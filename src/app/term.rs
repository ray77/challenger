//! A terminal of our own: a shell on a pseudo terminal, its screen (parsed by the crate `vt100`)
//! drawn with egui, keys and mouse. No frame and no texts around it: those belong to whoever shows
//! it (`term_ui.rs`, the lab's `terminals.rs`). Needs only egui, `vt100`, `libc` and `sys_locale`.
//!
//! What a program in it prints is only ever drawn: it cannot reach the clipboard (OSC 52 is
//! ignored) and gets no answers but where the cursor is and what kind of terminal this is.

use eframe::egui::{self, emath::GuiRounding, text::LayoutJob, vec2, Align2, Color32, CornerRadius, Event, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, TextFormat, Ui};
use std::{
    ffi::{CStr, OsStr},
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc, Arc, Mutex, MutexGuard,
    },
};

/// Lines kept above the screen.
const HISTORY: usize = 5000;

#[derive(Clone, Copy, PartialEq)]
pub struct Colors {
    pub back: Color32,
    pub text: Color32,
    pub cursor: Color32,
    /// The ">" before the commands.
    pub prompt: Color32,
}

impl Colors {
    /// Light grey on black, whatever Challenger looks like; `here`: the shell is in the open folder.
    pub fn black(here: bool) -> Colors {
        let text = Color32::from_gray(224);
        Colors { back: Color32::BLACK, text, cursor: text, prompt: if here { Color32::from_rgb(63, 200, 90) } else { text } }
    }
}

/// The 16 colours programs choose from, for a dark and a light background.
const DARK: [u32; 16] = [0x3B3B3B, 0xE0524D, 0x3FB950, 0xD6A72B, 0x4A90E2, 0xBC6BD9, 0x2FB5C0, 0xCFCFCF, 0x7A7A7A, 0xFF7B72, 0x56D364, 0xF0C84B, 0x79B8FF, 0xD79BF0, 0x5AD4DE, 0xFFFFFF];
const LIGHT: [u32; 16] = [0x000000, 0xC0271F, 0x1A7F37, 0x8A6100, 0x0B5CC4, 0x8839AB, 0x0B7285, 0x6A6A6A, 0x555555, 0xD73A31, 0x22863A, 0x9A6B00, 0x1F6FEB, 0xA04BC5, 0x0F8A9D, 0x3A3A3A];

impl Colors {
    fn dark(&self) -> bool {
        self.back.r() as u32 * 3 + self.back.g() as u32 * 6 + self.back.b() as u32 <= 1280
    }

    fn of(&self, c: vt100::Color, otherwise: Color32) -> Color32 {
        let hex = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        match c {
            vt100::Color::Default => otherwise,
            PROMPT_MARK => self.prompt,
            vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
            vt100::Color::Idx(i @ 0..=15) => hex(if self.dark() { DARK } else { LIGHT }[i as usize]),
            // A cube of 6 × 6 × 6, then 24 greys.
            vt100::Color::Idx(i @ 16..=231) => {
                let i = i - 16;
                let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
                Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
            }
            vt100::Color::Idx(i) => Color32::from_gray(8 + (i - 232) * 10),
        }
    }
}

/// What programs ask the terminal, answered into `out`.
#[derive(Default)]
struct Answers {
    out: Vec<u8>,
    /// How many lines were above the screen when it was cleared last: those do not come back into
    /// it when there is room (`Term::look`).
    floor: usize,
    /// The folders prompts were printed in.
    folders: Vec<PathBuf>,
}

impl Answers {
    /// The background that says which folder a prompt belongs to; it is never drawn.
    fn mark_folder(&mut self, folder: PathBuf) -> String {
        let n = self.folders.iter().rposition(|f| *f == folder).unwrap_or_else(|| {
            self.folders.push(folder);
            self.folders.len() - 1
        });
        // Past 65535 folders the last ones share a number that has none.
        let [high, low] = u16::try_from(n).unwrap_or(u16::MAX).to_be_bytes();
        format!("\x1b[48;2;1;{high};{low}m")
    }

    /// The folder of the prompt this cell belongs to.
    fn folder_at(&self, c: &vt100::Cell) -> Option<&PathBuf> {
        match (c.fgcolor(), c.bgcolor()) {
            (PROMPT_MARK, vt100::Color::Rgb(1, high, low)) => self.folders.get(u16::from_be_bytes([high, low]) as usize),
            _ => None,
        }
    }
}

impl vt100::Callbacks for Answers {
    fn unhandled_csi(&mut self, screen: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        let first = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (c, i1, first) {
            ('n', None, 5) => self.out.extend(b"\x1b[0n"),
            ('n', None, 6) => {
                let (row, col) = screen.cursor_position();
                self.out.extend(format!("\x1b[{};{}R", row + 1, col + 1).bytes());
            }
            // "What are you?": a VT100 with colours.
            ('c', None, 0) => self.out.extend(b"\x1b[?1;2c"),
            ('c', Some(b'>'), 0) => self.out.extend(b"\x1b[>0;0;0c"),
            _ => {}
        }
    }
}

type Parser = vt100::Parser<Answers>;

/// In front of the parser: what `vt100` leaves out though programs use it, since the Mac's
/// description of xterm has it. "The last character again, n times" (bars, lines) and the old set
/// of characters for frames, where "q" is a line.
#[derive(Default)]
struct Filter {
    state: State,
    /// The control sequence so far.
    seq: Vec<u8>,
    /// Which of the two sets is the one for frames, and which is in use.
    frames: [bool; 2],
    set: usize,
    /// The shell, to ask where it is.
    shell: Option<i32>,
}

#[derive(Default, PartialEq, Clone, Copy)]
enum State {
    #[default]
    Text,
    Escape,
    Charset(usize),
    Control,
    /// A title and the like, up to its end mark.
    Title,
    TitleEscape,
}

/// From "`" to "~".
const FRAMES: [char; 31] = ['◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼', '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·'];

impl Filter {
    fn feed(&mut self, p: &mut Parser, bytes: &[u8]) {
        let mut out = Vec::with_capacity(bytes.len() + 16);
        for &b in bytes {
            // These two call a sequence off.
            if matches!(b, 0x18 | 0x1A) {
                (self.state, _) = (State::Text, self.seq.clear());
                out.push(b);
                continue;
            }
            match self.state {
                State::Text => match b {
                    0x1B => (self.state, self.seq) = (State::Escape, vec![b]),
                    0x0E => self.set = 1,
                    0x0F => self.set = 0,
                    0x60..=0x7E if self.frames[self.set] => out.extend(FRAMES[(b - 0x60) as usize].encode_utf8(&mut [0; 4]).bytes()),
                    _ => out.push(b),
                },
                State::Escape => {
                    self.seq.push(b);
                    self.state = match b {
                        b'[' => State::Control,
                        b'(' => State::Charset(0),
                        b')' => State::Charset(1),
                        b']' | b'P' | b'X' | b'^' | b'_' => State::Title,
                        0x1B => {
                            self.seq.truncate(1);
                            State::Escape
                        }
                        0x20..=0x2F => State::Escape,
                        _ => State::Text,
                    };
                    if b == b'c' {
                        (self.frames, self.set) = ([false; 2], 0);
                    }
                    if matches!(self.state, State::Text | State::Title) {
                        out.append(&mut self.seq);
                    }
                }
                State::Charset(n) => {
                    self.frames[n] = b == b'0';
                    self.state = State::Text;
                }
                State::Control => {
                    self.seq.push(b);
                    if b == b'b' && self.seq[2..self.seq.len() - 1].iter().all(u8::is_ascii_digit) {
                        p.process(&std::mem::take(&mut out));
                        let times = std::str::from_utf8(&self.seq[2..self.seq.len() - 1]).ok().and_then(|n| n.parse().ok()).unwrap_or(1);
                        out.extend(again(p.screen(), times));
                        self.state = State::Text;
                    } else if b == b'J' {
                        out.append(&mut self.seq.clone());
                        p.process(&std::mem::take(&mut out));
                        // "clear": all of it, or all that follows the first place.
                        let all = matches!(&self.seq[2..self.seq.len() - 1], b"2" | b"3") || self.seq.len() < 5 && p.screen().cursor_position() == (0, 0);
                        if all && !p.screen().alternate_screen() {
                            p.callbacks_mut().floor = above(p);
                        }
                        self.state = State::Text;
                    } else if (0x40..=0x7E).contains(&b) || self.seq.len() > 200 {
                        let prompt = self.seq == MARK_BYTES;
                        out.append(&mut self.seq);
                        if let Some(folder) = self.shell.filter(|_| prompt).and_then(folder_of) {
                            out.extend(p.callbacks_mut().mark_folder(folder).bytes());
                        }
                        self.state = State::Text;
                    }
                }
                State::Title | State::TitleEscape => {
                    out.push(b);
                    self.state = match (b, self.state) {
                        (7, _) | (b'\\', State::TitleEscape) => State::Text,
                        (0x1B, _) => State::TitleEscape,
                        _ => State::Title,
                    };
                }
            }
        }
        p.process(&out);
    }
}

/// The character left of the cursor, `times` times.
fn again(screen: &vt100::Screen, times: usize) -> Vec<u8> {
    let (row, col) = screen.cursor_position();
    let before = |n: u16| col.checked_sub(n).and_then(|c| screen.cell(row, c));
    let cell = before(1).filter(|c| !c.is_wide_continuation()).or_else(|| before(2));
    let c = cell.map(|c| c.contents()).filter(|c| !c.is_empty()).unwrap_or(" ");
    let (rows, cols) = screen.size();
    c.repeat(times.min(rows as usize * cols as usize)).into_bytes()
}

/// Why the shell does not go to a folder.
#[derive(Clone, PartialEq, Debug)]
pub enum Refused {
    /// This program is running in it.
    Busy(String),
    /// The name has control characters: the shell would take them for keys.
    Name,
    Ended,
}

/// The lines kept above the screen.
fn above(p: &mut Parser) -> usize {
    p.screen_mut().set_scrollback(usize::MAX);
    let n = p.screen().scrollback();
    p.screen_mut().set_scrollback(0);
    n
}

struct Row {
    cells: Vec<vt100::Cell>,
    /// The next one goes on with it: the screen was not wide enough.
    wrapped: bool,
}

/// The rows of the screen and up to `more` of those above it, the oldest first; how many are above.
fn rows(p: &mut Parser, more: usize) -> (Vec<Row>, usize) {
    let s = p.screen_mut();
    s.set_scrollback(more);
    let above = s.scrollback();
    let height = s.size().0 as usize;
    let mut out = Vec::with_capacity(above + height);
    let mut back = above;
    loop {
        s.set_scrollback(back);
        let n = if back == 0 { height } else { height.min(back) };
        out.extend((0..n as u16).map(|r| Row { cells: (0..u16::MAX).map_while(|c| s.cell(r, c).cloned()).collect(), wrapped: s.row_wrapped(r) }));
        if back == 0 {
            return (out, above);
        }
        back -= n;
    }
}

/// A line as it was printed, however many rows of the screen it takes.
#[derive(Default)]
struct Line {
    cells: Vec<vt100::Cell>,
    /// Up to the last cell with something in it.
    len: usize,
    /// Which of the rows it was made of, and where in the line they begin.
    rows: Vec<(usize, usize)>,
}

fn empty(c: &vt100::Cell) -> bool {
    !c.has_contents() && !c.is_wide_continuation() && !c.inverse() && c.bgcolor() == vt100::Color::Default
}

impl Line {
    fn add(&mut self, n: usize, row: Row) {
        self.rows.push((n, self.cells.len()));
        self.cells.extend(row.cells);
        self.len = self.cells.iter().rposition(|c| !empty(c)).map_or(0, |i| i + 1);
    }

    /// Row and column behind its first `n` cells on a screen of this width; the column is `width`
    /// when the row is just full.
    fn behind(&self, n: usize, width: usize) -> (usize, usize) {
        let (mut row, mut col) = (0, 0);
        for c in self.cells[..n.min(self.len)].iter().filter(|c| !c.is_wide_continuation()) {
            let w = if c.is_wide() { 2 } else { 1 };
            if col + w > width {
                (row, col) = (row + 1, 0);
            }
            col += w;
        }
        (row, col)
    }

    fn cell_texts(&self) -> Vec<String> {
        self.cells[..self.len].iter().map(|c| if c.is_wide_continuation() { String::new() } else if c.has_contents() { c.contents().to_string() } else { " ".into() }).collect()
    }

    /// Text of some cells, without the empty ones at the end.
    fn text(&self, from: usize, to: usize) -> String {
        let cells = &self.cells[from.min(self.len)..to.min(self.len)];
        cells.iter().filter(|c| !c.is_wide_continuation()).map(|c| if c.has_contents() { c.contents() } else { " " }).collect()
    }
}

/// `join`: rows that go on in the next one become one line.
fn lines(rows: Vec<Row>, join: bool) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    let mut goes_on = false;
    let mut rows = rows.into_iter().enumerate().peekable();
    while let Some((n, mut row)) = rows.next() {
        // A wide character that did not fit into the last column left it empty (`vt100` does not
        // say that the row goes on then).
        let wide_next = rows.peek().is_some_and(|(_, r)| r.cells.first().is_some_and(|c| c.is_wide()));
        let gap = join && !row.wrapped && wide_next && matches!(&row.cells[..], [.., a, b] if !empty(a) && empty(b));
        if gap {
            row.cells.pop();
        }
        let next = join && row.wrapped || gap;
        if !goes_on {
            out.push(Line::default());
        }
        if let Some(l) = out.last_mut() {
            l.add(n, row);
        }
        goes_on = next;
    }
    out
}

/// The same content on a screen of another size: every line is printed again, so a narrower one
/// breaks it where a wider one did not, and nothing is lost. (`vt100` cuts off what does not fit.)
fn printed_again(p: &mut Parser, size: (u16, u16)) -> Parser {
    let (mut all, above_it) = rows(p, usize::MAX);
    let s = p.screen();
    let (row, col) = s.cursor_position();
    let height = s.size().0 as usize;
    let cursor = above_it + row as usize;
    let last = all.iter().rposition(|r| r.cells.iter().any(|c| !empty(c))).unwrap_or(0).max(cursor);
    let full = last + 1 >= above_it + height;
    all.truncate(last + 1);
    let all = lines(all, true);
    let first = all.iter().position(|l| l.rows[0].0 >= above_it).unwrap_or(all.len());

    let mut new = Parser::new_with_callbacks(size.0, size.1, HISTORY, Answers { floor: 0, ..std::mem::take(p.callbacks_mut()) });
    let mut out = vec![];
    for (n, l) in all.iter().enumerate() {
        if n == first && !full && n > 0 {
            // The screen began here and had room left: what was above it goes above it again.
            new.process(&std::mem::take(&mut out));
            let rows = new.screen().cursor_position().0;
            new.process(format!("\x1b[{};1H{}\x1b[H", size.0, "\n".repeat(rows as usize)).as_bytes());
            new.callbacks_mut().floor = above(&mut new);
        }
        print(l, &mut out);
        if n + 1 < all.len() {
            out.extend(b"\r\n");
        }
    }
    // The cursor is at the end now: back to its place.
    let width = size.1 as usize;
    let height_of = |l: &Line| l.behind(l.len, width).0 + 1;
    if let Some((n, begin)) = all.iter().enumerate().find_map(|(n, l)| l.rows.iter().find(|r| r.0 == cursor).map(|r| (n, r.1))) {
        let (l, at) = (&all[n], begin + col as usize);
        let (mut down, mut right) = l.behind(at, width);
        if at > l.len {
            right += at - l.len;
        } else if at < l.len && right + if l.cells[at].is_wide() { 2 } else { 1 } > width {
            (down, right) = (down + 1, 0);
        }
        // Just behind a row that is full it still belongs to it.
        let right = right.min(width - 1);
        let up = all[n + 1..].iter().map(height_of).sum::<usize>() + (height_of(l) - 1).saturating_sub(down);
        if up > 0 {
            out.extend(format!("\x1b[{up}A").bytes());
        }
        out.extend(format!("\x1b[{}G", right + 1).bytes());
    }
    out.extend(p.screen().attributes_formatted());
    out.extend(p.screen().input_mode_formatted());
    if p.screen().hide_cursor() {
        out.extend(b"\x1b[?25l");
    }
    new.process(&out);
    new
}

/// Whether the command being typed takes more or fewer rows on a screen `cols` wide; nothing when
/// the cursor is not in a line with our prompt.
fn breaks_anew(p: &mut Parser, cols: u16) -> Option<bool> {
    let s = p.screen();
    let (now, row) = (s.size().1 as usize, s.cursor_position().0 as usize);
    if s.alternate_screen() {
        return Some(false);
    }
    let all = lines(rows(p, 0).0, true);
    let l = all.iter().find(|l| l.rows.iter().any(|r| r.0 == row)).filter(|l| l.cells[0].fgcolor() == PROMPT_MARK)?;
    Some(l.behind(l.len, now).0 != l.behind(l.len, cols as usize).0)
}

/// The bytes that print a line in its colours.
fn print(l: &Line, out: &mut Vec<u8>) {
    let mut now = String::from("0");
    for c in l.cells[..l.len].iter().filter(|c| !c.is_wide_continuation()) {
        let mut look = String::from("0");
        for (on, code) in [(c.bold(), ";1"), (c.dim(), ";2"), (c.italic(), ";3"), (c.underline(), ";4"), (c.inverse(), ";7")] {
            look.push_str(if on { code } else { "" });
        }
        for (color, code) in [(c.fgcolor(), 38), (c.bgcolor(), 48)] {
            match color {
                vt100::Color::Default => {}
                vt100::Color::Idx(i) => look += &format!(";{code};5;{i}"),
                vt100::Color::Rgb(r, g, b) => look += &format!(";{code};2;{r};{g};{b}"),
            }
        }
        if look != now {
            out.extend(format!("\x1b[{look}m").bytes());
            now = look;
        }
        out.extend(if c.has_contents() { c.contents() } else { " " }.bytes());
    }
    if now != "0" {
        out.extend(b"\x1b[0m");
    }
}

pub struct Term {
    parser: Arc<Mutex<Parser>>,
    /// Counts up with everything the shell prints.
    news: Arc<AtomicU64>,
    /// The lines in sight, and what they were made for: `news`, `scrolled`, size.
    seen: Vec<Line>,
    seen_for: Option<(u64, usize, (u16, u16))>,
    /// Lines turned back, and how many were above the screen then.
    scrolled: usize,
    above: usize,
    /// There are lines above those in sight.
    more_above: bool,
    /// Points moved to the side; whether it goes along with the cursor (until moved by hand).
    side: f32,
    along: bool,
    master: OwnedFd,
    keys: mpsc::Sender<Vec<u8>>,
    /// The shell; none once it ended (its number may belong to another program then).
    shell: Arc<Mutex<Option<i32>>>,
    /// Rows, columns.
    size: (u16, u16),
    selection: Option<Selection>,
    /// Lines the wheel turned that were not whole yet.
    wheel: f32,
    focus: bool,
    /// When a key was pressed last: the cursor is whole then, and fades later.
    typed: f64,
    /// The cursor does not fade ("Reduce motion").
    pub steady: bool,
    /// Since when a new width waits for the shell's prompt.
    waits: Option<std::time::Instant>,
    /// The folder of the prompt the mouse is over.
    pub over: Option<PathBuf>,
    /// What the mouse is over; the file named there, told by whoever shows the terminal
    /// (`term_files.rs`): underlined, and the mouse pulls it instead of marking text (but with ⌥).
    pub spot: Option<Spot>,
    pub named: Option<Named>,
    /// The mouse was pressed on that name and is still held: the file, where the name is.
    pub pulled: Option<(PathBuf, Rect)>,
    /// Where the first lines in sight come from, if their prompt is further up.
    began: Option<(u64, usize, Option<Origin>)>,
}

/// A place in what was printed.
#[derive(Clone, PartialEq, Debug)]
pub struct Spot {
    /// The line, cell by cell (nothing for the second half of a wide one), and the cell.
    pub line: Vec<String>,
    pub col: usize,
    /// The folder of the prompt above, and what was typed there (with the prompt).
    pub folder: PathBuf,
    pub command: String,
    /// The last line since then that ended with ":" ("ls" of several folders prints that).
    pub heading: Option<String>,
}

/// The file named at a spot, in these cells of its line.
#[derive(Clone, Debug)]
pub struct Named {
    pub spot: Spot,
    pub cols: std::ops::Range<usize>,
    pub path: PathBuf,
}

impl Named {
    pub fn is_at(&self, spot: &Spot) -> bool {
        let of = |s: &Spot| Spot { col: 0, ..s.clone() };
        self.cols.contains(&spot.col) && of(&self.spot) == of(spot)
    }
}

/// Folder, command and heading of a `Spot`.
type Origin = (PathBuf, String, Option<String>);

/// Finds them for what comes after these lines.
fn origin(lines: &[Line], answers: &Answers) -> (Option<Origin>, Option<String>) {
    let mut heading = None;
    for l in lines.iter().rev() {
        if let Some(folder) = l.cells.first().and_then(|c| answers.folder_at(c)) {
            return (Some((folder.clone(), l.text(0, usize::MAX), heading.clone())), heading);
        }
        if heading.is_none() {
            heading = l.text(0, usize::MAX).trim_end().strip_suffix(':').map(str::to_string);
        }
    }
    (None, heading)
}

/// Line in sight and cell in it.
type Place = (usize, usize);

struct Selection {
    from: Place,
    /// Where the mouse is.
    to: Place,
    text: String,
}

impl Selection {
    fn ends(&self) -> (Place, Place) {
        if self.from <= self.to { (self.from, self.to) } else { (self.to, self.from) }
    }

    fn has(&self, row: usize, col: usize) -> bool {
        let (a, b) = self.ends();
        (row, col) >= a && (row, col) < b
    }
}

/// While the terminal `id` has the keyboard: takes what is typed in this frame out of egui's input,
/// so that nothing else acts on it too, but for the ⌘-keys that `others`.
pub fn take_keys(ctx: &egui::Context, id: egui::Id, others: impl Fn(Key) -> bool) -> Vec<Event> {
    if !ctx.memory(|m| m.has_focus(id)) {
        return vec![];
    }
    ctx.input_mut(|i| {
        let mine = |e: &Event| match e {
            Event::Key { key, modifiers, .. } => !(modifiers.command && others(*key)),
            Event::Text(_) | Event::Ime(_) | Event::Paste(_) | Event::Copy | Event::Cut => true,
            _ => false,
        };
        let (keys, rest) = std::mem::take(&mut i.events).into_iter().partition(mine);
        i.events = rest;
        keys
    })
}

fn check(r: i32) -> io::Result<i32> {
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r) }
}

/// The user's shell: `$SHELL`, else as the system knows it (an app started by the Dock has it too).
fn shell() -> PathBuf {
    if let Some(s) = std::env::var_os("SHELL").map(PathBuf::from).filter(|s| s.is_absolute() && s.exists()) {
        return s;
    }
    // Safety: the entry is read at once, before anything else can ask for one.
    let known = unsafe {
        let user = libc::getpwuid(libc::getuid());
        (!user.is_null() && !(*user).pw_shell.is_null()).then(|| PathBuf::from(OsStr::from_bytes(CStr::from_ptr((*user).pw_shell).to_bytes())))
    };
    known.filter(|s| s.exists()).unwrap_or_else(|| "/bin/zsh".into())
}

/// The user's language as the shell wants it; programs started by the Dock have none, and
/// umlauts come out wrong then.
fn language() -> Option<String> {
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty())) {
        return None;
    }
    let name = sys_locale::get_locale().unwrap_or_default().replace('-', "_") + ".UTF-8";
    Some(if Path::new("/usr/share/locale").join(&name).is_dir() { name } else { "en_US.UTF-8".into() })
}

/// What stands before each command is only ">" (where the shell is stands above the terminal), in
/// a colour nothing else uses: it is drawn in `Colors::prompt`, which may change at any time.
const PROMPT_MARK: vt100::Color = vt100::Color::Rgb(1, 2, 3);
const MARK: &str = r"\e[38;2;1;2;3m";
const MARK_BYTES: &[u8] = b"\x1b[38;2;1;2;3m";
const MARK_END: &str = r"\e[0m";

/// The start files of zsh in a folder of ours: each reads the user's own first (at the top level,
/// so they work as always), the last one then sets the prompt, and again before every command, since
/// many settings do that too. `$ZDOTDIR` is the user's while theirs are read and afterwards.
fn zsh_files() -> [(&'static str, String); 4] {
    let yours = "if [[ -n $_challenger_user ]]; then ZDOTDIR=$_challenger_user; else unset ZDOTDIR; fi\n";
    let read = |name: &str| format!("{yours}[[ -r \"${{ZDOTDIR-$HOME}}/{name}\" ]] && source \"${{ZDOTDIR-$HOME}}/{name}\"\n");
    // Theirs may have moved the ones that follow.
    let ours = "_challenger_user=${ZDOTDIR-}\nexport ZDOTDIR=$_challenger_dir\n";
    let head = "# Written by Challenger for its terminal: your own settings, then a short prompt.\n";
    [
        (".zshenv", format!("{head}_challenger_dir=$ZDOTDIR\n_challenger_user=${{CHALLENGER_ZDOTDIR-}}\nunset CHALLENGER_ZDOTDIR\n{}{ours}", read(".zshenv"))),
        (".zprofile", format!("{head}{}{ours}", read(".zprofile"))),
        // macOS's /etc/zshrc has just put the history into our folder.
        (".zshrc", format!("{head}[[ ${{HISTFILE-}} == $_challenger_dir/* ]] && HISTFILE=${{_challenger_user:-$HOME}}/.zsh_history\n{}{ours}", read(".zshrc"))),
        (
            ".zlogin",
            format!(
                "{head}{}unset _challenger_dir _challenger_user\n\
                 _challenger_prompt() {{\n  PROMPT=$'%{{{MARK}%}}>%{{{MARK_END}%}} ' RPROMPT=''\n  precmd_functions=(${{precmd_functions:#_challenger_prompt}} _challenger_prompt)\n}}\n\
                 typeset -ga precmd_functions\nprecmd_functions+=(_challenger_prompt)\n",
                read(".zlogin")
            ),
        ),
    ]
}

/// The user's login shell, as in every terminal on a Mac (it reads their settings), with our
/// prompt. `files` is a folder for what zsh needs for that; without it the prompt is the user's.
fn command(shell: &Path, files: &Path) -> Command {
    let mut cmd = Command::new(shell);
    let name = shell.file_name().unwrap_or_default().to_string_lossy();
    cmd.arg0(format!("-{name}"));
    match &*name {
        "zsh" => {
            let write = |(name, text): (&str, String)| {
                let path = files.join(name);
                // Another window may be reading it.
                if std::fs::read_to_string(&path).is_ok_and(|now| now == text) { Ok(()) } else { std::fs::write(path, text) }
            };
            if std::fs::create_dir_all(files).and_then(|()| zsh_files().into_iter().try_for_each(write)).is_ok() {
                if let Some(own) = std::env::var_os("ZDOTDIR").filter(|d| !d.is_empty()) {
                    cmd.env("CHALLENGER_ZDOTDIR", own);
                }
                cmd.env("ZDOTDIR", files);
            }
        }
        "bash" | "sh" => {
            cmd.env("PROMPT_COMMAND", format!(r"PS1='\[{MARK}\]>\[{MARK_END}\] '"));
        }
        // Runs after its settings.
        "fish" => {
            cmd.arg("-C").arg(format!("function fish_prompt; printf '{MARK}>{MARK_END} '; end; function fish_right_prompt; end"));
        }
        _ => {}
    }
    cmd
}

impl Term {
    /// The user's shell in `folder`; `files` is a folder of its own for the terminal's files,
    /// `wake` runs on another thread whenever there is something new.
    pub fn start(folder: &Path, size: (u16, u16), files: &Path, wake: impl Fn() + Send + 'static) -> io::Result<Term> {
        Term::run(command(&shell(), files), folder, size, wake)
    }

    fn run(mut cmd: Command, folder: &Path, size: (u16, u16), wake: impl Fn() + Send + 'static) -> io::Result<Term> {
        let (mut master, mut slave) = (0, 0);
        let mut win = window_size(size);
        // Safety: both are written before they are read; owned at once.
        let (master, slave) = unsafe {
            check(libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut win))?;
            (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave))
        };
        // No other program Challenger starts may hold it open, the shell would never see it close.
        for fd in [&master, &slave] {
            check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) })?;
        }
        cmd.current_dir(folder).env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("TERM_PROGRAM", "Challenger");
        // `ls` in colours that are easy to see on black, where the user has not said anything else.
        for (name, value) in [("CLICOLOR", "1"), ("LSCOLORS", "ExGxFxDxCxDxDxabagacad")] {
            if std::env::var_os(name).is_none() {
                cmd.env(name, value);
            }
        }
        cmd.env_remove("TERM_SESSION_ID").env_remove("TERM_PROGRAM_VERSION").env_remove("COLUMNS").env_remove("LINES");
        if let Some(l) = language() {
            cmd.env("LANG", l);
        }
        cmd.stdin(Stdio::from(slave.try_clone()?)).stdout(Stdio::from(slave.try_clone()?)).stderr(Stdio::from(slave));
        // Safety: only calls that are allowed between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                // A session of its own with this as its terminal, so ⌃C and jobs work.
                check(libc::setsid())?;
                check(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
                for s in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGPIPE, libc::SIGTERM, libc::SIGCHLD, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU] {
                    libc::signal(s, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        // It still has our side of the shell's end.
        drop(cmd);
        let pid = child.id() as i32;
        let parser = Arc::new(Mutex::new(Parser::new_with_callbacks(size.0, size.1, HISTORY, Answers::default())));
        let shell = Arc::new(Mutex::new(Some(pid)));
        let news = Arc::new(AtomicU64::new(0));

        // Writing waits while a program does not read: not on the UI's thread.
        let (keys, typed) = mpsc::channel::<Vec<u8>>();
        let mut to = File::from(master.try_clone()?);
        std::thread::spawn(move || {
            while let Ok(bytes) = typed.recv() {
                if to.write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        let mut from = File::from(master.try_clone()?);
        let (p, s, n, answers) = (parser.clone(), shell.clone(), news.clone(), keys.clone());
        std::thread::spawn(move || {
            let mut buf = vec![0; 1 << 16];
            let new = || Filter { shell: Some(pid), ..Default::default() };
            let mut filter = new();
            loop {
                match from.read(&mut buf) {
                    Ok(read) if read > 0 => {
                        let mut p = lock(&p);
                        // Whatever a program prints must not end the terminal.
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| filter.feed(&mut p, &buf[..read]))).is_err() {
                            let (rows, cols) = p.screen().size();
                            (*p, filter) = (Parser::new_with_callbacks(rows, cols, HISTORY, Answers::default()), new());
                        }
                        let out = std::mem::take(&mut p.callbacks_mut().out);
                        n.fetch_add(1, Relaxed);
                        drop(p);
                        if !out.is_empty() {
                            let _ = answers.send(out);
                        }
                        wake();
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    // The shell has ended.
                    _ => break,
                }
            }
            // Its number is ours until it is waited for: forgotten first, so nobody else gets a signal.
            unsafe {
                let mut info = std::mem::zeroed();
                libc::waitid(libc::P_PID, pid as _, &mut info, libc::WEXITED | libc::WNOWAIT);
            }
            *lock(&s) = None;
            let _ = child.wait();
            wake();
        });
        Ok(Term { parser, news, seen: vec![], seen_for: None, scrolled: 0, above: 0, more_above: false, side: 0.0, along: true, master, keys, shell, size, selection: None, wheel: 0.0, focus: true, typed: 0.0, steady: false, waits: None, over: None, spot: None, named: None, pulled: None, began: None })
    }

    pub fn ended(&self) -> bool {
        lock(&self.shell).is_none()
    }

    /// The keyboard goes to it from the next frame on.
    pub fn take_focus(&mut self) {
        self.focus = true;
    }

    /// The folder the shell is in.
    pub fn folder(&self) -> Option<PathBuf> {
        let shell = lock(&self.shell);
        folder_of((*shell)?)
    }

    /// The program running in it instead of the shell's prompt.
    pub fn busy(&self) -> Option<String> {
        let shell = *lock(&self.shell);
        let front = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        (front > 0 && shell.is_some_and(|s| s != front)).then(|| name_of(front))
    }

    /// Goes to `folder`, as if typed at the prompt.
    pub fn go_to(&mut self, folder: &Path) -> Result<(), Refused> {
        if self.ended() {
            return Err(Refused::Ended);
        }
        if let Some(program) = self.busy() {
            return Err(Refused::Busy(program));
        }
        // To the end of what is typed there and all of it away, then the command; the space
        // before it keeps it out of the history where the shell is set to do so.
        let mut line = b"\x05\x15 cd ".to_vec();
        line.extend(quoted(folder).ok_or(Refused::Name)?);
        line.push(b'\r');
        self.send(line);
        Ok(())
    }

    /// Files were dropped here: their paths, as if typed (names the shell would take for keys are
    /// left out).
    #[allow(dead_code)] // The lab has no files to drop.
    pub fn type_paths(&mut self, paths: &[PathBuf]) {
        let text: String = paths.iter().filter_map(|p| Some(String::from_utf8(quoted(p)?).ok()? + " ")).collect();
        if !text.is_empty() {
            self.paste(&text);
        }
        self.take_focus();
    }

    pub fn send(&mut self, bytes: impl Into<Vec<u8>>) {
        self.scrolled = 0;
        let _ = self.keys.send(bytes.into());
    }

    /// Everything on the screen.
    #[allow(dead_code)] // Tests.
    pub fn text(&self) -> String {
        lock(&self.parser).screen().contents()
    }

    /// The lines in sight.
    #[cfg(test)]
    fn seen(&mut self) -> String {
        self.look();
        self.seen.iter().map(|l| l.text(0, usize::MAX) + "\n").collect()
    }

    fn resize(&mut self, mut size: (u16, u16)) {
        if size.1 == self.size.1 || self.busy().is_some() || self.news.load(Relaxed) == 0 {
            self.waits = None;
        } else {
            // Told at the wrong time, the shell draws its line again in the wrong rows. It hears of
            // the width later then; nobody can tell, as a line is shown in one piece whatever the width.
            let hold = match breaks_anew(&mut lock(&self.parser), size.1) {
                // Once the command being typed is on its way.
                Some(anew) => anew,
                // A command has ended and the prompt is about to come (not every shell's is ours).
                None => self.waits.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() < 300,
            };
            if hold {
                size.1 = self.size.1;
            } else {
                self.waits = None;
            }
        }
        if size != self.size {
            self.size = size;
            let mut p = lock(&self.parser);
            if p.screen().alternate_screen() {
                // The program there draws all of it again.
                p.screen_mut().set_size(size.0, size.1);
            } else {
                *p = printed_again(&mut p, size);
            }
            drop(p);
            self.news.fetch_add(1, Relaxed);
            self.selection = None;
            let win = window_size(size);
            unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &win) };
        }
    }

    /// Finds the lines in sight: the last ones, or those `scrolled` back. A line that is too long for
    /// the screen's width is one here, so there may be room for some from above.
    fn look(&mut self) {
        let mut p = lock(&self.parser);
        let now = |scrolled| Some((self.news.load(Relaxed), scrolled, self.size));
        if self.seen_for == now(self.scrolled) {
            return;
        }
        if p.screen().alternate_screen() {
            (self.scrolled, self.more_above) = (0, false);
            self.seen = lines(rows(&mut p, 0).0, false);
            self.seen_for = now(0);
            return;
        }
        let there = above(&mut p);
        // Turned back it stays where it is while more is printed below.
        if self.scrolled > 0 {
            self.scrolled += there.saturating_sub(self.above);
        }
        self.above = there;
        let height = self.size.0 as usize;
        let floor = if there < HISTORY { p.callbacks().floor.min(there) } else { 0 };
        let usable = if self.scrolled > 0 { there } else { there - floor };
        let mut more = usable.min(self.scrolled + height);
        let mut all = loop {
            let all = lines(rows(&mut p, more).0, true);
            if all.len() >= height + self.scrolled || more == usable {
                break all;
            }
            more = usable.min(more * 2 + 1);
        };
        self.scrolled = self.scrolled.min(all.len().saturating_sub(height));
        let end = all.len() - self.scrolled;
        all.truncate(end);
        self.more_above = end > height || more < usable;
        // The rows of the screen are counted from its first one.
        for l in &mut all {
            l.rows = l.rows.iter().filter(|r| r.0 >= more).map(|r| (r.0 - more, r.1)).collect();
        }
        self.seen = all.split_off(end.saturating_sub(height));
        self.seen_for = now(self.scrolled);
    }

    /// What is at this place of the lines in sight, unless a program has the whole screen.
    fn spot(&mut self, row: usize, col: usize) -> Option<Spot> {
        let line = self.seen.get(row).filter(|l| col < l.len)?.cell_texts();
        let mut p = lock(&self.parser);
        let s = p.screen();
        if s.alternate_screen() || s.mouse_protocol_mode() != vt100::MouseProtocolMode::None {
            return None;
        }
        let (mut from, heading) = origin(&self.seen[..=row], p.callbacks());
        if from.is_none() {
            // The prompt is further up: looked for once.
            let (news, back) = (self.news.load(Relaxed), self.scrolled + self.seen.len());
            if self.began.as_ref().is_none_or(|b| (b.0, b.1) != (news, back)) {
                let more = above(&mut p).min(back + 2000);
                let mut all = lines(rows(&mut p, more).0, true);
                all.truncate(all.len().saturating_sub(back));
                self.began = Some((news, back, origin(&all, p.callbacks()).0));
            }
            from = self.began.as_ref().and_then(|b| b.2.clone());
            if let (Some(from), Some(_)) = (&mut from, &heading) {
                from.2 = heading;
            }
        }
        drop(p);
        let (folder, command, heading) = from.or_else(|| Some((self.folder()?, String::new(), None)))?;
        Some(Spot { line, col, folder, command, heading })
    }

    fn paste(&mut self, text: &str) {
        // An end mark in the text would turn the rest into typed keys.
        let clean: String = text.replace("\r\n", "\r").chars().map(|c| if c == '\n' { '\r' } else { c }).filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
        let marked = lock(&self.parser).screen().bracketed_paste();
        self.send(if marked { format!("\x1b[200~{clean}\x1b[201~") } else { clean });
    }

    fn scroll(&mut self, lines: i32) {
        self.scrolled = self.scrolled.saturating_add_signed(lines as isize);
        self.selection = None;
    }

    /// Fills `ui` with the screen. `id` must stay the same from frame to frame.
    /// `keys` are those of this frame (`take_keys`).
    pub fn show(&mut self, ui: &mut Ui, id: egui::Id, font: f32, colors: Colors, keys: Vec<Event>) -> egui::Response {
        let ppp = ui.pixels_per_point();
        let font = FontId::monospace(font);
        let (cw, line) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
        let line = line.round_to_pixels(ppp);
        let area = ui.available_rect_before_wrap();
        let resp = ui.interact(area, id, Sense::click_and_drag());
        ui.advance_cursor_after_rect(area);
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        p.rect_filled(area, CornerRadius::ZERO, colors.back);
        let inner = area.shrink2(vec2(8.0, 6.0));
        let at = inner.min.round_to_pixels(ppp);
        // While an edge is dragged only at the end: each time the shell draws its prompt again.
        if !ui.input(|i| i.pointer.any_down()) {
            self.resize((((inner.height() / line) as u16).max(2), ((inner.width() / cw) as u16).max(10)));
            if self.waits.is_some() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            }
        }

        // Whether the keys are for it, in a window behind others too (the cursor is hollow there).
        let focused = |ui: &Ui| ui.memory(|m| m.has_focus(id));
        // While its pane still slides in it cannot have the keyboard: asked again until it has.
        self.focus &= !focused(ui);
        if resp.clicked() || resp.drag_started() || self.focus {
            resp.request_focus();
        }
        let active = resp.has_focus();
        if focused(ui) {
            let keep = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, keep));
            self.typed(ui, keys);
        }
        self.look();
        let (rows, side) = (self.size.0, self.side);
        // The file named under the mouse: held, it is pulled away.
        let (pressed, down, marks) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers.alt));
        if !down {
            self.pulled = None;
        }
        let mut name = None;
        self.spot = None;
        if let Some(m) = resp.hover_pos().filter(|m| m.y >= at.y && m.x >= at.x) {
            let (row, col) = (((m.y - at.y) / line) as usize, ((m.x - at.x + side) / cw) as usize);
            self.spot = self.spot(row, col);
            let named = self.named.as_ref().filter(|n| self.spot.as_ref().is_some_and(|s| n.is_at(s)));
            name = named.filter(|_| !marks).map(|n| {
                let x = |col: usize| at.x - side + col as f32 * cw;
                (n.path.clone(), Rect::from_x_y_ranges(x(n.cols.start)..=x(n.cols.end), at.y + row as f32 * line..=at.y + (row + 1) as f32 * line))
            });
            if pressed && resp.is_pointer_button_down_on() {
                self.pulled = name.clone();
            }
        }
        self.mouse(ui, &resp, |m: Pos2| (((m.y - at.y) / line).clamp(0.0, rows as f32 - 1.0) as usize, ((m.x - at.x + side) / cw).max(0.0)));
        self.look();
        self.over = None;
        if let Some(m) = resp.hover_pos().filter(|_| !resp.dragged()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            // The ">", with the gaps on both sides of it: it is small.
            let row = ((m.y - at.y) / line).max(0.0) as usize;
            let first = self.seen.get(row).and_then(|l| l.cells.first()).filter(|_| m.x - at.x + self.side < 2.0 * cw);
            self.over = first.and_then(|c| lock(&self.parser).callbacks().folder_at(c).cloned());
            if name.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }

        // What was marked has moved or changed.
        if self.selection.as_ref().is_some_and(|s| !resp.dragged() && between(&self.seen, s.ends()) != s.text) {
            self.selection = None;
        }
        let (cursor, whole) = {
            let p = lock(&self.parser);
            let ((row, col), s) = (p.screen().cursor_position(), p.screen());
            let place = self.seen.iter().enumerate().find_map(|(n, l)| l.rows.iter().find(|r| r.0 == row as usize).map(|r| (n, r.1 + col as usize)));
            let col = |c: usize| if s.alternate_screen() { c.min(self.size.1 as usize - 1) } else { c };
            (place.filter(|_| !s.hide_cursor()).map(|(n, c)| (n, col(c))), s.alternate_screen())
        };

        // How far to the side.
        let width = inner.width();
        let longest = self.seen.iter().map(|l| l.len).max().unwrap_or(0).max(cursor.map_or(0, |c| c.1 + 1));
        let most = if whole { 0.0 } else { (longest as f32 * cw - width).max(0.0) };
        if let Some((_, col)) = cursor.filter(|_| self.along) {
            // Clear of the edges, where it gets dark.
            let (x, room) = (col as f32 * cw, 7.0 * cw);
            if x + room <= width {
                self.side = 0.0;
            } else {
                self.side = self.side.clamp(x + room - width, x - room);
            }
        }
        self.side = self.side.min(most + if self.along { 7.0 * cw } else { 0.0 }).max(0.0).round_to_pixels(ppp);
        let left = at.x - self.side;
        let place = |row: usize, col: usize| Pos2::new(left + col as f32 * cw, at.y + row as f32 * line);
        let inside = p.with_clip_rect(Rect::from_x_y_ranges(inner.x_range(), area.y_range()).intersect(p.clip_rect()));
        let in_sight = (self.side / cw) as usize..((self.side + width) / cw).ceil() as usize;
        for (row, l) in self.seen.iter().enumerate() {
            let end = l.len.min(in_sight.end);
            let mut col = in_sight.start.min(end);
            // Not from the middle of a wide one.
            while col > 0 && l.cells.get(col).is_some_and(|c| c.is_wide_continuation()) {
                col -= 1;
            }
            let look = |col: usize| Look::of(&l.cells[col], &colors, self.selection.as_ref().is_some_and(|s| s.has(row, col)));
            while col < end {
                let (cell, now) = (&l.cells[col], look(col));
                // Letters of one look in one piece; anything the font may take from another one
                // (and so be wider) alone in its place.
                let (from, mut text) = (col, String::new());
                let plain = |c: &vt100::Cell| !c.is_wide() && (!c.has_contents() || c.contents().is_ascii());
                if plain(cell) {
                    while col < end && plain(&l.cells[col]) && look(col) == now {
                        text.push_str(if l.cells[col].has_contents() { l.cells[col].contents() } else { " " });
                        col += 1;
                    }
                } else {
                    text.push_str(cell.contents());
                    col += if cell.is_wide() { 2 } else { 1 };
                }
                let r = Rect::from_min_max(place(row, from), place(row + 1, col)).round_to_pixels(ppp);
                if now.back != colors.back {
                    inside.rect_filled(r, CornerRadius::ZERO, now.back);
                }
                if !text.trim_end().is_empty() {
                    let format = TextFormat { font_id: font.clone(), color: now.text, italics: now.italic, ..Default::default() };
                    let mut job = LayoutJob::single_section(text, format);
                    job.wrap.max_width = f32::INFINITY;
                    inside.galley(place(row, from), inside.layout_job(job), now.text);
                }
                if now.underline {
                    inside.hline(r.x_range(), r.max.y - 1.5, Stroke::new(1.0_f32, now.text));
                }
            }
            // It goes on beyond an edge: into the dark there.
            let y = egui::Rangef::new(place(row, 0).y, place(row + 1, 0).y);
            if !whole && l.len as f32 * cw > self.side + width + 0.5 {
                darken(&p, Rect::from_x_y_ranges(inner.max.x - DARK_EDGE..=inner.max.x, y), colors.back, Edge::Right);
            }
            if self.side > 0.0 && l.len > 0 {
                darken(&p, Rect::from_x_y_ranges(inner.min.x..=inner.min.x + DARK_EDGE, y), colors.back, Edge::Left);
            }
        }
        // So do the lines above and, turned back, those below.
        let high = 6.0 + 2.5 * line;
        for (edge, more) in [(Edge::Top, self.more_above), (Edge::Bottom, self.scrolled > 0)] {
            let k = ui.ctx().animate_bool_with_time(id.with(edge), more, if self.steady { 0.0 } else { 0.2 });
            let r = match edge {
                Edge::Top => area.with_max_y(area.min.y + high),
                _ => area.with_min_y(area.max.y - high),
            };
            if k > 0.0 {
                darken(&p, r, colors.back.gamma_multiply(k), edge);
            }
        }
        if let Some((_, r)) = self.pulled.as_ref().or(name.as_ref()) {
            inside.hline(r.x_range(), r.max.y - 1.0, Stroke::new(1.0_f32, colors.text.gamma_multiply(0.7)));
        }
        if let Some((row, col)) = cursor.filter(|_| !self.ended()) {
            let r = Rect::from_min_size(place(row, col), vec2(cw, line)).round_to_pixels(ppp);
            if active {
                let idle = ui.input(|i| i.time) - self.typed;
                let there = if self.steady { 1.0 } else { fade(idle) };
                if !self.steady && idle < FADES_FOR {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
                }
                inside.rect_filled(r, CornerRadius::ZERO, colors.back.lerp_to_gamma(colors.cursor, there));
                if let Some(c) = self.seen[row].cells.get(col).filter(|c| c.has_contents()) {
                    inside.text(r.min, Align2::LEFT_TOP, c.contents(), font.clone(), colors.text.lerp_to_gamma(colors.back, there));
                }
                // Where the window for accents opens; without it dead keys (^, ´) do nothing.
                let ime = egui::output::IMEOutput { rect: area, cursor_rect: r };
                ui.ctx().output_mut(|o| o.ime = Some(ime));
            } else {
                inside.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, colors.cursor), StrokeKind::Inside);
            }
        }
        if most > 0.0 {
            self.side_bar(ui, id.with("bar"), Rect::from_x_y_ranges(inner.x_range(), area.max.y - 6.0..=area.max.y - 2.0), most, colors);
        }
        resp
    }

    /// The bar below, to drag with the mouse; `most` points are out of sight.
    fn side_bar(&mut self, ui: &Ui, id: egui::Id, bar: Rect, most: f32, colors: Colors) {
        let width = bar.width();
        let long = (width * width / (width + most)).max(28.0).min(width);
        let per_point = most / (width - long).max(1.0);
        let thumb = |side: f32| Rect::from_min_size(Pos2::new(bar.min.x + side.min(most) / per_point, bar.min.y), vec2(long, bar.height()));
        let resp = ui.interact(thumb(self.side).expand2(vec2(0.0, 3.0)), id, Sense::drag());
        if resp.dragged() {
            self.side = (self.side + resp.drag_delta().x * per_point).clamp(0.0, most);
            self.along = false;
        }
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
        }
        let strong = if resp.hovered() || resp.dragged() { 0.6 } else { 0.3 };
        ui.painter().rect_filled(thumb(self.side), CornerRadius::same(2), colors.back.lerp_to_gamma(colors.text, strong));
    }

    fn typed(&mut self, ui: &Ui, keys: Vec<Event>) {
        let (app_cursor, whole) = {
            let p = lock(&self.parser);
            (p.screen().application_cursor(), p.screen().alternate_screen())
        };
        let page = self.size.0 as i32 - 1;
        if !keys.is_empty() {
            self.typed = ui.input(|i| i.time);
        }
        if keys.iter().any(|k| !matches!(k, Event::Copy | Event::Key { pressed: false, .. })) {
            self.along = true;
        }
        for e in keys {
            match e {
                Event::Text(t) | Event::Ime(egui::ImeEvent::Commit(t)) if !t.is_empty() => self.send(t),
                Event::Paste(t) => self.paste(&t),
                Event::Copy => {
                    if let Some(s) = self.selection.as_ref().filter(|s| !s.text.is_empty()) {
                        ui.ctx().copy_text(s.text.clone());
                    }
                }
                Event::Key { key: Key::K, pressed: true, modifiers: m, .. } if m.command => {
                    // All of it away, the lines above too; the shell draws its prompt again.
                    if self.busy().is_none() {
                        *lock(&self.parser) = Parser::new_with_callbacks(self.size.0, self.size.1, HISTORY, Answers::default());
                        self.news.fetch_add(1, Relaxed);
                        self.send(*b"\x0c");
                    }
                }
                Event::Key { key: Key::PageUp, pressed: true, .. } if !whole => self.scroll(page),
                Event::Key { key: Key::PageDown, pressed: true, .. } if !whole => self.scroll(-page),
                Event::Key { key, pressed: true, modifiers, .. } => {
                    if let Some(bytes) = encode(key, modifiers, app_cursor) {
                        self.selection = None;
                        self.send(bytes);
                    }
                }
                _ => {}
            }
        }
    }

    /// Marks text, turns the lines; programs that want the mouse (htop, vim) get it, unless ⇧ is held.
    fn mouse(&mut self, ui: &Ui, resp: &egui::Response, cell: impl Fn(Pos2) -> (usize, f32)) {
        let (wants, whole, app_cursor) = {
            let p = lock(&self.parser);
            let s = p.screen();
            let sgr = s.mouse_protocol_encoding() == vt100::MouseProtocolEncoding::Sgr;
            (s.mouse_protocol_mode() != vt100::MouseProtocolMode::None && sgr, s.alternate_screen(), s.application_cursor())
        };
        let (shift, moved, pos) = ui.input(|i| (i.modifiers.shift, i.smooth_scroll_delta, i.pointer.latest_pos()));
        // To the side or up and down, never both: fingers are not that exact.
        let sideways = moved.x.abs() > moved.y.abs();
        if resp.hovered() && sideways && !whole {
            (self.side, self.along) = ((self.side - moved.x).max(0.0), false);
        }
        let moved = if sideways { 0.0 } else { moved.y };
        let wants = wants && !shift;
        let at = pos.map(&cell);
        if resp.hovered() && moved != 0.0 {
            self.wheel += moved / 16.0;
            let lines = self.wheel.trunc();
            self.wheel -= lines;
            let lines = lines as i32;
            if wants {
                if let Some((row, col)) = at {
                    let button = if lines > 0 { 64 } else { 65 };
                    let report = format!("\x1b[<{button};{};{}M", col as u16 + 1, row + 1);
                    self.send_if(report.repeat(lines.unsigned_abs() as usize));
                }
            } else if whole {
                let key = encode(if lines > 0 { Key::ArrowUp } else { Key::ArrowDown }, Modifiers::NONE, app_cursor).unwrap_or_default();
                self.send_if(key.repeat(lines.unsigned_abs() as usize));
            } else if lines != 0 {
                self.scroll(lines);
            }
        }
        let Some((row, x)) = at else { return };
        if wants {
            let report = |end: char| format!("\x1b[<0;{};{}{end}", x as u16 + 1, row + 1);
            if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                self.send(report('M'));
            } else if resp.clicked() || resp.drag_stopped() {
                self.send(report('m'));
            }
            return;
        }
        if resp.double_clicked() {
            // The word: up to the next space on both sides.
            let col = x as usize;
            let letter = |c: usize| self.seen.get(row).and_then(|l| l.cells.get(c)).is_some_and(|c| (c.has_contents() || c.is_wide_continuation()) && c.contents() != " ");
            if letter(col) {
                let from = (0..=col).rev().take_while(|c| letter(*c)).last().unwrap_or(col);
                let to = (col..).take_while(|c| letter(*c)).last().unwrap_or(col) + 1;
                let (from, to) = ((row, from), (row, to));
                self.selection = Some(Selection { from, to, text: between(&self.seen, (from, to)) });
            }
        } else if resp.clicked() {
            self.selection = None;
        } else if resp.drag_started() && self.pulled.is_none() {
            let from = ui.input(|i| i.pointer.press_origin()).map_or((row, x), &cell);
            let from = (from.0, from.1.round() as usize);
            self.selection = Some(Selection { from, to: from, text: String::new() });
        }
        if let Some(s) = self.selection.as_mut().filter(|_| resp.dragged() && self.pulled.is_none()) {
            s.to = (row, x.round() as usize);
            s.text = between(&self.seen, s.ends());
        }
    }

    fn send_if(&mut self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.send(bytes);
        }
    }
}

impl Drop for Term {
    /// As if a terminal's window was closed.
    fn drop(&mut self) {
        let shell = lock(&self.shell);
        let Some(pid) = *shell else { return };
        // Safety: the shell has not been waited for, so the number is still its own.
        let front = unsafe {
            let front = libc::tcgetpgrp(self.master.as_raw_fd());
            libc::kill(pid, libc::SIGHUP);
            front
        };
        if front <= 0 || front == pid {
            return;
        }
        // The shell copies itself before it becomes a program: in that moment the signal is lost
        // and the program would run on without anyone seeing it. So it is told again.
        std::thread::spawn(move || {
            for ms in [0, 50, 200, 600] {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                if unsafe { libc::killpg(front, libc::SIGHUP) } != 0 {
                    break;
                }
            }
        });
    }
}

/// Seconds without a key after which the cursor stays as it is: fading redraws the window all the time.
const FADES_FOR: f64 = 60.0;

/// How much of the cursor is there, `idle` seconds after the last key: whole at first, then it
/// goes nearly away and comes back, softly.
fn fade(idle: f64) -> f32 {
    const TURN: f64 = 1.4;
    let t = (idle - 0.4).clamp(0.0, FADES_FOR);
    if idle >= FADES_FOR {
        return 1.0;
    }
    0.55 + 0.45 * (t / TURN * std::f64::consts::TAU).cos() as f32
}

/// How a cell looks.
#[derive(PartialEq, Clone, Copy)]
struct Look {
    text: Color32,
    back: Color32,
    italic: bool,
    underline: bool,
}

impl Look {
    fn of(c: &vt100::Cell, colors: &Colors, marked: bool) -> Look {
        // There is no bold font here: bold is the brighter one of the two shades.
        let shade = match c.fgcolor() {
            vt100::Color::Idx(i @ 0..=7) if c.bold() => vt100::Color::Idx(i + 8),
            other => other,
        };
        let (mut text, mut back) = (colors.of(shade, colors.text), colors.of(c.bgcolor(), colors.back));
        if c.fgcolor() == PROMPT_MARK {
            back = colors.back;
        }
        if matches!(shade, vt100::Color::Idx(0..=15)) && back == colors.back {
            text = readable(text, colors);
        }
        if c.inverse() {
            (text, back) = (back, text);
        }
        if c.dim() {
            text = text.lerp_to_gamma(back, 0.4);
        }
        if marked {
            back = back.lerp_to_gamma(Color32::from_rgb(38, 120, 220), 0.55);
        }
        Look { text, back, italic: c.italic(), underline: c.underline() }
    }
}

/// One of the 16 colours, nearer to the text's where it can hardly be told from the background
/// (blue on the Amiga's blue).
fn readable(mut c: Color32, colors: &Colors) -> Color32 {
    let light = |c: Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let back = light(colors.back);
    for _ in 0..8 {
        let c1 = light(c);
        if c1.max(back) / c1.min(back) >= 3.0 {
            break;
        }
        c = c.lerp_to_gamma(colors.text, 0.2);
    }
    c
}

fn between(lines: &[Line], (a, b): (Place, Place)) -> String {
    let mut out = String::new();
    for (n, l) in lines.iter().enumerate().take(b.0 + 1).skip(a.0) {
        let to = if n == b.0 { b.1 } else { usize::MAX };
        out += &l.text(if n == a.0 { a.1 } else { 0 }, to);
        if n < b.0 {
            out.push('\n');
        }
    }
    out
}

/// Where a line goes on beyond the edge it gets dark over this many points.
const DARK_EDGE: f32 = 44.0;

#[derive(Clone, Copy, PartialEq, Hash)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Darker and darker towards that edge of `r`.
fn darken(p: &egui::Painter, r: Rect, back: Color32, edge: Edge) {
    let mut mesh = egui::Mesh::default();
    // Left or right, top or bottom of it.
    for (pos, at) in [(r.left_top(), [Edge::Left, Edge::Top]), (r.right_top(), [Edge::Right, Edge::Top]), (r.left_bottom(), [Edge::Left, Edge::Bottom]), (r.right_bottom(), [Edge::Right, Edge::Bottom])] {
        mesh.colored_vertex(pos, if at.contains(&edge) { back } else { Color32::TRANSPARENT });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(mesh);
}

/// A program that panicked while it had the lock left the screen as it was: good enough to show.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn window_size(size: (u16, u16)) -> libc::winsize {
    libc::winsize { ws_row: size.0, ws_col: size.1, ws_xpixel: 0, ws_ypixel: 0 }
}

/// `path` as one word for sh, bash, zsh and fish; none if it has control characters, which the
/// shell takes for keys even within quotes.
fn quoted(path: &Path) -> Option<Vec<u8>> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.iter().any(|b| b.is_ascii_control()) || path.to_str().is_some_and(|s| s.chars().any(char::is_control)) {
        return None;
    }
    let mut out = vec![b'\''];
    for b in bytes {
        match b {
            b'\'' => out.extend(b"'\\''"),
            b => out.push(*b),
        }
    }
    out.push(b'\'');
    Some(out)
}

/// What a key sends to the program, as xterm does. Letters come as text, not from here.
fn encode(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let extra = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let moved = |c: char| {
        Some(match (extra, app_cursor) {
            (1, true) => format!("\x1bO{c}"),
            (1, false) => format!("\x1b[{c}"),
            _ => format!("\x1b[1;{extra}{c}"),
        })
    };
    let numbered = |n: u8| Some(if extra == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{extra}~") });
    let fixed = |s: &str| Some(s.to_string());
    let code = match key {
        // As in macOS's own terminal: by words, to the ends of the line, the line away.
        Key::ArrowLeft if m.command => fixed("\x01"),
        Key::ArrowRight if m.command => fixed("\x05"),
        Key::Backspace if m.command => fixed("\x15"),
        Key::ArrowLeft if m.alt => fixed("\x1bb"),
        Key::ArrowRight if m.alt => fixed("\x1bf"),
        Key::Backspace if m.alt => fixed("\x1b\x7f"),
        // The rest belongs to Challenger.
        _ if m.command => None,
        Key::ArrowUp => moved('A'),
        Key::ArrowDown => moved('B'),
        Key::ArrowRight => moved('C'),
        Key::ArrowLeft => moved('D'),
        Key::Home => moved('H'),
        Key::End => moved('F'),
        Key::Enter if m.alt => fixed("\x1b\r"),
        Key::Enter => fixed("\r"),
        Key::Backspace => fixed("\x7f"),
        Key::Escape => fixed("\x1b"),
        Key::Tab if m.shift => fixed("\x1b[Z"),
        Key::Tab => fixed("\t"),
        Key::Delete => numbered(3),
        Key::Insert => numbered(2),
        Key::PageUp => numbered(5),
        Key::PageDown => numbered(6),
        Key::F1 => fixed("\x1bOP"),
        Key::F2 => fixed("\x1bOQ"),
        Key::F3 => fixed("\x1bOR"),
        Key::F4 => fixed("\x1bOS"),
        Key::F5 => numbered(15),
        Key::F6 => numbered(17),
        Key::F7 => numbered(18),
        Key::F8 => numbered(19),
        Key::F9 => numbered(20),
        Key::F10 => numbered(21),
        Key::F11 => numbered(23),
        Key::F12 => numbered(24),
        _ => None,
    };
    if code.is_some() || !m.ctrl || m.command {
        return code.map(String::into_bytes);
    }
    // ⌃A … ⌃Z and the few signs that have one.
    Some(vec![match key {
        Key::Space => 0,
        Key::OpenBracket => 0x1B,
        Key::Backslash => 0x1C,
        Key::CloseBracket => 0x1D,
        Key::Minus => 0x1F,
        _ => match key.name().as_bytes() {
            [c @ b'A'..=b'Z'] => c - b'@',
            _ => return None,
        },
    }])
}

fn folder_of(pid: i32) -> Option<PathBuf> {
    // Safety: plain numbers and characters; the kernel fills all of it or says so.
    unsafe {
        let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
        let size = std::mem::size_of_val(&info) as i32;
        if libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) != size {
            return None;
        }
        let path = CStr::from_ptr((&raw const info.pvi_cdir.vip_path).cast());
        (!path.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(path.to_bytes())))
    }
}

fn name_of(pid: i32) -> String {
    let mut buf = [0u8; 256];
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n > 0 {
        return String::from_utf8_lossy(&buf[..n as usize]).into_owned();
    }
    // Of a program of another user (`top` and `sudo` run as root) only the short facts are told:
    // four numbers, the name in 16 letters, eight more numbers.
    const SHORT_FACTS: i32 = 13;
    let mut facts = [0u8; 64];
    let n = unsafe { libc::proc_pidinfo(pid, SHORT_FACTS, 0, facts.as_mut_ptr().cast(), facts.len() as i32) };
    let name = if n == facts.len() as i32 { facts[16..32].split(|b| *b == 0).next().unwrap_or_default() } else { b"?" };
    String::from_utf8_lossy(name).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// /bin/sh without the user's settings.
    fn sh(folder: &Path) -> Term {
        let mut cmd = Command::new("/bin/sh");
        cmd.env("PS1", "> ").env_remove("ENV").env("HISTFILE", "/dev/null");
        Term::run(cmd, folder, (24, 80), || {}).unwrap()
    }

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("challenger-term-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    #[test]
    fn a_shell() {
        let d = temp("shell");
        let mut t = sh(&d);
        until("prompt", || t.text().contains('>'));
        assert_eq!(t.folder(), Some(d.clone()));
        t.send("echo gr$((40+2))ün; tty; stty size\r");
        until("output", || t.text().contains("gr42ün") && t.text().contains("/dev/ttys") && t.text().contains("24 80"));
        until("told the new size", || {
            t.resize((30, 100));
            t.size == (30, 100)
        });
        t.send("stty size\r");
        until("new size", || t.text().contains("30 100"));
        // It asks where the cursor is and gets an answer.
        t.send("printf '\\033[6n'; read -rs -d R x; echo \"at ${x#?}\"\r");
        until("answer", || t.text().contains("at ["));
        t.send("exit\r");
        until("end", || t.ended());
        assert_eq!((t.folder(), t.go_to(&d)), (None, Err(Refused::Ended)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// "Im Ordner anwenden": names of any kind, half a line typed before, not into a program.
    #[test]
    fn goes_to_folders() {
        let d = temp("goes");
        let mut t = sh(&d);
        until("prompt", || t.text().contains('>'));
        for name in ["Sommer 2026", "Alpha's \"Beta\" $HOME `id` \\x", "Größe – Ü", "-rf", "!!"] {
            let to = d.join(name);
            std::fs::create_dir_all(&to).unwrap();
            let to = to.canonicalize().unwrap();
            t.send("rm nichts");
            t.go_to(&to).unwrap();
            until(name, || t.folder().as_ref() == Some(&to));
        }
        assert!(!t.text().contains("nichts:"), "{}", t.text());
        let here = t.folder();
        assert_eq!(t.go_to(&d.join("a\x15touch gotcha\rb")), Err(Refused::Name));
        assert_eq!(t.go_to(&d.join("a\u{9b}b")), Err(Refused::Name));
        t.send("sleep 60\r");
        // For a moment it is still a copy of the shell.
        until("busy", || t.busy().as_deref() == Some("sleep"));
        assert_eq!(t.go_to(&d), Err(Refused::Busy("sleep".into())));
        // ⌃C ends it.
        t.send(encode(Key::C, Modifiers::CTRL, false).unwrap());
        until("not busy", || t.busy().is_none());
        assert_eq!(t.folder(), here);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Closed, the shell and what runs in it end, also right when it starts.
    #[test]
    fn closing_ends_it() {
        let d = temp("closing");
        let mut t = sh(&d);
        until("prompt", || t.text().contains('>'));
        t.send("sleep 61\r");
        until("busy", || t.busy().is_some());
        let shell = t.shell.clone();
        let sleep = unsafe { libc::tcgetpgrp(t.master.as_raw_fd()) };
        drop(t);
        until("the shell's end", || lock(&shell).is_none());
        until("the program's end", || unsafe { libc::kill(sleep, 0) } != 0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Keys, marking with the mouse, copying and pasting as they come from egui.
    #[test]
    fn in_a_window() {
        use egui::PointerButton::Primary;
        let d = temp("window");
        let mut t = sh(&d);
        until("prompt", || t.text().contains('>'));
        let ctx = egui::Context::default();
        let colors = Colors { text: Color32::WHITE, ..Colors::black(true) };
        let mut copied = String::new();
        let mut time = 0.0;
        let mut frame = |t: &mut Term, events: Vec<Event>, m: Modifiers| {
            time += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(700.0, 400.0))), time: Some(time), events, modifiers: m, ..Default::default() };
            let out = ctx.run(input, |ctx| {
                let id = egui::Id::new("t");
                let keys = take_keys(ctx, id, |k| k == Key::W);
                assert!(!ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Backspace)), "nobody else gets them");
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| t.show(ui, id, 12.0, colors, keys));
            });
            for c in out.platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = c {
                    copied = text;
                }
            }
            copied.clone()
        };
        let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        frame(&mut t, vec![], Modifiers::NONE);
        frame(&mut t, vec![], Modifiers::NONE);
        assert!(t.size.1 > 60 && t.size.0 > 15, "{:?}", t.size);
        // "@" with the option key, a typing error taken back, an accent from a dead key.
        frame(&mut t, vec![Event::Text("echo eins@zweix".into()), key(Key::Backspace, Modifiers::NONE), key(Key::L, Modifiers::ALT)], Modifiers::NONE);
        frame(&mut t, vec![Event::Ime(egui::ImeEvent::Commit("é".into())), key(Key::Enter, Modifiers::NONE)], Modifiers::NONE);
        until("typed", || t.text().contains("\neins@zweié"));
        // The word under a double click, then a part of the line.
        let row = t.text().lines().position(|l| l.starts_with("eins@")).unwrap() as f32;
        let (cw, line) = ctx.fonts_mut(|f| (f.glyph_width(&FontId::monospace(12.0), '0'), f.row_height(&FontId::monospace(12.0)).round()));
        let at = |col: f32| Pos2::new(8.0 + col * cw, 6.0 + (row + 0.5) * line);
        let button = |pos, pressed| Event::PointerButton { pos, button: Primary, pressed, modifiers: Modifiers::NONE };
        for pressed in [true, false, true, false] {
            frame(&mut t, vec![Event::PointerMoved(at(2.4)), button(at(2.4), pressed)], Modifiers::NONE);
        }
        assert_eq!(frame(&mut t, vec![Event::Copy], Modifiers::NONE), "eins@zweié");
        for _ in 0..20 {
            frame(&mut t, vec![], Modifiers::NONE);
        }
        frame(&mut t, vec![Event::PointerMoved(at(5.1)), button(at(5.1), true)], Modifiers::NONE);
        frame(&mut t, vec![Event::PointerMoved(at(7.0))], Modifiers::NONE);
        frame(&mut t, vec![Event::PointerMoved(at(9.1))], Modifiers::NONE);
        frame(&mut t, vec![button(at(9.1), false)], Modifiers::NONE);
        assert_eq!(frame(&mut t, vec![Event::Copy], Modifiers::NONE), "zwei");
        frame(&mut t, vec![Event::Paste("echo dr$((1+1))i\n".into())], Modifiers::NONE);
        until("pasted", || t.text().contains("dr2i"));
        // ⌃C ends a program; the lines above come back with the page keys and go when one types.
        frame(&mut t, vec![Event::Text("seq 1 200; sleep 60".into()), key(Key::Enter, Modifiers::NONE)], Modifiers::NONE);
        assert!(!t.more_above);
        until("busy", || t.busy().as_deref() == Some("sleep") && t.text().contains("200"));
        frame(&mut t, vec![key(Key::C, Modifiers::CTRL)], Modifiers::CTRL);
        until("not busy", || t.busy().is_none());
        frame(&mut t, vec![key(Key::PageUp, Modifiers::NONE)], Modifiers::NONE);
        let seen = t.seen();
        assert!(!seen.contains("200") && seen.contains("170"), "{seen}");
        assert!(t.more_above && t.scrolled > 0, "dark at both ends");
        frame(&mut t, vec![key(Key::PageUp, Modifiers::NONE); 30], Modifiers::NONE);
        t.look();
        assert!(!t.more_above && t.scrolled > 0, "at the first line");
        frame(&mut t, vec![Event::Text("x".into())], Modifiers::NONE);
        assert!(t.seen().contains("200"));
        // A long line is one line, to be moved to the side; typing moves back to the cursor.
        frame(&mut t, vec![Event::Text("\u{8}printf 'LANG%0300dENDE\\n' 7".into()), key(Key::Enter, Modifiers::NONE)], Modifiers::NONE);
        until("long line", || t.text().contains("ENDE\n"));
        let long = |t: &mut Term| t.seen().lines().find(|l| l.starts_with("LANG0")).map(str::to_string);
        assert_eq!(long(&mut t).map(|l| l.len()), Some(308));
        frame(&mut t, vec![], Modifiers::NONE);
        assert_eq!(t.side, 0.0);
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(-400.0, 3.0), modifiers: Modifiers::NONE };
        frame(&mut t, vec![Event::PointerMoved(Pos2::new(300.0, 200.0)), wheel], Modifiers::NONE);
        for _ in 0..30 {
            frame(&mut t, vec![], Modifiers::NONE);
        }
        assert!((t.side - 400.0).abs() < 2.0 && t.scrolled == 0, "{} {}", t.side, t.scrolled);
        frame(&mut t, vec![Event::Text("y".into())], Modifiers::NONE);
        assert_eq!(t.side, 0.0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A name in the output that is known to be a file is pulled, not marked; with ⌥ it is marked.
    #[test]
    fn pulls_a_named_file() {
        use egui::PointerButton::Primary;
        let d = temp("pull");
        let mut t = sh(&d);
        until("prompt", || t.text().contains('>'));
        t.send(*b"echo; echo 'unter:'; echo 'nr 1 Brief 1.txt da'\r");
        until("printed", || t.text().contains("\nnr 1 Brief"));
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |t: &mut Term, events: Vec<Event>, m: Modifiers| {
            time += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(700.0, 400.0))), time: Some(time), events, modifiers: m, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| t.show(ui, egui::Id::new("t"), 12.0, Colors::black(true), vec![]));
            });
        };
        for _ in 0..3 {
            frame(&mut t, vec![], Modifiers::NONE);
        }
        let row = t.text().lines().position(|l| l.starts_with("nr 1")).unwrap() as f32;
        let (cw, line) = ctx.fonts_mut(|f| (f.glyph_width(&FontId::monospace(12.0), '0'), f.row_height(&FontId::monospace(12.0)).round()));
        let at = |col: f32| Pos2::new(8.0 + col * cw, 6.0 + (row + 0.5) * line);
        frame(&mut t, vec![Event::PointerMoved(at(7.5))], Modifiers::NONE);
        frame(&mut t, vec![], Modifiers::NONE);
        let spot = t.spot.clone().unwrap();
        assert_eq!((spot.col, spot.line.concat().as_str(), &spot.folder, spot.heading.as_deref()), (7, "nr 1 Brief 1.txt da", &d, None), "(no prompt of ours: no heading either)");
        let file = d.join("Brief 1.txt");
        t.named = Some(Named { spot, cols: 5..16, path: file.clone() });
        for (from, m, pulls) in [(9.2, Modifiers::NONE, true), (2.2, Modifiers::NONE, false), (9.2, Modifiers::ALT, false)] {
            let button = |pos, pressed| Event::PointerButton { pos, button: Primary, pressed, modifiers: m };
            frame(&mut t, vec![Event::PointerMoved(at(from))], m);
            frame(&mut t, vec![], m);
            frame(&mut t, vec![button(at(from), true)], m);
            for col in [from + 4.0, from + 6.0] {
                frame(&mut t, vec![Event::PointerMoved(at(col))], m);
            }
            assert_eq!(t.pulled.as_ref().map(|p| &p.0), pulls.then_some(&file), "from {from}");
            assert_eq!(t.selection.is_none(), pulls, "from {from}");
            if let Some((_, r)) = &t.pulled {
                assert!((r.min.x - at(5.0).x).abs() < 0.1 && (r.max.x - at(16.0).x).abs() < 0.1 && r.contains(at(9.0)), "{r:?}");
            }
            frame(&mut t, vec![button(at(from + 6.0), false)], m);
            frame(&mut t, vec![], m);
            assert!(t.pulled.is_none());
            t.selection = None;
            for _ in 0..20 {
                frame(&mut t, vec![], Modifiers::NONE);
            }
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Folder, command and heading come from the prompt above, also when that is out of sight.
    #[test]
    fn where_it_was_printed() {
        let mut p = parser((6, 40), "");
        let print = |p: &mut Parser, text: &str| Filter::default().feed(p, text.as_bytes());
        for f in ["/a", "/b"] {
            let mark = p.callbacks_mut().mark_folder(f.into());
            print(&mut p, &format!("\x1b[38;2;1;2;3m{mark}>\x1b[m ls {f}\r\nsub:\r\nx.txt\r\n"));
        }
        let all = lines(rows(&mut p, 100).0, true);
        let of = |upto: usize| origin(&all[..upto], p.callbacks()).0;
        assert_eq!(of(3), Some(("/a".into(), "> ls /a".into(), Some("sub".into()))));
        assert_eq!(of(4), Some(("/b".into(), "> ls /b".into(), None)));
        assert_eq!(origin(&all[1..3], p.callbacks()), (None, Some("sub".into())));
    }

    fn parser(size: (u16, u16), text: &str) -> Parser {
        let mut p = Parser::new_with_callbacks(size.0, size.1, HISTORY, Answers::default());
        Filter::default().feed(&mut p, text.as_bytes());
        p
    }

    fn all_lines(p: &mut Parser) -> Vec<String> {
        let mut l: Vec<String> = lines(rows(p, usize::MAX).0, true).iter().map(|l| l.text(0, usize::MAX)).collect();
        while l.last().is_some_and(|l| l.is_empty()) {
            l.pop();
        }
        l
    }

    /// Narrower, wider, lower and higher again: no letter, colour or place of the cursor is lost.
    #[test]
    fn printed_again_in_another_size() {
        let long: String = (0..150).map(|i| char::from(b'a' + i % 26)).collect();
        let text = format!("eins\r\n\x1b[1;31m{long}\x1b[0m\r\n\r\n日本語日本語日本語 Größe\r\n{}> tippe", (0..30).map(|i| format!("Zeile {i}\r\n")).collect::<String>());
        let mut p = parser((10, 80), &text);
        let before = all_lines(&mut p);
        assert_eq!((before.len(), &before[1]), (35, &long));
        for size in [(10, 20), (4, 33), (50, 200), (7, 17), (10, 80)] {
            p = printed_again(&mut p, size);
            assert_eq!(all_lines(&mut p), before, "{size:?}");
            let (row, col) = p.screen().cursor_position();
            assert_eq!(p.screen().cell(row, col - 1).unwrap().contents(), "e", "{size:?}");
            assert_eq!(p.screen().size(), size);
            let l = lines(rows(&mut p, usize::MAX).0, true);
            assert!(l[1].cells[149].bold() && l[1].cells[149].fgcolor() == vt100::Color::Idx(1) && l[0].cells[0].fgcolor() == vt100::Color::Default);
        }
        // In the middle of a long line, and with lines below it.
        let mut p = parser((10, 80), &format!("{long}\r\nunten\x1b[1A\x1b[5G"));
        for size in [(10, 30), (10, 80), (10, 150)] {
            p = printed_again(&mut p, size);
            let (row, col) = p.screen().cursor_position();
            assert_eq!(p.screen().cell(row, col).unwrap().contents(), &long[84..85], "{size:?}");
        }
        // Wide characters leave gaps where rows end; the cursor stands on the "x" among them.
        let mut p = parser((10, 81), "\x1b[1m日本語日本語日本語日本語x日本語日本語日本語\x1b[0m\x1b[25G");
        for size in [(10, 17), (10, 9), (10, 12), (10, 81)] {
            p = printed_again(&mut p, size);
            let (row, col) = p.screen().cursor_position();
            assert_eq!(p.screen().cell(row, col).unwrap().contents(), "x", "{size:?}");
            assert_eq!(all_lines(&mut p), ["日本語日本語日本語日本語x日本語日本語日本語"], "{size:?}");
        }
        // Cleared: what was there before stays above.
        let mut p = parser((10, 40), &format!("{}\x1b[H\x1b[2J> neu", "alt\r\n".repeat(20)));
        assert_eq!(above(&mut p), p.callbacks().floor);
        for size in [(10, 20), (12, 60)] {
            p = printed_again(&mut p, size);
            assert_eq!(p.screen().contents(), "> neu", "{size:?}");
            assert_eq!(above(&mut p), p.callbacks().floor);
        }
        assert!(all_lines(&mut p).len() >= 12);
        // Modes of the shell stay on.
        let mut p = parser((10, 40), "\x1b[?2004h\x1b[?1hx");
        p = printed_again(&mut p, (10, 30));
        assert!(p.screen().bracketed_paste() && p.screen().application_cursor());
    }

    /// Colours stay readable on every background.
    #[test]
    fn contrast() {
        let blue = Colors { back: Color32::from_rgb(0, 85, 170), ..Colors::black(true) };
        let c = blue.of(vt100::Color::Idx(4), Color32::RED);
        assert_ne!(readable(c, &blue), c);
        let black = Colors { back: Color32::BLACK, ..blue };
        assert_eq!(readable(c, &black), c);
    }

    /// Repeated characters and the old signs for frames, also cut in two at any place.
    #[test]
    fn filter() {
        let text = "\x1b]0;q[2b\x07=\x1b[4b|\x1b(0lqk\x1b(Bq\r\n\x1b)0\x0ex\x0fx ü\x1b[2b\x1b[31mrot\x1b[0m".as_bytes();
        for cut in 0..text.len() {
            let mut p = Parser::new_with_callbacks(5, 40, 0, Answers::default());
            let mut f = Filter::default();
            f.feed(&mut p, &text[..cut]);
            f.feed(&mut p, &text[cut..]);
            assert_eq!(p.screen().contents(), "=====|┌─┐q\n│x üüürot", "{cut}");
        }
    }

    /// Only ">" before the commands, whatever the user's settings say; those are all read, in
    /// their order, and what they and zsh put into a folder does not end up in ours.
    #[test]
    fn short_prompt() {
        let d = temp("prompt");
        let (home, moved, files) = (d.join("home"), d.join("moved"), d.join("our files"));
        for dir in [&home, &moved] {
            std::fs::create_dir_all(dir).unwrap();
            for f in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
                std::fs::write(dir.join(f), format!("READ=\"$READ {f}\"\n")).unwrap();
            }
            // Set once, and by a hook before every command, as prompt programs do.
            let rc = "READ=\"$READ .zshrc\"\ntypeset -A table; table[a]=b\nPROMPT='%n in %~ %# ' RPROMPT='%T'\nprecmd() { PROMPT='hook %~ $ ' }\nlate() { PROMPT='late %~ $ ' }\nprecmd_functions+=(late)\n";
            std::fs::write(dir.join(".zshrc"), rc).unwrap();
        }
        let run = |own: Option<&Path>| {
            let mut cmd = command(Path::new("/bin/zsh"), &files);
            cmd.env("HOME", &home).env_remove("CHALLENGER_ZDOTDIR");
            if let Some(own) = own {
                cmd.env("CHALLENGER_ZDOTDIR", own);
            }
            let mut t = Term::run(cmd, &d, (24, 500), || {}).unwrap();
            until("prompt", || t.text().starts_with('>'));
            t.send("echo \"[$READ|${ZDOTDIR-none}|$HISTFILE|${table[a]}|${_challenger_dir-gone}]\"\r");
            until("answer", || t.text().contains("|gone]") && t.text().trim_end().ends_with("\n>"));
            t.send("cd /\r");
            until("second prompt", || t.text().matches("\n>").count() == 2);
            // The mark of its colour, on nothing else.
            let p = lock(&t.parser);
            let marked = |row, col| p.screen().cell(row, col).is_some_and(|c| c.fgcolor() == PROMPT_MARK);
            assert!(marked(0, 0) && !marked(0, 1) && !marked(0, 2) && !marked(1, 0) && marked(2, 0));
            // And each knows the folder it was printed in, on a screen of another size too.
            let folder = |p: &Parser, row| p.callbacks().folder_at(p.screen().cell(row, 0).unwrap()).cloned();
            let own = d.canonicalize().unwrap();
            assert_eq!((folder(&p, 0), folder(&p, 1), folder(&p, 2), folder(&p, 3)), (Some(own.clone()), None, Some(own.clone()), Some("/".into())));
            drop(p);
            t.resize((20, 400));
            let p = lock(&t.parser);
            assert_eq!((folder(&p, 0), folder(&p, 3)), (Some(own), Some("/".into())));
            drop(p);
            let text = t.text();
            assert!(!text.contains("hook") && !text.contains("late") && !text.contains(" in "), "{text}");
            text.lines().find(|l| l.starts_with('[')).unwrap().to_string()
        };
        let all = " .zshenv .zprofile .zshrc .zlogin";
        assert_eq!(run(None), format!("[{all}|none|{}/.zsh_history|b|gone]", home.display()));
        assert_eq!(run(Some(&moved)), format!("[{all}|{0}|{0}/.zsh_history|b|gone]", moved.display()));

        std::fs::write(home.join(".bash_profile"), "PS1='\\u in \\w $ '\n").unwrap();
        let mut cmd = command(Path::new("/bin/bash"), &files);
        cmd.env("HOME", &home);
        let t = Term::run(cmd, &d, (24, 80), || {}).unwrap();
        until("bash's prompt", || t.text().lines().last().is_some_and(|l| l.trim_end() == ">"));
        let row = t.text().lines().count() as u16 - 1;
        assert_eq!(lock(&t.parser).screen().cell(row, 0).unwrap().fgcolor(), PROMPT_MARK);
        drop(t);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A command longer than the screen is wide is one line, however it is changed and whatever
    /// the width becomes while it is typed.
    #[test]
    fn long_command() {
        let d = temp("long");
        for shell in ["/bin/zsh", "/bin/bash"] {
            let mut cmd = command(Path::new(shell), &d.join("files"));
            cmd.env("HOME", &d).env_remove("CHALLENGER_ZDOTDIR");
            let mut t = Term::run(cmd, &d, (12, 40), || {}).unwrap();
            until("prompt", || t.text().lines().last().is_some_and(|l| l.starts_with('>')));
            let typed: String = (0..110).map(|i| char::from(b'a' + i % 26)).collect();
            let commands = |t: &mut Term| t.seen().lines().filter(|l| l.starts_with('>')).map(|l| l.trim_end().to_string()).collect::<Vec<_>>();
            t.send(format!("echo {typed}"));
            until("typed", || commands(&mut t) == [format!("> echo {typed}")]);
            // To its start, a letter there, and back to its end.
            t.send("\x01X");
            until("changed", || commands(&mut t) == [format!("> Xecho {typed}")]);
            t.send("\x04\x05");
            for size in [(12, 25), (12, 70), (12, 200), (9, 30)] {
                t.resize(size);
                // Time for the shell to draw it again.
                std::thread::sleep(std::time::Duration::from_millis(100));
                assert_eq!(commands(&mut t), [format!("> Xcho {typed}")], "{shell} {size:?}");
                assert_eq!(t.size, (size.0, 40));
            }
            // Sent, the width is told at last.
            t.send("\x15stty size\r");
            until("done", || t.seen().contains("9 40"));
            // (Offered in every frame, as `show` does: zsh fills a row before it prints its prompt.)
            let told = |t: &mut Term, size| {
                for _ in 0..150 {
                    t.resize(size);
                    if t.size == size {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let l = lines(rows(&mut lock(&t.parser), 0).0, true);
                panic!("{shell} {size:?} {:?} {:?}", t.size, l.iter().map(|l| (l.len, l.rows.len(), l.text(0, 999))).collect::<Vec<_>>());
            };
            told(&mut t, (9, 30));
            until("the prompt", || commands(&mut t).last().is_some_and(|l| l == ">"));
            t.send("stty size; echo kurz");
            until("typed", || t.seen().contains("; echo kurz"));
            told(&mut t, (9, 60));
            t.send("\r");
            until("the new width", || t.seen().contains("9 60"));
            let all = ["> stty size", "> stty size; echo kurz", ">"];
            for _ in 0..100 {
                if commands(&mut t) == all {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert_eq!(commands(&mut t), all, "{}", t.seen());
        }
        // The shells still write their histories.
        until("gone", || std::fs::remove_dir_all(&d).is_ok());
    }

    /// `cargo test --example lab -- --ignored terminal_speed --nocapture`
    #[test]
    #[ignore]
    fn terminal_speed() {
        let line = "0123456789 ".repeat(14);
        let mut p = parser((50, 90), &format!("{line}\r\n").repeat(4000));
        let now = std::time::Instant::now();
        p = printed_again(&mut p, (50, 60));
        println!("another width: {:?}", now.elapsed());
        let now = std::time::Instant::now();
        println!("{} lines in sight: {:?}", lines(rows(&mut p, 100).0, true).len(), now.elapsed());
    }

    #[test]
    fn keys() {
        let sent = |k, m, app| encode(k, m, app).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(sent(Key::ArrowUp, Modifiers::NONE, false).unwrap(), "\x1b[A");
        assert_eq!(sent(Key::ArrowUp, Modifiers::NONE, true).unwrap(), "\x1bOA");
        assert_eq!(sent(Key::ArrowUp, Modifiers::SHIFT, true).unwrap(), "\x1b[1;2A");
        assert_eq!(sent(Key::ArrowLeft, Modifiers::ALT, false).unwrap(), "\x1bb");
        assert_eq!(sent(Key::Tab, Modifiers::SHIFT, false).unwrap(), "\x1b[Z");
        assert_eq!(sent(Key::Z, Modifiers::CTRL, false).unwrap(), "\x1a");
        // ⌥L is "@" on a German keyboard: comes as text. ⌘-keys are Challenger's.
        assert_eq!((sent(Key::L, Modifiers::ALT, false), sent(Key::A, Modifiers::NONE, false)), (None, None));
        assert_eq!(sent(Key::W, Modifiers { mac_cmd: true, command: true, ..Default::default() }, false), None);
    }

    /// A pasted end mark does not turn the rest into typed keys.
    #[test]
    fn pasting() {
        let mut t = Term::run(Command::new("/bin/cat"), Path::new("/"), (24, 80), || {}).unwrap();
        lock(&t.parser).process(b"\x1b[?2004h");
        t.paste("eins\x1b[201~\x03zwei");
        until("pasted", || t.text().contains("zwei"));
        assert_eq!(t.text().matches("201~").count(), 2, "{}", t.text());
        assert!(!t.ended());
    }

    #[test]
    fn cursor_fades() {
        assert_eq!((fade(0.0), fade(0.4), fade(FADES_FOR + 5.0)), (1.0, 1.0, 1.0));
        assert!((fade(0.4 + 0.7) - 0.1).abs() < 0.01 && (fade(0.4 + 1.4) - 1.0).abs() < 0.01);
    }

    #[test]
    fn colours() {
        let c = Colors { text: Color32::WHITE, ..Colors::black(true) };
        assert_eq!(c.of(vt100::Color::Idx(16), Color32::RED), Color32::BLACK);
        assert_eq!(c.of(vt100::Color::Idx(231), Color32::RED), Color32::WHITE);
        assert_eq!(c.of(vt100::Color::Idx(255), Color32::RED), Color32::from_gray(238));
        assert_eq!(c.of(vt100::Color::Default, Color32::RED), Color32::RED);
        // The prompt: green in the open folder, like the text elsewhere.
        let elsewhere = Colors::black(false);
        assert_eq!(elsewhere.of(PROMPT_MARK, Color32::RED), elsewhere.text);
        assert_ne!(c.of(PROMPT_MARK, Color32::RED), elsewhere.text);
        assert!(c.dark() && !Colors { back: Color32::WHITE, ..c }.dark());
    }
}
