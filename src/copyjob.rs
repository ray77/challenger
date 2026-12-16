//! Copying, moving (paste, drop) and deleting for good on the Mac in the
//! background, with progress and cancel. The window stays responsive; the UI shows the job
//! (`ChallengerApp::copy_dialogs`) and reloads when it is done.

use crate::fsops::{self, CopyWatch};
use crate::i18n::{t, tf};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobKind {
    Copy,
    Move,
    /// Not to the trash: gone for good.
    Delete,
}

#[derive(Clone, Default)]
pub struct Progress {
    /// Still finding out what to copy (files and bytes).
    pub counting: bool,
    pub total_bytes: u64,
    pub files_total: u64,
    /// The file being copied.
    pub current: String,
    pub finished: Option<Outcome>,
}

#[derive(Clone, Default)]
pub struct Outcome {
    /// The copied / moved items in the target folder.
    pub new: HashSet<PathBuf>,
    /// What was copied / moved (original, new item), for undo. Also after a
    /// cancel: these are complete.
    pub done: Vec<(PathBuf, PathBuf)>,
    /// `start_back` cancelled: not back yet (original place, item now).
    pub left: Vec<(PathBuf, PathBuf)>,
    pub errors: Vec<String>,
    /// Items Challenger may not delete (`admin_ui` offers the administrator).
    pub denied: Vec<PathBuf>,
    pub cancelled: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<Progress>,
    done_bytes: AtomicU64,
    files_done: AtomicU64,
    cancel: AtomicBool,
    /// Tests: stop after this many files.
    #[cfg(test)]
    stop_after: u64,
}

impl CopyWatch for Shared {
    fn file(&self, path: &Path) {
        if let Ok(mut s) = self.state.lock() {
            s.current = name_of(path);
        }
        // Test aid: CHALLENGER_SLOW_COPY=ms waits before every file.
        static WAIT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        if let Some(ms) = WAIT.get_or_init(|| std::env::var("CHALLENGER_SLOW_COPY").ok()?.parse().ok()) {
            std::thread::sleep(std::time::Duration::from_millis(*ms));
        }
    }
    fn bytes(&self, n: u64) {
        self.done_bytes.fetch_add(n, Ordering::Relaxed);
    }
    fn file_done(&self) {
        let _n = self.files_done.fetch_add(1, Ordering::Relaxed) + 1;
        #[cfg(test)]
        if self.stop_after > 0 && _n >= self.stop_after {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub struct Job {
    shared: Arc<Shared>,
    /// The target folder (deleting: the folder of the first item).
    pub dir: PathBuf,
    pub kind: JobKind,
    /// This is an undo (`start_back`): nothing new to undo.
    pub back: bool,
    /// For the window: the folder all items come from, and their number.
    pub from: Option<PathBuf>,
    pub count: usize,
    pub started: Instant,
}

/// What the window shows.
pub struct Snapshot {
    pub p: Progress,
    pub done_bytes: u64,
    pub files_done: u64,
}

impl Job {
    fn new(from: Option<PathBuf>, count: usize, dir: PathBuf, kind: JobKind, back: bool) -> Job {
        let shared = Arc::new(Shared::default());
        shared.state.lock().unwrap().counting = true;
        Job { shared, dir, kind, back, from, count, started: Instant::now() }
    }
    /// Runs `f` on a thread of its own; its result ends the job.
    fn spawn(&self, f: impl FnOnce(&Shared) -> Outcome + Send + 'static) {
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let out = f(&shared);
            let mut s = shared.state.lock().unwrap();
            s.counting = false;
            s.finished = Some(out);
        });
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            p: self.shared.state.lock().map(|s| s.clone()).unwrap_or_default(),
            done_bytes: self.shared.done_bytes.load(Ordering::Relaxed),
            files_done: self.shared.files_done.load(Ordering::Relaxed),
        }
    }
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
    pub fn cancelling(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }
    pub fn finished(&self) -> bool {
        self.shared.state.lock().map(|s| s.finished.is_some()).unwrap_or(true)
    }
}

/// Copies or moves `srcs` into `dir`, or deletes them, on a thread of its own.
/// Taken names get a new one, like Finder; a move on the same volume is a
/// rename, to another volume a copy and then the original is deleted.
pub fn start(srcs: Vec<PathBuf>, dir: PathBuf, kind: JobKind) -> Job {
    let job = Job::new(fsops::common_folder(srcs.iter()), srcs.len(), dir.clone(), kind, false);
    job.spawn(move |sh| match kind {
        JobKind::Copy => run(&srcs, &dir, false, sh),
        JobKind::Move => run(&srcs, &dir, true, sh),
        JobKind::Delete => run_delete(&srcs, sh),
    });
    job
}

/// Undo of a move: every item goes back (original place, where it is now),
/// never over an item that is there again.
pub fn start_back(items: Vec<(PathBuf, PathBuf)>) -> Job {
    let dir = items.first().and_then(|(orig, _)| orig.parent()).unwrap_or(Path::new("/")).to_path_buf();
    let job = Job::new(fsops::common_folder(items.iter().map(|(_, now)| now)), items.len(), dir, JobKind::Move, true);
    job.spawn(move |sh| run_back(&items, sh));
    job
}

/// Moves items back (see `start_back`).
fn run_back(items: &[(PathBuf, PathBuf)], sh: &Shared) -> Outcome {
    let mut out = Outcome::default();
    let (mut bytes, mut files) = (0, 0);
    for (orig, now) in items {
        // Only what goes back to another volume is copied.
        if orig.parent().and_then(fsops::device) != fsops::device(now) {
            count(now, &mut bytes, &mut files, false, sh);
        }
    }
    if let Ok(mut s) = sh.state.lock() {
        s.counting = false;
        s.total_bytes = bytes;
        s.files_total = files;
    }
    for (i, (orig, now)) in items.iter().enumerate() {
        if sh.stopped() {
            out.left = items[i..].to_vec();
            break;
        }
        let name = name_of(orig);
        let gone = |p: &Path| std::fs::symlink_metadata(p).is_err();
        if gone(now) {
            out.errors.push(tf("„{}“ ist nicht mehr da, wohin es verschoben wurde.", &[&name]));
        } else if !gone(orig) {
            out.errors.push(tf("„{}“ gibt es am alten Ort wieder; es bleibt, wo es ist.", &[&name]));
        } else if orig.parent().is_none_or(gone) {
            out.errors.push(tf("Den alten Ordner von „{}“ gibt es nicht mehr; es bleibt, wo es ist.", &[&name]));
        } else {
            match fsops::move_with(now, orig, sh) {
                Ok(()) => {
                    out.new.insert(orig.clone());
                }
                Err(_) if sh.stopped() => {
                    out.left = items[i..].to_vec();
                    break;
                }
                Err(e) => out.errors.push(format!("{name}: {e}")),
            }
        }
    }
    out.cancelled = sh.stopped();
    out
}

fn name_of(p: &Path) -> String {
    crate::fsops::shown_name(p)
}

/// Deletes `paths` for good. Stopped: what is gone by then stays gone.
fn run_delete(paths: &[PathBuf], sh: &Shared) -> Outcome {
    let mut out = Outcome::default();
    let mut files = 0;
    for p in paths {
        count(p, &mut 0, &mut files, true, sh);
    }
    if let Ok(mut s) = sh.state.lock() {
        s.counting = false;
        s.files_total = files;
    }
    for p in paths {
        match fsops::remove_tree(p, sh) {
            Ok(()) => {}
            Err(_) if sh.stopped() => break,
            // Already gone (deleted twice while a job was running).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => out.denied.push(p.clone()),
            Err(e) => out.errors.push(format!("{}: {e}", name_of(p))),
        }
    }
    out.cancelled = sh.stopped();
    out
}

fn run(srcs: &[PathBuf], dir: &Path, cut: bool, sh: &Shared) -> Outcome {
    let mut out = Outcome::default();
    // Moves on the same volume are done at once; what is left is copied.
    let mut copies = vec![];
    for src in srcs {
        if sh.stopped() {
            break;
        }
        if !cut {
            copies.push(src.clone());
            continue;
        }
        if src.parent() == Some(dir) {
            out.new.insert(src.clone());
            continue;
        }
        let name = name_of(src);
        if dir.starts_with(src) {
            out.errors.push(format!("{name}: {}", t("Ein Ordner kann nicht in sich selbst verschoben werden.")));
            continue;
        }
        let dst = fsops::unique_new(dir, &name, "");
        match std::fs::rename(src, &dst) {
            Ok(()) => {
                out.done.push((src.clone(), dst.clone()));
                out.new.insert(dst);
            }
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => copies.push(src.clone()),
            Err(e) => out.errors.push(format!("{name}: {e}")),
        }
    }
    // Count what is to be copied (for the progress bar).
    let (mut bytes, mut files) = (0, 0);
    for src in &copies {
        count(src, &mut bytes, &mut files, false, sh);
    }
    if let Ok(mut s) = sh.state.lock() {
        s.counting = false;
        s.total_bytes = bytes;
        s.files_total = files;
    }
    for src in &copies {
        if sh.stopped() {
            break;
        }
        let name = name_of(src);
        let res = if cut {
            let dst = fsops::unique_new(dir, &name, "");
            fsops::move_with(src, &dst, sh).map(|_| dst)
        } else {
            let dst = fsops::unique_target(dir, &name);
            match fsops::copy_tree(src, &dst, sh) {
                Ok(()) => Ok(dst),
                Err(e) => {
                    // Half an item is no copy: gone again when stopped.
                    if sh.stopped() {
                        let _ = fsops::remove_permanently(&dst);
                    }
                    Err(e)
                }
            }
        };
        match res {
            Ok(d) => {
                out.done.push((src.clone(), d.clone()));
                out.new.insert(d);
            }
            Err(_) if sh.stopped() => {}
            Err(e) => out.errors.push(format!("{name}: {e}")),
        }
    }
    out.cancelled = sh.stopped();
    out
}

/// Bytes and files below `p` (links not followed; counted as files with `links`).
fn count(p: &Path, bytes: &mut u64, files: &mut u64, links: bool, sh: &Shared) {
    if sh.stopped() {
        return;
    }
    let Ok(m) = std::fs::symlink_metadata(p) else { return };
    if m.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                count(&e.path(), bytes, files, links, sh);
            }
        }
    } else if m.is_file() || links {
        *bytes += m.len();
        *files += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("challenger-copyjob-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait(job: &Job) -> Outcome {
        let t0 = Instant::now();
        loop {
            if let Some(o) = job.snapshot().p.finished {
                return o;
            }
            assert!(t0.elapsed().as_secs() < 30, "copy job hangs");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Copies a tree with a big file into a folder that already has the
    /// name: new name, same bytes, counters at the total.
    #[test]
    fn copy_counts_and_renames() {
        let d = temp("copy");
        let src = d.join("src/Ordner");
        fs::create_dir_all(src.join("sub")).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(src.join("big.bin"), &big).unwrap();
        fs::write(src.join("sub/a.txt"), b"hello").unwrap();
        std::os::unix::fs::symlink("big.bin", src.join("link")).unwrap();
        let dst = d.join("dst");
        fs::create_dir_all(dst.join("Ordner")).unwrap();
        let job = start(vec![src.clone()], dst.clone(), JobKind::Copy);
        let o = wait(&job);
        assert!(o.errors.is_empty(), "{:?}", o.errors);
        let copy = o.new.iter().next().unwrap().clone();
        assert_eq!(o.done, vec![(src.clone(), copy.clone())]);
        assert_ne!(copy, dst.join("Ordner"));
        assert_eq!(fs::read(copy.join("big.bin")).unwrap(), big);
        assert_eq!(fs::read(copy.join("sub/a.txt")).unwrap(), b"hello");
        assert!(fs::symlink_metadata(copy.join("link")).unwrap().file_type().is_symlink());
        let s = job.snapshot();
        assert_eq!((s.p.files_total, s.files_done), (2, 2));
        assert_eq!((s.p.total_bytes, s.done_bytes), (3_000_005, 3_000_005));
        fs::remove_dir_all(&d).unwrap();
    }

    /// A move on the same volume is a rename; into itself is refused.
    #[test]
    fn move_renames() {
        let d = temp("move");
        fs::create_dir_all(d.join("a/inner")).unwrap();
        fs::write(d.join("f.txt"), b"x").unwrap();
        let job = start(vec![d.join("f.txt"), d.join("a")], d.join("a/inner"), JobKind::Move);
        let o = wait(&job);
        assert_eq!(o.errors.len(), 1, "{:?}", o.errors);
        assert!(o.new.contains(&d.join("a/inner/f.txt")));
        assert!(!d.join("f.txt").exists());
        assert!(d.join("a/inner").is_dir());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A move and back again: the new names are known (a taken name got
    /// another one), nothing is overwritten, what is missing is said.
    #[test]
    fn move_and_back() {
        let d = temp("back");
        for p in ["a", "b", "a/Ordner"] {
            fs::create_dir_all(d.join(p)).unwrap();
        }
        fs::write(d.join("a/x.txt"), b"mine").unwrap();
        fs::write(d.join("a/y.txt"), b"y").unwrap();
        fs::write(d.join("a/z.txt"), b"z").unwrap();
        fs::write(d.join("a/Ordner/i.txt"), b"i").unwrap();
        fs::write(d.join("b/x.txt"), b"other").unwrap();
        let srcs = ["a/x.txt", "a/y.txt", "a/z.txt", "a/Ordner", "b/x.txt"].map(|p| d.join(p)).to_vec();
        let o = wait(&start(srcs, d.join("b"), JobKind::Move));
        assert!(o.errors.is_empty(), "{:?}", o.errors);
        // "b/x.txt" was there already: selected, but not moved.
        assert_eq!((o.new.len(), o.done.len()), (5, 4));
        assert_eq!(fs::read(&o.done[0].1).unwrap(), b"mine");
        assert_ne!(o.done[0].1, d.join("b/x.txt"));

        fs::write(d.join("a/y.txt"), b"new y").unwrap();
        fs::remove_file(d.join("b/z.txt")).unwrap();
        let job = start_back(o.done);
        assert!(job.back);
        let r = wait(&job);
        assert_eq!(r.errors.len(), 2, "{:?}", r.errors);
        assert_eq!(r.new, HashSet::from([d.join("a/x.txt"), d.join("a/Ordner")]));
        assert!(r.done.is_empty() && r.left.is_empty());
        assert_eq!(fs::read(d.join("a/x.txt")).unwrap(), b"mine");
        assert_eq!(fs::read(d.join("b/x.txt")).unwrap(), b"other");
        assert_eq!(fs::read(d.join("a/y.txt")).unwrap(), b"new y");
        assert_eq!(fs::read(d.join("b/y.txt")).unwrap(), b"y");
        assert_eq!(fs::read(d.join("a/Ordner/i.txt")).unwrap(), b"i");
        fs::remove_dir_all(&d).unwrap();
    }

    /// Cancelled before anything went back: all of it can be undone again.
    #[test]
    fn cancelled_back_keeps_the_rest() {
        let d = temp("back-cancel");
        fs::create_dir_all(d.join("b")).unwrap();
        fs::write(d.join("b/x.txt"), b"x").unwrap();
        let items = vec![(d.join("x.txt"), d.join("b/x.txt"))];
        let sh = Shared::default();
        sh.cancel.store(true, Ordering::Relaxed);
        let o = run_back(&items, &sh);
        assert!(o.cancelled && o.errors.is_empty());
        assert_eq!(o.left, items);
        assert!(d.join("b/x.txt").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// Deletes trees and files; a link goes, not what it points to; items in
    /// a locked folder come back as denied, one that is gone is no error.
    #[test]
    fn delete_for_good() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp("delete");
        fs::create_dir_all(d.join("keep")).unwrap();
        fs::write(d.join("keep/k.txt"), b"k").unwrap();
        fs::create_dir_all(d.join("gone/sub/empty")).unwrap();
        fs::write(d.join("gone/sub/a.txt"), b"a").unwrap();
        std::os::unix::fs::symlink(d.join("keep"), d.join("gone/link")).unwrap();
        fs::write(d.join("b.txt"), b"b").unwrap();
        fs::create_dir_all(d.join("locked")).unwrap();
        fs::write(d.join("locked/c.txt"), b"c").unwrap();
        fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
        let paths = vec![d.join("gone"), d.join("b.txt"), d.join("locked/c.txt"), d.join("missing")];
        let job = start(paths, d.clone(), JobKind::Delete);
        let o = wait(&job);
        fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(o.denied, vec![d.join("locked/c.txt")]);
        assert!(o.errors.is_empty(), "{:?}", o.errors);
        assert!(!d.join("gone").exists() && !d.join("b.txt").exists());
        assert!(d.join("keep/k.txt").exists() && d.join("locked/c.txt").exists());
        let s = job.snapshot();
        assert_eq!((s.files_done, s.p.files_total), (3, 4));
        fs::remove_dir_all(&d).unwrap();
    }

    /// Stopped while deleting: the rest is still there.
    #[test]
    fn cancel_keeps_the_rest() {
        let d = temp("cancel-delete");
        for i in 0..10 {
            fs::write(d.join(format!("{i}.txt")), b"x").unwrap();
        }
        let sh = Shared { stop_after: 3, ..Default::default() };
        let paths: Vec<_> = (0..10).map(|i| d.join(format!("{i}.txt"))).collect();
        let o = run_delete(&paths, &sh);
        assert!(o.cancelled && o.errors.is_empty() && o.denied.is_empty());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 7);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Stopped while copying (after 3 of 40 files): no half item is left.
    #[test]
    fn cancel_removes_partial_copy() {
        let d = temp("cancel");
        let src = d.join("Gross");
        fs::create_dir_all(&src).unwrap();
        for i in 0..40 {
            fs::write(src.join(format!("{i}.bin")), vec![7u8; 64 * 1024]).unwrap();
        }
        let dst = d.join("dst");
        fs::create_dir_all(&dst).unwrap();
        let sh = Shared { stop_after: 3, ..Default::default() };
        let o = run(&[src.clone()], &dst, false, &sh);
        assert!(o.cancelled);
        assert!(o.errors.is_empty(), "{:?}", o.errors);
        assert_eq!(sh.files_done.load(Ordering::Relaxed), 3);
        assert_eq!(fs::read_dir(&dst).unwrap().count(), 0, "partial copy left");
        assert_eq!(fs::read_dir(&src).unwrap().count(), 40);
        fs::remove_dir_all(&d).unwrap();
    }
}
