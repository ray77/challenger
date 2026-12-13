//! Deleting items that belong to the system or another user (an app from
//! the App Store in /Applications) with an administrator's password, like
//! Finder.
//!
//! `osascript` runs `do shell script … with administrator privileges`: macOS
//! shows its own password dialog (Challenger never sees the password) and
//! runs one `/bin/mv -n` into the trash or one `/bin/rm -rf` per item as
//! root. The paths travel as arguments and are quoted by AppleScript's
//! `quoted form of`, never pasted into the script text. osascript rather
//! than NSAppleScript, so a background thread can wait for it (NSAppleScript
//! wants the main thread).
//!
//! `refused` keeps root away from "/", the folders directly in it, volume
//! roots and home folders, whatever was selected. `put_back` moves items
//! from the trash back the same way (undo).

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, PartialEq)]
pub enum AdminError {
    /// The password dialog was cancelled.
    Canceled,
    /// Not even root may do it (macOS's app protection, System Integrity
    /// Protection): the message from mv / rm.
    NotPermitted(String),
    /// Already translated where it comes from Challenger.
    Failed(String),
}

/// What to do with the items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Removal {
    Trash,
    Permanently,
}

const SCRIPT: &[&str] = &[
    "on run argv",
    "set cmd to \"set -e\"",
    "set i to 3",
    "repeat while i <= (count of argv)",
    "if item i of argv is \"mv\" then",
    "set cmd to cmd & \"; /bin/mv -n \" & (quoted form of (item (i + 1) of argv)) & \" \" & (quoted form of (item (i + 2) of argv))",
    "set i to i + 3",
    "else",
    "set cmd to cmd & \"; /bin/rm -rf \" & (quoted form of (item (i + 1) of argv))",
    "set i to i + 2",
    "end if",
    "end repeat",
    "if item 1 of argv is \"admin\" then",
    "do shell script cmd with prompt (item 2 of argv) with administrator privileges",
    "else",
    "do shell script cmd",
    "end if",
    "end run",
];

/// Paths root must never touch, whatever was selected: "/" and the folders
/// directly in it (/Applications, /System, /Users …), volume roots, the
/// folders directly in /Users and /private, the home folder and the folders
/// above it. Relative paths and ".." too.
pub fn refused(p: &Path) -> bool {
    if !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return true;
    }
    if p.components().count() <= 2 {
        return true;
    }
    if ["/Volumes", "/Users", "/private", "/System/Volumes"].iter().any(|d| p.parent() == Some(Path::new(d))) {
        return true;
    }
    dirs::home_dir().is_some_and(|home| home.starts_with(p))
}

/// The trash an item goes to: its volume's own trash for this user if
/// there is one, else the home trash (mv copies across volumes).
fn trash_for(p: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let home = crate::fsops::trash_dir()?;
    let dev = std::fs::symlink_metadata(p).ok()?.dev();
    if std::fs::metadata(&home).is_ok_and(|m| m.dev() == dev) {
        return Some(home);
    }
    let mut mount = p.parent()?;
    while let Some(up) = mount.parent() {
        if !std::fs::metadata(up).is_ok_and(|m| m.dev() == dev) {
            break;
        }
        mount = up;
    }
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    let own = mount.join(".Trashes").join(uid.to_string());
    Some(if own.is_dir() { own } else { home })
}

/// A name not taken in the trash (nor by `planned`, the other items of the
/// same run): the item's own, else with the time like Finder ("Steam Link
/// 19.52.07.app"), else with a number added.
fn free_in(dir: &Path, name: &str, planned: &[PathBuf]) -> PathBuf {
    let taken = |p: &Path| std::fs::symlink_metadata(p).is_ok() || planned.iter().any(|q| q == p);
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let p = Path::new(name);
    let (stem, ext) = match (p.file_stem(), p.extension()) {
        (Some(s), Some(e)) if !s.is_empty() => (s.to_string_lossy().to_string(), format!(".{}", e.to_string_lossy())),
        _ => (name.to_string(), String::new()),
    };
    let time = chrono::Local::now().format("%H.%M.%S").to_string();
    let mut k = 1;
    loop {
        let extra = if k == 1 { time.clone() } else { format!("{time} {k}") };
        let c = dir.join(format!("{stem} {extra}{ext}"));
        if !taken(&c) {
            return c;
        }
        k += 1;
    }
}

/// One command of a run: `/bin/mv -n` or `/bin/rm -rf`.
enum Step {
    Mv(PathBuf, PathBuf),
    Rm(PathBuf),
}

impl Step {
    fn source(&self) -> &Path {
        match self {
            Step::Mv(p, _) | Step::Rm(p) => p,
        }
    }
}

fn refused_error(p: &Path) -> AdminError {
    AdminError::Failed(crate::i18n::tf("„{}“ wird nicht mit Administratorrechten gelöscht.", &[&p.display()]))
}

/// Moves `paths` to the trash or deletes them as root, after macOS asked for
/// an administrator's password. `prompt` is shown in that dialog. Returns
/// where each item went in the trash (original place, item in the trash),
/// for undo; nothing for `Permanently`.
pub fn remove(paths: &[PathBuf], how: Removal, prompt: &str) -> Result<Vec<(PathBuf, PathBuf)>, AdminError> {
    remove_as(paths, how, prompt, true)
}

fn remove_as(paths: &[PathBuf], how: Removal, prompt: &str, admin: bool) -> Result<Vec<(PathBuf, PathBuf)>, AdminError> {
    if let Some(p) = paths.iter().find(|p| refused(p)) {
        return Err(refused_error(p));
    }
    let mut steps = vec![];
    let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
    for p in paths {
        match how {
            Removal::Trash => {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let Some(dir) = trash_for(p) else { return Err(AdminError::Failed(format!("{}: {}", p.display(), std::io::Error::from(std::io::ErrorKind::NotFound)))) };
                let planned: Vec<PathBuf> = moved.iter().map(|(_, t)| t.clone()).collect();
                let dst = free_in(&dir, &name, &planned);
                steps.push(Step::Mv(p.clone(), dst.clone()));
                moved.push((p.clone(), dst));
            }
            Removal::Permanently => steps.push(Step::Rm(p.clone())),
        }
    }
    run(&steps, prompt, admin)?;
    Ok(moved)
}

/// Undo: moves items from the trash back as root, after macOS asked for an
/// administrator's password. `items`: (original place, item in the trash).
/// Never over an item that is there again.
pub fn put_back(items: &[(PathBuf, PathBuf)], prompt: &str) -> Result<(), AdminError> {
    put_back_as(items, prompt, true)
}

fn put_back_as(items: &[(PathBuf, PathBuf)], prompt: &str, admin: bool) -> Result<(), AdminError> {
    if let Some((o, _)) = items.iter().find(|(o, t)| refused(o) || refused(t)) {
        return Err(refused_error(o));
    }
    if let Some((o, _)) = items.iter().find(|(o, _)| std::fs::symlink_metadata(o).is_ok()) {
        return Err(AdminError::Failed(crate::i18n::tf("„{}“ gibt es am alten Ort wieder; es bleibt im Papierkorb.", &[&o.file_name().unwrap_or_default().to_string_lossy()])));
    }
    let steps: Vec<Step> = items.iter().map(|(o, t)| Step::Mv(t.clone(), o.clone())).collect();
    run(&steps, prompt, admin)
}

fn run(steps: &[Step], prompt: &str, admin: bool) -> Result<(), AdminError> {
    let mut args: Vec<OsString> = vec![if admin { "admin" } else { "user" }.into(), prompt.into()];
    for step in steps {
        match step {
            Step::Mv(from, to) => args.extend(["mv".into(), from.into(), to.into()]),
            Step::Rm(p) => args.extend(["rm".into(), p.into()]),
        }
    }
    let mut cmd = Command::new("/usr/bin/osascript");
    for line in SCRIPT {
        cmd.arg("-e").arg(line);
    }
    let out = cmd.args(&args).stdin(Stdio::null()).output().map_err(|e| AdminError::Failed(e.to_string()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        // -128 = userCanceledErr.
        if err.contains("(-128)") {
            return Err(AdminError::Canceled);
        }
        // "…execution error: mv: …: Operation not permitted (1)" → the mv / rm part.
        let msg = err.split_once("execution error: ").map(|(_, m)| m).unwrap_or(&err);
        let msg = msg.trim_end_matches(|c: char| c == ')' || c.is_ascii_digit() || c == '(' || c == '-').trim().to_string();
        return Err(if err.contains("Operation not permitted") { AdminError::NotPermitted(msg) } else { AdminError::Failed(msg) });
    }
    // mv -n leaves an item in place when the name got taken meanwhile.
    if let Some(p) = steps.iter().map(Step::source).find(|p| std::fs::symlink_metadata(p).is_ok()) {
        return Err(AdminError::Failed(format!("{}: {}", p.display(), std::io::Error::from(std::io::ErrorKind::AlreadyExists))));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn never_with_root() {
        for p in ["/", "/Applications", "/System", "/Users", "/Volumes/Data", "/Users/someone", "/private/var", "/System/Volumes/Data", "relative/x", "/Applications/../System/x", "./x"] {
            assert!(refused(Path::new(p)), "{p}");
        }
        let home = dirs::home_dir().unwrap();
        assert!(refused(&home));
        assert!(refused(home.parent().unwrap()));
        for p in ["/Applications/Steam Link.app", "/Library/Application Support/Foo", "/Volumes/Data/folder"] {
            assert!(!refused(Path::new(p)), "{p}");
        }
        assert!(!refused(&home.join("Downloads/x")));
    }

    #[test]
    fn free_names() {
        let d = std::env::temp_dir().join(format!("challenger-admin-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        assert_eq!(free_in(&d, "Steam Link.app", &[]), d.join("Steam Link.app"));
        fs::create_dir(d.join("Steam Link.app")).unwrap();
        let second = free_in(&d, "Steam Link.app", &[]);
        let n = second.file_name().unwrap().to_string_lossy().to_string();
        assert!(n.starts_with("Steam Link ") && n.ends_with(".app") && n.len() == "Steam Link 00.00.00.app".len(), "{n}");
        // Two items of the same name in one run get different names.
        let third = free_in(&d, "Steam Link.app", std::slice::from_ref(&second));
        assert_ne!(third, second);
        fs::create_dir(&second).unwrap();
        assert_ne!(free_in(&d, "Steam Link.app", &[]), second);
        assert_eq!(free_in(&d, "Makefile", &[]), d.join("Makefile"));
        fs::remove_dir_all(&d).unwrap();
    }

    /// The script quotes every name for the shell: quotes, $( ), backticks,
    /// spaces, newlines and a leading "-" move and delete as they are, and
    /// nothing in a name runs. Putting back undoes the move. Runs without
    /// administrator privileges, with a trash folder of the test.
    #[test]
    fn script_quotes_names() {
        let d = std::env::temp_dir().join(format!("challenger-admin-run-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (src, trash) = (d.join("src"), d.join("trash"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&trash).unwrap();
        let names = ["it's \"x\"", "$(touch pwned)", "`touch pwned2`", "back\\slash; touch pwned3", "line\nbreak", "-rf", "ü ñ ✓.app"];
        let paths: Vec<PathBuf> = names.iter().map(|n| src.join(n)).collect();
        for p in &paths {
            fs::write(p, b"x").unwrap();
        }
        let keep = src.join("keep");
        fs::write(&keep, b"k").unwrap();
        // Permanently: the selected files go, nothing else.
        remove_as(&paths[..4], Removal::Permanently, "test", false).unwrap();
        for p in &paths[..4] {
            assert!(!p.exists(), "{}", p.display());
        }
        assert!(keep.exists());
        // To the trash and back.
        let mut planned = vec![];
        let mut items = vec![];
        for p in &paths[4..] {
            let t = free_in(&trash, &p.file_name().unwrap().to_string_lossy(), &planned);
            planned.push(t.clone());
            items.push((p.clone(), t));
        }
        let steps: Vec<Step> = items.iter().map(|(p, t)| Step::Mv(p.clone(), t.clone())).collect();
        run(&steps, "test", false).unwrap();
        for (p, t) in &items {
            assert!(!p.exists() && t.exists(), "{}", p.display());
        }
        put_back_as(&items, "test", false).unwrap();
        for (p, t) in &items {
            assert!(p.exists() && !t.exists(), "{}", p.display());
        }
        // Not over an item that is there again.
        run(&steps, "test", false).unwrap();
        fs::write(&items[0].0, b"new").unwrap();
        assert!(matches!(put_back_as(&items, "test", false), Err(AdminError::Failed(_))));
        assert!(items[1].1.exists() && fs::read(&items[0].0).unwrap() == b"new");
        for bad in ["pwned", "pwned2", "pwned3"] {
            assert!(!src.join(bad).exists() && !Path::new(bad).exists() && !d.join(bad).exists(), "{bad} ran");
        }
        // A protected path is refused before anything runs.
        assert!(matches!(remove_as(&[PathBuf::from("/Applications")], Removal::Permanently, "test", false), Err(AdminError::Failed(_))));
        assert!(matches!(put_back_as(&[(PathBuf::from("/Applications"), items[1].1.clone())], "test", false), Err(AdminError::Failed(_))));
        assert!(keep.exists());
        // An error of mv / rm comes back.
        assert!(matches!(run(&[Step::Rm(d.join("missing"))], "test", false), Ok(())));
        assert!(matches!(run(&[Step::Mv(d.join("missing"), trash.join("x"))], "test", false), Err(AdminError::Failed(_))));
        assert!(matches!(remove_as(&[d.join("missing")], Removal::Trash, "test", false), Err(AdminError::Failed(_))));
        fs::remove_dir_all(&d).unwrap();
    }
}
