//! Which file a text in the terminal names: the name or path under the mouse, looked up in the
//! folder it was printed in, so that it can be dragged out of the terminal like a file of the list.
//! The looking up is done on a thread (a server can take long to answer).

use super::term::{Named, Spot, Term};
use crate::mac::{disk_path, nfc};
use eframe::egui;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

/// What is in the folders asked about last: name as shown, path.
type Listings = Vec<(PathBuf, Instant, Arc<Vec<(String, PathBuf)>>)>;

#[derive(Default)]
pub struct Finder {
    asked: Option<Spot>,
    answer: Option<mpsc::Receiver<Option<Named>>>,
    listings: Arc<Mutex<Listings>>,
}

impl Finder {
    /// Once per frame, after the terminal was drawn: asks about what the mouse is over now, one
    /// question at a time, and tells the terminal the answer.
    pub fn update(&mut self, term: &mut Term, wake: impl FnOnce() + Send + 'static) {
        match self.answer.as_ref().map(|a| a.try_recv()) {
            Some(Err(mpsc::TryRecvError::Empty)) => return,
            Some(Ok(named)) => (term.named, self.answer) = (named, None),
            _ => self.answer = None,
        }
        let Some(spot) = term.spot.clone().filter(|s| self.asked.as_ref() != Some(s)) else { return };
        self.asked = Some(spot.clone());
        if term.named.as_ref().is_some_and(|n| n.is_at(&spot)) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let listings = self.listings.clone();
        let started = std::thread::Builder::new().name("terminal files".into()).spawn(move || {
            let _ = tx.send(find(&spot, |folder| listing(&listings, folder)));
            wake();
        });
        self.answer = started.is_ok().then_some(rx);
    }
}

/// The files in `folder`, for a moment without asking the drive again.
fn listing(known: &Mutex<Listings>, folder: &Path) -> Arc<Vec<(String, PathBuf)>> {
    let mut known = known.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|k| k.1.elapsed() < Duration::from_secs(2));
    if let Some(k) = known.iter().find(|k| k.0 == folder) {
        return k.2.clone();
    }
    let items = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = Arc::new(items.map(|e| (nfc(&e.file_name().to_string_lossy()), e.path())).collect::<Vec<_>>());
    known.push((folder.to_path_buf(), Instant::now(), files.clone()));
    files
}

/// `word` as typed or printed (with "~", quotes or "\ "), seen from `folder`.
fn resolve(folder: &Path, word: &str) -> Option<PathBuf> {
    let word = word.trim_matches(['"', '\'']);
    let mut plain = String::new();
    let mut letters = word.chars();
    while let Some(c) = letters.next() {
        plain.push(if c == '\\' { letters.next()? } else { c });
    }
    if plain.is_empty() {
        return None;
    }
    match plain.strip_prefix('~') {
        Some("") => dirs::home_dir(),
        Some(rest) if rest.starts_with('/') => Some(dirs::home_dir()?.join(rest.trim_start_matches('/'))),
        _ => Some(folder.join(plain)),
    }
}

/// The longest name or path the spot is in that there is.
fn find(spot: &Spot, listing: impl Fn(&Path) -> Arc<Vec<(String, PathBuf)>>) -> Option<Named> {
    // The line as one text, and which cell each byte of it is in.
    let (mut text, mut cells, mut at) = (String::new(), vec![], None);
    for (n, cell) in spot.line.iter().enumerate() {
        if n <= spot.col && !cell.is_empty() {
            at = Some(text.len());
        }
        text += &nfc(cell);
        cells.resize(text.len(), n);
    }
    let at = at.filter(|_| spot.col < spot.line.len())?;

    // Where the names may be: "ls a b" prints "a:" above the first ones, "ls a" only them.
    let mut folders: Vec<PathBuf> = vec![];
    let named = spot.heading.iter().map(String::as_str).chain(spot.command.split_whitespace().skip(1).filter(|w| !w.starts_with('-')));
    for f in named.filter_map(|w| resolve(&spot.folder, w)?.canonicalize().ok()).filter(|f| f.is_dir()).chain([spot.folder.clone()]) {
        if !folders.contains(&f) {
            folders.push(f);
        }
    }

    let mut best: Option<(Range<usize>, PathBuf)> = None;
    let mut better = |range: Range<usize>, path: &mut dyn FnMut() -> Option<PathBuf>| {
        if range.contains(&at) && best.as_ref().is_none_or(|b| range.len() > b.0.len()) {
            if let Some(p) = path() {
                best = Some((range, p));
            }
        }
    };
    let ends = |c: Option<char>, more: &str| c.is_none_or(|c| c.is_whitespace() || more.contains(c));
    for folder in &folders {
        for (name, path) in listing(folder).iter().filter(|f| !f.0.is_empty()) {
            for (from, _) in text.match_indices(name.as_str()) {
                let to = from + name.len();
                if ends(text[..from].chars().next_back(), "'\"([{<=:,|") && ends(text[to..].chars().next(), "'\")]}>:,;/|*@=%") {
                    better(from..to, &mut || Some(path.clone()));
                }
            }
        }
    }
    for range in words(&text, at) {
        for folder in &folders {
            better(range.clone(), &mut || {
                let word = &text[range.clone()];
                if word.chars().all(|c| matches!(c, '/' | '.' | '~')) {
                    return None;
                }
                let path = resolve(folder, word)?;
                // (The item itself, also when it is a link.)
                let path = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
                path.symlink_metadata().ok()?;
                Some(disk_path(&path))
            });
        }
    }
    let (range, path) = best?;
    Some(Named { spot: spot.clone(), cols: cells[range.start]..cells[range.end - 1] + 1, path })
}

/// What may be a path around `at`: between quotes, up to the next space, without what stands around
/// it ("src/a.rs:12:3", "(a.txt),").
fn words(text: &str, at: usize) -> Vec<Range<usize>> {
    let mut out = vec![];
    for quote in ['\'', '"'] {
        if let (Some(a), Some(b)) = (text[..at].rfind(quote), text[at..].find(quote)) {
            // An odd number of them before: it is within.
            if text[..at].matches(quote).count() % 2 == 1 {
                out.push(a + 1..at + b);
            }
        }
    }
    let space = |i: usize, c: char| c.is_whitespace() && !text[..i].ends_with('\\');
    if text[at..].chars().next().is_none_or(|c| space(at, c)) {
        return out;
    }
    let from = text[..at].char_indices().rev().find(|(i, c)| space(*i, *c)).map_or(0, |(i, c)| i + c.len_utf8());
    let to = text[at..].char_indices().find(|(i, c)| space(at + i, *c)).map_or(text.len(), |(i, _)| at + i);
    let word = &text[from..to];
    let start = from + (word.len() - word.trim_start_matches(['"', '\'', '(', '[', '{', '<']).len());
    let end = from + word.trim_end_matches(['"', '\'', ')', ']', '}', '>', ',', ';', ':', '.']).len();
    out.push(from..to);
    if start < end {
        out.push(start..end);
        // "file:12" and "name=file".
        let parts = |c: char| c == ':' || c == '=';
        let a = text[start..at.clamp(start, end)].rfind(parts).map_or(start, |i| start + i + 1);
        let b = text[at.clamp(start, end)..end].find(parts).map_or(end, |i| at.clamp(start, end) + i);
        out.push(a..b);
        out.push(start..b);
    }
    out.retain(|r| r.start < r.end);
    out
}

impl super::ChallengerApp {
    /// The file whose name was pressed in the terminal can be dragged like one of the list.
    pub(super) fn terminal_drag(&mut self, pulled: Option<(PathBuf, egui::Rect)>) {
        let Some((path, rect)) = pulled.filter(|_| self.side_press.is_none()) else { return };
        // It may be gone since it was printed.
        if path.symlink_metadata().is_ok() {
            let stays = crate::fsops::stays(&path);
            self.side_press = Some((path, stays));
            self.press_icon = Some(rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(folder: &Path, command: &str, line: &str, on: &str) -> Spot {
        let col = line[..line.find(on).unwrap()].chars().count();
        Spot { line: line.chars().map(String::from).collect(), col, folder: folder.into(), command: command.into(), heading: None }
    }

    /// Names with spaces, paths, what stands around them, other folders; and what is no file.
    #[test]
    fn names_in_a_line() {
        let d = std::env::temp_dir().join(format!("challenger-named-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Unter Ordner/tief")).unwrap();
        // "ü" of two characters, as other programs store it.
        for f in ["a.txt", "Brief 1.txt", "1.txt", "Mu\u{308}ll.txt", "Unter Ordner/b.rs", "Unter Ordner/a.txt"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let d = d.canonicalize().unwrap();
        let known = Mutex::new(vec![]);
        let look = |s: &Spot| find(s, |f| listing(&known, f)).map(|n| (n.cols.len(), n.path.strip_prefix(&d).map(|p| nfc(&p.to_string_lossy())).unwrap_or_default()));
        let hit = |command: &str, line: &str, on: &str| look(&spot(&d, command, line, on));
        let is = |cols: usize, path: &str| Some((cols, path.to_string()));

        let long = "-rw-r--r--  1 alex  staff  2 Dec 22 22:13 Brief 1.txt";
        assert_eq!(hit("> ll", long, "Brief"), is(11, "Brief 1.txt"));
        assert_eq!(hit("> ll", long, "1.txt"), is(11, "Brief 1.txt"), "the whole name");
        assert_eq!(hit("> ll", long, "staff"), None);
        assert_eq!(hit("> ls", "a.txt   Müll.txt  Unter Ordner/", "üll"), is(8, "Müll.txt"));
        assert_eq!(hit("> ls", "a.txt   Müll.txt  Unter Ordner/", "Ordner"), is(12, "Unter Ordner"));
        assert_eq!(hit("> ls", "xa.txt", "a.txt"), None, "a part of a word");
        assert_eq!(hit("> grep", "error in 'Unter Ordner/b.rs':3", "b.rs"), is(17, "Unter Ordner/b.rs"));
        assert_eq!(hit("> grep", "Unter\\ Ordner/b.rs:12:4: x", "b.rs"), is(18, "Unter Ordner/b.rs"));
        assert_eq!(hit("> x", &format!("({}/a.txt),", d.display()), "a.txt").map(|h| h.1), Some("a.txt".into()));
        assert_eq!(hit("> ls -a", ".   ..", ".."), None, "not the folder above");
        // Listed from another folder: by the argument, by the heading.
        assert_eq!(hit("> ls 'Unter", "b.rs", "b.rs"), None);
        assert_eq!(hit("> ls Unter\\ Ordner", "b.rs", "b.rs"), None, "(words with spaces are not put together)");
        let mut s = spot(&d, "> ls . x", "a.txt  b.rs", "a.txt");
        s.heading = Some("Unter Ordner".into());
        assert_eq!(look(&s), is(5, "Unter Ordner/a.txt"));
        assert_eq!(look(&spot(&d.join("Unter Ordner"), "> ls ..", "Brief 1.txt", "1")), is(11, "Brief 1.txt"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
