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
            // SAFETY: standard Apple event accessors.
            unsafe {
                let list: Option<Retained<objc2_foundation::NSAppleEventDescriptor>> =
                    msg_send_id![event, paramDescriptorForKeyword: 0x2d2d_2d2du32];
                let Some(list) = list else { return };
                let n = list.numberOfItems();
                let mut found = vec![];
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
                OPENED.lock().unwrap().extend(found);
            }
            if let Some(ctx) = EGUI_CTX.get() {
                ctx.request_repaint();
            }
        }
    }
);

fn install_odoc(handler: &OpenHandler) {
    use objc2_foundation::NSAppleEventManager;
    // SAFETY: valid handler object (kept alive for the whole run) and selector.
    unsafe {
        let mgr = NSAppleEventManager::sharedAppleEventManager();
        let _: () = msg_send![&mgr, setEventHandler: handler, andSelector: sel!(handleOpen:withReply:), forEventClass: 0x6165_7674u32, andEventID: 0x6f64_6f63u32];
    }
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
