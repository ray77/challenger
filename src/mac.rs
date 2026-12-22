//! macOS integration: application icon and the menu item "About Challenger".
//!
//! The menu item opens Challenger's own About window (with the logo, the same as
//! under Hilfe) instead of the standard macOS panel.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{class, declare_class, msg_send, msg_send_id, mutability, sel, ClassType, DeclaredClass};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::{MainThreadMarker, NSData, NSString};

declare_class!(
    struct AboutHandler;

    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    unsafe impl ClassType for AboutHandler {
        type Super = NSObject;
        type Mutability = mutability::InteriorMutable;
        const NAME: &'static str = "ChallengerAboutHandler";
    }

    impl DeclaredClass for AboutHandler {}

    unsafe impl AboutHandler {
        /// App menu "About Challenger": the app's own About window.
        #[method(showAbout:)]
        fn show_about(&self, _sender: Option<&AnyObject>) {
            ABOUT_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
            show_window();
        }

        /// App menu "Einstellungen …" (⌘-,).
        #[method(showSettings:)]
        fn show_settings(&self, _sender: Option<&AnyObject>) {
            SETTINGS_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
            show_window();
        }

        /// App menu "Nach Updates suchen …".
        #[method(checkUpdates:)]
        fn check_updates(&self, _sender: Option<&AnyObject>) {
            UPDATE_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
            show_window();
        }

        /// Dock menu: one of the last folders.
        #[method(openRecent:)]
        fn open_recent(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender else { return };
            // SAFETY: our Dock menu items carry their folder as an NSString.
            let path: Option<Retained<AnyObject>> = unsafe { msg_send_id![item, representedObject] };
            let Some(path) = path else { return };
            let path: Retained<NSString> = unsafe { Retained::cast(path) };
            OPENED.lock().unwrap().push(PathBuf::from(path.to_string()));
            show_window();
        }

        /// Dock menu "Mit Server verbinden …": shows the window with the server manager.
        #[method(connectServer:)]
        fn connect_server(&self, _sender: Option<&AnyObject>) {
            CONNECT_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
            show_window();
        }

        /// Dock menu "Neues Fenster": another Challenger window – or the
        /// closed (hidden) one again, if none is open.
        #[method(newWindow:)]
        fn new_window(&self, _sender: Option<&AnyObject>) {
            if open_windows().is_empty() {
                show_window();
            } else {
                request_window(None);
            }
        }

        /// Dock menu: one of the open windows.
        #[method(pickWindow:)]
        fn pick_window(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender else { return };
            // SAFETY: our Dock menu items carry the window's number as their tag.
            let tag: isize = unsafe { msg_send![item, tag] };
            bring_forward(tag as u32);
        }
    }
);

fn challenger_icon() -> Option<Retained<NSImage>> {
    let data = NSData::with_bytes(include_bytes!("../assets/icon.png"));
    // SAFETY: valid PNG data.
    unsafe { NSImage::initWithData(NSImage::alloc(), &data) }
}

/// "About Challenger" was chosen in the app menu (the app shows its About window).
static ABOUT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn take_about_request() -> bool {
    ABOUT_REQUESTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// "Nach Updates suchen …" was chosen in the app menu.
static UPDATE_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn take_update_request() -> bool {
    UPDATE_REQUESTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// "Einstellungen …" was chosen in the app menu.
static SETTINGS_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn take_settings_request() -> bool {
    SETTINGS_REQUESTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Challenger's own items of the app menu in the language chosen now.
pub fn sync_menu_titles() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu().and_then(|m| m.itemAtIndex(0)).and_then(|i| i.submenu()) else { return };
        for item in (0..menu.numberOfItems()).filter_map(|i| menu.itemAtIndex(i)) {
            let title = match item.action() {
                Some(a) if a == sel!(checkUpdates:) => "Nach Updates suchen …",
                Some(a) if a == sel!(showSettings:) => "Einstellungen …",
                _ => continue,
            };
            item.setTitle(&NSString::from_str(crate::i18n::t(title)));
        }
    }
}

/// Test aid: the titles in the app menu.
pub fn app_menu_titles() -> Vec<String> {
    let Some(mtm) = MainThreadMarker::new() else { return vec![] };
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu().and_then(|m| m.itemAtIndex(0)).and_then(|i| i.submenu()) else { return vec![] };
        (0..menu.numberOfItems()).filter_map(|i| menu.itemAtIndex(i)).map(|i| i.title().to_string()).collect()
    }
}

/// Test aid: ⌘-, as the menu bar gets it; true if a menu item took it.
pub fn press_settings_key() -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let comma = NSString::from_str(",");
    // SAFETY: a key event (NSEventTypeKeyDown, Command, key code 43) made and used on the main thread.
    unsafe {
        let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() else { return false };
        let ev: Option<Retained<AnyObject>> = msg_send_id![
            class!(NSEvent),
            keyEventWithType: 10usize,
            location: objc2_foundation::NSPoint::new(0.0, 0.0),
            modifierFlags: 1usize << 20,
            timestamp: 0f64,
            windowNumber: 0isize,
            context: std::ptr::null::<AnyObject>(),
            characters: &*comma,
            charactersIgnoringModifiers: &*comma,
            isARepeat: false,
            keyCode: 43u16
        ];
        ev.is_some_and(|ev| msg_send![&menu, performKeyEquivalent: &*ev])
    }
}

/// Test aid: chooses the app menu's first item ("About Challenger") as a click would.
pub fn press_about_menu_item() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let Some(menu) = app.mainMenu() else { return };
        let Some(app_item) = menu.itemAtIndex(0) else { return };
        let Some(app_menu) = app_item.submenu() else { return };
        app_menu.performActionForItemAtIndex(0);
    }
}

/// Sets the Dock icon and re-routes the menu item "About Challenger". Call once on the main thread
/// after the window exists (the menu bar is built at launch).
pub fn install() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        if let Some(icon) = challenger_icon() {
            app.setApplicationIconImage(Some(&icon));
        }
        give_program_file_icon();
        let dock_handler: Retained<AboutHandler> = msg_send_id![super(AboutHandler::alloc().set_ivars(())), init];
        install_dock_menu(&app, dock_handler.as_ref());
        std::mem::forget(dock_handler);
        let Some(menu) = app.mainMenu() else { return };
        let Some(app_item) = menu.itemAtIndex(0) else { return };
        let Some(app_menu) = app_item.submenu() else { return };
        let Some(about) = app_menu.itemAtIndex(0) else { return };
        let handler: Retained<AboutHandler> = msg_send_id![super(AboutHandler::alloc().set_ivars(())), init];
        let target: &AnyObject = handler.as_ref();
        about.setTarget(Some(target));
        about.setAction(Some(sel!(showAbout:)));
        // "Nach Updates suchen …" right below "About Challenger".
        let title = NSString::from_str(crate::i18n::t("Nach Updates suchen …"));
        let item = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &title,
            Some(sel!(checkUpdates:)),
            &NSString::from_str(""),
        );
        item.setTarget(Some(target));
        app_menu.insertItem_atIndex(&item, 1);
        // "Einstellungen …" (⌘-,) in a group of its own below, where every Mac program has it.
        app_menu.insertItem_atIndex(&objc2_app_kit::NSMenuItem::separatorItem(mtm), 2);
        let item = objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(crate::i18n::t("Einstellungen …")),
            Some(sel!(showSettings:)),
            &NSString::from_str(","),
        );
        item.setTarget(Some(target));
        app_menu.insertItem_atIndex(&item, 3);
        // Menu targets are weak references: keep the handler alive for the whole run.
        std::mem::forget(handler);
    }
}

/// Where "Senden an" sends files with the system sharing services.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShareVia {
    Mail,
    AirDrop,
    Messages,
}

/// Hands the files to macOS (Mail, AirDrop, Nachrichten). Returns false if the
/// service isn't available (e.g. AirDrop switched off, no mail account).
pub fn share(via: ShareVia, paths: &[std::path::PathBuf]) -> bool {
    use objc2_app_kit::{NSSharingService, NSSharingServiceNameComposeEmail, NSSharingServiceNameComposeMessage, NSSharingServiceNameSendViaAirDrop};
    use objc2_foundation::{NSArray, NSURL};
    if paths.is_empty() {
        return false;
    }
    if via == ShareVia::Mail {
        // The sharing service for mail silently does nothing for many setups.
        // Reliable: hand the files to the default mail program (the one that
        // opens "mailto:" links) – it opens a new message with the attachments.
        if let Some(app) = default_mail_app() {
            let ok = std::process::Command::new("/usr/bin/open")
                .arg("-a")
                .arg(&app)
                .args(paths)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                return true;
            }
        }
    }
    // SAFETY: called on the main thread (from the UI); static names come from AppKit.
    unsafe {
        let name = match via {
            ShareVia::Mail => NSSharingServiceNameComposeEmail,
            ShareVia::AirDrop => NSSharingServiceNameSendViaAirDrop,
            ShareVia::Messages => NSSharingServiceNameComposeMessage,
        };
        let Some(service) = NSSharingService::sharingServiceNamed(name) else { return false };
        let urls: Vec<Retained<NSURL>> = paths.iter().map(|p| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))).collect();
        let arr = NSArray::from_vec(urls);
        let arr: Retained<NSArray> = Retained::cast(arr);
        if !service.canPerformWithItems(Some(&arr)) {
            return false;
        }
        service.performWithItems(&arr);
        true
    }
}

/// Path of the program that handles "mailto:" (Mail, Outlook, Spark …).
fn default_mail_app() -> Option<std::path::PathBuf> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSURL;
    // SAFETY: plain AppKit/Foundation calls with valid arguments.
    unsafe {
        let mailto = NSURL::URLWithString(&NSString::from_str("mailto:"))?;
        let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&mailto)?;
        let path = app.path()?;
        Some(std::path::PathBuf::from(path.to_string()))
    }
}

/// Creates a real Finder alias (bookmark file) `alias` that points to `target`.
pub fn make_alias(target: &std::path::Path, alias: &std::path::Path) -> bool {
    use objc2_foundation::{NSURLBookmarkCreationOptions, NSURL};
    // SAFETY: plain Foundation calls with valid file URLs.
    unsafe {
        let src = NSURL::fileURLWithPath(&NSString::from_str(&target.to_string_lossy()));
        let dst = NSURL::fileURLWithPath(&NSString::from_str(&alias.to_string_lossy()));
        let Ok(data) = src.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
            NSURLBookmarkCreationOptions::NSURLBookmarkCreationSuitableForBookmarkFile,
            None,
            None,
        ) else {
            return false;
        };
        NSURL::writeBookmarkData_toURL_options_error(&data, &dst, 0).is_ok()
    }
}

// ---------------------------------------------------------------------------
// Trash.

/// Moves `p` to the trash of its own volume (NSFileManager), like Finder
/// without asking for a password; returns where it is now. "No permission"
/// comes back as `PermissionDenied` (e.g. apps in /Applications that belong to
/// the system; NSWorkspace recycleURLs does not ask for a password either), a
/// volume without a trash (network drives) as `Unsupported`.
pub fn trash_item(p: &std::path::Path) -> std::io::Result<PathBuf> {
    use objc2_foundation::NSURL;
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: Foundation calls with a valid file URL; `err` is an autoreleased out-parameter.
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            let fm: Retained<AnyObject> = msg_send_id![class!(NSFileManager), defaultManager];
            let mut err: *mut AnyObject = std::ptr::null_mut();
            let mut out: *mut AnyObject = std::ptr::null_mut();
            let ok: bool = msg_send![&fm, trashItemAtURL: &*url, resultingItemURL: &mut out, error: &mut err];
            if ok {
                let Some(out) = out.as_ref() else { return Err(std::io::Error::other("NSFileManager")) };
                let path: Retained<NSString> = msg_send_id![out, path];
                return Ok(PathBuf::from(path.to_string()));
            }
            let Some(err) = err.as_ref() else { return Err(std::io::Error::other("NSFileManager")) };
            let code: isize = msg_send![err, code];
            let text: Retained<NSString> = msg_send_id![err, localizedDescription];
            // NSFileNoSuchFileError = 4, NSFileWriteNoPermissionError = 513, NSFileReadNoPermissionError = 257,
            // NSFeatureUnsupportedError = 3328
            let kind = match code {
                4 | 260 => std::io::ErrorKind::NotFound,
                513 | 257 => std::io::ErrorKind::PermissionDenied,
                3328 => std::io::ErrorKind::Unsupported,
                _ => std::io::ErrorKind::Other,
            };
            Err(std::io::Error::new(kind, text.to_string()))
        }
    })
}

// ---------------------------------------------------------------------------
// Opening folders from Finder / the Desktop ("odoc" Apple event) and making
// Challenger the default program for folders.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static REVEALED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static EGUI_CTX: OnceLock<eframe::egui::Context> = OnceLock::new();
static OPEN_HANDLER: std::sync::atomic::AtomicPtr<AnyObject> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());


declare_class!(
    struct OpenHandler;

    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    unsafe impl ClassType for OpenHandler {
        type Super = NSObject;
        type Mutability = mutability::InteriorMutable;
        const NAME: &'static str = "ChallengerOpenHandler";
    }

    impl DeclaredClass for OpenHandler {}

    unsafe impl OpenHandler {
        /// NSApplication installs its own Apple event handlers while launching;
        /// ours replaces them right after (WillFinishLaunching), before the
        /// first "open" event is delivered.
        #[method(willFinish:)]
        fn will_finish(&self, _note: Option<&AnyObject>) {
            install_odoc(self);
        }

        #[method(handleOpen:withReply:)]
        fn handle_open(&self, event: &objc2_foundation::NSAppleEventDescriptor, _reply: Option<&AnyObject>) {
            let found = event_paths(event);
            ae_log("odoc", &found);
            ae_log_event(event);
            OPENED.lock().unwrap().extend(found);
            show_window();
        }

        /// "Reveal" (Finder's "misc/mvis" event): sent by other programs'
        /// "Show in Finder" when Challenger is the file viewer (NSFileViewer).
        #[method(handleReveal:withReply:)]
        fn handle_reveal(&self, event: &objc2_foundation::NSAppleEventDescriptor, _reply: Option<&AnyObject>) {
            let found = event_paths(event);
            ae_log("mvis", &found);
            ae_log_event(event);
            REVEALED.lock().unwrap().extend(found);
            show_window();
        }

        /// show_window() for other threads (performSelectorOnMainThread).
        #[method(showWindow:)]
        fn show_window_main(&self, _sender: Option<&AnyObject>) {
            show_window();
        }

        /// Debug aid (CHALLENGER_AE_LOG=file): records every other Apple event.
        #[method(handleAny:withReply:)]
        fn handle_any(&self, event: &objc2_foundation::NSAppleEventDescriptor, _reply: Option<&AnyObject>) {
            let class: u32 = unsafe { msg_send![event, eventClass] };
            let id: u32 = unsafe { msg_send![event, eventID] };
            let fourcc = |v: u32| String::from_utf8_lossy(&v.to_be_bytes()).to_string();
            ae_log(&format!("{} {}", fourcc(class), fourcc(id)), &event_paths(event));
            ae_log_event(event);
        }
    }
);

fn install_odoc(handler: &OpenHandler) {
    use objc2_foundation::NSAppleEventManager;
    // SAFETY: valid handler object (kept alive for the whole run) and selectors.
    unsafe {
        let mgr = NSAppleEventManager::sharedAppleEventManager();
        // 'aevt' 'odoc': open documents / folders.
        let _: () = msg_send![&mgr, setEventHandler: handler, andSelector: sel!(handleOpen:withReply:), forEventClass: 0x6165_7674u32, andEventID: 0x6f64_6f63u32];
        // 'misc' 'mvis': reveal (select in the file viewer).
        let _: () = msg_send![&mgr, setEventHandler: handler, andSelector: sel!(handleReveal:withReply:), forEventClass: 0x6d69_7363u32, andEventID: 0x6d76_6973u32];
        if std::env::var("CHALLENGER_AE_LOG").is_ok() {
            let _: () = msg_send![&mgr, setEventHandler: handler, andSelector: sel!(handleAny:withReply:), forEventClass: 0x2a2a_2a2au32, andEventID: 0x2a2a_2a2au32];
        }
    }
}

/// File paths in an Apple event's direct object (one item or a list).
fn event_paths(event: &objc2_foundation::NSAppleEventDescriptor) -> Vec<PathBuf> {
    let mut found = vec![];
    // SAFETY: standard Apple event accessors.
    unsafe {
        let list: Option<Retained<objc2_foundation::NSAppleEventDescriptor>> = msg_send_id![event, paramDescriptorForKeyword: 0x2d2d_2d2du32];
        let Some(list) = list else { return found };
        let n = list.numberOfItems();
        if n == 0 {
            found.extend(descriptor_path(&list));
        }
        for i in 1..=n {
            if let Some(d) = list.descriptorAtIndex(i) {
                found.extend(descriptor_path(&d));
            }
        }
    }
    found
}

/// One item of an Apple event as a path: a file URL, or anything the Apple
/// Event Manager can turn into one (alias, bookmark), or a POSIX path as text.
fn descriptor_path(d: &objc2_foundation::NSAppleEventDescriptor) -> Option<PathBuf> {
    // SAFETY: standard NSAppleEventDescriptor accessors.
    unsafe {
        if let Some(p) = d.fileURLValue().and_then(|u| u.path()) {
            return Some(PathBuf::from(p.to_string()));
        }
        let furl: Option<Retained<objc2_foundation::NSAppleEventDescriptor>> = msg_send_id![d, coerceToDescriptorType: 0x6675_726cu32];
        if let Some(p) = furl.and_then(|f| f.fileURLValue()).and_then(|u| u.path()) {
            return Some(PathBuf::from(p.to_string()));
        }
        let text = d.stringValue()?.to_string();
        text.starts_with('/').then(|| PathBuf::from(text))
    }
}

/// Debug aid: the whole event (types and data) in the CHALLENGER_AE_LOG file.
fn ae_log_event(event: &objc2_foundation::NSAppleEventDescriptor) {
    if std::env::var("CHALLENGER_AE_LOG").is_ok() {
        // SAFETY: description of an Objective-C object.
        let d: Retained<NSString> = unsafe { msg_send_id![event, description] };
        ae_log(&format!("  {d}"), &[]);
    }
}

/// Debug aid: CHALLENGER_AE_LOG=file records incoming Apple events (and what the app did with them).
pub fn ae_log(what: &str, paths: &[PathBuf]) {
    if let Ok(log) = std::env::var("CHALLENGER_AE_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            let _ = writeln!(f, "{what} {paths:?}");
        }
    }
}

/// Modal "Open" panel for one file, starting in `dir` with hidden files shown
/// (e.g. ~/.ssh). None if cancelled.
pub fn pick_file(message: &str, dir: &std::path::Path) -> Option<PathBuf> {
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::NSURL;
    let mtm = MainThreadMarker::new()?;
    unsafe {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        panel.setShowsHiddenFiles(true);
        panel.setMessage(Some(&NSString::from_str(message)));
        if dir.is_dir() {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()));
            panel.setDirectoryURL(Some(&url));
        }
        // Called while the app is still starting up it fails at once (-2).
        if panel.runModal() != NSModalResponseOK {
            return None;
        }
        let path = panel.URL()?.path()?;
        Some(PathBuf::from(path.to_string()))
    }
}

/// Modal "Open" panel for an app, starting in /Applications. None if cancelled.
pub fn pick_app(message: &str) -> Option<PathBuf> {
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSArray, NSURL};
    let mtm = MainThreadMarker::new()?;
    unsafe {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        panel.setMessage(Some(&NSString::from_str(message)));
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str("/Applications"))));
        if let Some(types) = objc2::runtime::AnyClass::get("UTType") {
            let app: Option<Retained<AnyObject>> = msg_send_id![types, typeWithIdentifier: &*NSString::from_str("com.apple.application-bundle")];
            if let Some(app) = app {
                let _: () = msg_send![&panel, setAllowedContentTypes: &*NSArray::from_vec(vec![app])];
            }
        }
        if panel.runModal() != NSModalResponseOK {
            return None;
        }
        let path = PathBuf::from(panel.URL()?.path()?.to_string());
        path.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")).then_some(path)
    }
}

/// Draws all windows again.
pub fn wake_ui() {
    let Some(ctx) = EGUI_CTX.get() else { return };
    let all: Vec<ViewportId> = WINDOWS.lock().unwrap().iter().map(|w| w.viewport).collect();
    for v in all {
        ctx.request_repaint_of(v);
    }
}

pub fn push_revealed(p: PathBuf) {
    REVEALED.lock().unwrap().push(p);
}

/// Items other programs asked Challenger to show ("Show in Finder").
pub fn take_revealed() -> Vec<PathBuf> {
    std::mem::take(&mut *REVEALED.lock().unwrap())
}

// ---------------------------------------------------------------------------
// File viewer setting: the global "NSFileViewer" default decides which program
// "Show in Finder" / "Reveal" uses (Path Finder and ForkLift work the same way).

pub const BUNDLE_ID: &str = "com.syntheticdevelopment.challenger";

fn defaults(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("/usr/bin/defaults").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Bundle id of the current file viewer, None = Finder (not set).
pub fn file_viewer() -> Option<String> {
    defaults(&["read", "-g", "NSFileViewer"]).filter(|v| !v.is_empty())
}

pub fn file_viewer_is_challenger() -> bool {
    file_viewer().map(|v| v.eq_ignore_ascii_case(BUNDLE_ID)).unwrap_or(false)
}

/// Makes Challenger the file viewer (remembering the previous one) or gives
/// the role back (to the previous viewer, otherwise Finder).
pub fn set_file_viewer(on: bool) -> bool {
    if on {
        if let Some(prev) = file_viewer().filter(|v| !v.eq_ignore_ascii_case(BUNDLE_ID)) {
            defaults(&["write", BUNDLE_ID, "PreviousFileViewer", "-string", &prev]);
        }
        let ok = defaults(&["write", "-g", "NSFileViewer", "-string", BUNDLE_ID]).is_some();
        if sync_dock_viewer() {
            restart_dock();
        }
        ok
    } else {
        let prev = defaults(&["read", BUNDLE_ID, "PreviousFileViewer"]).filter(|v| !v.is_empty());
        defaults(&["delete", BUNDLE_ID, "PreviousFileViewer"]);
        match prev {
            Some(p) => {
                let ok = defaults(&["write", "-g", "NSFileViewer", "-string", &p]).is_some();
                if sync_dock_viewer() {
                    restart_dock();
                }
                ok
            }
            None => restore_finder(),
        }
    }
}

/// Finder becomes the file viewer again (the macOS default).
pub fn restore_finder() -> bool {
    let ok = file_viewer().is_none() || defaults(&["delete", "-g", "NSFileViewer"]).is_some();
    if sync_dock_viewer() {
        restart_dock();
    }
    ok
}

// The Dock reads NSFileViewer from its own domain (then the global one) as the
// *path* of the viewer app and opens the item with it (LSOpenFromURLSpec). With
// the bundle id that AppKit and other programs need it finds no app, and its
// "Show in Finder" does nothing at all. So com.apple.dock gets Challenger's
// path. The Dock reads the value only once per process.
const DOCK: &str = "com.apple.dock";

/// "Reduce motion" in the system settings (Accessibility → Display).
pub fn reduce_motion() -> bool {
    // SAFETY: NSWorkspace query, any thread.
    unsafe { msg_send![&objc2_app_kit::NSWorkspace::sharedWorkspace(), accessibilityDisplayShouldReduceMotion] }
}

/// "Reduce transparency" in the system settings (Accessibility → Display).
pub fn reduce_transparency() -> bool {
    // SAFETY: NSWorkspace query, any thread.
    unsafe { msg_send![&objc2_app_kit::NSWorkspace::sharedWorkspace(), accessibilityDisplayShouldReduceTransparency] }
}

/// The Challenger.app the Dock should open: the copy macOS uses for the bundle
/// id (usually /Applications), else the running one.
fn viewer_app_path() -> Option<String> {
    // SAFETY: NSWorkspace query, any thread.
    let ls: Option<String> = unsafe {
        let ws = objc2_app_kit::NSWorkspace::sharedWorkspace();
        let url: Option<Retained<objc2_foundation::NSURL>> = msg_send_id![&ws, URLForApplicationWithBundleIdentifier: &*NSString::from_str(BUNDLE_ID)];
        url.and_then(|u| u.path()).map(|p| p.to_string())
    };
    ls.filter(|p| p.ends_with(".app") && std::path::Path::new(p).is_dir())
        .or_else(|| crate::update::installed_app().map(|p| p.to_string_lossy().into_owned()))
}

/// Brings the Dock's entry in line with the file viewer setting; true if it
/// changed (then the Dock has to be restarted to see it).
pub fn sync_dock_viewer() -> bool {
    let want = if file_viewer_is_challenger() { viewer_app_path() } else { None };
    let have = defaults(&["read", DOCK, "NSFileViewer"]).filter(|v| !v.is_empty());
    if want == have {
        return false;
    }
    match want {
        Some(p) => defaults(&["write", DOCK, "NSFileViewer", "-string", &p]).is_some(),
        // Only take back what Challenger wrote.
        None if have.as_deref().is_some_and(|h| h.ends_with("/Challenger.app")) => defaults(&["delete", DOCK, "NSFileViewer"]).is_some(),
        None => false,
    }
}

/// The Dock keeps the first file viewer it read: restart it (launchd starts it
/// again at once).
pub fn restart_dock() {
    let _ = std::process::Command::new("/usr/bin/killall").arg("Dock").status();
}

// ---------------------------------------------------------------------------
// Start at login: a LaunchAgent in ~/Library/LaunchAgents runs the installed
// app with `--hidden` (no window, like after the close button). launchd reads
// it at the next login; nothing is loaded now, so no second Challenger starts.
// Turning it off only deletes the file (`launchctl bootout` would also end a
// Challenger that this agent started).

const LOGIN_LABEL: &str = "com.syntheticdevelopment.challenger.login";

fn login_plist() -> Option<PathBuf> {
    // Test aid: CHALLENGER_LAUNCH_AGENTS_DIR replaces ~/Library/LaunchAgents.
    let dir = match std::env::var_os("CHALLENGER_LAUNCH_AGENTS_DIR") {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("HOME")?).join("Library/LaunchAgents"),
    };
    Some(dir.join(format!("{LOGIN_LABEL}.plist")))
}

pub fn login_item_enabled() -> bool {
    login_plist().is_some_and(|p| p.exists())
}

/// The LaunchAgent that starts `exe` (…/Challenger.app/Contents/MacOS/Challenger) hidden.
pub fn login_plist_text(exe: &std::path::Path) -> String {
    let esc = exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LOGIN_LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{esc}</string>
		<string>--hidden</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>{BUNDLE_ID}</string>
</dict>
</plist>
"#
    )
}

/// The program of the installed app that the login item may point to.
fn login_exe() -> Result<PathBuf, String> {
    use crate::i18n::t;
    let app = crate::update::installed_app().ok_or_else(|| t("Nur die installierte App (Challenger.app) kann beim Anmelden starten.").to_string())?;
    let p = app.to_string_lossy();
    // Started from the disk image or from a random place macOS copied it to.
    if p.starts_with("/Volumes/") || p.contains("/AppTranslocation/") {
        return Err(t("Bitte Challenger zuerst in den Ordner „Programme“ ziehen und von dort starten.").to_string());
    }
    Ok(app.join("Contents/MacOS/Challenger"))
}

pub fn set_login_item(on: bool) -> Result<(), String> {
    let plist = login_plist().ok_or("HOME")?;
    if !on {
        return match std::fs::remove_file(&plist) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    write_login_plist(&plist, &login_exe()?)
}

fn write_login_plist(plist: &std::path::Path, exe: &std::path::Path) -> Result<(), String> {
    let dir = plist.parent().ok_or("LaunchAgents")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{LOGIN_LABEL}.plist.tmp"));
    std::fs::write(&tmp, login_plist_text(exe)).and_then(|_| std::fs::rename(&tmp, plist)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Installed app, once per launch: a switched-on login item follows the app
/// (e.g. after it was moved). Returns true if the file was rewritten.
pub fn sync_login_item() -> bool {
    let (Some(plist), Ok(exe)) = (login_plist(), login_exe()) else { return false };
    match std::fs::read_to_string(&plist) {
        Ok(have) if have != login_plist_text(&exe) => write_login_plist(&plist, &exe).is_ok(),
        _ => false,
    }
}

/// Call once in main(), before the window exists.
pub fn early_install() {
    use objc2_foundation::NSNotificationCenter;
    let handler: Retained<OpenHandler> = unsafe { msg_send_id![super(OpenHandler::alloc().set_ivars(())), init] };
    install_odoc(&handler);
    OPEN_HANDLER.store(Retained::as_ptr(&handler) as *mut AnyObject, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: the observer lives for the whole run (leaked below).
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &handler,
            sel!(willFinish:),
            Some(objc2_app_kit::NSApplicationWillFinishLaunchingNotification),
            None,
        );
    }
    std::mem::forget(handler);
}

/// Lets an incoming "open" event wake the UI.
pub fn set_ctx(ctx: &eframe::egui::Context) {
    let _ = EGUI_CTX.set(ctx.clone());
}

/// Opens a folder as if Finder had sent it (desktop double-click without an
/// app bundle). Any thread.
pub fn push_opened(p: PathBuf) {
    OPENED.lock().unwrap().push(p);
    let handler = OPEN_HANDLER.load(std::sync::atomic::Ordering::Relaxed);
    if handler.is_null() {
        wake_ui();
        return;
    }
    // SAFETY: the handler lives for the whole run; AppKit work happens on the main thread.
    unsafe {
        let _: () = msg_send![handler, performSelectorOnMainThread: sel!(showWindow:), withObject: std::ptr::null::<AnyObject>(), waitUntilDone: false];
    }
}

/// Folders (or files) Finder asked Challenger to open since the last call.
pub fn take_opened() -> Vec<PathBuf> {
    std::mem::take(&mut *OPENED.lock().unwrap())
}

/// Resolves a Finder alias file to the path it points to.
pub fn resolve_alias(path: &std::path::Path) -> Option<PathBuf> {
    use objc2_foundation::{NSURLBookmarkResolutionOptions, NSURL};
    // SAFETY: plain Foundation call with a valid file URL.
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let opts = NSURLBookmarkResolutionOptions::NSURLBookmarkResolutionWithoutUI | NSURLBookmarkResolutionOptions::NSURLBookmarkResolutionWithoutMounting;
        let target = NSURL::URLByResolvingAliasFileAtURL_options_error(&url, opts).ok()?;
        let p = PathBuf::from(target.path()?.to_string());
        (p != path).then_some(p)
    }
}

/// The icon macOS shows for a file or app (e.g. the real app icon), rendered
/// to `px`×`px` premultiplied RGBA.
pub fn file_icon_rgba(path: &std::path::Path, px: usize) -> Option<Vec<u8>> {
    use objc2::class;
    use objc2::rc::Allocated;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    // SAFETY: AppKit drawing into our own bitmap on the main thread.
    unsafe {
        let img = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(&path.to_string_lossy()));
        let alloc: Allocated<AnyObject> = msg_send_id![class!(NSBitmapImageRep), alloc];
        let space = NSString::from_str("NSDeviceRGBColorSpace");
        let rep: Option<Retained<AnyObject>> = msg_send_id![alloc,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: px as isize,
            pixelsHigh: px as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: &*space,
            bytesPerRow: (px * 4) as isize,
            bitsPerPixel: 32isize];
        let rep = rep?;
        let gc: Option<Retained<AnyObject>> = msg_send_id![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*rep];
        let gc = gc?;
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*gc];
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(px as f64, px as f64));
        let zero = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        let _: () = msg_send![&img, drawInRect: rect, fromRect: zero, operation: 2usize, fraction: 1.0f64];
        let _: () = msg_send![&gc, flushGraphics];
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let data: *const u8 = msg_send![&rep, bitmapData];
        if data.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(data, px * px * 4).to_vec())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_default_mail_app() {
        let app = super::default_mail_app();
        println!("mail app: {app:?}");
        if let Some(a) = app {
            assert!(a.exists());
        }
    }

    #[test]
    fn renders_app_icon() {
        let px = super::file_icon_rgba(std::path::Path::new("/System/Applications/Calculator.app"), 64).unwrap();
        assert_eq!(px.len(), 64 * 64 * 4);
        assert!(px.chunks(4).filter(|c| c[3] > 0).count() > 500, "icon is empty");
    }

    #[test]
    fn creates_alias() {
        let dir = std::env::temp_dir().join(format!("challenger-alias-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ziel.txt"), "x").unwrap();
        let alias = dir.join("ziel.txt Alias");
        assert!(super::make_alias(&dir.join("ziel.txt"), &alias));
        assert!(alias.exists());
        assert!(crate::fsops::is_alias_file(&alias));
        let back = super::resolve_alias(&alias).unwrap();
        assert_eq!(back.file_name().unwrap(), "ziel.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// Dock menu (right-click on the Dock icon): the open windows, the last folders,
// "Neues Fenster" and "Mit Server verbinden …".

/// Target of the Dock menu's items (the AboutHandler, kept for the whole run).
static DOCK_TARGET: std::sync::atomic::AtomicPtr<AnyObject> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
/// Last folders shown in Challenger (path, name for the menu), newest first.
static RECENT_FOLDERS: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// "Mit Server verbinden …" was chosen in the Dock menu (the app opens its server manager).
static CONNECT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn take_connect_request() -> bool {
    CONNECT_REQUESTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// How many recent folders the Dock menu lists.
const DOCK_RECENT: usize = 3;

/// The app's list of recently shown folders, for the Dock menu.
pub fn set_recent_folders(list: Vec<(PathBuf, String)>) {
    *RECENT_FOLDERS.lock().unwrap() = list;
}

unsafe extern "C" fn dock_menu(_this: *mut AnyObject, _cmd: objc2::runtime::Sel, _app: *mut AnyObject) -> *mut AnyObject {
    match build_dock_menu() {
        Some(menu) => Retained::autorelease_return(menu) as *mut AnyObject,
        None => std::ptr::null_mut(),
    }
}

/// The Dock asks for its menu every time it opens it: the open windows (with a
/// dot; the Dock draws no pictures of other programs' items), the last folders
/// no window shows, then "Neues Fenster". No file system access here – a folder
/// on a sleeping NAS must not freeze the menu (a vanished one shows "not found"
/// when chosen).
fn build_dock_menu() -> Option<Retained<objc2_app_kit::NSMenu>> {
    use objc2_app_kit::{NSMenu, NSMenuItem};
    let mtm = MainThreadMarker::new()?;
    let target = DOCK_TARGET.load(std::sync::atomic::Ordering::Relaxed);
    if target.is_null() {
        return None;
    }
    // SAFETY: AppKit calls on the main thread; the target lives for the whole run.
    unsafe {
        let target: &AnyObject = &*target;
        let menu = NSMenu::new(mtm);
        let windows = open_windows();
        for w in &windows {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(&format!("•  {}", w.title)), Some(sel!(pickWindow:)), &NSString::from_str(""));
            item.setTarget(Some(target));
            let _: () = msg_send![&item, setTag: w.id as isize];
            menu.addItem(&item);
        }
        if !windows.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let shown = |p: &PathBuf| windows.iter().any(|w| w.folder.as_ref() == Some(p));
        let recent: Vec<(PathBuf, String)> = RECENT_FOLDERS.lock().unwrap().iter().filter(|(p, _)| !shown(p)).take(DOCK_RECENT).cloned().collect();
        let folder_icon: Option<Retained<AnyObject>> = msg_send_id![class!(NSImage), imageNamed: &*NSString::from_str("NSFolder")];
        for (path, name) in &recent {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(name), Some(sel!(openRecent:)), &NSString::from_str(""));
            item.setTarget(Some(target));
            let p = NSString::from_str(&path.to_string_lossy());
            let _: () = msg_send![&item, setRepresentedObject: &*p];
            let _: () = msg_send![&item, setToolTip: &*p];
            if let Some(icon) = &folder_icon {
                let icon: Retained<AnyObject> = msg_send_id![icon, copy];
                let _: () = msg_send![&icon, setSize: objc2_foundation::NSSize::new(16.0, 16.0)];
                let _: () = msg_send![&item, setImage: &*icon];
            }
            menu.addItem(&item);
        }
        if !recent.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(crate::i18n::t("Neues Fenster")), Some(sel!(newWindow:)), &NSString::from_str(""));
        item.setTarget(Some(target));
        menu.addItem(&item);
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(crate::i18n::t("Mit Server verbinden …")), Some(sel!(connectServer:)), &NSString::from_str(""));
        item.setTarget(Some(target));
        menu.addItem(&item);
        Some(menu)
    }
}

/// Titles of the Dock menu, and optionally choose item `pick` – test aid
/// (CHALLENGER_SHOT_DOCKMENU), the Dock itself can't be scripted.
pub fn dock_menu_test(pick: Option<isize>) -> Vec<String> {
    let Some(menu) = build_dock_menu() else { return vec![] };
    // SAFETY: NSMenu calls on the main thread.
    unsafe {
        let n: isize = msg_send![&menu, numberOfItems];
        let titles = (0..n)
            .map(|i| {
                let item: Retained<AnyObject> = msg_send_id![&menu, itemAtIndex: i];
                let title: Retained<NSString> = msg_send_id![&item, title];
                title.to_string()
            })
            .collect();
        if let Some(i) = pick.filter(|i| (0..n).contains(i)) {
            let _: () = msg_send![&menu, performActionForItemAtIndex: i];
        }
        titles
    }
}

/// winit owns the application delegate; add `applicationDockMenu:` to its class.
unsafe fn install_dock_menu(app: &NSApplication, target: &AnyObject) {
    DOCK_TARGET.store(target as *const AnyObject as *mut AnyObject, std::sync::atomic::Ordering::Relaxed);
    let delegate: Option<Retained<AnyObject>> = msg_send_id![app, delegate];
    let Some(delegate) = delegate else { return };
    let cls = delegate.class() as *const objc2::runtime::AnyClass as *mut objc2::runtime::AnyClass;
    let imp: objc2::ffi::IMP = Some(std::mem::transmute::<
        unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, *mut AnyObject) -> *mut AnyObject,
        unsafe extern "C" fn(),
    >(dock_menu));
    objc2::ffi::class_addMethod(cls as *mut objc2::ffi::objc_class, sel!(applicationDockMenu:).as_ptr(), imp, c"@@:@".as_ptr());
    // Click on the Dock icon while the window is closed (hidden): show it again.
    use objc2::encode::Encode;
    let reopen: objc2::ffi::IMP = Some(std::mem::transmute::<
        unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, *mut AnyObject, objc2::runtime::Bool) -> objc2::runtime::Bool,
        unsafe extern "C" fn(),
    >(should_handle_reopen));
    let b = objc2::runtime::Bool::ENCODING;
    let types = std::ffi::CString::new(format!("{b}@:@{b}")).unwrap();
    objc2::ffi::class_addMethod(cls as *mut objc2::ffi::objc_class, sel!(applicationShouldHandleReopen:hasVisibleWindows:).as_ptr(), reopen, types.as_ptr());
}

unsafe extern "C" fn should_handle_reopen(
    _this: *mut AnyObject,
    _cmd: objc2::runtime::Sel,
    _app: *mut AnyObject,
    has_visible: objc2::runtime::Bool,
) -> objc2::runtime::Bool {
    // The progress window alone does not count.
    if (has_visible.as_bool() && !panel_visible()) || !open_windows().is_empty() {
        // Visible, or only minimised: AppKit's default (un-minimise) is right.
        return objc2::runtime::Bool::YES;
    }
    show_window();
    objc2::runtime::Bool::NO
}

/// When the plain program runs (not Challenger.app), the Dock shows the
/// program file's own icon after quitting – a generic "exec" tile. Give the
/// file Challenger's icon (once per build; a rebuild replaces the file).
fn give_program_file_icon() {
    use objc2_app_kit::{NSWorkspace, NSWorkspaceIconCreationOptions};
    let Ok(exe) = std::env::current_exe() else { return };
    if exe.ancestors().any(|p| p.extension().map(|e| e == "app").unwrap_or(false)) {
        return;
    }
    // A custom icon is stored as a resource fork: skip if it is already there.
    let rsrc = exe.join("..namedfork/rsrc");
    if std::fs::metadata(&rsrc).map(|m| m.len() > 0).unwrap_or(false) {
        return;
    }
    let Some(icon) = challenger_icon() else { return };
    // SAFETY: AppKit call on the main thread with a valid image and path.
    unsafe {
        NSWorkspace::sharedWorkspace().setIcon_forFile_options(
            Some(&icon),
            &NSString::from_str(&exe.to_string_lossy()),
            NSWorkspaceIconCreationOptions(0),
        );
    }
}

// ---------------------------------------------------------------------------
// Closing the window keeps Challenger running, like Finder: the window is only
// ordered out. The Dock icon, folders opened from elsewhere (also the desktop
// double-click) and the Dock menu "Neues Fenster" bring it back; ⌘-Q quits.

use eframe::egui::ViewportId;

/// One of Challenger's windows. Number 0 is eframe's first window: it lives as
/// long as the program and is only hidden when closed. The others
/// (`app/windows.rs`) come and go.
#[derive(Clone)]
pub struct Win {
    pub id: u32,
    /// Its NSWindow – only compared with the program's windows, never used on its own.
    ptr: usize,
    viewport: ViewportId,
    /// What the Dock menu shows: the name and path of the open folder.
    pub title: String,
    pub folder: Option<PathBuf>,
    /// Not closed (hidden). Minimised windows and those of a hidden program are open.
    open: bool,
}

static WINDOWS: Mutex<Vec<Win>> = Mutex::new(Vec::new());
/// The window whose frame is being drawn.
static CURRENT: AtomicU32 = AtomicU32::new(0);
/// The window used last.
static FRONT: AtomicU32 = AtomicU32::new(0);
/// Windows to open (the folder to show), taken by `app/windows.rs`.
static NEW_WINDOWS: Mutex<Vec<Option<PathBuf>>> = Mutex::new(Vec::new());

/// Runs `f` with the program's windows of winit. Main thread only.
fn with_winit_windows<R>(f: impl FnOnce(&[&AnyObject]) -> R) -> Option<R> {
    use objc2_foundation::NSArray;
    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: plain AppKit getters on the main thread.
    unsafe {
        let windows: Retained<NSArray<AnyObject>> = msg_send_id![&app, windows];
        // Observed windows get a KVO subclass ("NSKVONotifying_WinitWindow").
        let all: Vec<&AnyObject> = windows.iter().filter(|w| w.class().name().ends_with("WinitWindow")).collect();
        Some(f(&all))
    }
}

/// Runs `f` with the NSWindow of window `id`. Main thread only.
pub fn with_window<R>(id: u32, f: impl FnOnce(&AnyObject) -> R) -> Option<R> {
    let ptr = WINDOWS.lock().unwrap().iter().find(|w| w.id == id)?.ptr;
    with_winit_windows(|all| all.iter().copied().find(|w| *w as *const AnyObject as usize == ptr).map(f)).flatten()
}

/// … of the window whose frame is being drawn.
pub fn with_current_window<R>(f: impl FnOnce(&AnyObject) -> R) -> Option<R> {
    with_window(CURRENT.load(Ordering::Relaxed), f)
}

/// Start of a frame of window `id`: in the first one its NSWindow becomes known –
/// the only one not known yet, since windows are opened one at a time.
pub fn enter_window(id: u32, viewport: ViewportId) {
    CURRENT.store(id, Ordering::Relaxed);
    let known: Vec<(u32, usize)> = WINDOWS.lock().unwrap().iter().map(|w| (w.id, w.ptr)).collect();
    if known.iter().any(|(i, _)| *i == id) {
        return;
    }
    let found = with_winit_windows(|all| {
        let panel = PANEL.load(Ordering::Relaxed);
        let w = all.iter().copied().find(|w| {
            let ptr = *w as *const AnyObject as usize;
            ptr != panel && !known.iter().any(|(_, p)| *p == ptr)
        })?;
        // The Dock menu lists the windows itself (`build_dock_menu`).
        // SAFETY: NSWindow setter on the main thread.
        let _: () = unsafe { msg_send![w, setExcludedFromWindowsMenu: true] };
        Some(w as *const AnyObject as usize)
    })
    .flatten();
    if let Some(ptr) = found {
        WINDOWS.lock().unwrap().push(Win { id, ptr, viewport, title: String::new(), folder: None, open: true });
        show_window_count();
    }
}

/// Window `id` was opened and drew its first frame.
pub fn window_known(id: u32) -> bool {
    WINDOWS.lock().unwrap().iter().any(|w| w.id == id)
}

/// Window `id` is gone.
pub fn forget_window(id: u32) {
    WINDOWS.lock().unwrap().retain(|w| w.id != id);
    show_window_count();
}

/// What window `id` shows (for the Dock menu).
pub fn set_window_folder(id: u32, title: String, folder: Option<PathBuf>) {
    if let Some(w) = WINDOWS.lock().unwrap().iter_mut().find(|w| w.id == id) {
        (w.title, w.folder) = (title, folder);
    }
}

/// The windows that are not closed, oldest first.
pub fn open_windows() -> Vec<Win> {
    WINDOWS.lock().unwrap().iter().filter(|w| w.open).cloned().collect()
}

/// Window `id` has the keyboard.
pub fn window_focused(id: u32) {
    FRONT.store(id, Ordering::Relaxed);
}

/// The window for what comes from outside (folders from Finder, menu items):
/// the one used last, else another open one, else the first one.
pub fn front_window() -> u32 {
    let last = FRONT.load(Ordering::Relaxed);
    let open = open_windows();
    if open.iter().any(|w| w.id == last) {
        return last;
    }
    open.last().map(|w| w.id).unwrap_or(0)
}

/// Opens another window (with this folder) at the next frame.
pub fn request_window(folder: Option<PathBuf>) {
    NEW_WINDOWS.lock().unwrap().push(folder);
    if let Some(ctx) = EGUI_CTX.get() {
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

/// The next window to open, if any.
pub fn take_window_request() -> Option<Option<PathBuf>> {
    let mut v = NEW_WINDOWS.lock().unwrap();
    (!v.is_empty()).then(|| v.remove(0))
}

/// The Dock icon's badge: the number of open windows, from two on.
fn show_window_count() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let n = open_windows().len();
    let label = (n > 1).then(|| NSString::from_str(&n.to_string()));
    // SAFETY: NSDockTile setter on the main thread; nil removes the badge.
    unsafe {
        let app = NSApplication::sharedApplication(mtm);
        let tile: Retained<AnyObject> = msg_send_id![&app, dockTile];
        let label: *const NSString = label.as_deref().map_or(std::ptr::null(), |l| l);
        let _: () = msg_send![&tile, setBadgeLabel: label];
    }
}

/// Test aid: what choosing this item of the Dock menu does.
pub fn dock_action(action: &str, id: u32) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let target = DOCK_TARGET.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: the target lives for the whole run; both actions take a menu item.
    unsafe {
        let item = objc2_app_kit::NSMenuItem::new(mtm);
        let _: () = msg_send![&item, setTag: id as isize];
        if action == "pickWindow" {
            let _: () = msg_send![target, pickWindow: &*item];
        } else {
            let _: () = msg_send![target, newWindow: &*item];
        }
    }
}

/// Test aid: presses the close button of window `id`.
pub fn press_close(id: u32) {
    // SAFETY: NSWindow action on the main thread.
    with_window(id, |w| unsafe {
        let _: () = msg_send![w, performClose: std::ptr::null::<AnyObject>()];
    });
}

/// Test aid: the Dock icon's badge.
pub fn badge() -> Option<String> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    // SAFETY: NSDockTile getter on the main thread.
    unsafe {
        let tile: Retained<AnyObject> = msg_send_id![&app, dockTile];
        let label: Option<Retained<NSString>> = msg_send_id![&tile, badgeLabel];
        label.map(|l| l.to_string())
    }
}

pub fn set_window_alpha(alpha: f64) {
    // SAFETY: NSWindow setter on the main thread.
    with_current_window(|w| unsafe {
        let _: () = msg_send![w, setAlphaValue: alpha];
    });
}

/// Test aid (`CHALLENGER_WINDOW_LOG`): "visible=… minimized=… alpha=…" of the window being drawn.
pub fn window_state() -> String {
    // SAFETY: NSWindow getters.
    with_current_window(|w| unsafe {
        let visible: bool = msg_send![w, isVisible];
        let mini: bool = msg_send![w, isMiniaturized];
        let alpha: f64 = msg_send![w, alphaValue];
        format!("visible={visible} minimized={mini} alpha={alpha}")
    })
    .unwrap_or_else(|| "no window".into())
}

fn set_open(id: u32, open: bool) {
    if let Some(w) = WINDOWS.lock().unwrap().iter_mut().find(|w| w.id == id) {
        w.open = open;
    }
    show_window_count();
}

/// "Closes" window `id`: hides it, Challenger stays running.
pub fn hide_window(id: u32) {
    set_open(id, false);
    // SAFETY: NSWindow call on the main thread.
    with_window(id, |w| unsafe {
        let _: () = msg_send![w, orderOut: std::ptr::null::<AnyObject>()];
    });
    // The keyboard goes to the next window, not to the progress window lying above it.
    // SAFETY: NSWindow calls on the main thread.
    let panel_has_it: bool = with_panel(|w| unsafe { msg_send![w, isKeyWindow] }).unwrap_or(false);
    if panel_has_it && !open_windows().is_empty() {
        with_window(front_window(), |w| unsafe {
            let _: () = msg_send![w, makeKeyWindow];
        });
    }
}

// ---------------------------------------------------------------------------
// The progress window (`app/progress_ui.rs`): one for all jobs of all windows.
// It is opened with the first job and from then on only hidden and shown.

/// Its NSWindow (only compared, like `Win::ptr`); 0 = not opened yet.
static PANEL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Upper left corner where `place_panel` put it; elsewhere = moved by the user.
static PANEL_PLACE: Mutex<Option<(f64, f64)>> = Mutex::new(None);
/// How it lies now (see `float_panel`).
static PANEL_LIES: Mutex<Option<(bool, Option<u32>)>> = Mutex::new(None);

fn with_panel<R>(f: impl FnOnce(&AnyObject) -> R) -> Option<R> {
    let ptr = PANEL.load(Ordering::Relaxed);
    with_winit_windows(|all| all.iter().copied().find(|w| *w as *const AnyObject as usize == ptr).map(f)).flatten()
}

fn frame_of(w: &AnyObject) -> NSRect {
    // SAFETY: NSWindow getter on the main thread.
    unsafe { msg_send![w, frame] }
}

/// Start of a frame of the progress window: whether its NSWindow is known. In the first frame it
/// is the only unknown one (no other window is opened meanwhile).
pub fn enter_panel() -> bool {
    if panel_known() {
        return true;
    }
    let known: Vec<usize> = WINDOWS.lock().unwrap().iter().map(|w| w.ptr).collect();
    with_winit_windows(|all| {
        let Some(w) = all.iter().copied().find(|w| !known.contains(&(*w as *const AnyObject as usize))) else { return };
        // On the space the user is on, also beside a full-screen window
        // (moveToActiveSpace, fullScreenAuxiliary).
        // SAFETY: NSWindow setters on the main thread.
        unsafe {
            let _: () = msg_send![w, setExcludedFromWindowsMenu: true];
            let _: () = msg_send![w, setCollectionBehavior: (1usize << 1) | (1 << 8)];
            // Only the close button: the other two would be grey anyway.
            for button in [1usize, 2] {
                let b: *const AnyObject = msg_send![w, standardWindowButton: button];
                if let Some(b) = b.as_ref() {
                    let _: () = msg_send![b, setHidden: true];
                }
            }
        }
        PANEL.store(w as *const AnyObject as usize, Ordering::Relaxed);
    });
    panel_known()
}

pub fn panel_known() -> bool {
    PANEL.load(Ordering::Relaxed) != 0
}

pub fn panel_visible() -> bool {
    // SAFETY: NSWindow getter on the main thread.
    with_panel(|w| unsafe { msg_send![w, isVisible] }).unwrap_or(false)
}

/// Height of its title bar, which the content lies under.
pub fn panel_title_height() -> Option<f32> {
    // SAFETY: NSWindow getter on the main thread.
    with_panel(|w| {
        let inside: NSRect = unsafe { msg_send![w, contentLayoutRect] };
        (frame_of(w).size.height - inside.size.height) as f32
    })
    .filter(|h| (20.0..60.0).contains(h))
}

/// Puts it, still hidden, in the middle of window `over`, or where the user moved it to; None:
/// where it was last.
pub fn place_panel(over: Option<u32>) {
    let parent = with_window(over.unwrap_or(0), |w| {
        // SAFETY: NSWindow getter on the main thread.
        let visible: bool = unsafe { msg_send![w, isVisible] };
        visible.then(|| (frame_of(w), screen_of(w)))
    })
    .flatten();
    // SAFETY: NSWindow / NSScreen calls on the main thread.
    with_panel(|w| unsafe {
        let f = frame_of(w);
        let screen: *const AnyObject = msg_send![w, screen];
        let mut place = PANEL_PLACE.lock().unwrap();
        let untouched = place.is_none_or(|p| p == (f.origin.x, f.origin.y + f.size.height));
        if (over.is_some() && untouched) || screen.is_null() {
            match parent {
                Some((p, seen)) => {
                    let x = p.origin.x + (p.size.width - f.size.width) / 2.0;
                    let y = p.origin.y + (p.size.height - f.size.height) / 2.0;
                    let at = within(seen, NSRect::new(NSPoint::new(x.round(), y.round()), f.size));
                    let _: () = msg_send![w, setFrame: at, display: false];
                }
                None => {
                    let _: () = msg_send![w, center];
                }
            }
            let f = frame_of(w);
            *place = Some((f.origin.x, f.origin.y + f.size.height));
        }
    });
}

/// Its upper left corner from the one of what window `id` shows, if the user sees it all in there.
pub fn panel_in_window(id: u32) -> Option<(f32, f32)> {
    let p = with_panel(frame_of)?;
    with_window(id, |w| {
        // SAFETY: NSWindow / NSView getters on the main thread. 2: NSWindowOcclusionStateVisible.
        let (visible, occlusion, view): (bool, usize, *const AnyObject) = unsafe { (msg_send![w, isVisible], msg_send![w, occlusionState], msg_send![w, contentView]) };
        // SAFETY: as above.
        let v: NSRect = unsafe { msg_send![view.as_ref()?, frame] };
        let f = frame_of(w);
        let (left, top) = (f.origin.x + v.origin.x, f.origin.y + v.origin.y + v.size.height);
        let (x, y) = (p.origin.x - left, top - (p.origin.y + p.size.height));
        let inside = x >= 0.0 && y >= 0.0 && x + p.size.width <= v.size.width && y + p.size.height <= v.size.height;
        (visible && occlusion & 2 != 0 && inside).then_some((x as f32, y as f32))
    })
    .flatten()
}

/// Middle and size of its close button, from its upper left corner.
pub fn panel_button() -> Option<(f32, f32, f32)> {
    with_panel(|w| {
        // SAFETY: NSWindow / NSView getters on the main thread.
        let r: NSRect = unsafe {
            let b: *const AnyObject = msg_send![w, standardWindowButton: 0usize];
            let b = b.as_ref()?;
            let bounds: NSRect = msg_send![b, bounds];
            msg_send![b, convertRect: bounds, toView: std::ptr::null::<AnyObject>()]
        };
        let (x, y) = (r.origin.x + r.size.width / 2.0, frame_of(w).size.height - r.origin.y - r.size.height / 2.0);
        Some((x as f32, y as f32, r.size.width as f32))
    })
    .flatten()
}

/// Raised whenever the panel is shown or hidden: a fade-out that was overtaken must not hide it.
static PANEL_TURN: AtomicUsize = AtomicUsize::new(0);

/// Fades it to `alpha` in `secs`, then does `done`.
fn fade_panel(alpha: f64, secs: f64, done: impl Fn() + 'static) {
    let changes = block2::RcBlock::new(move |context: *mut AnyObject| {
        // SAFETY: AppKit hands out its NSAnimationContext, on the main thread.
        unsafe {
            let _: () = msg_send![context, setDuration: secs];
        }
        // SAFETY: as above.
        with_panel(|w| unsafe {
            let animator: *const AnyObject = msg_send![w, animator];
            let _: () = msg_send![animator, setAlphaValue: alpha];
        });
    });
    let done = block2::RcBlock::new(done);
    // SAFETY: both blocks are copied by AppKit, which calls them on the main thread.
    unsafe {
        let _: () = msg_send![class!(NSAnimationContext), runAnimationGroup: &*changes, completionHandler: &*done];
    }
}

/// Shows it without taking the keyboard, fading in for `secs`.
pub fn show_panel(secs: f32) {
    *PANEL_LIES.lock().unwrap() = None;
    PANEL_TURN.fetch_add(1, Ordering::Relaxed);
    // SAFETY: NSWindow calls on the main thread.
    with_panel(|w| unsafe {
        if secs > 0.0 {
            let _: () = msg_send![w, setAlphaValue: 0.0f64];
        }
        let _: () = msg_send![w, orderFront: std::ptr::null::<AnyObject>()];
    });
    fade_panel(1.0, secs as f64, || {});
}

/// Fades it out for `secs` and hides it.
pub fn hide_panel(secs: f32) {
    let turn = PANEL_TURN.fetch_add(1, Ordering::Relaxed) + 1;
    fade_panel(0.0, secs as f64, move || {
        if PANEL_TURN.load(Ordering::Relaxed) == turn {
            // SAFETY: NSWindow call on the main thread.
            with_panel(|w| unsafe {
                let _: () = msg_send![w, orderOut: std::ptr::null::<AnyObject>()];
            });
        }
    });
}

/// Lets what lies behind the panel show through where it draws nothing, blurred by `blur` points
/// (None: not see-through). AppKit has no way to choose the blur; this is what winit's
/// `Window::set_blur` uses, with a radius of 80.
pub fn panel_glass(blur: Option<f32>) {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSMainConnectionID() -> *mut std::ffi::c_void;
        fn CGSSetWindowBackgroundBlurRadius(connection: *mut std::ffi::c_void, window: isize, radius: i64) -> i32;
    }
    // SAFETY: NSWindow / NSColor calls on the main thread; the window is our own.
    with_panel(|w| unsafe {
        let number: isize = msg_send![w, windowNumber];
        let _: () = msg_send![w, setOpaque: blur.is_none()];
        let color: *const AnyObject = if blur.is_some() { msg_send![class!(NSColor), clearColor] } else { msg_send![class!(NSColor), windowBackgroundColor] };
        let _: () = msg_send![w, setBackgroundColor: color];
        if number > 0 {
            // In pixels, as deep as a Gaussian of that many points.
            let scale: f64 = msg_send![w, backingScaleFactor];
            let radius = (blur.unwrap_or(0.0) as f64 * scale).round() as i64;
            CGSSetWindowBackgroundBlurRadius(CGSMainConnectionID(), number, radius);
        }
    });
}

/// While a window is painted: what it draws see-through stays see-through on the screen.
pub fn gl_see_through() {
    // SAFETY: the context eframe made current, on the main thread; 236 is
    // NSOpenGLContextParameterSurfaceOpacity.
    unsafe {
        let context: *const AnyObject = msg_send![class!(NSOpenGLContext), currentContext];
        if let Some(context) = context.as_ref() {
            let no: i32 = 0;
            let _: () = msg_send![context, setValues: &no as *const i32, forParameter: 236isize];
        }
    }
}

/// The part of the screen window `w` is on that windows may use.
fn screen_of(w: &AnyObject) -> Option<NSRect> {
    // SAFETY: NSWindow / NSScreen getters on the main thread.
    unsafe {
        let screen: *const AnyObject = msg_send![w, screen];
        screen.as_ref().map(|s| msg_send![s, visibleFrame])
    }
}

/// `rect` moved into `seen`.
fn within(seen: Option<NSRect>, mut rect: NSRect) -> NSRect {
    let Some(seen) = seen else { return rect };
    // Higher than the screen: the upper edge stays visible.
    let top = (rect.origin.y + rect.size.height).min(seen.origin.y + seen.size.height).max(seen.origin.y + rect.size.height.min(seen.size.height));
    let x = rect.origin.x.min(seen.origin.x + seen.size.width - rect.size.width).max(seen.origin.x);
    rect.origin = NSPoint::new(x, top - rect.size.height);
    rect
}

/// Gives it this size: the upper edge stays, and the right one (`keep_right`) or the left one.
/// Done after the frame being drawn, whose picture has the old size.
pub fn size_panel(width: f32, height: f32, keep_right: bool) {
    extern "C" {
        static _dispatch_main_q: std::ffi::c_void;
        fn dispatch_async_f(queue: *const std::ffi::c_void, context: *mut std::ffi::c_void, work: extern "C" fn(*mut std::ffi::c_void));
    }
    extern "C" fn work(p: *mut std::ffi::c_void) {
        // SAFETY: the box made below, used once.
        let (width, height, keep_right) = *unsafe { Box::from_raw(p as *mut (f64, f64, bool)) };
        with_panel(|w| {
            let f = frame_of(w);
            let x = if keep_right { f.origin.x + f.size.width - width } else { f.origin.x };
            let rect = NSRect::new(NSPoint::new(x, f.origin.y + f.size.height - height), NSSize::new(width, height));
            // SAFETY: NSWindow getter / setter on the main thread.
            unsafe {
                let visible: bool = msg_send![w, isVisible];
                let _: () = msg_send![w, setFrame: if visible { within(screen_of(w), rect) } else { rect }, display: false];
            }
        });
    }
    let args = Box::new((width as f64, height as f64, keep_right));
    // SAFETY: libdispatch runs `work` once on the main thread and hands it the box.
    unsafe { dispatch_async_f(&_dispatch_main_q, Box::into_raw(args) as *mut std::ffi::c_void, work) };
}

/// While Challenger is the active program it lies above Challenger's windows, or below window
/// `asks`, which shows a question. Otherwise it is an ordinary window just above them, so it
/// never covers another program.
pub fn float_panel(asks: Option<u32>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: NSApplication getter on the main thread.
    let active: bool = unsafe { msg_send![&app, isActive] };
    if PANEL_LIES.lock().unwrap().replace((active, asks)) == Some((active, asks)) {
        return;
    }
    let float = active && asks.is_none();
    let (beside, order): (u32, isize) = match asks {
        Some(id) => (id, -1),
        None => (front_window(), 1),
    };
    // SAFETY: NSWindow calls on the main thread.
    unsafe {
        let number = with_window(beside, |w| {
            let visible: bool = msg_send![w, isVisible];
            let n: isize = msg_send![w, windowNumber];
            visible.then_some(n)
        });
        with_panel(|w| {
            // NSFloatingWindowLevel / NSNormalWindowLevel
            let level: isize = if float { 3 } else { 0 };
            let _: () = msg_send![w, setLevel: level];
            if let Some(n) = number.flatten().filter(|_| !float) {
                let _: () = msg_send![w, orderWindow: order, relativeTo: n];
            }
        });
    }
}

/// Test aid: shown?, left, top, width, height, level of the progress window.
pub fn panel_state() -> String {
    with_panel(|w| {
        let f = frame_of(w);
        // SAFETY: NSWindow getters on the main thread.
        let (visible, key, level): (bool, bool, isize) = unsafe { (msg_send![w, isVisible], msg_send![w, isKeyWindow], msg_send![w, level]) };
        format!("visible {visible}, key {key}, level {level}, x {}, top {}, {}x{}", f.origin.x, f.origin.y + f.size.height, f.size.width, f.size.height)
    })
    .unwrap_or_else(|| "none".into())
}

/// Test aid: the mouse button pressed (and released) at this point of it, from the upper left
/// corner, handed out by AppKit like a real click.
pub fn click_panel(x: f64, y: f64, release: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: events made and queued on the main thread.
    with_panel(|w| unsafe {
        let at = NSPoint::new(x, frame_of(w).size.height - y);
        let number: isize = msg_send![w, windowNumber];
        // Mouse moved, left down, left up.
        for (kind, clicks) in [(5usize, 0isize), (1, 1), (2, 1)].into_iter().take(if release { 3 } else { 2 }) {
            let e: Option<Retained<AnyObject>> = msg_send_id![
                class!(NSEvent),
                mouseEventWithType: kind,
                location: at,
                modifierFlags: 0usize,
                timestamp: 0.0f64,
                windowNumber: number,
                context: std::ptr::null::<AnyObject>(),
                eventNumber: 0isize,
                clickCount: clicks,
                pressure: if kind == 1 { 1.0f32 } else { 0.0 }
            ];
            if let Some(e) = e {
                let _: () = msg_send![&app, postEvent: &*e, atStart: false];
            }
        }
    });
}

/// Test aid: its close button.
pub fn close_panel() {
    // SAFETY: NSWindow action on the main thread.
    with_panel(|w| unsafe {
        let _: () = msg_send![w, performClose: std::ptr::null::<AnyObject>()];
    });
}

/// Brings the window used last back (see `front_window`) and to the front.
pub fn show_window() {
    bring_forward(front_window());
}

/// Brings window `id` back (also from the Dock or minimised) and to the front.
pub fn bring_forward(id: u32) {
    set_open(id, true);
    // SAFETY: AppKit calls on the main thread.
    with_window(id, |w| unsafe {
        let mini: bool = msg_send![w, isMiniaturized];
        if mini {
            let _: () = msg_send![w, deminiaturize: std::ptr::null::<AnyObject>()];
        }
        let _: () = msg_send![w, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
        FRONT.store(id, Ordering::Relaxed);
    });
    if let Some(mtm) = MainThreadMarker::new() {
        // SAFETY: main thread; `activate` exists from macOS 14 on, where
        // activateIgnoringOtherApps: is deprecated and may be ignored.
        unsafe {
            let app = NSApplication::sharedApplication(mtm);
            let modern: bool = msg_send![&app, respondsToSelector: sel!(activate)];
            if modern {
                let _: () = msg_send![&app, activate];
            } else {
                let _: () = msg_send![&app, activateIgnoringOtherApps: true];
            }
        }
    }
    wake_ui();
}

/// No other Challenger process runs: closing the last window should then keep
/// this one alive. A second process (started in the Terminal, another copy of
/// the app) really quits with its last window.
pub fn is_only_instance() -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSArray, NSURL};
    let me = std::process::id() as i32;
    let Some(exe) = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok()) else { return true };
    // SAFETY: NSWorkspace / NSRunningApplication getters.
    unsafe {
        let apps: Retained<NSArray<AnyObject>> = msg_send_id![&NSWorkspace::sharedWorkspace(), runningApplications];
        !apps.iter().any(|a| {
            let pid: i32 = msg_send![a, processIdentifier];
            let url: Option<Retained<NSURL>> = msg_send_id![a, executableURL];
            pid != me
                && url
                    .and_then(|u| u.path())
                    .and_then(|p| PathBuf::from(p.to_string()).canonicalize().ok())
                    .is_some_and(|p| p == exe)
        })
    }
}

/// Quits Challenger (like ⌘-Q).
pub fn quit() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // Not right away: terminate: makes winit hand its exit event to the event
    // handler, which is still busy with the frame calling this – winit panics
    // and the app aborts. Queued, it runs once the current event is done.
    // SAFETY: main thread; NSApplication responds to terminate:.
    unsafe {
        let app = NSApplication::sharedApplication(mtm);
        let _: () = msg_send![&app, performSelectorOnMainThread: sel!(terminate:), withObject: std::ptr::null::<AnyObject>(), waitUntilDone: false];
    }
}

// ---------------------------------------------------------------------------
// Files on the system clipboard (NSPasteboard) and drag & drop with other
// programs: copied items can be pasted in Finder, items dragged out of the
// window land in Finder / on the Desktop, and the window knows where a drag
// over it points to (winit only reports the files, not the position).

use objc2_foundation::{NSPoint, NSRect, NSSize};

const FILE_URL: &str = "public.file-url";
const PLAIN_TEXT: &str = "public.utf8-plain-text";

pub const DRAG_NONE: usize = 0;
pub const DRAG_COPY: usize = 1;
pub const DRAG_LINK: usize = 2;
pub const DRAG_GENERIC: usize = 4;
pub const DRAG_MOVE: usize = 16;
pub const DRAG_DELETE: usize = 32;

/// The clipboard. Test aid: CHALLENGER_PASTEBOARD=name uses one of its own, so tests leave the
/// user's alone.
fn general_pasteboard() -> Retained<AnyObject> {
    if let Ok(name) = std::env::var("CHALLENGER_PASTEBOARD") {
        // SAFETY: class method with a string.
        return unsafe { msg_send_id![class!(NSPasteboard), pasteboardWithName: &*NSString::from_str(&name)] };
    }
    // SAFETY: class method without arguments.
    unsafe { msg_send_id![class!(NSPasteboard), generalPasteboard] }
}

/// Puts the files on the clipboard the way Finder does: one file URL per item,
/// the names as text (so ⌘-V also works in text fields). Returns the
/// clipboard's change count afterwards.
pub fn pasteboard_write_files(paths: &[PathBuf]) -> isize {
    write_files_to(&general_pasteboard(), paths)
}

fn write_files_to(pb: &AnyObject, paths: &[PathBuf]) -> isize {
    use objc2_foundation::{NSArray, NSURL};
    let names: Vec<String> = paths.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).collect();
    // SAFETY: NSPasteboard / NSPasteboardItem calls with valid objects.
    unsafe {
        let _: isize = msg_send![pb, clearContents];
        let mut items: Vec<Retained<AnyObject>> = vec![];
        for (i, p) in paths.iter().enumerate() {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            let Some(s) = url.absoluteString() else { continue };
            let item: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSPasteboardItem), alloc];
            let item: Retained<AnyObject> = msg_send_id![item, init];
            let _: bool = msg_send![&item, setString: &*s, forType: &*NSString::from_str(FILE_URL)];
            if i == 0 {
                let _: bool = msg_send![&item, setString: &*NSString::from_str(&names.join("\n")), forType: &*NSString::from_str(PLAIN_TEXT)];
            }
            items.push(item);
        }
        let arr = NSArray::from_vec(items);
        let _: bool = msg_send![pb, writeObjects: &*arr];
        msg_send![pb, changeCount]
    }
}

/// Counts up whenever any program changes the clipboard.
pub fn pasteboard_change_count() -> isize {
    let pb = general_pasteboard();
    // SAFETY: plain getter.
    unsafe { msg_send![&pb, changeCount] }
}

/// The clipboard holds files (copied in Finder or here).
pub fn pasteboard_has_files() -> bool {
    has_files_in(&general_pasteboard())
}

fn has_files_in(pb: &AnyObject) -> bool {
    use objc2_foundation::NSArray;
    // SAFETY: plain getter with an array of type names.
    unsafe {
        let types = NSArray::from_vec(vec![NSString::from_str(FILE_URL)]);
        let t: Option<Retained<NSString>> = msg_send_id![pb, availableTypeFromArray: &*types];
        t.is_some()
    }
}

/// Files on the clipboard. Finder writes file reference URLs
/// ("file:///.file/id=…"); they are turned into normal paths.
pub fn pasteboard_files() -> Vec<PathBuf> {
    files_from(&general_pasteboard())
}

fn files_from(pb: &AnyObject) -> Vec<PathBuf> {
    use objc2_foundation::{NSArray, NSURL};
    let mut out = vec![];
    // SAFETY: NSPasteboard / NSURL getters.
    unsafe {
        let items: Option<Retained<NSArray<AnyObject>>> = msg_send_id![pb, pasteboardItems];
        let ty = NSString::from_str(FILE_URL);
        for item in items.iter().flat_map(|a| a.iter()) {
            let s: Option<Retained<NSString>> = msg_send_id![item, stringForType: &*ty];
            let Some(url) = s.and_then(|s| NSURL::URLWithString(&s)) else { continue };
            let url: Option<Retained<NSURL>> = msg_send_id![&url, filePathURL];
            if let Some(p) = url.and_then(|u| u.path()) {
                out.push(disk_path(std::path::Path::new(&p.to_string())));
            }
        }
    }
    out
}

/// Fonts every Mac has, for characters egui's own fonts lack (in this order): accented Latin
/// and "ẞ", nearly every script of Unicode 2.1 (Chinese, Japanese, Korean, Thai …), rare Chinese, symbols.
const FALLBACK_FONTS: [&str; 4] = [
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/System/Library/Fonts/Apple Symbols.ttf",
];

/// (name, file content) of the fallback fonts that are there. Mapped, not read: only the parts
/// that are used take memory. They stay mapped until Challenger quits.
pub fn fallback_fonts() -> Vec<(&'static str, &'static [u8])> {
    FALLBACK_FONTS.iter().filter_map(|p| Some((*p, map_file(p)?))).collect()
}

fn map_file(path: &str) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path).ok()?;
    let len = usize::try_from(f.metadata().ok()?.len()).ok().filter(|n| *n > 0)?;
    // SAFETY: a private read-only mapping of the whole file that is never unmapped; only used for
    // files on the sealed system volume, which nobody can change or shorten.
    unsafe {
        let at = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        (at != libc::MAP_FAILED).then(|| std::slice::from_raw_parts(at as *const u8, len))
    }
}

/// NFC form of a string.
pub fn nfc(s: &str) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    let ns = NSString::from_str(s);
    // SAFETY: plain NSString method.
    let out: Retained<NSString> = unsafe { msg_send_id![&ns, precomposedStringWithCanonicalMapping] };
    out.to_string()
}

/// The path with every name spelled as it is stored on disk. APFS keeps the
/// Unicode form a name was created with, but file URLs (clipboard, drags)
/// hand out decomposed names ("a\u{308}" for "ä") – comparisons with the
/// paths Challenger lists would fail.
pub fn disk_path(p: &std::path::Path) -> PathBuf {
    use std::path::Component;
    if p.to_str().is_some_and(|s| s.is_ascii()) {
        return p.to_path_buf();
    }
    let mut out = PathBuf::new();
    for c in p.components() {
        let name = c.as_os_str();
        if matches!(c, Component::Normal(_)) && !name.to_str().is_some_and(|s| s.is_ascii()) {
            let want = nfc(&name.to_string_lossy());
            if let Some(found) = std::fs::read_dir(&out).ok().and_then(|rd| rd.flatten().find(|e| nfc(&e.file_name().to_string_lossy()) == want)) {
                out.push(found.file_name());
                continue;
            }
        }
        out.push(name);
    }
    out
}

/// Option (copy) and Command (move) as held right now – also during a drag,
/// when the window gets no key events.
pub fn modifier_keys() -> (bool, bool) {
    // SAFETY: class getter.
    let flags: usize = unsafe { msg_send![class!(NSEvent), modifierFlags] };
    (flags & (1 << 19) != 0, flags & (1 << 20) != 0)
}

/// The left mouse button is held right now (also during a drag, when the window gets no events).
pub fn mouse_down() -> bool {
    // SAFETY: class getter.
    let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    buttons & 1 != 0
}

/// Mouse position in the window's content, in points from the top left.
pub fn mouse_in_view() -> Option<(f32, f32)> {
    with_current_window(|w| unsafe {
        let view: Option<Retained<AnyObject>> = msg_send_id![w, contentView];
        let view = view?;
        let p: NSPoint = msg_send![w, mouseLocationOutsideOfEventStream];
        let p: NSPoint = msg_send![&view, convertPoint: p, fromView: std::ptr::null::<AnyObject>()];
        let b: NSRect = msg_send![&view, bounds];
        let flipped: bool = msg_send![&view, isFlipped];
        let y = if flipped { p.y } else { b.size.height - p.y };
        Some((p.x as f32, y as f32))
    })
    .flatten()
}

/// What of our last drag may only be copied, wherever it is dropped (also in another window, and
/// when the drop is told after the drag's end).
static ONLY_COPIED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// A drag of `paths` starts; `copies`: they are never moved.
pub fn note_dragged(paths: &[PathBuf], copies: bool) {
    *ONLY_COPIED.lock().unwrap() = if copies { paths.iter().map(|p| disk_path(p)).collect() } else { vec![] };
}

/// One of these was dragged by us and may only be copied.
pub fn only_copied(paths: &[PathBuf]) -> bool {
    let only = ONLY_COPIED.lock().unwrap();
    !only.is_empty() && paths.iter().any(|p| only.contains(p))
}

/// The window the drag of our items started in.
static DRAG_FROM: AtomicU32 = AtomicU32::new(0);
static DRAG_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DRAG_ENDED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
static DROP_OP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(DRAG_COPY);
/// The files dragged are copies of what is in an image: whoever takes them only copies.
static DRAG_COPIES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DRAG_SOURCE: std::sync::atomic::AtomicPtr<AnyObject> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

declare_class!(
    struct DragSource;

    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    unsafe impl ClassType for DragSource {
        type Super = NSObject;
        type Mutability = mutability::InteriorMutable;
        const NAME: &'static str = "ChallengerDragSource";
    }

    impl DeclaredClass for DragSource {}

    unsafe impl DragSource {
        /// Inside the window Challenger moves / copies itself; outside, Finder
        /// decides (same volume = move, ⌥ = copy, ⌥⌘ = alias, Trash = delete).
        #[method(draggingSession:sourceOperationMaskForDraggingContext:)]
        fn op_mask(&self, _session: &AnyObject, context: isize) -> usize {
            if drag_cancelled() {
                DRAG_NONE
            } else if DRAG_COPIES.load(Ordering::Relaxed) {
                // Inside the window also "move": to another folder of the same image.
                if context == 1 { DRAG_COPY | DRAG_MOVE | DRAG_GENERIC } else { DRAG_COPY | DRAG_GENERIC }
            } else if context == 1 {
                DRAG_COPY | DRAG_MOVE | DRAG_GENERIC
            } else {
                DRAG_COPY | DRAG_LINK | DRAG_GENERIC | DRAG_MOVE | DRAG_DELETE
            }
        }

        #[method(draggingSession:movedToPoint:)]
        fn moved(&self, _session: &AnyObject, at: NSPoint) {
            watch_drag();
            crate::desktop_drop::moved(at);
        }

        #[method(draggingSession:endedAtPoint:operation:)]
        fn ended(&self, _session: &AnyObject, _at: NSPoint, op: usize) {
            crate::desktop_drop::note(|| format!("drag ended, operation {op}"));
            crate::desktop_drop::end();
            DRAG_SESSION.with(|s| s.borrow_mut().take());
            DRAG_CANCELLED.store(false, Ordering::Relaxed);
            DRAG_ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
            DRAG_ENDED.store(op, std::sync::atomic::Ordering::Relaxed);
            wake_ui();
        }
    }
);

/// A drag of our items is under way (started with `start_drag`).
pub fn drag_active() -> bool {
    DRAG_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The right mouse button was pressed while our items were dragged: called off (until the next
/// drag starts).
static DRAG_CANCELLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// Our drag under way (main thread).
    static DRAG_SESSION: std::cell::RefCell<Option<Retained<AnyObject>>> = const { std::cell::RefCell::new(None) };
}

/// Our drag under way was called off with the right mouse button. Only ever for the drag under way:
/// AppKit asks what the drag may do as it starts, and a "nothing" left over from the last one would
/// keep every window from hearing of it.
pub fn drag_cancelled() -> bool {
    drag_active() && DRAG_CANCELLED.load(Ordering::Relaxed)
}

/// Calls our drag off if the right mouse button is down now (both buttons: like Escape). Called
/// whenever the drag moves, while it is over a window and in the frames of the window it came from.
pub fn watch_drag() {
    if !drag_active() || drag_cancelled() {
        return;
    }
    // SAFETY: class getter.
    let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    if buttons & 2 != 0 {
        // Called from AppKit's callbacks: a panic must not cross them.
        let _ = std::panic::catch_unwind(cancel_drag);
    }
}

/// AppKit has no way to end a drag before the button is let go, so it is made harmless: the drag
/// carries no files any more (nothing anywhere can take them: Finder, the desktop, other programs,
/// our windows), it refuses every operation, and its pictures are empty (inside a window
/// Challenger's card flies back). Letting go then ends it with nothing done.
fn cancel_drag() {
    DRAG_CANCELLED.store(true, Ordering::Relaxed);
    DRAG_SESSION.with(|s| unsafe {
        let Some(session) = s.borrow().clone() else { return };
        let _: () = msg_send![&session, setAnimatesToStartingPositionsOnCancelOrFail: false];
        let empty: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSImage), alloc];
        let empty: Retained<AnyObject> = msg_send_id![empty, initWithSize: NSSize::new(1.0, 1.0)];
        let pasteboard_item = class!(NSPasteboardItem) as *const objc2::runtime::AnyClass as *const AnyObject;
        let classes: Retained<AnyObject> = msg_send_id![class!(NSArray), arrayWithObject: pasteboard_item];
        let block = block2::RcBlock::new(move |item: *mut AnyObject, _index: isize, _stop: *mut objc2::runtime::Bool| {
            let frame: NSRect = msg_send![item, draggingFrame];
            let _: () = msg_send![item, setDraggingFrame: frame, contents: &*empty];
        });
        let _: () = msg_send![
            &session,
            enumerateDraggingItemsWithOptions: 1usize << 16,
            forView: std::ptr::null::<AnyObject>(),
            classes: &*classes,
            searchOptions: std::ptr::null::<AnyObject>(),
            usingBlock: &*block
        ];
        // Only now: the pictures are found through what the pasteboard holds.
        let board: Option<Retained<AnyObject>> = msg_send_id![&session, draggingPasteboard];
        if let Some(board) = board {
            let _: isize = msg_send![&board, clearContents];
        }
    });
    wake_ui();
}

/// The operation of a finished drag of our items (DRAG_*), once, for the
/// window `id` it started in.
pub fn take_drag_ended(id: u32) -> Option<usize> {
    if DRAG_FROM.load(Ordering::Relaxed) != id {
        return None;
    }
    let op = DRAG_ENDED.swap(usize::MAX, std::sync::atomic::Ordering::Relaxed);
    (op != usize::MAX).then_some(op)
}

/// What a drop at the mouse position would do (DRAG_*), told to the drag
/// while files are dragged over the window: the pointer shows "+" for copy,
/// nothing for move, and a drop where nothing can be dropped is refused.
pub fn set_drop_operation(op: usize) {
    DROP_OP.store(op, std::sync::atomic::Ordering::Relaxed);
}

/// `draggingUpdated:` for winit's view (winit only implements draggingEntered,
/// which always answers "copy"). Also wakes the UI so it can follow the pointer.
unsafe extern "C" fn dragging_updated(this: *mut AnyObject, _cmd: objc2::runtime::Sel, _info: *mut AnyObject) -> usize {
    watch_drag();
    if drag_active() && drag_cancelled() {
        return DRAG_NONE;
    }
    // Only the window under the pointer.
    let window: *const AnyObject = msg_send![this, window];
    let over = WINDOWS.lock().unwrap().iter().find(|w| w.ptr == window as usize).map(|w| w.viewport);
    if let (Some(ctx), Some(v)) = (EGUI_CTX.get(), over) {
        ctx.request_repaint_of(v);
    }
    DROP_OP.load(std::sync::atomic::Ordering::Relaxed)
}

/// winit's `draggingEntered:` and `draggingExited:` (on its window delegate), called first by ours.
static WINIT_ENTERED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static WINIT_EXITED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

type DragCall<R> = unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, *mut AnyObject) -> R;

/// `draggingEntered:` around winit's: files dragged into one of Challenger's file windows (ours or
/// from Finder and other programs) are drawn by Challenger there (`app/drag.rs`), so macOS's
/// pictures of them are made empty. Not with "Reduce motion": then macOS draws them everywhere.
unsafe extern "C" fn dragging_entered(this: *mut AnyObject, cmd: objc2::runtime::Sel, info: *mut AnyObject) -> objc2::runtime::Bool {
    let winit = WINIT_ENTERED.load(Ordering::Relaxed);
    if winit == 0 {
        return objc2::runtime::Bool::NO;
    }
    if !drag_active() {
        // From another program.
        ONLY_COPIED.lock().unwrap().clear();
    }
    let files = std::mem::transmute::<usize, DragCall<objc2::runtime::Bool>>(winit)(this, cmd, info);
    if files.as_bool() && !reduce_motion() {
        let window: *const AnyObject = msg_send![info, draggingDestinationWindow];
        if WINDOWS.lock().unwrap().iter().any(|w| w.ptr == window as usize) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hide_drag_images(info)));
        }
    }
    files
}

/// `draggingExited:` around winit's: the pictures hidden on the way in come back (macOS does not
/// promise to do that itself).
unsafe extern "C" fn dragging_exited(this: *mut AnyObject, cmd: objc2::runtime::Sel, info: *mut AnyObject) {
    let winit = WINIT_EXITED.load(Ordering::Relaxed);
    if winit != 0 {
        std::mem::transmute::<usize, DragCall<()>>(winit)(this, cmd, info);
    }
    if !info.is_null() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| show_drag_images(info)));
    }
}

/// What gives an NSDraggingItem its pictures (`imageComponentsProvider`).
type Pictures = block2::Block<dyn Fn() -> *mut AnyObject>;

thread_local! {
    /// How the files dragged in were shown (frame, picture provider), while they are hidden.
    static HIDDEN: std::cell::RefCell<Vec<(NSRect, Option<block2::RcBlock<dyn Fn() -> *mut AnyObject>>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Calls `each` for every file the drag `info` carries (its NSDraggingItem, its number).
unsafe fn each_dragged_file(info: *mut AnyObject, each: impl Fn(*mut AnyObject, usize) + 'static) {
    let url = class!(NSURL) as *const objc2::runtime::AnyClass as *const AnyObject;
    let classes: Retained<AnyObject> = msg_send_id![class!(NSArray), arrayWithObject: url];
    let yes: Retained<AnyObject> = msg_send_id![class!(NSNumber), numberWithBool: true];
    let key = NSString::from_str("NSPasteboardURLReadingFileURLsOnlyKey");
    let options: Retained<AnyObject> = msg_send_id![class!(NSDictionary), dictionaryWithObject: &*yes, forKey: &*key];
    let block = block2::RcBlock::new(move |item: *mut AnyObject, index: isize, _stop: *mut objc2::runtime::Bool| each(item, index as usize));
    let _: () = msg_send![
        info,
        enumerateDraggingItemsWithOptions: 0usize,
        forView: std::ptr::null::<AnyObject>(),
        classes: &*classes,
        searchOptions: &*options,
        usingBlock: &*block
    ];
}

/// Makes the drag's pictures of files empty (pictures of anything else stay) and keeps them.
unsafe fn hide_drag_images(info: *mut AnyObject) {
    let empty: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSImage), alloc];
    let empty: Retained<AnyObject> = msg_send_id![empty, initWithSize: NSSize::new(1.0, 1.0)];
    HIDDEN.with(|h| h.borrow_mut().clear());
    each_dragged_file(info, move |item, _| {
        let frame: NSRect = msg_send![item, draggingFrame];
        let shown: *mut Pictures = msg_send![item, imageComponentsProvider];
        HIDDEN.with(|h| h.borrow_mut().push((frame, block2::RcBlock::copy(shown))));
        let _: () = msg_send![item, setDraggingFrame: frame, contents: &*empty];
    });
}

/// Gives the drag back the pictures `hide_drag_images` kept.
unsafe fn show_drag_images(info: *mut AnyObject) {
    let hidden = HIDDEN.with(|h| std::mem::take(&mut *h.borrow_mut()));
    // A called-off drag stays without pictures outside the window too.
    if hidden.is_empty() || drag_cancelled() {
        return;
    }
    each_dragged_file(info, move |item, index| {
        let Some((frame, shown)) = hidden.get(index) else { return };
        let shown: *const Pictures = shown.as_ref().map_or(std::ptr::null(), |b| &**b);
        let _: () = msg_send![item, setDraggingFrame: *frame];
        let _: () = msg_send![item, setImageComponentsProvider: shown];
    });
}

/// Adds `draggingUpdated:` to the window's view and puts `dragging_entered` around winit's. Call
/// once on the main thread after the first window exists (all windows share both classes).
pub fn install_drop_updates() {
    with_current_window(|w| unsafe {
        let delegate: Option<Retained<AnyObject>> = msg_send_id![w, delegate];
        if let Some(d) = delegate.filter(|_| WINIT_ENTERED.load(Ordering::Relaxed) == 0) {
            let cls = objc2::ffi::object_getClass(Retained::as_ptr(&d) as *const objc2::ffi::objc_object);
            let entered = std::mem::transmute::<DragCall<objc2::runtime::Bool>, unsafe extern "C" fn()>(dragging_entered);
            let exited = std::mem::transmute::<DragCall<()>, unsafe extern "C" fn()>(dragging_exited);
            for (name, ours, winit) in [(sel!(draggingExited:), exited, &WINIT_EXITED), (sel!(draggingEntered:), entered, &WINIT_ENTERED)] {
                let m = objc2::ffi::class_getInstanceMethod(cls, name.as_ptr());
                // Winit's is known before ours is put in (both on the main thread).
                if let Some(old) = (!m.is_null()).then(|| objc2::ffi::method_getImplementation(m)).flatten() {
                    winit.store(old as usize, Ordering::Relaxed);
                    objc2::ffi::method_setImplementation(m as *mut _, Some(ours));
                }
            }
        }
        let view: Option<Retained<AnyObject>> = msg_send_id![w, contentView];
        let Some(view) = view else { return };
        let cls = objc2::ffi::object_getClass(Retained::as_ptr(&view) as *const objc2::ffi::objc_object);
        let imp: objc2::ffi::IMP = Some(std::mem::transmute::<
            unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, *mut AnyObject) -> usize,
            unsafe extern "C" fn(),
        >(dragging_updated));
        objc2::ffi::class_addMethod(cls as *mut objc2::ffi::objc_class, sel!(draggingUpdated:).as_ptr(), imp, c"Q@:@".as_ptr());
    });
}

/// The left mouse button is down right now (egui only knows what the last frame was told).
pub fn left_button_down() -> bool {
    // SAFETY: class getter.
    let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    buttons & 1 != 0
}

/// Starts dragging the files out of the window (Finder, Desktop, other
/// programs, Dock, Trash – or a folder in this window). Call while the mouse
/// button is held. `copies`: they may only be copied (files taken out of an image). False if it
/// could not start.
pub fn start_drag(paths: &[PathBuf], copies: bool) -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSArray, NSProcessInfo, NSURL};
    if paths.is_empty() || drag_active() {
        return false;
    }
    // Before AppKit asks what this drag may do.
    DRAG_CANCELLED.store(false, Ordering::Relaxed);
    DRAG_COPIES.store(copies, Ordering::Relaxed);
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let source = {
        let p = DRAG_SOURCE.load(std::sync::atomic::Ordering::Relaxed);
        if p.is_null() {
            // SAFETY: plain NSObject subclass; kept alive for the whole run.
            let s: Retained<DragSource> = unsafe { msg_send_id![super(DragSource::alloc().set_ivars(())), init] };
            let p = Retained::into_raw(s) as *mut AnyObject;
            DRAG_SOURCE.store(p, std::sync::atomic::Ordering::Relaxed);
            p
        } else {
            p
        }
    };
    let started = with_current_window(|w| unsafe {
        let view: Option<Retained<AnyObject>> = msg_send_id![w, contentView];
        let view = view?;
        let win_pt: NSPoint = msg_send![w, mouseLocationOutsideOfEventStream];
        let pt: NSPoint = msg_send![&view, convertPoint: win_pt, fromView: std::ptr::null::<AnyObject>()];
        let ws = NSWorkspace::sharedWorkspace();
        let size = 48.0;
        let mut items: Vec<Retained<AnyObject>> = vec![];
        let mut icon: Option<Retained<NSImage>> = None;
        for (i, p) in paths.iter().enumerate() {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            let item: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSDraggingItem), alloc];
            let item: Retained<AnyObject> = msg_send_id![item, initWithPasteboardWriter: &*url];
            // Real icons for the first few; the rest share the last one (fast with thousands).
            if i < 12 || icon.is_none() {
                icon = Some(ws.iconForFile(&NSString::from_str(&p.to_string_lossy())));
            }
            let off = (i.min(6) as f64) * 4.0;
            let frame = NSRect::new(NSPoint::new(pt.x - size / 2.0 + off, pt.y - size / 2.0 - off), NSSize::new(size, size));
            let _: () = msg_send![&item, setDraggingFrame: frame, contents: &**icon.as_ref().unwrap()];
            items.push(item);
        }
        let items = NSArray::from_vec(items);
        // The drag needs the mouse event it starts from; egui runs after it, so
        // use the current one if it is a mouse event, otherwise make one.
        let app = NSApplication::sharedApplication(mtm);
        let cur: Option<Retained<AnyObject>> = msg_send_id![&app, currentEvent];
        let cur = cur.filter(|e| {
            // `-[NSEvent type]` ("type" is a Rust keyword, so not via msg_send!).
            let ty: usize = objc2::runtime::MessageReceiver::send_message(&**e, objc2::runtime::Sel::register("type"), ());
            ty == 1 || ty == 6
        });
        let event = match cur {
            Some(e) => e,
            None => {
                let num: isize = msg_send![w, windowNumber];
                let ts: f64 = msg_send![&*NSProcessInfo::processInfo(), systemUptime];
                let e: Option<Retained<AnyObject>> = msg_send_id![
                    class!(NSEvent),
                    mouseEventWithType: 6usize,
                    location: win_pt,
                    modifierFlags: 0usize,
                    timestamp: ts,
                    windowNumber: num,
                    context: std::ptr::null::<AnyObject>(),
                    eventNumber: 0isize,
                    clickCount: 1isize,
                    pressure: 1.0f32
                ];
                e?
            }
        };
        let session: Option<Retained<AnyObject>> = msg_send_id![&view, beginDraggingSessionWithItems: &*items, event: &*event, source: source];
        let session = session?;
        let _: () = msg_send![&session, setAnimatesToStartingPositionsOnCancelOrFail: true];
        DRAG_SESSION.with(|s| *s.borrow_mut() = Some(session.clone()));
        Some(())
    })
    .flatten()
    .is_some();
    if started {
        DRAG_FROM.store(CURRENT.load(Ordering::Relaxed), Ordering::Relaxed);
        DRAG_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::desktop_drop::begin(paths, copies);
    }
    crate::desktop_drop::note(|| format!("drag of {paths:?}, started: {started}"));
    started
}

#[cfg(test)]
mod drag_image_tests {
    use super::*;
    use objc2::runtime::Bool;

    /// Only what was dragged to be copied, until the next drag.
    #[test]
    fn copied_only_until_the_next_drag() {
        let (a, b) = (PathBuf::from("/nowhere/a"), PathBuf::from("/nowhere/b"));
        note_dragged(std::slice::from_ref(&a), true);
        assert!(only_copied(&[b.clone(), a.clone()]) && !only_copied(std::slice::from_ref(&b)));
        note_dragged(std::slice::from_ref(&a), false);
        assert!(!only_copied(&[a, b]));
    }

    /// The NSDraggingItem the made-up drag carries.
    static ITEM: AtomicUsize = AtomicUsize::new(0);

    declare_class!(
        /// Stands in for macOS's NSDraggingInfo: it has one file.
        struct FakeDrag;

        unsafe impl ClassType for FakeDrag {
            type Super = NSObject;
            type Mutability = mutability::InteriorMutable;
            const NAME: &'static str = "ChallengerTestFakeDrag";
        }

        impl DeclaredClass for FakeDrag {}

        unsafe impl FakeDrag {
            #[method(enumerateDraggingItemsWithOptions:forView:classes:searchOptions:usingBlock:)]
            fn enumerate(&self, _options: usize, _view: *mut AnyObject, _classes: *mut AnyObject, _search: *mut AnyObject, block: &block2::Block<dyn Fn(*mut AnyObject, isize, *mut Bool)>) {
                let mut stop = Bool::NO;
                block.call((ITEM.load(Ordering::Relaxed) as *mut AnyObject, 0, &mut stop));
            }
        }
    );

    /// The width of the picture the item shows (what macOS asks its provider for).
    unsafe fn shown_width(item: &AnyObject) -> f64 {
        let provider: *mut Pictures = msg_send![item, imageComponentsProvider];
        let parts = (*provider).call(()) as *mut objc2_foundation::NSArray<AnyObject>;
        let image: Retained<AnyObject> = msg_send_id![&*(*parts).objectAtIndex(0), contents];
        let size: NSSize = msg_send![&*image, size];
        size.width
    }

    /// Hidden on the way in, back on the way out, with real AppKit dragging items.
    #[test]
    fn pictures_come_back() {
        unsafe {
            let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str("/tmp"));
            let item: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSDraggingItem), alloc];
            let item: Retained<AnyObject> = msg_send_id![item, initWithPasteboardWriter: &*url];
            let icon: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSImage), alloc];
            let icon: Retained<AnyObject> = msg_send_id![icon, initWithSize: NSSize::new(48.0, 48.0)];
            let frame = NSRect::new(objc2_foundation::NSPoint::new(10.0, 20.0), NSSize::new(48.0, 48.0));
            let _: () = msg_send![&item, setDraggingFrame: frame, contents: &*icon];
            ITEM.store(Retained::as_ptr(&item) as usize, Ordering::Relaxed);
            let drag: Retained<FakeDrag> = msg_send_id![super(FakeDrag::alloc().set_ivars(())), init];
            let info = Retained::as_ptr(&drag) as *mut AnyObject;
            hide_drag_images(info);
            assert_eq!(shown_width(&item), 1.0);
            show_drag_images(info);
            assert_eq!(shown_width(&item), 48.0);
            let back: NSRect = msg_send![&item, draggingFrame];
            assert_eq!((back.origin.x, back.size.width), (10.0, 48.0));
        }
    }
}

#[cfg(test)]
mod pasteboard_tests {
    use super::*;

    /// A private pasteboard: the tests never touch the real clipboard.
    fn private_pasteboard() -> Retained<AnyObject> {
        // SAFETY: class method; the pasteboard is released in the test.
        unsafe { msg_send_id![class!(NSPasteboard), pasteboardWithUniqueName] }
    }

    #[test]
    fn disk_path_finds_the_stored_spelling() {
        let dir = std::env::temp_dir().join(format!("challenger-nfd-{}", std::process::id()));
        let stored = dir.join("Über").join("ä ö.txt");
        std::fs::create_dir_all(stored.parent().unwrap()).unwrap();
        std::fs::write(&stored, "x").unwrap();
        let decomposed = dir.join("U\u{308}ber").join("a\u{308} o\u{308}.txt");
        assert_ne!(decomposed, stored);
        assert_eq!(disk_path(&decomposed), stored);
        assert_eq!(disk_path(&stored), stored);
        // Not there (yet): unchanged.
        assert_eq!(disk_path(&dir.join("fehlt-ä")), dir.join("fehlt-ä"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_round_trip_like_finder() {
        let dir = std::env::temp_dir().join(format!("challenger-pb-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Ordner mit Leerzeichen")).unwrap();
        std::fs::write(dir.join("ä ö.txt"), "x").unwrap();
        let paths = vec![dir.join("ä ö.txt"), dir.join("Ordner mit Leerzeichen")];
        let pb = private_pasteboard();
        assert!(!has_files_in(&pb));
        write_files_to(&pb, &paths);
        assert!(has_files_in(&pb));
        assert_eq!(files_from(&pb), paths);
        // SAFETY: getters / setters on our private pasteboard.
        unsafe {
            let text: Option<Retained<NSString>> = msg_send_id![&pb, stringForType: &*NSString::from_str(PLAIN_TEXT)];
            assert_eq!(text.unwrap().to_string(), "ä ö.txt\nOrdner mit Leerzeichen");
            // Finder writes file reference URLs ("file:///.file/id=…").
            use objc2_foundation::{NSArray, NSURL};
            let url = NSURL::fileURLWithPath(&NSString::from_str(&paths[0].to_string_lossy()));
            let r: Option<Retained<NSURL>> = msg_send_id![&url, fileReferenceURL];
            let r = r.unwrap();
            assert!(r.absoluteString().unwrap().to_string().contains(".file/id="));
            let _: isize = msg_send![&pb, clearContents];
            let item: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSPasteboardItem), alloc];
            let item: Retained<AnyObject> = msg_send_id![item, init];
            let _: bool = msg_send![&item, setString: &*r.absoluteString().unwrap(), forType: &*NSString::from_str(FILE_URL)];
            let _: bool = msg_send![&pb, writeObjects: &*NSArray::from_vec(vec![item])];
            // (a reference URL resolves to the real path: /var → /private/var)
            assert_eq!(files_from(&pb), vec![std::fs::canonicalize(&paths[0]).unwrap()]);
            let _: () = msg_send![&pb, releaseGlobally];
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

}

#[cfg(test)]
mod login_tests {
    use super::*;

    #[test]
    fn login_item_file() {
        let dir = std::env::temp_dir().join(format!("challenger-login-test-{}", std::process::id()));
        std::env::set_var("CHALLENGER_LAUNCH_AGENTS_DIR", &dir);
        let plist = login_plist().unwrap();
        assert_eq!(plist, dir.join("com.syntheticdevelopment.challenger.login.plist"));
        // The test program is no installed app: switching on is refused, off is fine.
        assert!(set_login_item(true).is_err());
        assert!(!login_item_enabled());
        assert!(set_login_item(false).is_ok());
        let exe = std::path::Path::new("/Applications/A & <B>.app/Contents/MacOS/Challenger");
        write_login_plist(&plist, exe).unwrap();
        assert!(login_item_enabled());
        let ok = std::process::Command::new("/usr/bin/plutil").arg("-lint").arg(&plist).output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stdout));
        let json = std::process::Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(&plist).output().unwrap();
        let json = String::from_utf8_lossy(&json.stdout).to_string();
        assert!(json.contains(r#""ProgramArguments":["\/Applications\/A & <B>.app\/Contents\/MacOS\/Challenger","--hidden"]"#), "{json}");
        assert!(json.contains(r#""RunAtLoad":true"#) && json.contains(r#""LimitLoadToSessionType":"Aqua""#), "{json}");
        set_login_item(false).unwrap();
        assert!(!login_item_enabled());
        std::env::remove_var("CHALLENGER_LAUNCH_AGENTS_DIR");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
