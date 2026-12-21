//! Which apps open a file (Launch Services, through NSWorkspace): the default app, all apps that
//! can open it, opening several files at once and changing the default app.

use crate::i18n::{t, tf};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, msg_send_id};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSData, NSError, NSString, NSURL};
use std::path::{Path, PathBuf};

/// An app that can open a file.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub path: PathBuf,
    pub name: String,
}

/// The apps for some files: those that can open all of them, the default app first.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    /// What a double-click opens them with; None: nothing is set, or not the same for all.
    pub default: Option<App>,
    /// The files do not all open with the same app.
    pub mixed: bool,
    pub apps: Vec<App>,
}

/// For which files a default app is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    /// Only this one.
    File,
    /// All files of its type.
    Type,
}

fn file_url(p: &Path) -> Retained<NSURL> {
    // SAFETY: plain Foundation call.
    unsafe { NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy())) }
}

fn url_path(u: &NSURL) -> Option<PathBuf> {
    // SAFETY: plain getter.
    unsafe { u.path() }.map(|p| PathBuf::from(p.to_string()))
}

/// The app a double-click on this file starts. Any thread.
pub fn default_app(file: &Path) -> Option<PathBuf> {
    // SAFETY: NSWorkspace query, any thread.
    unsafe {
        let url: Option<Retained<NSURL>> = msg_send_id![&NSWorkspace::sharedWorkspace(), URLForApplicationToOpenURL: &*file_url(file)];
        url_path(&*url?)
    }
}

/// "VLC" for /Applications/VLC.app, as macOS shows it (system apps have translated names).
pub fn app_name(app: &Path) -> String {
    // SAFETY: NSFileManager query.
    let name: Retained<NSString> = unsafe {
        let fm: Retained<AnyObject> = msg_send_id![class!(NSFileManager), defaultManager];
        msg_send_id![&fm, displayNameAtPath: &*NSString::from_str(&app.to_string_lossy())]
    };
    let name = name.to_string();
    name.strip_suffix(".app").map(str::to_string).unwrap_or(name)
}

fn bundle_id(app: &Path) -> Option<String> {
    // SAFETY: NSBundle getters.
    unsafe {
        let b: Option<Retained<AnyObject>> = msg_send_id![class!(NSBundle), bundleWithURL: &*file_url(app)];
        let id: Option<Retained<NSString>> = msg_send_id![&b?, bundleIdentifier];
        id.map(|s| s.to_string())
    }
}

// Launch Services' older functions, for macOS 11 (NSWorkspace has the newer ones from macOS 12 on).
#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    fn LSCopyApplicationURLsForURL(url: *const std::ffi::c_void, roles: u32) -> *mut std::ffi::c_void;
    fn LSSetDefaultRoleHandlerForContentType(content_type: *const std::ffi::c_void, roles: u32, handler: *const std::ffi::c_void) -> i32;
}
const LS_ROLES_ALL: u32 = 0xFFFF_FFFF;

/// NSWorkspace knows `sel` (macOS 12 and later). Test aid: CHALLENGER_AS_MACOS11=1 takes the
/// macOS 11 way also on newer systems.
fn workspace_has(sel: objc2::runtime::Sel) -> bool {
    // SAFETY: plain NSObject query.
    std::env::var_os("CHALLENGER_AS_MACOS11").is_none() && unsafe { msg_send![&NSWorkspace::sharedWorkspace(), respondsToSelector: sel] }
}

/// macOS 11: the apps for a file from Launch Services' older function.
fn app_urls_11(file: &Path) -> Retained<NSArray<NSURL>> {
    let url = file_url(file);
    // SAFETY: NSURL is toll-free bridged to CFURL; the returned CFArray is ours (Create rule),
    // NSArray takes it over.
    unsafe { Retained::from_raw(LSCopyApplicationURLsForURL(Retained::as_ptr(&url).cast(), LS_ROLES_ALL).cast::<NSArray<NSURL>>()) }
        .unwrap_or_else(|| NSArray::from_vec(Vec::new()))
}

/// All apps that can open this file, one per app (macOS lists every copy), without Challenger.
fn apps_for(file: &Path, default: Option<&PathBuf>) -> Vec<App> {
    let urls = if workspace_has(objc2::sel!(URLsForApplicationsToOpenURL:)) {
        // SAFETY: NSWorkspace query, any thread.
        unsafe { msg_send_id![&NSWorkspace::sharedWorkspace(), URLsForApplicationsToOpenURL: &*file_url(file)] }
    } else {
        app_urls_11(file)
    };
    let mut seen = std::collections::HashSet::new();
    let found = urls.iter().filter_map(url_path);
    default
        .cloned()
        .into_iter()
        .chain(found)
        .filter(|p| !p.components().any(|c| c.as_os_str() == ".Trash"))
        .filter(|p| {
            let id = bundle_id(p).unwrap_or_else(|| p.to_string_lossy().into_owned()).to_ascii_lowercase();
            id != crate::mac::BUNDLE_ID && seen.insert(id)
        })
        .map(|path| App { name: app_name(&path), path })
        .collect()
}

/// Lower-case extension, "" without one.
pub fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// One file of every extension among `files`, in their order.
pub fn one_per_kind(files: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    files.iter().filter(|p| seen.insert(ext_of(p))).cloned().collect()
}

/// The apps that can open all of `files` (one file of every extension is asked about).
pub fn choices(files: &[PathBuf]) -> Choices {
    let per_kind: Vec<(Option<PathBuf>, Vec<App>)> = one_per_kind(files)
        .iter()
        .map(|f| {
            let default = default_app(f);
            let apps = apps_for(f, default.as_ref());
            (default, apps)
        })
        .collect();
    common(per_kind)
}

fn common(per_kind: Vec<(Option<PathBuf>, Vec<App>)>) -> Choices {
    let Some((default, apps)) = per_kind.first().cloned() else { return Choices::default() };
    let mixed = per_kind.iter().any(|(d, _)| *d != default);
    let mut apps: Vec<App> = apps.into_iter().filter(|a| per_kind.iter().all(|(_, l)| l.iter().any(|b| b.path == a.path))).collect();
    let default = default.filter(|_| !mixed).map(|p| App { name: app_name(&p), path: p });
    let first = |a: &App| default.as_ref().is_some_and(|d| d.path == a.path);
    apps.sort_by_key(|a| (!first(a), a.name.to_lowercase()));
    Choices { default, mixed, apps }
}

/// What goes to which app: one batch per app, files in their order; then the files without one.
fn batches(files: Vec<PathBuf>, app_of: impl Fn(&Path) -> Option<PathBuf>) -> (Vec<(PathBuf, Vec<PathBuf>)>, Vec<PathBuf>) {
    let mut all: Vec<(PathBuf, Vec<PathBuf>)> = vec![];
    let mut none = vec![];
    for f in files {
        match app_of(&f) {
            Some(app) => match all.iter_mut().find(|(a, _)| *a == app) {
                Some((_, v)) => v.push(f),
                None => all.push((app, vec![f])),
            },
            None => none.push(f),
        }
    }
    (all, none)
}

/// The error's text; None: there is none or the person cancelled.
///
/// # Safety
/// `e` is null or a valid NSError.
unsafe fn error_text(e: *mut NSError) -> Option<String> {
    let e = e.as_ref()?;
    let cancelled = e.code() == 3072 || e.code() == -128;
    (!cancelled).then(|| e.localizedDescription().to_string())
}

/// Opens the files with `app`, or each with its default app. Every app gets all its files at
/// once, so a player makes one playlist of them. `fail` gets the message for an error (any thread).
pub fn open(files: Vec<PathBuf>, app: Option<PathBuf>, fail: impl Fn(String) + Clone + Send + 'static) {
    // Asking for thousands of files (or a slow network drive) takes a while: not on the UI thread.
    let work = move || {
        let files = files.into_iter().map(|f| if crate::fsops::is_alias_file(&f) { crate::mac::resolve_alias(&f).unwrap_or(f) } else { f }).collect();
        let (all, none) = batches(files, |f| app.clone().or_else(|| default_app(f)));
        for (app, files) in all {
            open_batch(&app, &files, fail.clone());
        }
        if let Some(f) = none.first() {
            fail(tf("Für „{}“ ist keine App festgelegt. Rechtsklick auf die Datei, dann „Öffnen mit“.", &[&crate::fsops::shown_name(f)]));
        }
    };
    let _ = std::thread::Builder::new().name("open".into()).spawn(move || objc2::rc::autoreleasepool(|_| work()));
}

fn open_batch(app: &Path, files: &[PathBuf], fail: impl Fn(String) + 'static) {
    let what = match files {
        [one] => crate::fsops::shown_name(one),
        more => tf("{} Dateien", &[&more.len()]),
    };
    let done = block2::RcBlock::new(move |_app: *mut AnyObject, e: *mut NSError| {
        // SAFETY: AppKit hands over nil or an error.
        if let Some(text) = unsafe { error_text(e) } {
            fail(tf("\"{}\" konnte nicht geöffnet werden: {}", &[&what, &text]));
        }
    });
    let urls = NSArray::from_vec(files.iter().map(|f| file_url(f)).collect());
    // SAFETY: NSWorkspace may be used on any thread; the block is copied by AppKit.
    unsafe {
        let config: Retained<AnyObject> = msg_send_id![class!(NSWorkspaceOpenConfiguration), configuration];
        let _: () = msg_send![&NSWorkspace::sharedWorkspace(), openURLs: &*urls, withApplicationAtURL: &*file_url(app), configuration: &*config, completionHandler: &*done];
    }
}

/// Makes `app` the default for this file or for all files of its type. `done` (any thread) gets
/// false if the person declined macOS's question.
pub fn set_default(app: &Path, file: &Path, scope: Scope, done: impl Fn(Result<bool, String>) + 'static) {
    if !workspace_has(objc2::sel!(setDefaultApplicationAtURL:toOpenFileAtURL:completionHandler:)) {
        // macOS 11: Launch Services directly, macOS asks nothing there.
        done(set_default_11(app, file, scope).map(|()| true));
        return;
    }
    let done = block2::RcBlock::new(move |e: *mut NSError| {
        // SAFETY: AppKit hands over nil or an error.
        done(match unsafe { error_text(e) } {
            Some(text) => Err(text),
            None => Ok(e.is_null()),
        });
    });
    // SAFETY: as in `open_batch`.
    unsafe {
        let ws = NSWorkspace::sharedWorkspace();
        let (app, file) = (file_url(app), file_url(file));
        let _: () = match scope {
            Scope::File => msg_send![&ws, setDefaultApplicationAtURL: &*app, toOpenFileAtURL: &*file, completionHandler: &*done],
            Scope::Type => msg_send![&ws, setDefaultApplicationAtURL: &*app, toOpenContentTypeOfFileAtURL: &*file, completionHandler: &*done],
        };
    }
}

/// Removes the app chosen for this file alone (Finder and `Scope::File` keep it in an attribute):
/// it would win over the one for its type.
pub fn forget_own_app(file: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(file.as_os_str().as_bytes()) else { return };
    // SAFETY: two valid C strings.
    unsafe { libc::removexattr(path.as_ptr(), c"com.apple.LaunchServices.OpenWith".as_ptr(), 0) };
}

/// macOS 11: what `setDefaultApplicationAtURL:…` does from macOS 12 on. One file: Finder's
/// attribute; its type: Launch Services' handler for the content type.
fn set_default_11(app: &Path, file: &Path, scope: Scope) -> Result<(), String> {
    let id = bundle_id(app).ok_or_else(|| tf("„{}“ hat keine Bundle-Kennung.", &[&app_name(app)]))?;
    match scope {
        Scope::File => set_own_app(file, app, &id),
        Scope::Type => {
            let none = std::ptr::null_mut::<*mut NSError>();
            // SAFETY: NSWorkspace query; the error is not wanted.
            let uti: Option<Retained<NSString>> =
                unsafe { msg_send_id![&NSWorkspace::sharedWorkspace(), typeOfFile: &*NSString::from_str(&file.to_string_lossy()), error: none] };
            let uti = uti.ok_or_else(|| tf("Die Art von „{}“ ist unbekannt.", &[&crate::fsops::shown_name(file)]))?;
            let id = NSString::from_str(&id);
            // SAFETY: NSString is toll-free bridged to CFString.
            let status = unsafe { LSSetDefaultRoleHandlerForContentType(Retained::as_ptr(&uti).cast(), LS_ROLES_ALL, Retained::as_ptr(&id).cast()) };
            if status == 0 {
                Ok(())
            } else {
                Err(tf("Launch Services meldet Fehler {}.", &[&status]))
            }
        }
    }
}

/// Finder's choice of app for one file: the attribute com.apple.LaunchServices.OpenWith, a binary
/// property list with the app's path and bundle id.
fn set_own_app(file: &Path, app: &Path, id: &str) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let none = std::ptr::null_mut::<*mut NSError>();
    // SAFETY: Foundation objects made and turned into data on this thread.
    let data: Option<Retained<NSData>> = unsafe {
        let dict: Retained<AnyObject> = msg_send_id![class!(NSMutableDictionary), dictionary];
        let zero: Retained<AnyObject> = msg_send_id![class!(NSNumber), numberWithInt: 0i32];
        let _: () = msg_send![&dict, setObject: &*zero, forKey: &*NSString::from_str("version")];
        let _: () = msg_send![&dict, setObject: &*NSString::from_str(&app.to_string_lossy()), forKey: &*NSString::from_str("path")];
        let _: () = msg_send![&dict, setObject: &*NSString::from_str(id), forKey: &*NSString::from_str("bundleidentifier")];
        // 200 = NSPropertyListBinaryFormat_v1_0.
        msg_send_id![class!(NSPropertyListSerialization), dataWithPropertyList: &*dict, format: 200usize, options: 0usize, error: none]
    };
    let bytes = data.map(|d| d.bytes().to_vec()).ok_or("property list")?;
    let path = std::ffi::CString::new(file.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: valid C strings and buffer.
    let r = unsafe { libc::setxattr(path.as_ptr(), c"com.apple.LaunchServices.OpenWith".as_ptr(), bytes.as_ptr().cast(), bytes.len(), 0, 0) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// "Für alle …": the files meant by their type.
pub fn kind_label(files: &[PathBuf]) -> String {
    let kinds = one_per_kind(files);
    match &kinds[..] {
        [one] if !ext_of(one).is_empty() => tf("Für alle „.{}“-Dateien", &[&ext_of(one)]),
        [_] => t("Für alle Dateien dieser Art").into(),
        _ => t("Für alle Dateien dieser Arten").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn one_batch_per_app() {
        let by_ext = |p: &Path| match ext_of(p).as_str() {
            "mkv" | "mp4" => Some(PathBuf::from("/VLC.app")),
            "txt" => Some(PathBuf::from("/TextEdit.app")),
            _ => None,
        };
        let (all, none) = batches(paths(&["/b.mkv", "/a.txt", "/c.MP4", "/x.zzz", "/a.mkv"]), by_ext);
        assert_eq!(all, [(PathBuf::from("/VLC.app"), paths(&["/b.mkv", "/c.MP4", "/a.mkv"])), (PathBuf::from("/TextEdit.app"), paths(&["/a.txt"]))]);
        assert_eq!(none, paths(&["/x.zzz"]));
    }

    /// The macOS 11 ways give what NSWorkspace gives from macOS 12 on (runs on any macOS).
    #[test]
    fn macos_11_ways() {
        let dir = std::env::temp_dir().join(format!("challenger-apps-11-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.txt");
        std::fs::write(&file, "x").unwrap();
        let paths = |a: Retained<NSArray<NSURL>>| a.iter().filter_map(|u| url_path(&u)).collect::<std::collections::BTreeSet<_>>();
        let old = paths(app_urls_11(&file));
        // SAFETY: NSWorkspace query.
        let new = paths(unsafe { msg_send_id![&NSWorkspace::sharedWorkspace(), URLsForApplicationsToOpenURL: &*file_url(&file)] });
        // The older function may list a few more (System Information for text files).
        assert!(!new.is_empty() && new.is_subset(&old), "missing on macOS 11: {:?}", new.difference(&old).collect::<Vec<_>>());
        // Finder's attribute for this one file: Launch Services opens it with that app.
        let default = default_app(&file);
        let other = old.iter().find(|a| Some(*a) != default.as_ref() && bundle_id(a).is_some()).expect("a second app for .txt").clone();
        set_default_11(&other, &file, Scope::File).unwrap();
        assert_eq!(default_app(&file), Some(other));
        forget_own_app(&file);
        assert_eq!(default_app(&file), default);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn asks_once_per_kind() {
        assert_eq!(one_per_kind(&paths(&["/a.jpg", "/b.JPG", "/c", "/d.png", "/e"])), paths(&["/a.jpg", "/c", "/d.png"]));
    }

    #[test]
    fn only_apps_for_all_files() {
        let app = |n: &str| App { path: PathBuf::from(format!("/{n}.app")), name: n.into() };
        let path = |n: &str| Some(PathBuf::from(format!("/{n}.app")));
        let same = common(vec![(path("VLC"), vec![app("VLC"), app("Zoo"), app("iina")]), (path("VLC"), vec![app("iina"), app("VLC")])]);
        assert!(!same.mixed);
        assert_eq!(same.default.map(|a| a.path), path("VLC"));
        assert_eq!(same.apps, [app("VLC"), app("iina")]);
        let mixed = common(vec![(path("VLC"), vec![app("VLC"), app("Foto")]), (path("Foto"), vec![app("Foto"), app("VLC")])]);
        assert!(mixed.mixed && mixed.default.is_none());
        assert_eq!(mixed.apps, [app("Foto"), app("VLC")]);
        assert!(common(vec![]).apps.is_empty());
    }

    /// Asks the real Launch Services (changes nothing).
    #[test]
    fn finds_apps_for_a_text_file() {
        let f = std::env::temp_dir().join(format!("challenger-apps-{}.txt", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        let c = choices(&[f.clone()]);
        let _ = std::fs::remove_file(&f);
        let default = c.default.expect("macOS has an app for text files");
        assert!(default.path.exists() && !default.name.is_empty() && !default.name.ends_with(".app"));
        assert_eq!(c.apps[0], default);
        let mut seen = std::collections::HashSet::new();
        assert!(c.apps.iter().all(|a| seen.insert(a.path.clone())));
    }

    /// The choice for one file alone (its attribute, on a file of our own), and forgetting it.
    #[test]
    fn sets_the_app_of_one_file() {
        let f = std::env::temp_dir().join(format!("challenger-own-app-{}.txt", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        let before = default_app(&f);
        let other = choices(&[f.clone()]).apps.into_iter().map(|a| a.path).find(|p| Some(p) != before.as_ref());
        if let Some(other) = other {
            let (tx, rx) = std::sync::mpsc::channel();
            set_default(&other, &f, Scope::File, move |r| tx.send(r).unwrap());
            assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap(), Ok(true));
            assert_eq!(default_app(&f), Some(other));
            forget_own_app(&f);
            assert_eq!(default_app(&f), before);
        }
        let _ = std::fs::remove_file(&f);
    }

    /// Really opens three files of our own with the app in CHALLENGER_TEST_APP. That app writes
    /// "<number> <paths>;" per call into CHALLENGER_TEST_LOG: one line with all three.
    #[test]
    #[ignore]
    fn opens_files_together() {
        let var = |n: &str| PathBuf::from(std::env::var(n).expect(n));
        let (app, log) = (var("CHALLENGER_TEST_APP"), var("CHALLENGER_TEST_LOG"));
        let dir = std::env::temp_dir().join(format!("challenger-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["eins.txt", "zwei.jpg", "drei ä.zzz"].iter().map(|n| dir.join(n)).collect();
        for f in &files {
            std::fs::write(f, "x").unwrap();
        }
        let _ = std::fs::remove_file(&log);
        let (tx, rx) = std::sync::mpsc::channel();
        let errors = tx.clone();
        open(files, Some(app), move |e| errors.send(e).unwrap());
        let start = std::time::Instant::now();
        while !log.exists() && start.elapsed().as_secs() < 20 {
            assert_eq!(rx.recv_timeout(std::time::Duration::from_millis(100)).ok(), None);
        }
        drop(tx);
        let got = std::fs::read_to_string(&log).expect("the app wrote nothing");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.lines().count(), 1, "{got}");
        assert!(got.starts_with("3 ") && got.contains("eins.txt;") && got.contains("zwei.jpg;") && got.contains(".zzz;"), "{got}");
    }
}
