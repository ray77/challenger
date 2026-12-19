//! Dropping our own items on the desktop: Challenger copies or moves them itself.
//!
//! The desktop belongs to Finder: what is dragged there from a window would be copied by Finder,
//! with its progress window and outside Challenger's undo. So while items are dragged out of a
//! window, an invisible window lies right above the desktop icons and below all other windows and
//! takes the drop. Over a folder, a drive, an app or an alias on the desktop it lets the drag
//! through: what is dropped there is Finder's, as before. Where these icons are is asked from
//! Finder (Accessibility, the permission of the desktop double-click); without the permission, or
//! when Finder does not answer, the window stays away and Finder does everything.

use crate::desktop::Place;
use crate::mac::{DRAG_COPY, DRAG_GENERIC, DRAG_MOVE, DRAG_NONE};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, msg_send_id, sel};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSString};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The drag under way that may end on the desktop; 0 = none.
static RUN: AtomicU64 = AtomicU64::new(0);
/// The icons Finder keeps, for the drag they were asked for.
static KEPT: Mutex<Option<(u64, Vec<Place>)>> = Mutex::new(None);
static SAME_VOLUME: AtomicBool = AtomicBool::new(false);
/// What was dropped on the desktop: the operation, 0 = nothing.
static DROPPED: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Cover {
    /// One window per screen; kept until the next drag.
    windows: Vec<Retained<AnyObject>>,
    /// The drag goes through to Finder at the moment.
    through: bool,
}

thread_local! {
    static COVER: RefCell<Cover> = RefCell::default();
}

/// The desktop. Test aid: CHALLENGER_DESKTOP_DIR=folder takes what is dropped on the desktop
/// instead (and the drag is logged).
fn folder() -> Option<PathBuf> {
    test_folder().or_else(dirs::desktop_dir)
}

fn test_folder() -> Option<PathBuf> {
    std::env::var_os("CHALLENGER_DESKTOP_DIR").map(PathBuf::from)
}

/// Test aid: CHALLENGER_DRAG_LOG=1 prints what happens to real drags out of the window.
pub fn note(what: impl FnOnce() -> String) {
    if test_folder().is_some() || std::env::var_os("CHALLENGER_DRAG_LOG").is_some() {
        eprintln!("DESKTOP {}", what());
    }
}

/// Finder keeps items that are on the desktop already (it only moves their icons) and what
/// cannot go there (a folder the desktop is in).
fn ours(paths: &[PathBuf], desktop: &Path) -> bool {
    !paths.is_empty() && !paths.iter().any(|p| desktop.starts_with(p)) && !paths.iter().all(|p| p.parent() == Some(desktop))
}

/// Like everywhere: move on the same volume, copy to another one; ⌥ copies, ⌘ moves.
fn moves(same_volume: bool, option: bool, command: bool) -> bool {
    !option && (same_volume || command)
}

/// A drag of `paths` out of a window has started (`copies`: they are never moved).
pub fn begin(paths: &[PathBuf], copies: bool) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    RUN.store(0, Relaxed);
    DROPPED.store(0, Relaxed);
    COVER.with(|c| *c.borrow_mut() = Cover::default());
    let Some(dir) = folder() else { return };
    if !ours(paths, &dir) || !crate::desktop::is_trusted() {
        note(|| format!("left to Finder (permission: {})", crate::desktop::is_trusted()));
        return;
    }
    let device = std::fs::metadata(&dir).ok().map(|m| std::os::unix::fs::MetadataExt::dev(&m));
    SAME_VOLUME.store(!copies && paths.iter().take(20).all(|p| crate::fsops::device(p) == device), Relaxed);
    let run = LAST.fetch_add(1, Relaxed) + 1;
    RUN.store(run, Relaxed);
    std::thread::spawn(move || {
        let Some(kept) = crate::desktop::container_icons() else { return };
        note(|| format!("{} icons stay Finder's", kept.len()));
        let mut k = KEPT.lock().unwrap();
        if RUN.load(Relaxed) == run {
            *k = Some((run, kept));
        }
    });
}

/// The pointer moved while dragging (`at` from the bottom left of the main screen).
pub fn moved(at: NSPoint) {
    let run = RUN.load(Relaxed);
    if run == 0 {
        return;
    }
    let kept = KEPT.lock().unwrap();
    let Some((_, icons)) = kept.as_ref().filter(|(r, _)| *r == run) else { return };
    // ⌥⌘ makes an alias: Finder does that.
    let alias = crate::mac::modifier_keys() == (true, true);
    let y = main_screen_height() - at.y;
    let through = alias || icons.iter().any(|i| i.contains(at.x, y));
    drop(kept);
    COVER.with(|c| {
        let mut c = c.borrow_mut();
        if c.windows.is_empty() {
            c.windows = cover_screens();
            c.through = false;
            note(|| format!("{} screens covered", c.windows.len()));
        }
        if c.through != through {
            c.through = through;
            note(|| format!("{} at {:.0},{y:.0}", if through { "through to Finder" } else { "ours" }, at.x));
            for w in &c.windows {
                // SAFETY: our own window, on the main thread.
                let _: () = unsafe { msg_send![&**w, setIgnoresMouseEvents: through] };
            }
        }
    });
}

/// The drag is over.
pub fn end() {
    RUN.store(0, Relaxed);
    *KEPT.lock().unwrap() = None;
    COVER.with(|c| {
        for w in &c.borrow().windows {
            // SAFETY: our own window, on the main thread.
            let _: () = unsafe { msg_send![&**w, orderOut: std::ptr::null::<AnyObject>()] };
        }
    });
}

/// The items of the finished drag were dropped on the desktop: the folder, and true to move them.
pub fn take() -> Option<(PathBuf, bool)> {
    match DROPPED.swap(0, Relaxed) {
        0 => None,
        op => Some((folder()?, op == DRAG_MOVE)),
    }
}

/// Test aid CHALLENGER_SHOT_DESKTOP_DROP="x,y;/path/a|/path/b" (screenshot mode, only with
/// CHALLENGER_DESKTOP_DIR): the files are dragged over this point of the screen (from the top
/// left) from frame 40 and dropped at frame 160, everything but the mouse is real. Returns the
/// files once they were dropped; over an icon of Finder's nothing is.
pub fn rehearse(frame: u32) -> Option<Vec<PathBuf>> {
    test_folder()?;
    let spec = std::env::var("CHALLENGER_SHOT_DESKTOP_DROP").ok()?;
    let (at, files) = spec.split_once(';')?;
    let (x, y) = at.split_once(',')?;
    let files: Vec<PathBuf> = files.split('|').map(PathBuf::from).collect();
    match frame {
        40 => begin(&files, false),
        41..=159 => moved(NSPoint::new(x.parse().ok()?, main_screen_height() - y.parse::<f64>().ok()?)),
        160 => {
            let covered = COVER.with(|c| !c.borrow().windows.is_empty() && !c.borrow().through);
            if covered {
                // SAFETY: `perform` uses none of its arguments.
                unsafe { perform(std::ptr::null_mut(), sel!(performDragOperation:), std::ptr::null_mut()) };
            }
            end();
            return covered.then_some(files);
        }
        _ => {}
    }
    None
}

fn main_screen_height() -> f64 {
    // SAFETY: class getters on the main thread; the first screen is the one with the origin.
    unsafe {
        let screens: Retained<NSArray<AnyObject>> = msg_send_id![class!(NSScreen), screens];
        let Some(first) = screens.first() else { return 0.0 };
        let f: NSRect = msg_send![first, frame];
        f.size.height
    }
}

/// A window right above the desktop icons on each screen.
fn cover_screens() -> Vec<Retained<AnyObject>> {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowLevelForKey(key: i32) -> i32;
    }
    const DESKTOP_ICONS: i32 = 18;
    const BUFFERED: usize = 2;
    // All spaces, stays with the desktop, not for ⌘-`.
    const BEHAVIOR: usize = 1 | 1 << 4 | 1 << 6;
    // SAFETY: plain AppKit calls on the main thread.
    unsafe {
        let screens: Retained<NSArray<AnyObject>> = msg_send_id![class!(NSScreen), screens];
        let mut out = vec![];
        for s in screens.iter() {
            let frame: NSRect = msg_send![s, frame];
            let w: objc2::rc::Allocated<AnyObject> = msg_send_id![class!(NSWindow), alloc];
            let w: Option<Retained<AnyObject>> = msg_send_id![w, initWithContentRect: frame, styleMask: 0usize, backing: BUFFERED, defer: false];
            let Some(w) = w else { continue };
            let _: () = msg_send![&w, setReleasedWhenClosed: false];
            let _: () = msg_send![&w, setOpaque: false];
            let _: () = msg_send![&w, setHasShadow: false];
            // Not quite clear: macOS gives nothing to a window where it is fully transparent.
            let color: Retained<AnyObject> = msg_send_id![class!(NSColor), colorWithWhite: 0.5f64, alpha: 0.006f64];
            let _: () = msg_send![&w, setBackgroundColor: &*color];
            let _: () = msg_send![&w, setLevel: (CGWindowLevelForKey(DESKTOP_ICONS) + 1) as isize];
            let _: () = msg_send![&w, setCollectionBehavior: BEHAVIOR];
            let _: () = msg_send![&w, setExcludedFromWindowsMenu: true];
            let _: () = msg_send![&w, setIgnoresMouseEvents: false];
            let view: objc2::rc::Allocated<AnyObject> = msg_send_id![view_class(), alloc];
            let view: Retained<AnyObject> = msg_send_id![view, initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), frame.size)];
            let _: () = msg_send![&view, registerForDraggedTypes: &*NSArray::from_vec(vec![NSString::from_str("public.file-url")])];
            let _: () = msg_send![&w, setContentView: &*view];
            let _: () = msg_send![&w, orderFrontRegardless];
            out.push(w);
        }
        out
    }
}

/// An empty view that takes our drags.
fn view_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut b = ClassBuilder::new("ChallengerDesktopDrop", class!(NSView)).expect("class name is free");
        // SAFETY: the signatures are those of NSDraggingDestination.
        unsafe {
            b.add_method(sel!(draggingEntered:), dragging as unsafe extern "C" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize);
            b.add_method(sel!(draggingUpdated:), dragging as unsafe extern "C" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize);
            b.add_method(sel!(performDragOperation:), perform as unsafe extern "C" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool);
        }
        b.register()
    })
}

/// What a drop does now, as far as the drag allows it (with ⌘ held it only offers "generic").
fn operation(offered: usize) -> usize {
    if RUN.load(Relaxed) == 0 || crate::mac::drag_cancelled() {
        return DRAG_NONE;
    }
    let (option, command) = crate::mac::modifier_keys();
    let want = if moves(SAME_VOLUME.load(Relaxed), option, command) { DRAG_MOVE } else { DRAG_COPY };
    [want, DRAG_GENERIC].into_iter().find(|op| offered & op != 0).unwrap_or(DRAG_NONE)
}

unsafe extern "C" fn dragging(_this: *mut AnyObject, _cmd: Sel, info: *mut AnyObject) -> usize {
    let offered: usize = msg_send![info, draggingSourceOperationMask];
    // Also when only a key was pressed.
    let at: NSPoint = msg_send![class!(NSEvent), mouseLocation];
    moved(at);
    operation(offered)
}

unsafe extern "C" fn perform(_this: *mut AnyObject, _cmd: Sel, _info: *mut AnyObject) -> Bool {
    if RUN.load(Relaxed) == 0 || crate::mac::drag_cancelled() {
        return Bool::NO;
    }
    let (option, command) = crate::mac::modifier_keys();
    let op = if moves(SAME_VOLUME.load(Relaxed), option, command) { DRAG_MOVE } else { DRAG_COPY };
    note(|| format!("dropped, {}", if op == DRAG_MOVE { "move" } else { "copy" }));
    DROPPED.store(op, Relaxed);
    Bool::YES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_keeps_what_is_on_the_desktop_already() {
        let d = Path::new("/Users/x/Desktop");
        let p = |s: &str| PathBuf::from(s);
        assert!(ours(&[p("/Volumes/nas/a.mov")], d));
        assert!(ours(&[p("/Users/x/Desktop/sub/a"), p("/Users/x/Desktop/b")], d));
        assert!(!ours(&[p("/Users/x/Desktop/a"), p("/Users/x/Desktop/b")], d));
        assert!(!ours(&[p("/Users/x")], d));
        assert!(!ours(&[p("/Users/x/Desktop")], d));
        assert!(!ours(&[], d));
    }

    #[test]
    fn keys_choose_copy_or_move() {
        assert!(moves(true, false, false));
        assert!(!moves(false, false, false));
        assert!(!moves(true, true, false));
        assert!(moves(false, false, true));
    }

    /// The window is built and goes away again (needs the main thread's AppKit, so only the class here).
    #[test]
    fn the_view_takes_drags() {
        let c = view_class();
        assert!(c.responds_to(sel!(performDragOperation:)) && c.responds_to(sel!(draggingUpdated:)));
        assert_eq!(operation(usize::MAX), DRAG_NONE, "no drag of ours: refused");
    }
}
