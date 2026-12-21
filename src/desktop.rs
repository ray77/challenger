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
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(element: CFTypeRef, x: f32, y: f32, out: *mut CFTypeRef) -> i32;
    fn AXUIElementCopyAttributeValue(element: CFTypeRef, attribute: CFTypeRef, out: *mut CFTypeRef) -> i32;
    fn AXUIElementGetPid(element: CFTypeRef, pid: *mut i32) -> i32;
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
    fn CFArrayGetTypeID() -> usize;
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, i: isize) -> CFTypeRef;
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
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
/// How long one question to the program under the pointer may take.
const WAIT: Duration = Duration::from_millis(250);
/// All questions about one double-click together (the mouse waits meanwhile).
const BUDGET: Duration = Duration::from_millis(500);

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
    if !is_trusted() {
        log(|| "no Accessibility permission".into());
        return;
    }
    if !take_lock(&lock_file()) {
        log(|| "another Challenger holds desktop.lock".into());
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
        // Every double-click asks the program under the pointer. Finder
        // usually answers within a millisecond, an old Mac in tens; a busy
        // program must not stall the mouse – after WAIT the click simply goes
        // on as usual (on the system-wide element this is the timeout for all).
        AXUIElementSetMessagingTimeout(sys, WAIT.as_secs_f32());
        SYSTEM_WIDE.store(sys as *mut c_void, Ordering::Relaxed);
        // The first question makes Finder build what it tells about the
        // desktop, which can take longer than WAIT: ask it now, not on the
        // first double-click.
        let icons = finder_app().map(|app| desktop_icons(app.0).len());
        log(|| format!("tap starts, {icons:?} desktop icons"));
        if logging() {
            eprintln!("{}", report());
        }
        let mask = (1u64 << LEFT_MOUSE_DOWN) | (1u64 << LEFT_MOUSE_UP);
        let tap = CGEventTapCreate(SESSION_EVENT_TAP, HEAD_INSERT, TAP_DEFAULT, mask, on_event, std::ptr::null_mut());
        if tap.is_null() {
            // No permission after all: try again later.
            log(|| "CGEventTapCreate failed".into());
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
            log(|| format!("tap switched off by macOS ({kind:#x}), on again"));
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
            let asked = Instant::now();
            let found = desktop_folder_at(p);
            log(|| format!("double-click at {:.0},{:.0}: {:?} after {} ms", p.x, p.y, found, asked.elapsed().as_millis()));
            match found {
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

/// A rectangle on the screen, from the top left of the main one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Place {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

unsafe fn children(element: CFTypeRef) -> Vec<Cf> {
    let Some(list) = copy_attr(element, "AXChildren") else { return vec![] };
    if CFGetTypeID(list.0) != CFArrayGetTypeID() {
        return vec![];
    }
    (0..CFArrayGetCount(list.0)).map(|i| Cf(CFRetain(CFArrayGetValueAtIndex(list.0, i)))).collect()
}

unsafe fn place_of(element: CFTypeRef) -> Option<Place> {
    const POINT: u32 = 1;
    const SIZE: u32 = 2;
    let (at, size) = (copy_attr(element, "AXPosition")?, copy_attr(element, "AXSize")?);
    let (mut p, mut s) = (CGPoint { x: 0.0, y: 0.0 }, CGPoint { x: 0.0, y: 0.0 });
    // CGSize is two doubles as well.
    let ok = AXValueGetValue(at.0, POINT, &mut p as *mut _ as *mut c_void) != 0 && AXValueGetValue(size.0, SIZE, &mut s as *mut _ as *mut c_void) != 0;
    ok.then_some(Place { x: p.x, y: p.y, w: s.x, h: s.y })
}

/// Finder's application element (`wait` = how long a question to it may take).
unsafe fn finder_app_waiting(wait: f32) -> Option<Cf> {
    use objc2_foundation::NSArray;
    let id = NSString::from_str("com.apple.finder");
    // SAFETY: AppKit's list of running programs may be read on any thread.
    let finder: Retained<NSArray<objc2::runtime::AnyObject>> = msg_send_id![objc2::class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*id];
    let pid: i32 = msg_send![finder.first()?, processIdentifier];
    let app = Cf(AXUIElementCreateApplication(pid));
    AXUIElementSetMessagingTimeout(app.0, wait);
    Some(app)
}

unsafe fn finder_app() -> Option<Cf> {
    finder_app_waiting(2.0)
}

/// The program with this process id is Finder.
fn is_finder(pid: i32) -> bool {
    // SAFETY: AppKit's list of running programs may be read on any thread.
    unsafe {
        let app: Option<Retained<objc2::runtime::AnyObject>> = msg_send_id![objc2::class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
        let Some(app) = app else { return false };
        let id: Option<Retained<NSString>> = msg_send_id![&app, bundleIdentifier];
        id.is_some_and(|id| id.to_string() == "com.apple.finder")
    }
}

unsafe fn role(element: CFTypeRef) -> String {
    string_attr(element, "AXRole").unwrap_or_default()
}

unsafe fn subrole(element: CFTypeRef) -> String {
    string_attr(element, "AXSubrole").unwrap_or_default()
}

/// Finder's desktop among its application element's children: the one with the
/// subrole AXDesktop, else its scroll area (windows and the menu bar are the others).
unsafe fn desktop_area(app: CFTypeRef) -> Option<Cf> {
    let mut scroll = None;
    for kid in children(app) {
        if subrole(kid.0) == "AXDesktop" {
            return Some(kid);
        }
        if scroll.is_none() && role(kid.0) == "AXScrollArea" {
            scroll = Some(kid);
        }
    }
    scroll
}

/// The icons on the desktop (AXImage): in the desktop area itself or in its group with
/// the subrole AXDesktop (macOS 14 and later; widgets are groups beside the icons),
/// else in any of its groups.
unsafe fn desktop_icons(app: CFTypeRef) -> Vec<Cf> {
    let Some(area) = desktop_area(app) else { return vec![] };
    let kids = children(area.0);
    let marked = kids.iter().any(|k| subrole(k.0) == "AXDesktop");
    let mut out = vec![];
    for kid in kids {
        match role(kid.0).as_str() {
            "AXImage" => out.push(kid),
            "AXGroup" | "AXList" if !marked || subrole(kid.0) == "AXDesktop" => {
                out.extend(children(kid.0).into_iter().filter(|e| role(e.0) == "AXImage"));
            }
            _ => {}
        }
    }
    out
}

/// The path an element of Finder stands for (its AXURL; Finder gives file reference
/// URLs, file:///.file/id=…, which are turned into paths).
unsafe fn file_path(element: CFTypeRef) -> Option<PathBuf> {
    let url = copy_attr(element, "AXURL")?;
    if CFGetTypeID(url.0) != CFURLGetTypeID() {
        return None;
    }
    // SAFETY: CFURL is toll-free bridged with NSURL.
    let url: &NSURL = &*(url.0 as *const NSURL);
    let file: Option<Retained<NSURL>> = msg_send_id![url, filePathURL];
    Some(PathBuf::from(file?.path()?.to_string()))
}

/// Where desktop icons are that take a drop themselves: folders, drives, apps, aliases, stacks.
/// None: not allowed to ask, or Finder did not answer. Takes about 50 ms; not for the UI thread.
pub fn container_icons() -> Option<Vec<Place>> {
    if !is_trusted() {
        return None;
    }
    // SAFETY: Accessibility may be asked on any thread.
    unsafe {
        let app = finder_app_waiting(0.5)?;
        let icons = desktop_icons(app.0);
        if icons.is_empty() {
            return None;
        }
        let mut out = vec![];
        for icon in icons {
            let path = file_path(icon.0);
            let plain_file = path.is_some_and(|p| !p.is_dir() && !crate::fsops::is_alias_file(&p));
            if !plain_file {
                out.push(place_of(icon.0)?);
            }
        }
        Some(out)
    }
}

/// The folder whose desktop icon is at `p` (global screen coordinates), or
/// None: no desktop icon there, or not a folder (files, apps and other
/// packages keep opening the way Finder does it).
///
/// What Finder tells about its desktop differs between macOS versions, so this
/// asks only what all of them have: an element of Finder with a URL (the icon,
/// or its name below it) that is not inside a Finder window.
unsafe fn desktop_folder_at(p: CGPoint) -> Option<PathBuf> {
    let start = Instant::now();
    let late = || {
        let over = start.elapsed() > BUDGET;
        if over {
            log(|| format!("Finder too slow ({} ms)", start.elapsed().as_millis()));
        }
        over
    };
    if SYSTEM_WIDE.load(Ordering::Relaxed).is_null() {
        SYSTEM_WIDE.store(AXUIElementCreateSystemWide() as *mut c_void, Ordering::Relaxed);
    }
    let sys = SYSTEM_WIDE.load(Ordering::Relaxed) as CFTypeRef;
    let mut hit: CFTypeRef = std::ptr::null();
    let err = AXUIElementCopyElementAtPosition(sys, p.x as f32, p.y as f32, &mut hit);
    if err != 0 || hit.is_null() {
        log(|| format!("nothing found there (AX error {err})"));
        return None;
    }
    let hit = Cf(hit);
    let mut pid = 0;
    if AXUIElementGetPid(hit.0, &mut pid) != 0 || !is_finder(pid) {
        return None;
    }
    if logging() {
        log(|| format!("hit {}", chain(hit.0)));
    }
    // The icon itself, or a part of it (e.g. its name).
    let mut el = hit;
    let mut path = None;
    for _ in 0..4 {
        if late() {
            return None;
        }
        path = file_path(el.0);
        if path.is_some() {
            break;
        }
        el = copy_attr(el.0, "AXParent")?;
    }
    let mut path = path?;
    // On the desktop, not in a Finder window.
    let mut up = copy_attr(el.0, "AXParent");
    let mut on_desktop = false;
    for _ in 0..12 {
        let Some(e) = up else { break };
        if late() {
            return None;
        }
        let r = role(e.0);
        if r == "AXWindow" {
            log(|| "in a Finder window".into());
            return None;
        }
        if r == "AXApplication" || subrole(e.0) == "AXDesktop" {
            on_desktop = true;
            break;
        }
        up = copy_attr(e.0, "AXParent");
    }
    if !on_desktop {
        log(|| "not on the desktop".into());
        return None;
    }
    if crate::fsops::is_alias_file(&path) {
        path = crate::mac::resolve_alias(&path)?;
    }
    if !std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false) || is_package(&path) {
        return None;
    }
    Some(path)
}

/// Debug log of the desktop double-click (`CHALLENGER_DESKTOP_LOG=1`, to stderr).
fn logging() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CHALLENGER_DESKTOP_LOG").is_some())
}

fn log(text: impl FnOnce() -> String) {
    if logging() {
        eprintln!("DESKTOP-TAP {}", text());
    }
}

/// One element for the log: role, subrole, title or description, path.
unsafe fn describe(element: CFTypeRef) -> String {
    let mut out = role(element);
    let sub = subrole(element);
    if !sub.is_empty() {
        out += &format!("/{sub}");
    }
    for attr in ["AXTitle", "AXDescription"] {
        if let Some(text) = string_attr(element, attr).filter(|t| !t.is_empty()) {
            out += &format!(" {attr}={text:?}");
        }
    }
    if let Some(path) = file_path(element) {
        out += &format!(" {}", path.display());
    }
    out
}

/// An element and its parents up to the application, for the log.
unsafe fn chain(element: CFTypeRef) -> String {
    let mut parts = vec![describe(element)];
    let mut up = copy_attr(element, "AXParent");
    while let Some(e) = up {
        if parts.len() > 12 {
            break;
        }
        parts.push(format!("{}{}", role(e.0), Some(subrole(e.0)).filter(|s| !s.is_empty()).map(|s| format!("/{s}")).unwrap_or_default()));
        up = copy_attr(e.0, "AXParent");
    }
    parts.join(" < ")
}

/// What Finder tells about the desktop, for the log: its top elements, the
/// icons, and what the double-click would find at the middle of each.
pub fn report() -> String {
    let mut out = String::new();
    // SAFETY: AppKit / Accessibility reads, allowed on any thread.
    unsafe {
        let info: Retained<objc2::runtime::AnyObject> = msg_send_id![objc2::class!(NSProcessInfo), processInfo];
        let version: Retained<NSString> = msg_send_id![&info, operatingSystemVersionString];
        out += &format!("macOS {version}, {}, Accessibility: {}\n", std::env::consts::ARCH, is_trusted());
        let Some(app) = finder_app() else { return out + "Finder is not running\n" };
        for kid in children(app.0) {
            out += &format!("  Finder > {}\n", describe(kid.0));
        }
        if let Some(area) = desktop_area(app.0) {
            for kid in children(area.0).iter().take(12) {
                out += &format!("  desktop > {}\n", describe(kid.0));
            }
        }
        let icons = desktop_icons(app.0);
        out += &format!("  {} icons\n", icons.len());
        for icon in icons.iter().take(8) {
            let Some(at) = place_of(icon.0) else { continue };
            let p = CGPoint { x: at.x + at.w / 2.0, y: at.y + at.h / 2.0 };
            let asked = Instant::now();
            let found = desktop_folder_at(p);
            out += &format!("  {} at {:.0},{:.0}: {:?} ({} ms)\n", chain(icon.0), p.x, p.y, found, asked.elapsed().as_millis());
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementPerformAction(element: CFTypeRef, action: CFTypeRef) -> i32;
    }

    /// A double-click on a folder in a Finder window stays Finder's. Opens a Finder window
    /// with a folder of its own for two seconds; needs Accessibility like `desktop_report`.
    #[test]
    #[ignore]
    fn finder_window_is_not_desktop() {
        let name = format!("challenger-ax-{}", std::process::id());
        let dir = std::env::temp_dir().join(&name);
        let inner = dir.join("Ordner");
        std::fs::create_dir_all(&inner).unwrap();
        std::process::Command::new("/usr/bin/open").arg(&dir).status().unwrap();
        std::thread::sleep(Duration::from_secs(2));
        // SAFETY: Accessibility reads, one press of the window's own close button.
        let (found, place) = unsafe {
            let app = finder_app().unwrap();
            let win = children(app.0)
                .into_iter()
                .find(|w| role(w.0) == "AXWindow" && string_attr(w.0, "AXTitle").as_deref() == Some(name.as_str()))
                .expect("Finder window");
            let mut todo = vec![(Cf(CFRetain(win.0)), 0)];
            let mut item = None;
            while let Some((e, depth)) = todo.pop() {
                if file_path(e.0).is_some_and(|p| p.ends_with("Ordner")) {
                    item = Some(e);
                    break;
                }
                if depth < 14 {
                    todo.extend(children(e.0).into_iter().map(|c| (c, depth + 1)));
                }
            }
            let item = item.expect("folder in the window");
            println!("{}", chain(item.0));
            let at = place_of(item.0).unwrap();
            let found = desktop_folder_at(CGPoint { x: at.x + at.w / 2.0, y: at.y + at.h / 2.0 });
            if let Some(close) = copy_attr(win.0, "AXCloseButton") {
                let press = NSString::from_str("AXPress");
                AXUIElementPerformAction(close.0, Retained::as_ptr(&press) as CFTypeRef);
            }
            (found, at)
        };
        let _ = std::fs::remove_dir_all(&dir);
        println!("{place:?}: {found:?}");
        assert_eq!(found, None);
    }

    /// What Finder tells about the desktop on this Mac and what a double-click would open.
    /// Needs Accessibility for the program that runs the test; reads only, clicks nothing.
    #[test]
    #[ignore]
    fn desktop_report() {
        println!("{}", super::report());
    }
}
