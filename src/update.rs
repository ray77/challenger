//! Updates: Challenger asks GitHub for the newest release of its repository, takes the DMG for
//! its own processor (`Challenger-<version>-ARM.dmg` / `-X64.dmg`), downloads it, mounts it out
//! of sight, checks the app in it (the checksum GitHub keeps for the file, the version, and the
//! same code signature as the running app – a DMG that someone else made is refused), replaces
//! the installed app, unmounts and deletes the DMG and starts again.
//!
//! Copies up to 0.8.6 ask the old release folder on the web server instead (`latest.txt`).
//! `Challenger --publish-update <ARM dmg> [notes.txt]` puts a release there by SFTP, as a bridge
//! to GitHub; the password comes from the keychain (never from a file).

use crate::i18n::{t, tf};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The newest release (GitHub's API, JSON; drafts and pre-releases are left out).
const RELEASES: &str = "https://api.github.com/repos/ray77/challenger/releases/latest";
/// Where the DMGs of the releases are.
const DOWNLOADS: &str = "https://github.com/ray77/challenger/releases/download/";
/// The old release folder, read by copies up to 0.8.6 (HTTPS).
const FEED: &str = "https://arcade4ever.net/challenger-release-88438843/";
/// Where `--publish-update` puts them (SFTP).
const UPLOAD_HOST: &str = "ftp.cluster100.hosting.ovh.net";
const UPLOAD_USER: &str = "arcadee";
const UPLOAD_DIR: &str = "www/challenger-release-88438843";

/// The end of the DMG name for this processor.
pub const ARCH: &str = if cfg!(target_arch = "aarch64") { "ARM" } else { "X64" };

/// The release to ask for. Test aid: CHALLENGER_UPDATE_URL=<URL of a release in GitHub's JSON,
/// e.g. file:///dir/latest.json>; its DMGs may then lie anywhere (true).
fn releases() -> (String, bool) {
    match std::env::var("CHALLENGER_UPDATE_URL") {
        Ok(u) => (u, true),
        Err(_) => (RELEASES.to_string(), false),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub version: String,
    /// The DMG's file name.
    pub dmg: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub notes: String,
}

/// A release as GitHub's API describes it. Ok(None): not newer than `current`.
fn parse_release(json: &str, arch: &str, current: &str, anywhere: bool) -> Result<Option<Info>, String> {
    let bad = || t("Die Update-Information auf dem Server ist ungültig.").to_string();
    let r: serde_json::Value = serde_json::from_str(json).map_err(|_| bad())?;
    let version = r["tag_name"].as_str().ok_or_else(bad)?.trim_start_matches('v').to_string();
    version_tuple(&version).ok_or_else(bad)?;
    if !newer(&version, current) {
        return Ok(None);
    }
    let end = format!("-{arch}.dmg");
    let asset = r["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("Challenger-") && n.ends_with(&end)))
        .ok_or_else(|| tf("Version {} hat keinen Download für diesen Mac ({}).", &[&version, &arch]))?;
    let dmg = asset["name"].as_str().unwrap_or_default().to_string();
    let url = asset["browser_download_url"].as_str().unwrap_or_default().to_string();
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default().to_lowercase();
    let size = asset["size"].as_u64().unwrap_or(0);
    // A plain file name, only from the repository's releases, with a real checksum.
    let ok = !dmg.contains('/')
        && (anywhere || url.starts_with(DOWNLOADS))
        && sha256.len() == 64
        && sha256.bytes().all(|c| c.is_ascii_hexdigit())
        && size > 0;
    ok.then(|| Info { version, dmg, url, size, sha256, notes: whats_new(r["body"].as_str().unwrap_or_default()) }).ok_or_else(bad).map(Some)
}

/// The part "What's new" of the release text (Markdown) as plain text for the update window.
fn whats_new(body: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut inside = false;
    for line in body.lines().map(str::trim_end) {
        if let Some(head) = line.strip_prefix("## ") {
            inside = head.to_lowercase().contains("new");
            continue;
        }
        if line.starts_with("# ") || line.starts_with('\u{1F916}') {
            inside = false;
        }
        if inside && !(line.is_empty() && lines.last().is_none_or(String::is_empty)) {
            lines.push(plain_text(line));
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

/// Markdown marks out: bold, code, links (their text stays), pictures.
fn plain_text(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line.replace("**", "").replace('`', "");
    while let Some(open) = rest.find('[') {
        let picture = open > 0 && rest.as_bytes()[open - 1] == b'!';
        let Some(mid) = rest[open..].find("](").map(|m| open + m) else { break };
        let Some(close) = rest[mid..].find(')').map(|c| mid + c) else { break };
        out.push_str(&rest[..if picture { open - 1 } else { open }]);
        if !picture {
            out.push_str(&rest[open + 1..mid]);
        }
        rest = rest[close + 1..].to_string();
    }
    out.push_str(&rest);
    out
}

/// `latest.txt` of the old release folder: key=value lines; "\n" in the notes stands for a line break.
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
    let (url, anywhere) = releases();
    let json = run(
        "/usr/bin/curl",
        &["-fsSL", "--max-time", "20", "--proto", "=https,file", "--proto-redir", "=https", "-H", "Accept: application/vnd.github+json", &url],
    )
    .map_err(|e| tf("Die Update-Information konnte nicht geladen werden: {}", &[&e]))?;
    parse_release(&json, ARCH, current_version(), anywhere)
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
    let mut child = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--max-time", "1800", "--proto", "=https,file", "--proto-redir", "=https", "-o"])
        .arg(&dmg)
        .arg(&info.url)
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

/// What the relaunch helper does, as an `sh -c` script; arguments: process id, app, its program, log file.
/// It waits until that process has ended, then opens the app and checks that its program runs.
/// `open` may come too early: right after the end macOS can still count the old app as running
/// (seen on macOS 15 on a slow Mac) and only "activate" it, so nothing starts. Then it tries
/// again, five times at most; an `open` of an app that does run only brings it to the front.
const RELAUNCH: &str = r#"exec >"$4" 2>&1
echo "$(date '+%F %T') waiting for $1 to end"
while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
echo "$(date '+%T') ended"
for try in 1 2 3 4 5; do
  sleep 1
  /usr/bin/open "$2"
  rc=$?
  echo "$(date '+%T') open $try: $rc"
  i=0
  [ $rc -eq 0 ] || i=16
  while [ $i -lt 16 ]; do
    if /bin/ps -axo comm= | /usr/bin/grep -Fxq -- "$3"; then echo "$(date '+%T') running"; exit 0; fi
    sleep 0.5
    i=$((i + 1))
  done
done
echo "$(date '+%T') not running, gave up"
"#;

/// The relaunch helper's log (`RELAUNCH`), kept until the next update.
pub fn relaunch_log() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Caches/Challenger/relaunch.log")
}

/// Starts the (new) app once this process has ended, then quits.
pub fn relaunch(app: &str) {
    spawn_relaunch(std::process::id(), app, &relaunch_log());
    crate::mac::quit();
}

/// The relaunch helper, in a process group of its own: nothing that ends Challenger's group ends it too.
fn spawn_relaunch(pid: u32, app: &str, log: &Path) -> Option<std::process::Child> {
    use std::os::unix::process::CommandExt;
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let program = Path::new(app).join("Contents/MacOS/Challenger");
    Command::new("/bin/sh")
        .args(["-c", RELAUNCH, "challenger-relaunch", &pid.to_string(), app])
        .arg(&program)
        .arg(log)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .ok()
}

// ---------------------------------------------------------------------------
// Publishing a release (developer side).

/// `Challenger --publish-update <ARM dmg> [notes.txt]`: uploads the DMG and then
/// `latest.txt` to the old release folder (SFTP), for copies up to 0.8.6 (all of them ARM). The password is the keychain's
/// internet password for the upload server. An unknown server key is only
/// accepted with CHALLENGER_ACCEPT_KEY=<SHA256 fingerprint>.
pub fn publish(args: &[String]) -> Result<(), String> {
    use crate::remote::backend::Backend;
    let dmg = PathBuf::from(args.first().ok_or("usage: --publish-update <ARM dmg> [notes.txt]")?);
    let name = dmg.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?.to_string();
    let version = bridge_version(&name).ok_or(format!("{name}: not Challenger-<version>-ARM.dmg (copies up to 0.8.6 run on ARM only)"))?;
    let notes = match args.get(1) {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?.trim().to_string(),
        None => String::new(),
    };
    let size = std::fs::metadata(&dmg).map_err(|e| e.to_string())?.len();
    let sha256 = run("/usr/bin/shasum", &["-a", "256", &dmg.to_string_lossy()])?.split_whitespace().next().unwrap_or_default().to_string();
    let info = Info { version, dmg: name.clone(), url: format!("{FEED}{name}"), size, sha256, notes };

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
    eprintln!("published {} ({} bytes) to {FEED}", info.version, info.size);
    Ok(())
}

/// The version of an ARM release DMG for the old release folder ("Challenger-1.2.3-ARM.dmg" →
/// "1.2.3"): copies up to 0.8.6 compare it with their own and check it in the app.
fn bridge_version(name: &str) -> Option<String> {
    let v = name.strip_prefix("Challenger-")?.strip_suffix("-ARM.dmg")?;
    (version_tuple(v).is_some() && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))).then(|| v.to_string())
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

    /// The relaunch helper waits for the process to end, opens the app through Launch Services
    /// and sees it run. A made-up app (own bundle id, a C program that notes its start and runs
    /// 4 s) in a folder with "(" and spaces; Challenger itself is not started.
    /// `CHALLENGER_TEST_DIR=<dir> cargo test -- --ignored relaunch_opens_the_app`
    #[test]
    #[ignore]
    fn relaunch_opens_the_app() {
        let dir = PathBuf::from(std::env::var("CHALLENGER_TEST_DIR").expect("CHALLENGER_TEST_DIR")).join("Test (2) [x]");
        let app = dir.join("Relaunch Test.app");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Challenger</string>
<key>CFBundleIdentifier</key><string>com.syntheticdevelopment.challenger.relaunch-test</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>"#,
        )
        .unwrap();
        let marker = dir.join("started");
        let source = dir.join("main.c");
        std::fs::write(
            &source,
            format!("#include <stdio.h>\n#include <unistd.h>\nint main(void) {{ FILE *f = fopen(\"{}\", \"a\"); if (f) {{ fputs(\"x\", f); fclose(f); }} sleep(4); return 0; }}\n", marker.display()),
        )
        .unwrap();
        let built = Command::new("/usr/bin/cc").arg(&source).arg("-o").arg(app.join("Contents/MacOS/Challenger")).status().unwrap();
        assert!(built.success());
        let mut old = Command::new("/bin/sleep").arg("1").spawn().unwrap();
        let log = dir.join("relaunch.log");
        let mut helper = spawn_relaunch(old.id(), app.to_str().unwrap(), &log).unwrap();
        old.wait().unwrap();
        helper.wait().unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        println!("{text}");
        assert!(text.contains("ended") && text.trim_end().ends_with("running"), "{text}");
        let starts = |n: usize| {
            for _ in 0..50 {
                if std::fs::read_to_string(&marker).unwrap_or_default().len() >= n {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            std::fs::read_to_string(&marker).unwrap_or_default()
        };
        assert_eq!(starts(1), "x", "started once");
        std::thread::sleep(std::time::Duration::from_secs(4));

        // The first open finds nothing (here: the app is not there yet), the next one starts it.
        let away = dir.join("away.app");
        std::fs::rename(&app, &away).unwrap();
        let mut old = Command::new("/bin/sleep").arg("1").spawn().unwrap();
        let mut helper = spawn_relaunch(old.id(), app.to_str().unwrap(), &log).unwrap();
        old.wait().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2500));
        std::fs::rename(&away, &app).unwrap();
        helper.wait().unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        println!("{text}");
        assert!(text.contains("open 1: 1") && text.trim_end().ends_with("running"), "{text}");
        assert_eq!(starts(2), "xx", "started once more");
        std::thread::sleep(std::time::Duration::from_secs(4));
        let _ = std::fs::remove_dir_all(&dir);
    }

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

    /// How copies up to 0.8.6 read `latest.txt` (their `parse_info`).
    fn read_like_0_8_6(text: &str) -> Option<(String, String, u64, String, String)> {
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).map(|v| v.trim().to_string());
        let (version, dmg, size, sha256) = (get("version")?, get("dmg")?, get("size")?.parse().ok()?, get("sha256")?.to_lowercase());
        let ok = !dmg.contains('/') && dmg.ends_with(".dmg") && sha256.len() == 64 && version_tuple(&version).is_some();
        ok.then(|| (version, dmg, size, sha256, get("notes").unwrap_or_default().replace("\\n", "\n")))
    }

    #[test]
    fn old_copies_read_the_bridge() {
        let version = bridge_version("Challenger-0.8.7-ARM.dmg").unwrap();
        assert_eq!(version, "0.8.7");
        let i = Info { version, dmg: "Challenger-0.8.7-ARM.dmg".into(), url: String::new(), size: 42, sha256: "a".repeat(64), notes: "Neu:\n- Updates".into() };
        let (v, dmg, size, sha, notes) = read_like_0_8_6(&render_info(&i)).unwrap();
        // They compare the version with theirs and with the app in the DMG: no "-ARM" in it.
        assert!(newer(&v, "0.8.6"));
        assert_eq!((dmg.as_str(), size, sha.as_str(), notes.as_str()), ("Challenger-0.8.7-ARM.dmg", 42, "a".repeat(64).as_str(), "Neu:\n- Updates"));
        assert_eq!(bridge_version("Challenger-0.8.7-X64.dmg"), None);
        assert_eq!(bridge_version("Challenger-0.8.7.dmg"), None);
        assert_eq!(bridge_version("Challenger-0.8.x-ARM.dmg"), None);
    }

    fn release(tag: &str, assets: &str) -> String {
        format!(
            r#"{{"tag_name": "{tag}", "draft": false, "body": "<p><img src=\"x\"></p>\r\n\r\nA file manager.\r\n\r\n## Install\r\nOpen the DMG.\r\n\r\n## What's new\r\n\r\n**Intel Macs**\r\n- Runs on Intel Macs too (`-X64.dmg`), see [the README](https://x/y).\r\n- ![pic](https://x/p.png)Updates come from GitHub.\r\n\r\n\r\nKeep the backup.\r\n\r\n\ud83e\udd16 Generated with [Claude Code](https://claude.com/claude-code)", "assets": [{assets}]}}"#
        )
    }

    fn asset(name: &str, url: &str, digest: &str) -> String {
        format!(r#"{{"name": "{name}", "size": 1234, "digest": "{digest}", "browser_download_url": "{url}"}}"#)
    }

    #[test]
    fn picks_the_dmg_for_this_processor() {
        let sha = "ab".repeat(32);
        let digest = format!("sha256:{sha}");
        let dl = |n: &str| format!("{DOWNLOADS}v0.8.7/{n}");
        let both = [asset("Challenger-0.8.7-ARM.dmg", &dl("Challenger-0.8.7-ARM.dmg"), &digest), asset("Challenger-0.8.7-X64.dmg", &dl("Challenger-0.8.7-X64.dmg"), &digest)].join(",");
        let json = release("v0.8.7", &both);
        for arch in ["ARM", "X64"] {
            let i = parse_release(&json, arch, "0.8.6", false).unwrap().unwrap();
            assert_eq!(i.dmg, format!("Challenger-0.8.7-{arch}.dmg"));
            assert_eq!((i.version.as_str(), i.size, i.sha256.as_str(), i.url.clone()), ("0.8.7", 1234, sha.as_str(), dl(&i.dmg)));
            assert_eq!(i.notes, "Intel Macs\n- Runs on Intel Macs too (-X64.dmg), see the README.\n- Updates come from GitHub.\n\nKeep the backup.");
        }
        // Not newer: nothing to do, whatever the release has.
        assert_eq!(parse_release(&json, "ARM", "0.8.7", false), Ok(None));
        assert_eq!(parse_release(&release("v0.8.6", ""), "ARM", "0.8.7", false), Ok(None));
        // Newer, but no DMG for this processor.
        let arm_only = release("v0.9.0", &asset("Challenger-0.9.0-ARM.dmg", &dl("Challenger-0.9.0-ARM.dmg"), &digest));
        assert!(parse_release(&arm_only, "X64", "0.8.7", false).unwrap_err().contains("X64"));
        // DMGs from elsewhere only in tests, never without a checksum or with a path.
        let elsewhere = release("v0.9.0", &asset("Challenger-0.9.0-ARM.dmg", "https://example.com/Challenger-0.9.0-ARM.dmg", &digest));
        assert!(parse_release(&elsewhere, "ARM", "0.8.7", false).is_err());
        assert!(parse_release(&elsewhere, "ARM", "0.8.7", true).unwrap().is_some());
        for bad in ["", "sha256:abc", "md5:0123", &format!("sha256:{}", "z".repeat(64))] {
            let j = release("v0.9.0", &asset("Challenger-0.9.0-ARM.dmg", &dl("Challenger-0.9.0-ARM.dmg"), bad));
            assert!(parse_release(&j, "ARM", "0.8.7", false).is_err(), "{bad}");
        }
        let path = release("v0.9.0", &asset("Challenger-0.9.0/../x-ARM.dmg", &dl("x"), &digest));
        assert!(parse_release(&path, "ARM", "0.8.7", false).is_err());
        assert!(parse_release("<html>rate limit</html>", "ARM", "0.8.7", false).is_err());
    }

    #[test]
    fn plain_text_of_markdown() {
        assert_eq!(plain_text("**Fixed**"), "Fixed");
        assert_eq!(plain_text("- `.d64` and [link](http://a) end ![x](p.png)"), "- .d64 and link end ");
        assert_eq!(plain_text("a [b] c"), "a [b] c");
        assert_eq!(whats_new("## Install\nx\n## What's new\n\n- a\n\n\n- b\n"), "- a\n\n- b");
        assert_eq!(whats_new("no sections"), "");
    }
}
