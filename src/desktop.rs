//! Double-click on a folder on the desktop → open it in Challenger.
//!
//! macOS lets no program replace Finder for folders, and the desktop icons
//! belong to Finder itself. So Challenger watches left clicks with an event
//! tap. On the second click of a double-click it asks Accessibility what is
//! under the pointer: if it is a folder icon on the Finder desktop (an
//! `AXImage` in the `AXDesktop` group), the click is swallowed – Finder never
//! sees it – and the folder opens in Challenger. Every other click passes
//! through unchanged; with Option (⌥) held Finder opens the folder as before.
//!
//! Needs the "Bedienungshilfen" (Accessibility) permission. Only one
//! Challenger process owns the tap (a lock file); a second window started from
//! the Dock menu takes over when the first one quits.

use objc2::rc::Retained;
use objc2::{msg_send, msg_send_id};
use objc2_foundation::{NSString, NSURL};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type CFTypeRef = *const c_void;
type CGEventRef = *mut c_void;
type TapCallback = unsafe extern "C" fn(*mut c_void, u32, CGEventRef, *mut c_void) -> CGEventRef;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, callback: TapCallback, info: *mut c_void) -> *mut c_void;
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventGetFlags(event: CGEventRef) -> u64;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> u8;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(element: CFTypeRef, x: f32, y: f32, out: *mut CFTypeRef) -> i32;
    fn AXUIElementCopyAttributeValue(element: CFTypeRef, attribute: CFTypeRef, out: *mut CFTypeRef) -> i32;
    static kAXTrustedCheckOptionPrompt: CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(alloc: CFTypeRef, port: *mut c_void, order: isize) -> *mut c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: CFTypeRef);
    fn CFRunLoopRun();
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFURLGetTypeID() -> usize;
    fn CFDictionaryCreate(
        alloc: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFTypeRef;
    static kCFRunLoopCommonModes: CFTypeRef;
    static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
}

const SESSION_EVENT_TAP: u32 = 1;
const HEAD_INSERT: u32 = 0;
const TAP_DEFAULT: u32 = 0; // active: may swallow events
const LEFT_MOUSE_DOWN: u32 = 1;
const LEFT_MOUSE_UP: u32 = 2;
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
const FIELD_CLICK_STATE: u32 = 1;
const FLAG_OPTION: u64 = 0x0008_0000;

/// The user wants the desktop double-click (setting on).
static WANTED: AtomicBool = AtomicBool::new(false);
/// The tap thread runs in this process.
static STARTED: AtomicBool = AtomicBool::new(false);
static TAP: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static SYSTEM_WIDE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// The second mouse-down was swallowed: swallow its mouse-up as well.
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);
static LAST_TRY: Mutex<Option<Instant>> = Mutex::new(None);
static LOCK: OnceLock<std::fs::File> = OnceLock::new();

/// Owned CoreFoundation object (released on drop).
struct Cf(CFTypeRef);

impl Drop for Cf {
    fn drop(&mut self) {
        // SAFETY: we own one reference (from a Copy/Create call).
        unsafe { CFRelease(self.0) }
    }
}

/// Challenger may use Accessibility ("Bedienungshilfen").
pub fn is_trusted() -> bool {
    // SAFETY: no arguments.
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Asks macOS to show its Accessibility prompt; this also puts Challenger
/// into the list under Datenschutz & Sicherheit → Bedienungshilfen.
pub fn request_permission() {
    // SAFETY: a one-entry CF dictionary with static CF constants.
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const c_void,
        );
        if !dict.is_null() {
            AXIsProcessTrustedWithOptions(dict);
            CFRelease(dict);
        }
    }
}

/// Call often (every frame is fine): switches the tap on or off and starts it
/// once it is wanted, Accessibility is granted and no other Challenger process
/// holds it. `lock_file` gives the lock file's path (in the settings folder).
pub fn sync(want: bool, lock_file: impl FnOnce() -> PathBuf) {
    let was = WANTED.swap(want, Ordering::Relaxed);
    let tap = TAP.load(Ordering::Relaxed);
    if was != want && !tap.is_null() {
        // SAFETY: the tap port lives for the whole run.
        unsafe { CGEventTapEnable(tap, want) };
    }
    if !want || STARTED.load(Ordering::Relaxed) {
        return;
    }
    // Retry at most every two seconds (permission granted later, other process quit).
    {
        let mut last = LAST_TRY.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        *last = Some(Instant::now());
    }
    if !is_trusted() || !take_lock(&lock_file()) {
        return;
    }
    STARTED.store(true, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name("desktop-tap".into()).spawn(run_tap);
    if spawned.is_err() {
        STARTED.store(false, Ordering::Relaxed);
    }
}

/// One tap per user: an exclusive lock on a file, held until the process ends.
fn take_lock(path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    if LOCK.get().is_some() {
        return true;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path) else { return false };
    // SAFETY: valid file descriptor.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return false;
    }
    let _ = LOCK.set(file);
    true
}

fn run_tap() {
    // SAFETY: CoreGraphics / CoreFoundation calls on this thread's own run loop.
    unsafe {
        let sys = AXUIElementCreateSystemWide();
        // Every double-click asks the program under the pointer once. Finder
        // answers within a millisecond; a busy program must not stall the
        // mouse – after 0.1 s the click simply goes on as usual.
        AXUIElementSetMessagingTimeout(sys, 0.1);
        SYSTEM_WIDE.store(sys as *mut c_void, Ordering::Relaxed);
        let mask = (1u64 << LEFT_MOUSE_DOWN) | (1u64 << LEFT_MOUSE_UP);
        let tap = CGEventTapCreate(SESSION_EVENT_TAP, HEAD_INSERT, TAP_DEFAULT, mask, on_event, std::ptr::null_mut());
        if tap.is_null() {
            // No permission after all: try again later.
            STARTED.store(false, Ordering::Relaxed);
            return;
        }
        let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, WANTED.load(Ordering::Relaxed));
        TAP.store(tap, Ordering::Relaxed);
        CFRunLoopRun();
    }
}

unsafe extern "C" fn on_event(_proxy: *mut c_void, kind: u32, event: CGEventRef, _info: *mut c_void) -> CGEventRef {
    match kind {
        TAP_DISABLED_BY_TIMEOUT | TAP_DISABLED_BY_USER_INPUT => {
            let tap = TAP.load(Ordering::Relaxed);
            if !tap.is_null() && WANTED.load(Ordering::Relaxed) {
                CGEventTapEnable(tap, true);
            }
            event
        }
        LEFT_MOUSE_UP => {
            if SWALLOW_UP.swap(false, Ordering::Relaxed) {
                std::ptr::null_mut()
            } else {
                event
            }
        }
        LEFT_MOUSE_DOWN => {
            SWALLOW_UP.store(false, Ordering::Relaxed);
            if !WANTED.load(Ordering::Relaxed)
                || CGEventGetIntegerValueField(event, FIELD_CLICK_STATE) != 2
                || CGEventGetFlags(event) & FLAG_OPTION != 0
            {
                return event;
            }
            let p = CGEventGetLocation(event);
            match desktop_folder_at(p) {
                Some(dir) => {
                    SWALLOW_UP.store(true, Ordering::Relaxed);
                    open_in_challenger(dir);
                    std::ptr::null_mut()
                }
                None => event,
            }
        }
        _ => event,
    }
}

unsafe fn copy_attr(element: CFTypeRef, name: &str) -> Option<Cf> {
    let key = NSString::from_str(name);
    let mut value: CFTypeRef = std::ptr::null();
    let err = AXUIElementCopyAttributeValue(element, Retained::as_ptr(&key) as CFTypeRef, &mut value);
    (err == 0 && !value.is_null()).then(|| Cf(value))
}

unsafe fn string_attr(element: CFTypeRef, name: &str) -> Option<String> {
    let v = copy_attr(element, name)?;
    if CFGetTypeID(v.0) != CFStringGetTypeID() {
        return None;
    }
    // SAFETY: CFString is toll-free bridged with NSString.
    Some((*(v.0 as *const NSString)).to_string())
}

/// The folder whose desktop icon is at `p` (global screen coordinates), or
/// None: no desktop icon there, or not a folder (files, apps and other
/// packages keep opening the way Finder does it).
unsafe fn desktop_folder_at(p: CGPoint) -> Option<PathBuf> {
    let sys = SYSTEM_WIDE.load(Ordering::Relaxed) as CFTypeRef;
    let mut hit: CFTypeRef = std::ptr::null();
    if AXUIElementCopyElementAtPosition(sys, p.x as f32, p.y as f32, &mut hit) != 0 || hit.is_null() {
        return None;
    }
    // The icon itself, or a part of it (e.g. its name).
    let mut el = Cf(hit);
    for _ in 0..3 {
        if string_attr(el.0, "AXRole").as_deref() == Some("AXImage") {
            break;
        }
        el = copy_attr(el.0, "AXParent")?;
    }
    if string_attr(el.0, "AXRole").as_deref() != Some("AXImage") {
        return None;
    }
    let parent = copy_attr(el.0, "AXParent")?;
    if string_attr(parent.0, "AXSubrole").as_deref() != Some("AXDesktop") {
        return None;
    }
    let url = copy_attr(el.0, "AXURL")?;
    if CFGetTypeID(url.0) != CFURLGetTypeID() {
        return None;
    }
    // Finder gives a file reference URL (file:///.file/id=…): turn it into a path.
    // SAFETY: CFURL is toll-free bridged with NSURL.
    let url: &NSURL = &*(url.0 as *const NSURL);
    let file: Option<Retained<NSURL>> = msg_send_id![url, filePathURL];
    let mut path = PathBuf::from(file?.path()?.to_string());
    if crate::fsops::is_alias_file(&path) {
        path = crate::mac::resolve_alias(&path)?;
    }
    if !std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false) || is_package(&path) {
        return None;
    }
    Some(path)
}

/// Apps, documents saved as folders (.rtfd, .pages …) and other bundles.
fn is_package(path: &Path) -> bool {
    use objc2_app_kit::NSWorkspace;
    // SAFETY: NSWorkspace is thread-safe for this query.
    unsafe {
        let ws = NSWorkspace::sharedWorkspace();
        let p = NSString::from_str(&path.to_string_lossy());
        let pkg: bool = msg_send![&ws, isFilePackageAtPath: &*p];
        pkg
    }
}

fn open_in_challenger(dir: PathBuf) {
    std::thread::spawn(move || {
        // Inside Challenger.app: let Launch Services hand the folder over. That
        // also brings Challenger to the front – a program in the background may
        // not activate itself while the user works in Finder.
        let bundle = std::env::current_exe()
            .ok()
            .and_then(|e| e.ancestors().find(|p| p.extension().is_some_and(|x| x == "app")).map(Path::to_path_buf));
        if let Some(app) = bundle {
            let ok = std::process::Command::new("/usr/bin/open").arg("-a").arg(&app).arg(&dir).status().map(|s| s.success()).unwrap_or(false);
            if ok {
                return;
            }
        }
        crate::mac::push_opened(dir);
    });
}
