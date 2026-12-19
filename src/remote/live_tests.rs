//! Tests against real servers – only the throwaway ones from
//! `scripts/remote-test-servers.py` on 127.0.0.1. Export the CHALLENGER_TEST_*
//! lines it prints, then: `cargo test -- --ignored remote::live`.

use super::backend::{exists, remove_tree, Backend, Error};
use super::config::{Auth, Proto, Server};
use super::conn::{open_server, Conn, ConnectOpts, Reply, Source, State};
use super::{join, transfer};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} fehlt – Testserver starten (scripts/remote-test-servers.py)"))
}

fn server(proto: Proto, var: &str) -> Server {
    let addr = env(var);
    let (host, port) = addr.rsplit_once(':').unwrap();
    assert_eq!(host, "127.0.0.1", "nur lokale Testserver");
    Server { id: 1, name: var.into(), proto, host: host.into(), port: port.parse().unwrap(), user: env("CHALLENGER_TEST_USER"), ..Default::default() }
}

fn pw() -> String {
    env("CHALLENGER_TEST_PASS")
}

/// A fresh local folder below the test servers' folder.
fn scratch(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = PathBuf::from(env("CHALLENGER_TEST_DIR")).join(format!("local-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(tag: &str) -> ConnectOpts {
    ConnectOpts { known_hosts: scratch(tag).join("known_hosts"), ..Default::default() }
}

/// Connects to an SSH test server, trusting its key the way the UI does.
fn ssh_trusted(s: &Server, o: &mut ConnectOpts) -> Box<dyn Backend> {
    match open_server(s, &pw(), o) {
        Err(Error::UnknownHost { fingerprint, .. }) => o.accept_key = Some(fingerprint),
        Ok(_) => panic!("unbekannter Server ohne Rückfrage akzeptiert"),
        Err(e) => panic!("{e}"),
    }
    let b = open_server(s, &pw(), o).unwrap();
    o.accept_key = None;
    b
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

/// Everything the file list does: new folder, upload, list, download,
/// rename, delete – with a name that needs quoting in a shell.
fn exercise(b: &mut dyn Backend) {
    let home = b.home().unwrap();
    let dir = join(&home, "Prüf Ordner 'x' $HOME");
    b.mkdir(&dir).unwrap();
    assert!(exists(b, &dir).unwrap());

    let data = pattern(300_001);
    let file = join(&dir, "a b.bin");
    let mut last = 0;
    b.upload(&mut &data[..], data.len() as u64, &file, &mut |n| {
        last = n;
        true
    })
    .unwrap();
    assert_eq!(last, data.len() as u64);

    let list = b.list(&dir).unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0].name, "a b.bin");
    assert_eq!(list[0].size, data.len() as u64);
    assert!(!list[0].is_dir && list[0].modified.is_some());

    let mut back = vec![];
    b.download(&file, &mut back, &mut |_| true).unwrap();
    assert!(back == data, "Download weicht ab");

    let renamed = join(&dir, "c.bin");
    b.rename(&file, &renamed).unwrap();
    let names: Vec<String> = b.list(&dir).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["c.bin"]);

    // A cancelled upload reports Cancelled.
    let r = b.upload(&mut &data[..], data.len() as u64, &join(&dir, "abbruch.bin"), &mut |n| n < 100_000);
    assert_eq!(r, Err(Error::Cancelled));
    // The session still works after a cancelled transfer.
    let _ = b.remove_file(&join(&dir, "abbruch.bin"));
    assert!(b.alive());

    let sub = join(&dir, "unter");
    b.mkdir(&sub).unwrap();
    b.upload(&mut &b"hallo"[..], 5, &join(&sub, "x.txt"), &mut |_| true).unwrap();
    let l = b.list(&dir).unwrap();
    assert!(l.iter().any(|e| e.name == "unter" && e.is_dir));

    // Refuses to delete the root.
    assert!(remove_tree(b, "/", true).is_err());
    remove_tree(b, &dir, true).unwrap();
    assert!(!exists(b, &dir).unwrap());
}

#[test]
#[ignore]
fn live_sftp() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SFTP");
    let mut o = opts("sftp");
    // Unknown key: asks; accepted key goes into Challenger's own known_hosts.
    let fp = match open_server(&s, &pw(), &o) {
        Err(Error::UnknownHost { fingerprint, key_type, .. }) => {
            assert!(fingerprint.starts_with("SHA256:") && key_type == "ED25519", "{fingerprint} {key_type}");
            fingerprint
        }
        other => panic!("{:?}", other.err()),
    };
    // A wrong fingerprint is not enough.
    o.accept_key = Some("SHA256:falsch".into());
    assert!(matches!(open_server(&s, &pw(), &o).err(), Some(Error::UnknownHost { .. })));
    o.accept_key = Some(fp);
    let mut b = open_server(&s, &pw(), &o).unwrap();
    assert_eq!(b.kind(), "SFTP");
    let kh = std::fs::read_to_string(&o.known_hosts).unwrap();
    assert!(kh.contains(&format!("[127.0.0.1]:{}", s.port)), "{kh}");
    // Known now: no question.
    o.accept_key = None;
    open_server(&s, &pw(), &o).unwrap();
    // Wrong password.
    assert_eq!(open_server(&s, "falsch", &o).err(), Some(Error::Auth));
    exercise(b.as_mut());
    assert!(b.alive());
}

#[test]
#[ignore]
fn live_sftp_changed_key_is_refused() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SFTP");
    let o = opts("mismatch");
    // Some other ed25519 key for the same host and port.
    let mut blob = vec![0, 0, 0, 11];
    blob.extend_from_slice(b"ssh-ed25519");
    blob.extend_from_slice(&[0, 0, 0, 32]);
    blob.extend_from_slice(&[42u8; 32]);
    std::fs::write(&o.known_hosts, format!("[127.0.0.1]:{} ssh-ed25519 {}\n", s.port, super::base64_nopad(&blob))).unwrap();
    match open_server(&s, &pw(), &o).err() {
        Some(Error::HostKeyChanged { fingerprint, .. }) => assert!(fingerprint.starts_with("SHA256:")),
        other => panic!("{other:?}"),
    }
    // Accepting the new fingerprint does not override a changed key.
    let mut o2 = o.clone();
    o2.accept_key = Some("x".into());
    assert!(matches!(open_server(&s, &pw(), &o2).err(), Some(Error::HostKeyChanged { .. })));
}

#[test]
#[ignore]
fn live_scp_fallback() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SCP");
    let mut o = opts("scp");
    let mut b = ssh_trusted(&s, &mut o);
    assert_eq!(b.kind(), "SCP", "Server ohne SFTP muss auf SCP ausweichen");
    assert_eq!(b.home().unwrap(), std::fs::canonicalize(env("CHALLENGER_TEST_SCP_ROOT")).unwrap().to_string_lossy());
    exercise(b.as_mut());
    // Links: a link to a folder counts as a folder.
    let root = PathBuf::from(env("CHALLENGER_TEST_SCP_ROOT"));
    let _ = std::fs::create_dir_all(root.join("ziel ordner"));
    let _ = std::os::unix::fs::symlink("ziel ordner", root.join("verweis"));
    let home = b.home().unwrap();
    let l = b.list(&home).unwrap();
    let link = l.iter().find(|e| e.name == "verweis").expect("verweis");
    assert!(link.is_link && link.is_dir, "{link:?}");
    let _ = std::fs::remove_file(root.join("verweis"));
    let _ = std::fs::remove_dir(root.join("ziel ordner"));
}

#[test]
#[ignore]
fn live_ftp() {
    let s = server(Proto::Ftp, "CHALLENGER_TEST_FTP");
    let o = opts("ftp");
    assert_eq!(open_server(&s, "falsch", &o).err(), Some(Error::Auth));
    let mut b = open_server(&s, &pw(), &o).unwrap();
    assert_eq!(b.kind(), "FTP");
    exercise(b.as_mut());
    assert!(b.alive());
}

#[test]
#[ignore]
fn live_ftps_rejects_untrusted_certificate() {
    // The test server has a self-signed certificate: macOS does not trust it,
    // so the connection must fail instead of silently going unencrypted.
    let s = server(Proto::Ftps, "CHALLENGER_TEST_FTPS");
    match open_server(&s, &pw(), &opts("ftps")).err() {
        Some(Error::Tls(msg)) => assert!(!msg.is_empty()),
        other => panic!("{other:?}"),
    }
}

#[test]
#[ignore]
fn live_worker_and_transfers() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SFTP");
    let mut o = opts("worker");
    drop(ssh_trusted(&s, &mut o));
    let mut c = Conn::start(7, s.clone(), pw(), o.clone());
    let home = match c.wait() {
        Some(Reply::Connected { kind: "SFTP", home, .. }) => home,
        other => panic!("{other:?}"),
    };
    assert!(matches!(c.state, State::Ready { .. }));
    let dest = join(&home, "Übertragung");
    let t = c.mkdir(&dest);
    assert!(matches!(c.wait(), Some(Reply::Done { token, result: Ok(()) }) if token == t));

    // Upload a local tree, twice: the second copy gets a new name.
    let local = scratch("up");
    std::fs::create_dir_all(local.join("Ordner/tief")).unwrap();
    std::fs::write(local.join("Ordner/eins.txt"), b"eins").unwrap();
    std::fs::write(local.join("Ordner/tief/zwei.bin"), pattern(70_000)).unwrap();
    std::fs::write(local.join("Ordner/.DS_Store"), b"x").unwrap();
    let wait = |j: &transfer::Job| loop {
        let p = j.snapshot();
        if p.finished {
            return p;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    for expected in ["Ordner", "Ordner - Kopie"] {
        let j = transfer::start(7, Source::server(s.clone(), pw(), o.clone()), transfer::Kind::Upload { items: vec![local.join("Ordner")], dest: dest.clone(), cut: false });
        let p = wait(&j);
        assert_eq!(p.error, None);
        assert_eq!((p.files_total, p.files_done, p.done, p.total), (2, 2, 70_004, 70_004));
        assert_eq!(p.created, [join(&dest, expected)]);
    }
    let t = c.list(&join(&dest, "Ordner"));
    match c.wait() {
        Some(Reply::Listed { token, result: Ok(l), .. }) if token == t => {
            let mut n: Vec<_> = l.iter().map(|e| (e.name.clone(), e.is_dir)).collect();
            n.sort();
            assert_eq!(n, [("eins.txt".to_string(), false), ("tief".to_string(), true)]);
        }
        other => panic!("{other:?}"),
    }

    // Download it again and compare.
    let down = scratch("down");
    let item = transfer::RemoteItem { path: join(&dest, "Ordner"), is_dir: true, is_link: false, size: 0 };
    let j = transfer::start(7, Source::server(s.clone(), pw(), o.clone()), transfer::Kind::Download { items: vec![item.clone()], dest: down.clone(), cut: false, open_after: false, limit: None });
    let p = wait(&j);
    assert_eq!(p.error, None);
    assert_eq!(std::fs::read(down.join("Ordner/tief/zwei.bin")).unwrap(), pattern(70_000));
    assert_eq!(std::fs::read(down.join("Ordner/eins.txt")).unwrap(), b"eins");
    // Second download of the same folder: "Ordner - Kopie".
    let p = wait(&transfer::start(7, Source::server(s.clone(), pw(), o.clone()), transfer::Kind::Download { items: vec![item], dest: down.clone(), cut: true, open_after: false, limit: None }));
    assert_eq!(p.error, None);
    assert!(down.join("Ordner - Kopie/tief/zwei.bin").exists());
    // cut = true: the server copy is gone.
    let t = c.list(&dest);
    match c.wait() {
        Some(Reply::Listed { token, result: Ok(l), .. }) if token == t => {
            let n: Vec<_> = l.iter().map(|e| e.name.as_str()).collect();
            assert_eq!(n, ["Ordner - Kopie"]);
        }
        other => panic!("{other:?}"),
    }

    // Cancelling a transfer removes the half-written file.
    let big = scratch("big");
    std::fs::write(big.join("gross.bin"), pattern(8_000_000)).unwrap();
    let j = transfer::start(7, Source::server(s.clone(), pw(), o.clone()), transfer::Kind::Upload { items: vec![big.join("gross.bin")], dest: dest.clone(), cut: false });
    j.cancel();
    let p = wait(&j);
    assert_eq!(p.error.as_deref(), Some(Error::Cancelled.to_string().as_str()));

    let t = c.remove(vec![(dest.clone(), true, false)]);
    assert!(matches!(c.wait(), Some(Reply::Done { token, result: Ok(()) }) if token == t));
    let t = c.list(&home);
    match c.wait() {
        Some(Reply::Listed { token, result: Ok(l), .. }) if token == t => assert!(l.iter().all(|e| e.name != "Übertragung")),
        other => panic!("{other:?}"),
    }
}

#[test]
#[ignore]
fn live_keychain_round_trip() {
    // A made-up host (.invalid never resolves); the entry is removed again.
    let s = Server { id: 1, proto: Proto::Sftp, host: "challenger-test.invalid".into(), port: 2222, user: "test".into(), ..Default::default() };
    super::keychain::delete(&s);
    assert_eq!(super::keychain::get(&s), None);
    super::keychain::set(&s, "geheim-1").unwrap();
    assert_eq!(super::keychain::get(&s).as_deref(), Some("geheim-1"));
    super::keychain::set(&s, "geheim-2").unwrap();
    assert_eq!(super::keychain::get(&s).as_deref(), Some("geheim-2"));
    // The key passphrase is a separate item: setting one leaves the other.
    let k = Server { auth: super::config::Auth::Key, ..s.clone() };
    assert_eq!(super::keychain::get(&k), None);
    super::keychain::set(&k, "passphrase").unwrap();
    assert_eq!(super::keychain::get(&k).as_deref(), Some("passphrase"));
    assert_eq!(super::keychain::get(&s).as_deref(), Some("geheim-2"));
    super::keychain::set(&s, "geheim-3").unwrap();
    assert_eq!(super::keychain::get(&k).as_deref(), Some("passphrase"));
    super::keychain::delete(&s);
    assert_eq!(super::keychain::get(&s), None);
    assert_eq!(super::keychain::get(&k), None);
}

#[test]
#[ignore]
fn live_scp_transfer_tree() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SCP");
    let mut o = opts("scptree");
    let mut b = ssh_trusted(&s, &mut o);
    let home = b.home().unwrap();
    let dest = join(&home, "Baum Ziel");
    b.mkdir(&dest).unwrap();
    let local = scratch("scptree-up");
    std::fs::create_dir_all(local.join("Fotos/tief")).unwrap();
    std::fs::write(local.join("Fotos/eins.jpg"), pattern(300_000)).unwrap();
    std::fs::write(local.join("Fotos/zwei.jpg"), pattern(120_000)).unwrap();
    std::fs::write(local.join("Fotos/tief/drei.txt"), b"drei").unwrap();
    let j = transfer::start(1, Source::server(s.clone(), pw(), o.clone()), transfer::Kind::Upload { items: vec![local.join("Fotos")], dest: dest.clone(), cut: false });
    let p = loop {
        let p = j.snapshot();
        if p.finished {
            break p;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(p.error, None);
    assert_eq!((p.files_total, p.files_done), (3, 3));
    let mut names: Vec<(String, u64)> = b.list(&join(&dest, "Fotos")).unwrap().into_iter().map(|e| (e.name, e.size)).collect();
    names.sort();
    assert_eq!(names, [("eins.jpg".to_string(), 300_000), ("tief".to_string(), names[1].1), ("zwei.jpg".to_string(), 120_000)]);
    remove_tree(b.as_mut(), &dest, true).unwrap();
}

// ------------------------------------------------------------ SSH keys

/// Options for key tests: never the user's ~/.ssh or ssh-agent – an empty
/// folder and no agent unless a test sets them.
fn kopts(tag: &str) -> ConnectOpts {
    let d = scratch(tag);
    std::fs::create_dir_all(d.join("ssh")).unwrap();
    ConnectOpts { known_hosts: d.join("known_hosts"), ssh_dir: Some(d.join("ssh")), agent_sock: Some(d.join("kein-agent.sock")), ..Default::default() }
}

/// Server with key login; `key` empty = automatic.
fn key_server(var: &str, key: &str) -> Server {
    Server { auth: Auth::Key, key: key.into(), ..server(Proto::Sftp, var) }
}

/// Trusts the host key (asked before the login), then logs in.
fn key_open(s: &Server, secret: &str, o: &mut ConnectOpts) -> Result<Box<dyn Backend>, Error> {
    if o.accept_key.is_none() {
        match open_server(s, secret, o) {
            Err(Error::UnknownHost { fingerprint, .. }) => o.accept_key = Some(fingerprint),
            other => return other,
        }
    }
    open_server(s, secret, o)
}

fn key_err(r: Result<Box<dyn Backend>, Error>) -> String {
    match r {
        Err(Error::Key(m)) => m,
        Err(e) => panic!("erwartet Schlüssel-Fehler, bekommen: {e}"),
        Ok(_) => panic!("Anmeldung hätte scheitern sollen"),
    }
}

fn shown(p: &str) -> String {
    super::keys::display(std::path::Path::new(p))
}

#[test]
#[ignore]
fn live_key_only_server_refuses_password_with_hint() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SFTP_KEY");
    let mut o = kopts("keyonly");
    match key_open(&s, &pw(), &mut o) {
        Err(Error::KeyOnly) => {}
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("Passwort auf Schlüssel-Server angenommen"),
    }
    // And the other way round: a password-only server.
    let p = key_server("CHALLENGER_TEST_SFTP", &env("CHALLENGER_TEST_KEY"));
    let m = key_err(key_open(&p, "", &mut kopts("pwonly")));
    assert_eq!(m, crate::i18n::t("Der Server erlaubt keine Anmeldung mit SSH-Schlüssel – bitte bei „Anmeldung“ „Passwort“ wählen."));
}

#[test]
#[ignore]
fn live_key_files() {
    use crate::i18n::tf;
    let mut o = kopts("keyfiles");
    // ed25519 without passphrase; RSA in the old PEM format.
    for var in ["CHALLENGER_TEST_KEY", "CHALLENGER_TEST_KEY_RSA"] {
        let s = key_server("CHALLENGER_TEST_SFTP_KEY", &env(var));
        let mut b = key_open(&s, "", &mut o).unwrap_or_else(|e| panic!("{var}: {e}"));
        assert_eq!(b.kind(), "SFTP");
        b.home().unwrap();
    }
    // Protected key: no passphrase, wrong one, right one.
    let enc = env("CHALLENGER_TEST_KEY_ENC");
    let s = key_server("CHALLENGER_TEST_SFTP_KEY", &enc);
    assert_eq!(key_err(key_open(&s, "", &mut o)), tf("Der Schlüssel {} ist mit einer Passphrase geschützt – bitte die Passphrase eingeben.", &[&shown(&enc)]));
    assert_eq!(key_err(key_open(&s, "falsch", &mut o)), tf("Die Passphrase für den Schlüssel {} ist falsch.", &[&shown(&enc)]));
    key_open(&s, &env("CHALLENGER_TEST_KEY_PASS"), &mut o).unwrap().home().unwrap();
    // Key the server does not know; a file that is not there.
    let other = env("CHALLENGER_TEST_KEY_OTHER");
    let s = key_server("CHALLENGER_TEST_SFTP_KEY", &other);
    let o2 = shown(&other);
    assert_eq!(
        key_err(key_open(&s, "", &mut o)),
        tf("Der Server hat den Schlüssel {} abgelehnt. Der öffentliche Schlüssel ({}.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen.", &[&o2, &o2])
    );
    let gone = format!("{other}-gibts-nicht");
    let s = key_server("CHALLENGER_TEST_SFTP_KEY", &gone);
    assert_eq!(key_err(key_open(&s, "", &mut o)), tf("Schlüsseldatei nicht gefunden: {}", &[&shown(&gone)]));
}

#[test]
#[ignore]
fn live_key_automatic() {
    use crate::i18n::tf;
    let s = key_server("CHALLENGER_TEST_SFTP_KEY", "");
    // Our own agent (holds KEY_AGENT), empty key folder.
    let mut o = kopts("auto-agent");
    o.agent_sock = Some(env("CHALLENGER_TEST_AGENT").into());
    key_open(&s, "", &mut o).unwrap().home().unwrap();
    // No agent, id_ed25519 in the key folder.
    let mut o = kopts("auto-file");
    o.ssh_dir = Some(env("CHALLENGER_TEST_SSH_DIR").into());
    key_open(&s, "", &mut o).unwrap().home().unwrap();
    // Nothing at all.
    let mut o = kopts("auto-none");
    let dir = shown(&o.ssh_dir.as_ref().unwrap().to_string_lossy());
    assert_eq!(
        key_err(key_open(&s, "", &mut o)),
        tf("Kein SSH-Schlüssel gefunden: Der ssh-agent hat keinen, und in {} liegt keiner der üblichen Schlüssel (id_ed25519, id_ecdsa, id_rsa). Bitte die Schlüsseldatei auswählen.", &[&dir])
    );
    // Only a key the server does not know.
    std::fs::copy(env("CHALLENGER_TEST_KEY_OTHER"), o.ssh_dir.as_ref().unwrap().join("id_rsa")).unwrap();
    assert_eq!(
        key_err(key_open(&s, "", &mut o)),
        tf("Der Server hat keinen der Schlüssel angenommen (ssh-agent und {}). Der öffentliche Schlüssel (.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen – oder die passende Schlüsseldatei auswählen.", &[&dir])
    );
    // A protected id_ed25519 without passphrase: says so.
    std::fs::copy(env("CHALLENGER_TEST_KEY_ENC"), o.ssh_dir.as_ref().unwrap().join("id_ed25519")).unwrap();
    let id = shown(&o.ssh_dir.as_ref().unwrap().join("id_ed25519").to_string_lossy());
    assert_eq!(key_err(key_open(&s, "", &mut o)), tf("Der Schlüssel {} ist mit einer Passphrase geschützt – bitte die Passphrase eingeben.", &[&id]));
    key_open(&s, &env("CHALLENGER_TEST_KEY_PASS"), &mut o).unwrap().home().unwrap();
}

/// SCP fallback with key login, the worker and a transfer on its own connection.
#[test]
#[ignore]
fn live_scp_key_worker_and_transfer() {
    let s = key_server("CHALLENGER_TEST_SCP_KEY", &env("CHALLENGER_TEST_KEY_ENC"));
    let pass = env("CHALLENGER_TEST_KEY_PASS");
    let mut o = kopts("scpkey");
    let mut b = key_open(&s, &pass, &mut o).unwrap();
    assert_eq!(b.kind(), "SCP");
    exercise(b.as_mut());
    let home = b.home().unwrap();
    let mut c = Conn::start(7, s.clone(), pass.clone(), o.clone());
    match c.wait() {
        Some(Reply::Connected { kind, .. }) => assert_eq!(kind, "SCP"),
        Some(Reply::Failed(e)) => panic!("{e}"),
        _ => panic!("unerwartete Antwort"),
    }
    assert!(matches!(c.state, State::Ready { .. }));
    let local = scratch("scpkey-up");
    std::fs::write(local.join("schluessel.txt"), b"per Schluessel").unwrap();
    let j = transfer::start(7, Source::server(s.clone(), pass, o), transfer::Kind::Upload { items: vec![local.join("schluessel.txt")], dest: home.clone(), cut: false });
    let p = loop {
        let p = j.snapshot();
        if p.finished {
            break p;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(p.error, None);
    let file = join(&home, "schluessel.txt");
    assert!(exists(b.as_mut(), &file).unwrap());
    b.remove_file(&file).unwrap();
}

/// Publishing an update leaves the new and the previous release on the server.
#[test]
#[ignore]
fn live_prune_releases() {
    let s = server(Proto::Sftp, "CHALLENGER_TEST_SFTP");
    let mut o = opts("prune");
    let mut b = ssh_trusted(&s, &mut o);
    let dir = join(&b.home().unwrap(), &format!("release-{}", std::process::id()));
    b.mkdir(&dir).unwrap();
    let files = ["Challenger-0.4.0.dmg", "Challenger-0.5.0.dmg", "Challenger-0.6.0.dmg", "Challenger-0.7.0.dmg", "latest.txt", "Notiz.dmg"];
    for n in files {
        b.upload(&mut &b"x"[..], 1, &join(&dir, n), &mut |_| true).unwrap();
    }
    let gone = crate::update::prune_releases(b.as_mut(), &dir, "Challenger-0.6.0.dmg").unwrap();
    assert_eq!(gone, ["Challenger-0.4.0.dmg"]);
    let mut left: Vec<String> = b.list(&dir).unwrap().into_iter().map(|e| e.name).collect();
    left.sort();
    assert_eq!(left, ["Challenger-0.5.0.dmg", "Challenger-0.6.0.dmg", "Challenger-0.7.0.dmg", "Notiz.dmg", "latest.txt"]);
    // Nothing more to do the second time.
    assert!(crate::update::prune_releases(b.as_mut(), &dir, "Challenger-0.6.0.dmg").unwrap().is_empty());
    remove_tree(b.as_mut(), &dir, true).unwrap();
}
