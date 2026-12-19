//! Items of an image drive (ADF, D64 …) as files on the Mac. Finder, other programs and other
//! windows of Challenger only take files: so for a drag out of an image, and when items are copied,
//! they are put into a folder of the cache first. Images are small and local, that takes a moment
//! at most; a drag starts as soon as it is done, if the mouse button is still held. Servers and
//! selections above `LIMIT` are only copied with "Kopieren" and "Einfügen" inside Challenger.

use super::*;
use crate::remote::{
    conn::State,
    transfer::{self, Kind as TransferKind, RemoteItem},
};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

const LIMIT: u64 = 256 << 20;

/// What was taken out stays this long, so it can be pasted elsewhere.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

pub(super) enum Why {
    Drag,
    /// The clipboard's change count when the items were copied.
    Copy(isize),
}

pub(super) struct TakeOut {
    job: transfer::Job,
    why: Why,
    from: Home,
    /// The items in the list.
    picked: Vec<PathBuf>,
}

/// Where files taken out come from.
pub(super) struct Home {
    pub conn: u32,
    pub dir: String,
    pub items: Vec<RemoteItem>,
    files: Vec<PathBuf>,
}

fn base() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("Challenger/out")
}

/// A file taken out of an image: it is copied, never moved, and never put into the trash.
pub(super) fn taken_out(path: &Path) -> bool {
    path.starts_with(base())
}

/// An empty folder for the next items. Removes old ones, but not what is on the clipboard.
fn new_folder() -> std::io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let base = base();
    let kept = crate::mac::pasteboard_files();
    let old = std::fs::read_dir(&base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| {
        let age = std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
        age.is_some_and(|a| a > KEEP) && !kept.iter().any(|k| k.starts_with(p))
    });
    old.for_each(|p| drop(std::fs::remove_dir_all(p)));
    let dir = base.join(format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
    // Left over from an earlier program with this number.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

impl ChallengerApp {
    /// The open folder is on an image drive: its items can be dragged out.
    pub(super) fn drags_out(&self) -> bool {
        let conn = self.remote_here().and_then(|(id, _)| self.conn(id));
        conn.is_some_and(|c| c.is_drive() && matches!(c.state, State::Ready { .. }))
    }

    /// Starts putting `picked` (items of the open image drive) into files; `take_outs` goes on.
    pub(super) fn take_out(&mut self, picked: Vec<PathBuf>, why: Why) {
        if picked.is_empty() || !self.drags_out() {
            return;
        }
        let Some((conn, dir)) = self.remote_here() else { return };
        let Some(source) = self.conn(conn).map(|c| c.source.clone()) else { return };
        let dest = match new_folder() {
            Ok(d) => d,
            Err(e) => {
                if matches!(why, Why::Drag) {
                    self.error = Some(tf("Element konnte nicht erstellt werden: {}", &[&e]));
                }
                return;
            }
        };
        let items = self.remote_items(&picked);
        let job = transfer::start(conn, source, TransferKind::Download { items: items.clone(), dest, cut: false, open_after: false, limit: Some(LIMIT) });
        self.taking_out.push(TakeOut { job, why, from: Home { conn, dir, items, files: vec![] }, picked });
    }

    /// The items are files now: starts the drag or puts them on the clipboard (every frame).
    pub(super) fn take_outs(&mut self, ctx: &egui::Context) {
        // The real button too: a drag that starts after it was let go would hang on the pointer.
        let held = ctx.input(|i| i.pointer.primary_down()) && (self.screenshot.is_some() || crate::mac::left_button_down());
        for t in std::mem::take(&mut self.taking_out) {
            let p = t.job.snapshot();
            if !p.finished {
                if matches!(t.why, Why::Drag) && !held {
                    crate::desktop_drop::note(|| "let go before the files were there".into());
                    t.job.cancel();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(10));
                    self.taking_out.push(t);
                }
                continue;
            }
            let files: Vec<PathBuf> = p.created.iter().map(PathBuf::from).collect();
            if self.screenshot.is_some() || std::env::var_os("CHALLENGER_DRAG_LOG").is_some() {
                eprintln!("OUT after {} ms: {files:?} {:?}", t.job.started.elapsed().as_millis(), p.error);
            }
            match t.why {
                Why::Drag => {
                    if let Some(e) = p.error {
                        self.error = Some(e);
                    } else if held && self.start_drag(&files, true) {
                        self.drag_origin = self.press_icon.map(|r| r.center());
                        self.drag_set = t.picked.into_iter().collect();
                        self.drag_paths = files.clone();
                        self.drag_home = Some(Home { files, ..t.from });
                    }
                }
                // Still the same on the clipboard: from now on these are files, also for Finder.
                // Too much for that: they stay items of the image, for this window.
                Why::Copy(n) => {
                    let ours = self.clip.as_ref().is_some_and(|c| !c.cut && c.paths == t.picked);
                    if p.error.is_none() && ours && crate::mac::pasteboard_change_count() == n {
                        self.clip_change = Some(crate::mac::pasteboard_write_files(&files));
                        self.clip = Some(Clip { paths: files, cut: false, remote: None });
                    }
                }
            }
        }
    }

    /// Where these dragged files come from, if from an image drive of this window.
    pub(super) fn home_of(&self, files: &[PathBuf]) -> Option<&Home> {
        self.drag_home.as_ref().filter(|h| files.first().is_some_and(|f| h.files.contains(f)))
    }

    /// The drive is closed.
    pub(super) fn stop_taking_out(&mut self, conn: u32) {
        self.taking_out.retain(|t| {
            if t.from.conn == conn {
                t.job.cancel();
            }
            t.from.conn != conn
        });
    }
}
