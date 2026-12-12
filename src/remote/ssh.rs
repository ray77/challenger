//! SFTP, and SCP + shell commands when a server offers no SFTP (libssh2).
//!
//! Server keys are checked against ~/.ssh/known_hosts (only read, never
//! rewritten) and Challenger's own known_hosts in its settings folder, where
//! keys the user trusted in Challenger are added.
//!
//! Login with the password (then keyboard-interactive with it), or with an
//! SSH key: a chosen key file, or like ssh itself the keys in ssh-agent and
//! then id_ed25519 / id_ecdsa / id_rsa in ~/.ssh.

use super::backend::{pump, Backend, Error, Progress, RemoteEntry, Result};
use super::config::Server;
use super::keys;
use super::{lsparse, shell_quote};
use crate::i18n::{t, tf};
use ssh2::{CheckResult, ErrorCode, HashType, HostKeyType, KeyboardInteractivePrompt, KnownHostFileKind, Prompt, Session, Sftp};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub struct Ssh {
    sess: Session,
    /// None: SCP mode (no SFTP on the server).
    sftp: Option<Sftp>,
}

pub struct Options<'a> {
    /// SHA256 fingerprint the user accepted for an unknown server.
    pub accept_key: Option<&'a str>,
    /// Challenger's own known_hosts file.
    pub own_known_hosts: &'a Path,
    /// Use SCP even when SFTP is there (tests).
    pub force_scp: bool,
    /// Folder with the usual key files; None = ~/.ssh.
    pub ssh_dir: Option<&'a Path>,
    /// ssh-agent socket; None = $SSH_AUTH_SOCK.
    pub agent_sock: Option<&'a Path>,
}

fn map(e: ssh2::Error) -> Error {
    // Lost / refused connections and timeouts (LIBSSH2_ERROR_SOCKET_*, TIMEOUT).
    match e.code() {
        ErrorCode::Session(-1 | -2 | -3 | -7 | -9 | -13 | -30 | -43) => Error::Connect(e.message().to_string()),
        _ => Error::Other(e.message().to_string()),
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Connect(e.to_string())
}

pub fn tcp_connect(host: &str, port: u16) -> Result<TcpStream> {
    let addrs: Vec<_> = (host.trim(), port).to_socket_addrs().map_err(|e| Error::Connect(e.to_string()))?.collect();
    let mut last = Error::Connect(t("Server nicht gefunden.").into());
    for a in addrs {
        match TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
            Ok(s) => return Ok(s),
            Err(e) => last = io(e),
        }
    }
    Err(last)
}

struct PasswordPrompt<'a>(&'a str);

impl KeyboardInteractivePrompt for PasswordPrompt<'_> {
    fn prompt<'b>(&mut self, _user: &str, _instructions: &str, prompts: &[Prompt<'b>]) -> Vec<String> {
        prompts.iter().map(|_| self.0.to_string()).collect()
    }
}

fn key_type_name(k: HostKeyType) -> &'static str {
    match k {
        HostKeyType::Rsa => "RSA",
        HostKeyType::Dss => "DSA",
        HostKeyType::Ecdsa256 => "ECDSA-256",
        HostKeyType::Ecdsa384 => "ECDSA-384",
        HostKeyType::Ecdsa521 => "ECDSA-521",
        HostKeyType::Ed25519 => "ED25519",
        HostKeyType::Unknown => "?",
    }
}

fn check_host_key(sess: &Session, s: &Server, opt: &Options) -> Result<()> {
    let (key, ktype) = sess.host_key().ok_or_else(|| Error::Other(t("Der Server hat keinen Schlüssel gesendet.").into()))?;
    let fp = sess.host_key_hash(HashType::Sha256).map(|h| format!("SHA256:{}", super::base64_nopad(h))).unwrap_or_default();
    let host = s.host.trim();
    let mut files = vec![opt.own_known_hosts.to_path_buf()];
    if let Some(home) = dirs::home_dir() {
        files.insert(0, home.join(".ssh/known_hosts"));
    }
    for f in &files {
        if !f.exists() {
            continue;
        }
        let mut kh = sess.known_hosts().map_err(map)?;
        // Lines libssh2 can't read are skipped; what it read is checked.
        let _ = kh.read_file(f, KnownHostFileKind::OpenSSH);
        match kh.check_port(host, s.port, key) {
            CheckResult::Match => return Ok(()),
            CheckResult::Mismatch => return Err(Error::HostKeyChanged { host: host.to_string(), fingerprint: fp }),
            CheckResult::NotFound | CheckResult::Failure => {}
        }
    }
    if opt.accept_key != Some(fp.as_str()) || fp.is_empty() {
        return Err(Error::UnknownHost { host: host.to_string(), key_type: key_type_name(ktype).into(), fingerprint: fp });
    }
    // Trusted by the user: remember it in Challenger's own file.
    let mut kh = sess.known_hosts().map_err(map)?;
    if opt.own_known_hosts.exists() {
        kh.read_file(opt.own_known_hosts, KnownHostFileKind::OpenSSH).map_err(map)?;
    }
    let entry = if s.port == 22 { host.to_string() } else { format!("[{host}]:{}", s.port) };
    kh.add(&entry, key, "Challenger", ktype.into()).map_err(map)?;
    if let Some(d) = opt.own_known_hosts.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    kh.write_file(opt.own_known_hosts, KnownHostFileKind::OpenSSH).map_err(map)?;
    Ok(())
}

pub fn connect(s: &Server, secret: &str, opt: &Options) -> Result<Ssh> {
    let tcp = tcp_connect(&s.host, s.port)?;
    let mut sess = Session::new().map_err(map)?;
    sess.set_tcp_stream(tcp);
    sess.set_timeout(30_000);
    sess.handshake().map_err(map)?;
    check_host_key(&sess, s, opt)?;
    authenticate(&sess, s, secret, opt)?;
    sess.set_keepalive(true, 30);
    let sftp = if opt.force_scp { None } else { sess.sftp().ok() };
    Ok(Ssh { sess, sftp })
}

/// `secret`: the password, or the passphrase of the key (may be empty).
fn authenticate(sess: &Session, s: &Server, secret: &str, opt: &Options) -> Result<()> {
    let methods = match sess.auth_methods(&s.user) {
        Ok(m) => m.to_string(),
        // The server let the user in without any check ("none").
        Err(_) if sess.authenticated() => return Ok(()),
        Err(e) => return Err(map(e)),
    };
    let has = |m: &str| methods.split(',').any(|x| x.trim() == m);
    if !s.uses_key() {
        if !has("password") && !has("keyboard-interactive") && has("publickey") {
            return Err(Error::KeyOnly);
        }
        if has("password") {
            let _ = sess.userauth_password(&s.user, secret);
        }
        if !sess.authenticated() && has("keyboard-interactive") {
            let _ = sess.userauth_keyboard_interactive(&s.user, &mut PasswordPrompt(secret));
        }
        return if sess.authenticated() { Ok(()) } else { Err(Error::Auth) };
    }
    if !has("publickey") {
        return Err(Error::Key(t("Der Server erlaubt keine Anmeldung mit SSH-Schlüssel – bitte bei „Anmeldung“ „Passwort“ wählen.").into()));
    }
    // A chosen key file.
    if !s.key.trim().is_empty() {
        let path = keys::expand(&s.key);
        return key_file(sess, &s.user, &path, secret).map_err(|f| f.into_error(&path));
    }
    // Automatic, like ssh: the keys in ssh-agent, then the usual files.
    let (ok, mut tried) = agent_auth(sess, &s.user, opt.agent_sock);
    if ok {
        return Ok(());
    }
    let dir = opt.ssh_dir.map(Path::to_path_buf).unwrap_or_else(keys::ssh_dir);
    let mut problem: Option<(KeyFail, PathBuf)> = None;
    for name in keys::DEFAULT_NAMES {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        match key_file(sess, &s.user, &path, secret) {
            Ok(()) => return Ok(()),
            Err(KeyFail::Other(e)) => return Err(e),
            Err(KeyFail::Rejected) => tried += 1,
            // Not readable (passphrase): tell that if no other key works.
            Err(f) => {
                if problem.is_none() {
                    problem = Some((f, path));
                }
            }
        }
    }
    let dir_s = keys::display(&dir);
    Err(match problem {
        Some((f, path)) => f.into_error(&path),
        None if tried == 0 => Error::Key(tf(
            "Kein SSH-Schlüssel gefunden: Der ssh-agent hat keinen, und in {} liegt keiner der üblichen Schlüssel (id_ed25519, id_ecdsa, id_rsa). Bitte die Schlüsseldatei auswählen.",
            &[&dir_s],
        )),
        None => Error::Key(tf(
            "Der Server hat keinen der Schlüssel angenommen (ssh-agent und {}). Der öffentliche Schlüssel (.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen – oder die passende Schlüsseldatei auswählen.",
            &[&dir_s],
        )),
    })
}

/// Why logging in with one key file did not work.
enum KeyFail {
    Missing,
    NeedsPassphrase,
    WrongPassphrase,
    /// Format libssh2 cannot read.
    Unreadable,
    Rejected,
    /// Connection lost etc.
    Other(Error),
}

impl KeyFail {
    fn into_error(self, path: &Path) -> Error {
        let p = keys::display(path);
        Error::Key(match self {
            KeyFail::Missing => tf("Schlüsseldatei nicht gefunden: {}", &[&p]),
            KeyFail::NeedsPassphrase => tf("Der Schlüssel {} ist mit einer Passphrase geschützt – bitte die Passphrase eingeben.", &[&p]),
            KeyFail::WrongPassphrase => tf("Die Passphrase für den Schlüssel {} ist falsch.", &[&p]),
            KeyFail::Unreadable => tf("Der Schlüssel {} konnte nicht gelesen werden (Format wird nicht unterstützt).", &[&p]),
            KeyFail::Rejected => tf("Der Server hat den Schlüssel {} abgelehnt. Der öffentliche Schlüssel ({}.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen.", &[&p, &p]),
            KeyFail::Other(e) => return e,
        })
    }
}

fn key_file(sess: &Session, user: &str, path: &Path, passphrase: &str) -> std::result::Result<(), KeyFail> {
    if !path.is_file() {
        return Err(KeyFail::Missing);
    }
    let encrypted = keys::is_encrypted(path);
    // Without a passphrase it can't be read: don't spend a login attempt.
    if encrypted == Some(true) && passphrase.is_empty() {
        return Err(KeyFail::NeedsPassphrase);
    }
    let pass = (!passphrase.is_empty()).then_some(passphrase);
    match sess.userauth_pubkey_file(user, None, path, pass) {
        Ok(()) if sess.authenticated() => Ok(()),
        Ok(()) => Err(KeyFail::Rejected),
        // LIBSSH2_ERROR_FILE: the private key could not be read.
        Err(e) if e.code() == ErrorCode::Session(-16) => Err(if encrypted == Some(true) { KeyFail::WrongPassphrase } else { KeyFail::Unreadable }),
        // AUTHENTICATION_FAILED, PUBLICKEY_UNVERIFIED
        Err(e) if matches!(e.code(), ErrorCode::Session(-18 | -19)) => Err(KeyFail::Rejected),
        Err(e) => match map(e) {
            Error::Connect(m) => Err(KeyFail::Other(Error::Connect(m))),
            _ => Err(KeyFail::Rejected),
        },
    }
}

/// Tries the keys of ssh-agent. (logged in?, number of keys tried)
fn agent_auth(sess: &Session, user: &str, sock: Option<&Path>) -> (bool, usize) {
    let Ok(mut agent) = sess.agent() else { return (false, 0) };
    if let Some(p) = sock {
        if agent.set_identity_path(p).is_err() {
            return (false, 0);
        }
    }
    if agent.connect().is_err() {
        return (false, 0);
    }
    let ids = if agent.list_identities().is_ok() { agent.identities().unwrap_or_default() } else { vec![] };
    let mut tried = 0;
    let mut ok = false;
    for id in &ids {
        tried += 1;
        if agent.userauth(user, id).is_ok() && sess.authenticated() {
            ok = true;
            break;
        }
    }
    let _ = agent.disconnect();
    (ok, tried)
}

impl Ssh {
    /// Runs a shell command on the server: (exit status, stdout, stderr).
    fn run(&self, cmd: &str) -> Result<(i32, String, String)> {
        let mut ch = self.sess.channel_session().map_err(map)?;
        ch.exec(cmd).map_err(map)?;
        let mut out = String::new();
        ch.read_to_string(&mut out).map_err(io)?;
        let mut err = String::new();
        let _ = ch.stderr().read_to_string(&mut err);
        let _ = ch.wait_close();
        Ok((ch.exit_status().unwrap_or(-1), out, err))
    }

    fn run_ok(&self, cmd: &str) -> Result<String> {
        let (code, out, err) = self.run(cmd)?;
        if code != 0 {
            let msg = err.trim();
            return Err(Error::Other(if msg.is_empty() { format!("{cmd}: {code}") } else { msg.to_string() }));
        }
        Ok(out)
    }

    fn sftp_list(sftp: &Sftp, dir: &str) -> Result<Vec<RemoteEntry>> {
        let mut out = vec![];
        for (path, st) in sftp.readdir(Path::new(dir)).map_err(map)? {
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
            if name == "." || name == ".." {
                continue;
            }
            let is_link = st.file_type().is_symlink();
            // A link counts as a folder when it points to one.
            let is_dir = if is_link { sftp.stat(&path).map(|t| t.is_dir()).unwrap_or(false) } else { st.is_dir() };
            out.push(RemoteEntry {
                name,
                is_dir,
                is_link,
                size: if is_dir { 0 } else { st.size.unwrap_or(0) },
                modified: st.mtime.map(|m| SystemTime::UNIX_EPOCH + Duration::from_secs(m)),
            });
        }
        Ok(out)
    }

    fn scp_list(&self, dir: &str) -> Result<Vec<RemoteEntry>> {
        const SEP: &str = "@@CHALLENGER-DEREF@@";
        let out = self.run_ok(&format!(
            "cd -- {} || exit 1; LC_ALL=C ls -la; echo {SEP}; LC_ALL=C ls -laL 2>/dev/null; exit 0",
            shell_quote(dir)
        ))?;
        let (plain, deref) = out.split_once(SEP).unwrap_or((&out, ""));
        let now = chrono::Local::now();
        let dirs: std::collections::HashSet<String> = lsparse::parse(deref, now).into_iter().filter(|e| e.is_dir).map(|e| e.name).collect();
        let mut list = lsparse::parse(plain, now);
        for e in &mut list {
            if e.is_link {
                e.is_dir = dirs.contains(&e.name);
            }
        }
        Ok(list)
    }
}

impl Backend for Ssh {
    fn kind(&self) -> &'static str {
        if self.sftp.is_some() {
            "SFTP"
        } else {
            "SCP"
        }
    }

    fn home(&mut self) -> Result<String> {
        match &self.sftp {
            Some(s) => Ok(s.realpath(Path::new(".")).map_err(map)?.to_string_lossy().to_string()),
            None => Ok(self.run_ok("pwd")?.trim().to_string()),
        }
    }

    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>> {
        match &self.sftp {
            Some(s) => Self::sftp_list(s, dir),
            None => self.scp_list(dir),
        }
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        match &self.sftp {
            Some(s) => s.mkdir(Path::new(path), 0o755).map_err(map),
            None => self.run_ok(&format!("mkdir -- {}", shell_quote(path))).map(|_| ()),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        match &self.sftp {
            Some(s) => s.rename(Path::new(from), Path::new(to), None).map_err(map),
            None => self.run_ok(&format!("mv -n -- {} {}", shell_quote(from), shell_quote(to))).map(|_| ()),
        }
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        match &self.sftp {
            Some(s) => s.unlink(Path::new(path)).map_err(map),
            None => self.run_ok(&format!("rm -f -- {}", shell_quote(path))).map(|_| ()),
        }
    }

    fn remove_dir(&mut self, path: &str) -> Result<()> {
        match &self.sftp {
            Some(s) => s.rmdir(Path::new(path)).map_err(map),
            None => self.run_ok(&format!("rmdir -- {}", shell_quote(path))).map(|_| ()),
        }
    }

    fn download(&mut self, remote: &str, out: &mut dyn Write, progress: Progress) -> Result<()> {
        match &self.sftp {
            Some(s) => {
                let mut f = s.open(Path::new(remote)).map_err(map)?;
                pump(&mut f, out, None, progress).map(|_| ())
            }
            None => {
                let (mut ch, st) = self.sess.scp_recv(Path::new(remote)).map_err(map)?;
                let r = pump(&mut ch, out, Some(st.size()), progress);
                // Also when cancelled: a channel left open breaks the session.
                let _ = ch.send_eof();
                if r.is_ok() {
                    let _ = ch.wait_eof();
                }
                let _ = ch.close();
                let _ = ch.wait_close();
                r.map(|_| ())
            }
        }
    }

    fn upload(&mut self, input: &mut dyn Read, size: u64, remote: &str, progress: Progress) -> Result<()> {
        match &self.sftp {
            Some(s) => {
                let mut f = s.create(Path::new(remote)).map_err(map)?;
                pump(input, &mut f, None, progress).map(|_| ())
            }
            None => {
                let mut ch = self.sess.scp_send(Path::new(remote), 0o644, size, None).map_err(map)?;
                if let Err(e) = pump(input, &mut ch, Some(size), progress) {
                    let _ = ch.send_eof();
                    let _ = ch.close();
                    let _ = ch.wait_close();
                    return Err(e);
                }
                ch.send_eof().map_err(map)?;
                ch.wait_eof().map_err(map)?;
                ch.close().map_err(map)?;
                ch.wait_close().map_err(map)?;
                Ok(())
            }
        }
    }

    fn alive(&mut self) -> bool {
        match &self.sftp {
            Some(s) => s.realpath(Path::new(".")).is_ok(),
            None => self.run("true").map(|r| r.0 == 0).unwrap_or(false),
        }
    }
}
