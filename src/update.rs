//! Updates: Challenger asks the release folder on the web server for the
//! newest version (`latest.txt`), downloads the DMG, mounts it out of sight,
//! checks the app in it (checksum, version, and the same code signature as the
//! running app – a DMG that someone else put on the server is refused),
//! replaces the installed app, unmounts and deletes the DMG and starts again.
//!
//! `Challenger --publish-update <dmg> [notes.txt]` uploads a release there by
//! SFTP; the password comes from the keychain (never from a file). Only the new
//! and the previous release DMG stay on the server.

use crate::i18n::{t, tf};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Where the releases are (HTTPS, read by the app).
const FEED: &str = "https://arcade4ever.net/challenger-release-88438843/";
/// Where `--publish-update` puts them (SFTP).
const UPLOAD_HOST: &str = "ftp.cluster100.hosting.ovh.net";
const UPLOAD_USER: &str = "arcadee";
const UPLOAD_DIR: &str = "www/challenger-release-88438843";

/// Test aid: CHALLENGER_UPDATE_URL=<folder URL> reads the releases from another place.
fn feed() -> String {
    let mut f = std::env::var("CHALLENGER_UPDATE_URL").unwrap_or_else(|_| FEED.to_string());
    if !f.ends_with('/') {
        f.push('/');
    }
    f
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub version: String,
    pub dmg: String,
    pub size: u64,
    pub sha256: String,
    pub notes: String,
}

/// `latest.txt`: key=value lines; "\n" in the notes stands for a line break.
fn parse_info(text: &str) -> Option<Info> {
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).map(|v| v.trim().to_string());
    let info = Info {
        version: get("version")?,
        dmg: get("dmg")?,
        size: get("size")?.parse().ok()?,
        sha256: get("sha256")?.to_lowercase(),
        notes: get("notes").unwrap_or_default().replace("\\n", "\n"),
    };
    // Only a plain file name in the same folder.
    let ok = !info.dmg.contains('/') && info.dmg.ends_with(".dmg") && info.sha256.len() == 64 && version_tuple(&info.version).is_some();
    ok.then_some(info)
}

fn render_info(i: &Info) -> String {
    format!("version={}\ndmg={}\nsize={}\nsha256={}\nnotes={}\n", i.version, i.dmg, i.size, i.sha256, i.notes.replace('\n', "\\n"))
}

fn version_tuple(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next().flatten().unwrap_or(0), it.next().flatten().unwrap_or(0)))
}

/// `a` is newer than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    match (version_tuple(a), version_tuple(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The installed app this process runs from (…/Challenger.app), if any.
pub fn installed_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.parent()?.parent()?.parent()?.to_path_buf();
    (app.extension().is_some_and(|e| e == "app") && exe.parent()?.ends_with("Contents/MacOS")).then_some(app)
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("{cmd}: {}", out.status) } else { err })
    }
}

fn fetch_info() -> Result<Option<Info>, String> {
    let url = format!("{}latest.txt", feed());
    let text = run("/usr/bin/curl", &["-fsSL", "--max-time", "20", "--proto", "=https,file", &url])
        .map_err(|e| tf("Die Update-Information konnte nicht geladen werden: {}", &[&e]))?;
    let info = parse_info(&text).ok_or_else(|| t("Die Update-Information auf dem Server ist ungültig.").to_string())?;
    Ok(newer(&info.version, current_version()).then_some(info))
}

#[derive(Clone, Debug)]
pub enum State {
    Checking,
    UpToDate,
    Available(Info),
    Downloading { done: u64, total: u64 },
    Installing(String),
    /// Installed: the app restarts now.
    Done(String),
    Failed(String),
}

pub struct Updater {
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
}

impl Updater {
    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn busy(&self) -> bool {
        matches!(self.state(), State::Checking | State::Downloading { .. } | State::Installing(_))
    }

    /// Asks the server for a newer version (in the background).
    pub fn check() -> Updater {
        let state = Arc::new(Mutex::new(State::Checking));
        let s = state.clone();
        std::thread::spawn(move || {
            let r = match fetch_info() {
                Ok(Some(i)) => State::Available(i),
                Ok(None) => State::UpToDate,
                Err(e) => State::Failed(e),
            };
            *s.lock().unwrap() = r;
            crate::mac::wake_ui();
        });
        Updater { state, cancel: Arc::new(AtomicBool::new(false)) }
    }

    /// Downloads and installs `info` (in the background).
    pub fn install(&self, info: Info) {
        let s = self.state.clone();
        let cancel = self.cancel.clone();
        cancel.store(false, Ordering::Relaxed);
        *s.lock().unwrap() = State::Downloading { done: 0, total: info.size };
        std::thread::spawn(move || {
            let r = match install(&info, &s, &cancel) {
                Ok(app) => State::Done(app.display().to_string()),
                Err(e) => State::Failed(e),
            };
            *s.lock().unwrap() = r;
            crate::mac::wake_ui();
        });
    }
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("Challenger").join("update")
}

/// Mounted DMG; unmounted (and the file deleted) when dropped.
struct Mounted {
    point: PathBuf,
    dmg: PathBuf,
}

impl Drop for Mounted {
    fn drop(&mut self) {
        let p = self.point.to_string_lossy().to_string();
        if run("/usr/bin/hdiutil", &["detach", &p, "-quiet"]).is_err() {
            let _ = run("/usr/bin/hdiutil", &["detach", &p, "-force", "-quiet"]);
        }
        let _ = std::fs::remove_dir(&self.point);
        let _ = std::fs::remove_file(&self.dmg);
    }
}

fn set(s: &Mutex<State>, st: State) {
    *s.lock().unwrap() = st;
    crate::mac::wake_ui();
}

fn install(info: &Info, s: &Mutex<State>, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let app = installed_app().ok_or_else(|| t("Updates gehen nur in der installierten App (Challenger.app).").to_string())?;
    let parent = app.parent().ok_or("?")?.to_path_buf();
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Leftovers of an update that was cut off (app quit meanwhile): old DMGs,
    // empty mount folders (a folder still mounted is not empty and stays).
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "dmg") {
                let _ = std::fs::remove_file(&p);
            } else if e.file_name().to_string_lossy().starts_with("mnt-") {
                let _ = std::fs::remove_dir(&p);
            }
        }
    }
    let dmg = dir.join(&info.dmg);
    let _ = std::fs::remove_file(&dmg);

    // 1. Download (curl in the background; progress from the file size).
    let url = format!("{}{}", feed(), info.dmg);
    let mut child = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--max-time", "1800", "--proto", "=https,file", "-o"])
        .arg(&dmg)
        .arg(&url)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&dmg);
            return Err(t("Abgebrochen.").into());
        }
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            if !st.success() {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    use std::io::Read;
                    let _ = e.read_to_string(&mut err);
                }
                let _ = std::fs::remove_file(&dmg);
                return Err(tf("Download fehlgeschlagen: {}", &[&err.trim()]));
            }
            break;
        }
        let done = std::fs::metadata(&dmg).map(|m| m.len()).unwrap_or(0);
        set(s, State::Downloading { done, total: info.size });
        std::thread::sleep(std::time::Duration::from_millis(150));
    }

    // 2. Checksum.
    set(s, State::Installing(t("Prüfen …").into()));
    let size = std::fs::metadata(&dmg).map(|m| m.len()).unwrap_or(0);
    let sum = run("/usr/bin/shasum", &["-a", "256", &dmg.to_string_lossy()]).unwrap_or_default();
    if size != info.size || sum.split_whitespace().next() != Some(info.sha256.as_str()) {
        let _ = std::fs::remove_file(&dmg);
        return Err(t("Die heruntergeladene Datei ist beschädigt (Prüfsumme stimmt nicht).").into());
    }

    // 3. Mount without showing it in Finder.
    let point = dir.join(format!("mnt-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&point);
    run(
        "/usr/bin/hdiutil",
        &["attach", &dmg.to_string_lossy(), "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", &point.to_string_lossy()],
    )
    .map_err(|e| {
        let _ = std::fs::remove_file(&dmg);
        let _ = std::fs::remove_dir(&point);
        tf("Das Update konnte nicht geöffnet werden: {}", &[&e])
    })?;
    let mounted = Mounted { point: point.clone(), dmg: dmg.clone() };
    let new_app = point.join("Challenger.app");

    // 4. Same version as announced, and signed like the running app.
    let plist = new_app.join("Contents/Info.plist");
    let v = run("/usr/libexec/PlistBuddy", &["-c", "Print :CFBundleShortVersionString", &plist.to_string_lossy()]).unwrap_or_default();
    if v.trim() != info.version {
        return Err(t("Das Update enthält nicht die angekündigte Version.").into());
    }
    let req = designated_requirement(&app)?;
    run("/usr/bin/codesign", &["--verify", "--deep", "--strict", &format!("-R={req}"), &new_app.to_string_lossy()])
        .map_err(|_| t("Das Update ist nicht von Challenger signiert – es wird nicht installiert.").to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err(t("Abgebrochen.").into());
    }

    // 5. Copy next to the installed app, then swap the two.
    set(s, State::Installing(t("Installieren …").into()));
    let staged = parent.join(".Challenger-update.app");
    let old = parent.join(".Challenger-alt.app");
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&old);
    run("/usr/bin/ditto", &[&new_app.to_string_lossy(), &staged.to_string_lossy()]).map_err(|e| {
        let _ = std::fs::remove_dir_all(&staged);
        tf("Das Update konnte nicht kopiert werden: {}", &[&e])
    })?;
    std::fs::rename(&app, &old).map_err(|e| {
        let _ = std::fs::remove_dir_all(&staged);
        tf("Die App konnte nicht ersetzt werden: {}", &[&e])
    })?;
    if let Err(e) = std::fs::rename(&staged, &app) {
        let _ = std::fs::rename(&old, &app);
        let _ = std::fs::remove_dir_all(&staged);
        return Err(tf("Die App konnte nicht ersetzt werden: {}", &[&e]));
    }
    let _ = std::fs::remove_dir_all(&old);
    // Launch Services should see the new version.
    let _ = run(
        "/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/LaunchServices.framework/Versions/A/Support/lsregister",
        &["-f", &app.to_string_lossy()],
    );
    drop(mounted);
    Ok(app)
}

/// The code requirement the running app is signed with ("designated => …").
fn designated_requirement(app: &Path) -> Result<String, String> {
    let out = Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(app).output().map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    text.lines()
        .find_map(|l| l.trim().strip_prefix("designated => ").map(str::to_string))
        // An ad-hoc signed app has no stable requirement: no updates for it.
        .filter(|r| !r.starts_with("cdhash"))
        .ok_or_else(|| t("Die installierte App ist nicht dauerhaft signiert – Updates sind nicht möglich.").to_string())
}

/// Starts the (new) app once this process has ended, then quits.
pub fn relaunch(app: &str) {
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; /usr/bin/open {}", std::process::id(), crate::remote::shell_quote(app));
    let _ = Command::new("/bin/sh").args(["-c", &script]).spawn();
    crate::mac::quit();
}

// ---------------------------------------------------------------------------
// Publishing a release (developer side).

/// `Challenger --publish-update <dmg> [notes.txt]`: uploads the DMG and then
/// `latest.txt` to the release folder (SFTP). The password is the keychain's
/// internet password for the upload server. An unknown server key is only
/// accepted with CHALLENGER_ACCEPT_KEY=<SHA256 fingerprint>.
pub fn publish(args: &[String]) -> Result<(), String> {
    use crate::remote::backend::Backend;
    let dmg = PathBuf::from(args.first().ok_or("usage: --publish-update <dmg> [notes.txt]")?);
    let name = dmg.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?.to_string();
    let version = name.trim_start_matches("Challenger-").trim_end_matches(".dmg").to_string();
    version_tuple(&version).ok_or(format!("no version in {name}"))?;
    let notes = match args.get(1) {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?.trim().to_string(),
        None => String::new(),
    };
    let size = std::fs::metadata(&dmg).map_err(|e| e.to_string())?.len();
    let sha256 = run("/usr/bin/shasum", &["-a", "256", &dmg.to_string_lossy()])?.split_whitespace().next().unwrap_or_default().to_string();
    let info = Info { version, dmg: name.clone(), size, sha256, notes };

    let pass = run("/usr/bin/security", &["find-internet-password", "-a", UPLOAD_USER, "-s", UPLOAD_HOST, "-w"])
        .map_err(|_| format!("no keychain password for {UPLOAD_USER}@{UPLOAD_HOST}"))?;
    let server = crate::remote::config::Server {
        proto: crate::remote::config::Proto::Sftp,
        host: UPLOAD_HOST.into(),
        port: 22,
        user: UPLOAD_USER.into(),
        ..Default::default()
    };
    let accept = std::env::var("CHALLENGER_ACCEPT_KEY").ok();
    let known = crate::app::config_dir_path().join("known_hosts");
    let opt = crate::remote::ssh::Options { accept_key: accept.as_deref(), own_known_hosts: &known, force_scp: false, ssh_dir: None, agent_sock: None };
    let mut b = crate::remote::ssh::connect(&server, pass.trim_end_matches('\n'), &opt).map_err(|e| match e {
        crate::remote::backend::Error::UnknownHost { fingerprint, .. } => {
            format!("unknown server key {fingerprint} – check it, then run again with CHALLENGER_ACCEPT_KEY={fingerprint}")
        }
        e => e.to_string(),
    })?;
    let put = |b: &mut crate::remote::ssh::Ssh, data: &mut dyn std::io::Read, size: u64, target: &str| -> Result<(), String> {
        // Under a temporary name first, so a half upload is never seen.
        let tmp = format!("{UPLOAD_DIR}/.{}.part", crate::remote::file_name(target));
        let _ = b.remove_file(&tmp);
        let mut last = 0u64;
        b.upload(data, size, &tmp, &mut |n| {
            if n >= last + 1_000_000 || n == size {
                eprint!("\r  {} {:>5.1} %", crate::remote::file_name(target), n as f64 * 100.0 / size.max(1) as f64);
                last = n;
            }
            true
        })
        .map_err(|e| e.to_string())?;
        eprintln!();
        let _ = b.remove_file(target);
        b.rename(&tmp, target).map_err(|e| e.to_string())
    };
    let mut f = std::fs::File::open(&dmg).map_err(|e| e.to_string())?;
    put(&mut b, &mut f, size, &format!("{UPLOAD_DIR}/{name}"))?;
    let text = render_info(&info);
    put(&mut b, &mut text.as_bytes(), text.len() as u64, &format!("{UPLOAD_DIR}/latest.txt"))?;
    // Only the new and the previous release stay on the server.
    match prune_releases(&mut b, UPLOAD_DIR, &name) {
        Ok(gone) => gone.iter().for_each(|n| eprintln!("  removed {n}")),
        Err(e) => eprintln!("  old releases not removed: {e}"),
    }
    eprintln!("published {} ({} bytes) to {}", info.version, info.size, feed());
    Ok(())
}

/// The version of a release DMG ("Challenger-1.2.3.dmg"). Other names – also
/// "Challenger-1.2.3 (2).dmg" – are no release, so they are never deleted.
fn release_version(name: &str) -> Option<(u32, u32, u32)> {
    let v = name.strip_prefix("Challenger-")?.strip_suffix(".dmg")?;
    let num = |x: &str| (!x.is_empty() && x.bytes().all(|c| c.is_ascii_digit())).then(|| x.parse().ok()).flatten();
    let p: Vec<u32> = v.split('.').map(num).collect::<Option<_>>()?;
    match p[..] {
        [a, b, c] => Some((a, b, c)),
        _ => None,
    }
}

/// The release DMGs to delete once `current` is published: all older than the
/// release before it. The previous one stays (an installed copy may still be
/// downloading it), newer ones are left alone (publishing an older version).
fn stale_releases(names: &[String], current: &str) -> Vec<String> {
    let Some(cur) = release_version(current) else { return Vec::new() };
    let Some(prev) = names.iter().filter_map(|n| release_version(n)).filter(|v| *v < cur).max() else { return Vec::new() };
    let mut stale: Vec<&String> = names.iter().filter(|n| release_version(n).is_some_and(|v| v < prev)).collect();
    stale.sort_by_key(|n| release_version(n));
    stale.into_iter().cloned().collect()
}

/// Deletes the stale release DMGs in `dir` on the server; returns their names.
pub(crate) fn prune_releases(b: &mut dyn crate::remote::backend::Backend, dir: &str, current: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = b.list(dir).map_err(|e| e.to_string())?.into_iter().filter(|e| !e.is_dir).map(|e| e.name).collect();
    let stale = stale_releases(&names, current);
    for n in &stale {
        b.remove_file(&crate::remote::join(dir, n)).map_err(|e| format!("{n}: {e}"))?;
    }
    Ok(stale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.6.0", "0.5.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("1.0", "0.99.1"));
        assert!(!newer("0.5.0", "0.5.0"));
        assert!(!newer("0.4.9", "0.5.0"));
        assert!(!newer("x", "0.5.0"));
    }

    #[test]
    fn only_the_previous_release_stays() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let on_server = names(&[
            "Challenger-0.4.0.dmg",
            "Challenger-0.5.0.dmg",
            "Challenger-0.3.9.dmg",
            "Challenger-0.6.0.dmg",
            "Challenger-0.7.0.dmg",
            "Challenger-0.2.0 (2).dmg",
            ".Challenger-0.6.0.dmg.part",
            "latest.txt",
        ]);
        assert_eq!(stale_releases(&on_server, "Challenger-0.6.0.dmg"), ["Challenger-0.3.9.dmg", "Challenger-0.4.0.dmg"]);
        // Versions compare as numbers, not as text.
        assert_eq!(stale_releases(&names(&["Challenger-0.9.0.dmg", "Challenger-0.10.0.dmg", "Challenger-0.8.1.dmg"]), "Challenger-0.10.0.dmg"), ["Challenger-0.8.1.dmg"]);
        // First releases on the server: nothing to delete.
        assert!(stale_releases(&names(&["Challenger-0.6.0.dmg"]), "Challenger-0.6.0.dmg").is_empty());
        assert!(stale_releases(&names(&["Challenger-0.5.0.dmg", "Challenger-0.6.0.dmg"]), "Challenger-0.6.0.dmg").is_empty());
        assert!(stale_releases(&on_server, "kaputt.dmg").is_empty());
        assert_eq!(release_version("Challenger-1.2.3.dmg"), Some((1, 2, 3)));
        assert_eq!(release_version("Challenger-1.2.dmg"), None);
        assert_eq!(release_version("Challenger-1.2.3 (2).dmg"), None);
        assert_eq!(release_version("Challenger-1.2.+3.dmg"), None);
    }

    #[test]
    fn info_round_trip_and_checks() {
        let i = Info { version: "0.6.0".into(), dmg: "Challenger-0.6.0.dmg".into(), size: 42, sha256: "a".repeat(64), notes: "Neu:\n- Updates".into() };
        assert_eq!(parse_info(&render_info(&i)), Some(i.clone()));
        // No paths, no other files, a real checksum.
        assert_eq!(parse_info(&render_info(&Info { dmg: "../x.dmg".into(), ..i.clone() })), None);
        assert_eq!(parse_info(&render_info(&Info { dmg: "x.pkg".into(), ..i.clone() })), None);
        assert_eq!(parse_info(&render_info(&Info { sha256: "abc".into(), ..i.clone() })), None);
        assert_eq!(parse_info("version=0.6.0"), None);
    }
}
