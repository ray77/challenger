//! macOS integration: application icon and the system "About Challenger" panel.
//!
//! When Challenger runs as a plain program (not inside Challenger.app), macOS takes
//! the About panel's icon from the folder the program lives in – a generic
//! folder. So we point the menu item "About Challenger" at our own handler and
//! open the standard panel with Challenger's icon passed in explicitly.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{declare_class, msg_send, msg_send_id, mutability, sel, ClassType, DeclaredClass};
use objc2_app_kit::{
    NSAboutPanelOptionApplicationIcon, NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion,
    NSAboutPanelOptionVersion, NSApplication, NSImage,
};
use objc2_foundation::{MainThreadMarker, NSData, NSDictionary, NSString};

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
        #[method(showAbout:)]
        fn show_about(&self, _sender: Option<&AnyObject>) {
            show_about_panel();
        }

        /// Dock menu "Neues Fenster": another Challenger window.
        #[method(newWindow:)]
        fn new_window(&self, _sender: Option<&AnyObject>) {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).spawn();
            }
        }
    }
);

fn challenger_icon() -> Option<Retained<NSImage>> {
    let data = NSData::with_bytes(include_bytes!("../assets/icon.png"));
    // SAFETY: valid PNG data.
    unsafe { NSImage::initWithData(NSImage::alloc(), &data) }
}

/// Opens the standard macOS About panel with Challenger's name, version and icon.
pub fn show_about_panel() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: AppKit constants and calls on the main thread.
    unsafe {
        let mut keys: Vec<&NSString> = vec![
            NSAboutPanelOptionApplicationName,
            NSAboutPanelOptionApplicationVersion,
            NSAboutPanelOptionVersion,
        ];
        let mut values: Vec<Retained<AnyObject>> = vec![
            Retained::cast(NSString::from_str("Challenger")),
            Retained::cast(NSString::from_str(env!("CARGO_PKG_VERSION"))),
            // Empty build version: shows "Version 0.1.0" instead of "Version 0.1.0 (0.1.0)".
            Retained::cast(NSString::from_str("")),
        ];
        if let Some(icon) = challenger_icon() {
            keys.push(NSAboutPanelOptionApplicationIcon);
            values.push(Retained::cast(icon));
        }
        let dict = NSDictionary::<NSString, AnyObject>::from_vec(&keys, values);
        app.orderFrontStandardAboutPanelWithOptions(&dict);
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
// Opening folders from Finder / the Desktop ("odoc" Apple event) and making
// Challenger the default program for folders.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static REVEALED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static EGUI_CTX: OnceLock<eframe::egui::Context> = OnceLock::new();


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
            OPENED.lock().unwrap().extend(found);
            wake_ui();
        }

        /// "Reveal" (Finder's "misc/mvis" event): sent by other programs'
        /// "Show in Finder" when Challenger is the file viewer (NSFileViewer).
        #[method(handleReveal:withReply:)]
        fn handle_reveal(&self, event: &objc2_foundation::NSAppleEventDescriptor, _reply: Option<&AnyObject>) {
            let found = event_paths(event);
            ae_log("mvis", &found);
            REVEALED.lock().unwrap().extend(found);
            wake_ui();
        }

        /// Debug aid (CHALLENGER_AE_LOG=file): records every other Apple event.
        #[method(handleAny:withReply:)]
        fn handle_any(&self, event: &objc2_foundation::NSAppleEventDescriptor, _reply: Option<&AnyObject>) {
            let class: u32 = unsafe { msg_send![event, eventClass] };
            let id: u32 = unsafe { msg_send![event, eventID] };
            let fourcc = |v: u32| String::from_utf8_lossy(&v.to_be_bytes()).to_string();
            ae_log(&format!("{} {}", fourcc(class), fourcc(id)), &event_paths(event));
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
            if let Some(url) = list.fileURLValue().and_then(|u| u.path()) {
                found.push(PathBuf::from(url.to_string()));
            }
        }
        for i in 1..=n {
            if let Some(url) = list.descriptorAtIndex(i).and_then(|d| d.fileURLValue()).and_then(|u| u.path()) {
                found.push(PathBuf::from(url.to_string()));
            }
        }
    }
    found
}

/// Debug aid: CHALLENGER_AE_LOG=file records incoming Apple events.
fn ae_log(what: &str, paths: &[PathBuf]) {
    if let Ok(log) = std::env::var("CHALLENGER_AE_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
            let _ = writeln!(f, "{what} {paths:?}");
        }
    }
}

fn wake_ui() {
    if let Some(ctx) = EGUI_CTX.get() {
        ctx.request_repaint();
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
        defaults(&["write", "-g", "NSFileViewer", "-string", BUNDLE_ID]).is_some()
    } else {
        let prev = defaults(&["read", BUNDLE_ID, "PreviousFileViewer"]).filter(|v| !v.is_empty());
        defaults(&["delete", BUNDLE_ID, "PreviousFileViewer"]);
        match prev {
            Some(p) => defaults(&["write", "-g", "NSFileViewer", "-string", &p]).is_some(),
            None => restore_finder(),
        }
    }
}

/// Finder becomes the file viewer again (the macOS default).
pub fn restore_finder() -> bool {
    if file_viewer().is_none() {
        return true;
    }
    defaults(&["delete", "-g", "NSFileViewer"]).is_some()
}

/// Call once in main(), before the window exists.
pub fn early_install() {
    use objc2_foundation::NSNotificationCenter;
    let handler: Retained<OpenHandler> = unsafe { msg_send_id![super(OpenHandler::alloc().set_ivars(())), init] };
    install_odoc(&handler);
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
// Dock menu (right-click on the Dock icon): "Neues Fenster".

static DOCK_MENU: std::sync::atomic::AtomicPtr<AnyObject> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

unsafe extern "C" fn dock_menu(_this: *mut AnyObject, _cmd: objc2::runtime::Sel, _app: *mut AnyObject) -> *mut AnyObject {
    DOCK_MENU.load(std::sync::atomic::Ordering::Relaxed)
}

/// winit owns the application delegate; add `applicationDockMenu:` to its class.
unsafe fn install_dock_menu(app: &NSApplication, target: &AnyObject) {
    use objc2_app_kit::{NSMenu, NSMenuItem};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let menu = NSMenu::new(mtm);
    let item = NSMenuItem::initWithTitle_action_keyEquivalent(
        mtm.alloc(),
        &NSString::from_str(crate::i18n::t("Neues Fenster")),
        Some(sel!(newWindow:)),
        &NSString::from_str(""),
    );
    item.setTarget(Some(target));
    menu.addItem(&item);
    let raw = Retained::into_raw(menu) as *mut AnyObject; // kept for the whole run
    DOCK_MENU.store(raw, std::sync::atomic::Ordering::Relaxed);
    let delegate: Option<Retained<AnyObject>> = msg_send_id![app, delegate];
    let Some(delegate) = delegate else { return };
    let cls = delegate.class() as *const objc2::runtime::AnyClass as *mut objc2::runtime::AnyClass;
    let imp: objc2::ffi::IMP = Some(std::mem::transmute::<
        unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, *mut AnyObject) -> *mut AnyObject,
        unsafe extern "C" fn(),
    >(dock_menu));
    objc2::ffi::class_addMethod(cls as *mut objc2::ffi::objc_class, sel!(applicationDockMenu:).as_ptr(), imp, c"@@:@".as_ptr());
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
