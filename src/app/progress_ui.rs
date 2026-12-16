//! The window shown while copying / moving / deleting, packing, unpacking and for transfers from and
//! to servers: a ring with the percentage on the left; what happens, the amount, the speed, the time
//! left and a bar on the right. Folded (`MINI`) only a bar and the percentage are left.
//!
//! It is a macOS window of its own, one for the jobs of all Challenger windows: the running ones
//! below each other, the waiting ones as short rows. Every window hands in its jobs with each frame
//! (`post`) and gets back what the user wants to stop; `panel` draws them (`app/windows.rs` keeps
//! the window, `mac.rs` places it).
//!
//! The first time it opens like the windows inside Challenger's (`popup::POPPING`): a picture of it
//! flows out of the button in the window the job belongs to (`opens_in`), then the real one stands
//! in its place. Where that cannot be seen, and when it closes, it fades.

use super::*;
use eframe::egui::{ViewportBuilder, ViewportCommand, ViewportId};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// What the window shows of a running job.
pub(super) struct Work {
    pub job: Kind,
    /// Tells the job from the one that ran before it.
    pub started: Instant,
    pub title: &'static str,
    /// Headline with a `{}` for each of `values`; names (`true`) are coloured.
    pub what: &'static str,
    pub values: Vec<(String, bool)>,
    /// Done and in all; without bytes the files count.
    pub bytes: (u64, u64),
    pub files: (u64, u64),
    /// The amounts are not known yet.
    pub counting: bool,
    /// A last step after everything is done ("Archiv wird abgeschlossen …"), else empty.
    pub phase: &'static str,
    /// The file being worked on.
    pub current: String,
    /// What else there is to say after the number of files.
    pub notes: Vec<String>,
    pub cancelling: bool,
}

/// Of each kind but transfers one job runs at a time; the others wait.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    /// Copying, moving, deleting.
    Copy,
    Pack,
    Unpack,
    /// To or from a server.
    Transfer,
}

/// A job that has not started yet.
pub(super) struct Waiting {
    pub job: Kind,
    /// Its number in the `Queue`.
    pub id: usize,
    pub what: &'static str,
    pub values: Vec<(String, bool)>,
}

/// What the user wants to stop.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Stop {
    Running(Kind, Instant),
    Waiting(Kind, usize),
    All,
}

/// Jobs waiting for their turn. Each keeps its number: the window shows what was there a moment
/// ago, and the cross must not take the next one off when the first has just started.
pub(super) struct Queue<T> {
    next: usize,
    items: VecDeque<(usize, T)>,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Queue { next: 0, items: VecDeque::new() }
    }
}

impl<T> Queue<T> {
    pub fn push_back(&mut self, item: T) {
        self.items.push_back((self.next, item));
        self.next += 1;
    }
    pub fn pop_front(&mut self) -> Option<T> {
        self.items.pop_front().map(|(_, item)| item)
    }
    pub fn iter(&self) -> impl Iterator<Item = (usize, &T)> {
        self.items.iter().map(|(id, item)| (*id, item))
    }
    pub fn remove(&mut self, id: usize) {
        self.items.retain(|(i, _)| *i != id);
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

type Words = (&'static str, Vec<(String, bool)>);

/// Headline of a copy job (see `Work::what`).
pub(super) fn copy_words(kind: JobKind, count: usize, from: Option<&Path>, to: &Path) -> Words {
    let (from, to) = (from.map(|d| (display_name(d), true)), (display_name(to), true));
    let n = (fsops::group_thousands(count as u64), false);
    match (kind, count, from) {
        (JobKind::Copy, 1, Some(d)) => ("1 Element von {} nach {} kopieren", vec![d, to]),
        (JobKind::Copy, _, Some(d)) => ("{} Elemente von {} nach {} kopieren", vec![n, d, to]),
        (JobKind::Copy, _, None) => ("{} Elemente nach {} kopieren", vec![n, to]),
        (JobKind::Move, 1, Some(d)) => ("1 Element von {} nach {} verschieben", vec![d, to]),
        (JobKind::Move, _, Some(d)) => ("{} Elemente von {} nach {} verschieben", vec![n, d, to]),
        (JobKind::Move, _, None) => ("{} Elemente nach {} verschieben", vec![n, to]),
        (JobKind::Delete, 1, Some(d)) => ("1 Element aus {} endgültig löschen", vec![d]),
        (JobKind::Delete, _, Some(d)) => ("{} Elemente aus {} endgültig löschen", vec![n, d]),
        (JobKind::Delete, _, None) => ("{} Elemente endgültig löschen", vec![n]),
    }
}

pub(super) fn pack_words(count: usize, from: Option<&Path>, target: &Path) -> Words {
    let target = (fsops::shown_name(target), true);
    let n = (fsops::group_thousands(count as u64), false);
    match (from.map(|d| (display_name(d), true)), count) {
        (Some(d), 1) => ("1 Element aus {} in {} packen", vec![d, target]),
        (Some(d), _) => ("{} Elemente aus {} in {} packen", vec![n, d, target]),
        (None, _) => ("{} Elemente in {} packen", vec![n, target]),
    }
}

pub(super) fn unpack_words(archive: &Path) -> Words {
    let into = archive.parent().map(display_name).unwrap_or_default();
    ("{} nach {} entpacken", vec![(fsops::shown_name(archive), true), (into, true)])
}

/// `server`: its name.
pub(super) fn transfer_words(upload: bool, server: String) -> Words {
    (if upload { "Hochladen auf \"{}\"" } else { "Herunterladen von \"{}\"" }, vec![(server, true)])
}

impl Work {
    /// The amounts are known: something can be told about how far it is.
    fn known(&self) -> bool {
        !self.counting && self.amount().1 > 0
    }

    /// How much is done, 0 to 1.
    fn part(&self) -> f32 {
        let (done, total) = self.amount();
        let part = if total > 0 { (done as f64 / total as f64) as f32 } else { 0.0 };
        // 100 % only in the last step.
        part.clamp(0.0, if self.phase.is_empty() { 0.99 } else { 1.0 })
    }

    fn amount(&self) -> (u64, u64) {
        if self.bytes.1 > 0 {
            self.bytes
        } else {
            self.files
        }
    }
}

/// Speed of a job, from what was done in the last seconds.
#[derive(Default)]
pub(super) struct Meter {
    /// Time and amount done, oldest first.
    seen: VecDeque<(f64, u64)>,
    /// When the shown speed was worked out, and the speed: a new one only twice a second, so the
    /// numbers can be read.
    shown: Option<(f64, f64)>,
}

impl Meter {
    const SPAN: f64 = 4.0;

    /// Amount per second; None until there is something to tell from.
    fn speed(&mut self, now: f64, done: u64) -> Option<f64> {
        if self.seen.back().is_some_and(|(_, d)| *d > done) {
            // Another job.
            *self = Meter::default();
        }
        if self.seen.back().is_none_or(|(t, _)| now - t >= 0.1) {
            self.seen.push_back((now, done));
        }
        while self.seen.len() > 2 && now - self.seen[1].0 > Self::SPAN {
            self.seen.pop_front();
        }
        if let Some((at, v)) = self.shown.filter(|(at, _)| now - at < 0.5) {
            let _ = at;
            return Some(v);
        }
        let (t0, d0) = *self.seen.front()?;
        if now - t0 < 0.7 {
            return None;
        }
        let v = (done - d0) as f64 / (now - t0);
        self.shown = Some((now, v));
        Some(v)
    }
}

/// "8 Sekunden", "3 Minuten", "1 Std. 20 Min."
fn time_left(secs: f64) -> String {
    let s = secs.max(1.0).ceil() as u64;
    match s {
        1 => t("1 Sekunde").to_string(),
        2..=20 => tf("{} Sekunden", &[&s]),
        21..=57 => tf("{} Sekunden", &[&(s.div_ceil(5) * 5)]),
        58..=89 => t("1 Minute").to_string(),
        90..=3569 => tf("{} Minuten", &[&((s + 30) / 60)]),
        _ => {
            let m = (s + 30) / 60;
            tf("{} Std. {} Min.", &[&(m / 60), &(m % 60)])
        }
    }
}

/// Long names keep their beginning and end.
fn shorten(name: &str, max: usize) -> String {
    let n = name.chars().count();
    if n <= max {
        return name.to_string();
    }
    let head: String = name.chars().take(max * 3 / 5).collect();
    let tail: String = name.chars().skip(n - max / 3).collect();
    format!("{head}…{tail}")
}

fn headline(what: &'static str, values: &[(String, bool)], size: f32, longest: usize) -> egui::text::LayoutJob {
    let font = FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    let mut values = values.iter();
    for (i, part) in t(what).split("{}").enumerate() {
        if i > 0 {
            if let Some((v, name)) = values.next() {
                let (v, color) = if *name { (shorten(v, longest), c_link()) } else { (v.clone(), c_text()) };
                job.append(&v, 0.0, egui::TextFormat::simple(font.clone(), color));
            }
        }
        job.append(part, 0.0, egui::TextFormat::simple(font.clone(), c_text()));
    }
    job.wrap.max_rows = 2;
    job
}

/// Challenger's blue from bright (0) to deep (1).
fn blue(k: f32) -> Color32 {
    let (a, b) = if dark() { ((64.0, 168.0, 255.0), (0.0, 103.0, 212.0)) } else { ((45.0, 145.0, 235.0), (0.0, 95.0, 184.0)) };
    let k = k.clamp(0.0, 1.0);
    let mix = |x: f32, y: f32| (x + (y - x) * k).round() as u8;
    Color32::from_rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn c_track() -> Color32 {
    pick((62, 66, 73), (221, 227, 235))
}

/// Ring filled clockwise from the top; None: a piece of it goes round (nothing known yet).
fn ring(ui: &Ui, rect: Rect, width: f32, part: Option<f32>) {
    let (p, c, r) = (ui.painter(), rect.center(), rect.width() / 2.0 - width / 2.0);
    // `k` goes once round from the top.
    let at = move |k: f32| {
        let a = k * std::f32::consts::TAU;
        c + vec2(a.sin(), -a.cos()) * r
    };
    // Drawn as a line like the blue part: `circle_stroke` lies half its width further out.
    p.add(egui::epaint::PathShape {
        points: (0..120).map(|i| at(i as f32 / 120.0)).collect(),
        closed: true,
        fill: Color32::TRANSPARENT,
        stroke: egui::epaint::PathStroke::new(width, c_track()),
    });
    let (from, len) = match part {
        Some(f) => (0.0, f),
        None => ((ui.input(|i| i.time) as f32 * 0.7).fract(), 0.22),
    };
    if len <= 0.0 {
        return;
    }
    let n = (len * 120.0).ceil().max(2.0) as usize;
    let points = (0..=n).map(|i| at(from + len * i as f32 / n as f32)).collect();
    let color = move |_: Rect, pos: egui::Pos2| {
        let d = pos - c;
        let k = (d.x.atan2(-d.y) / std::f32::consts::TAU - from).rem_euclid(1.0);
        // Just before the start (the line has a width): still the start.
        blue(if k > (1.0 + len) / 2.0 { 0.0 } else { k / len })
    };
    p.circle_filled(at(from), width / 2.0, blue(0.0));
    p.add(egui::epaint::PathShape {
        points,
        closed: false,
        fill: Color32::TRANSPARENT,
        stroke: egui::epaint::PathStroke::new_uv(width, color),
    });
    p.circle_filled(at(from + len), width / 2.0, blue(1.0));
}

/// Round bar, deep blue on the left, bright at its end.
fn bar(ui: &Ui, rect: Rect, part: f32) {
    let (p, h) = (ui.painter(), rect.height());
    p.rect_filled(rect, CornerRadius::same((h / 2.0) as u8), c_track());
    let (a, y) = (rect.min.x + h / 2.0, rect.center().y);
    let b = a + (rect.width() - h) * part;
    if part <= 0.0 {
        return;
    }
    p.circle_filled(pos2(a, y), h / 2.0, blue(1.0));
    if b - a > 0.5 {
        p.add(egui::epaint::PathShape {
            points: vec![pos2(a, y), pos2(b, y)],
            closed: false,
            fill: Color32::TRANSPARENT,
            stroke: egui::epaint::PathStroke::new_uv(h, move |_, pos| blue(1.0 - (pos.x - a) / (b - a))),
        });
        p.circle_filled(pos2(b, y), h / 2.0, blue(0.0));
    }
}

const TEXT: f32 = 392.0;

/// Of the buttons: with a bare `Sense::click` pressing one would drag what lies behind it, the window.
fn on_button() -> Sense {
    Sense::click_and_drag()
}

/// One running job; true when the user cancels it. `small`: one of several.
fn section(ui: &mut Ui, meter: &mut Meter, w: &Work, small: bool) -> bool {
    let (ring_size, ring_width) = if small { (96.0, 8.0) } else { (136.0, 10.0) };
    let (done, total) = w.amount();
    let (part, known) = (w.part(), w.known());
    let speed = if known { meter.speed(ui.input(|i| i.time), done) } else { None };
    if !known {
        // The piece of the ring moves.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
    let muted = |s: String| egui::RichText::new(s).color(c_muted()).size(12.0);
    let mut stop = false;
    ui.horizontal_top(|ui| {
        ui.add_space(16.0);
        let (r, _) = ui.allocate_exact_size(vec2(136.0, ring_size + if small { 4.0 } else { 10.0 }), Sense::hover());
        let r = Rect::from_center_size(r.center() + vec2(0.0, 3.0), vec2(ring_size, ring_size));
        ring(ui, r, ring_width, known.then_some(part));
        if known {
            let p = ui.painter();
            let percent = tf("{} %", &[&((part * 100.0).floor() as u32)]);
            if small {
                p.text(r.center(), Align2::CENTER_CENTER, percent, FontId::proportional(22.0), c_text());
            } else {
                p.text(r.center() - vec2(0.0, 8.0), Align2::CENTER_CENTER, percent, FontId::proportional(31.0), c_text());
                p.text(r.center() + vec2(0.0, 18.0), Align2::CENTER_CENTER, t("fertig"), FontId::proportional(13.0), c_muted());
            }
        }
        ui.add_space(26.0);
        ui.vertical(|ui| {
            ui.set_width(TEXT);
            let gap = if small { 5.0 } else { 12.0 };
            ui.add(egui::Label::new(headline(w.what, &w.values, if small { 13.5 } else { 14.5 }, 36)));
            ui.add_space(gap);
            let amount = if !known {
                t("Wird vorbereitet …").to_string()
            } else if w.bytes.1 > 0 {
                format!("{} / {}", fsops::size_human(done), fsops::size_human(total))
            } else {
                tf("{} / {} Dateien", &[&fsops::group_thousands(done), &fsops::group_thousands(total)])
            };
            ui.label(egui::RichText::new(amount).size(if small { 16.0 } else { 21.0 }));
            ui.add_space(if small { 1.0 } else { 3.0 });
            let line = match speed {
                _ if !w.phase.is_empty() => t(w.phase).to_string(),
                _ if !known => " ".to_string(),
                Some(v) if v >= 1.0 => {
                    let per_second = if w.bytes.1 > 0 { tf("{}/s", &[&fsops::size_human(v as u64)]) } else { tf("{} Dateien/s", &[&fsops::group_thousands(v as u64)]) };
                    let left = time_left((total - done.min(total)) as f64 / v);
                    tf("Tempo: {}  •  Restzeit: {}", &[&per_second, &left])
                }
                _ => t("Restzeit wird berechnet …").to_string(),
            };
            ui.label(egui::RichText::new(line).color(c_muted()).size(if small { 12.0 } else { 13.0 }));
            ui.add_space(if small { 7.0 } else { 12.0 });
            let (r, _) = ui.allocate_exact_size(vec2(TEXT, if small { 7.0 } else { 9.0 }), Sense::hover());
            bar(ui, r, if known { part } else { 0.0 });
            ui.add_space(if small { 4.0 } else { 9.0 });
            // A space keeps the line's height while there is no name.
            let current = if known && !w.current.is_empty() { w.current.clone() } else { " ".into() };
            if !small {
                ui.add(egui::Label::new(muted(current.clone())).truncate());
                ui.add_space(2.0);
            }
            ui.allocate_ui_with_layout(vec2(TEXT, 26.0), Layout::right_to_left(Align::Center), |ui| {
                if w.cancelling {
                    ui.label(t("Wird abgebrochen …"));
                    ui.add_space(6.0);
                    ui.add(egui::Spinner::new().size(14.0));
                } else if ui.add(egui::Button::new(t("Abbrechen")).sense(on_button()).min_size(vec2(92.0, if small { 24.0 } else { 26.0 }))).clicked() {
                    stop = true;
                }
                ui.add_space(8.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let mut line = vec![];
                    if small {
                        line.push(current);
                    } else {
                        // One file: its name is already there.
                        if known && w.bytes.1 > 0 && w.files.1 > 1 {
                            line.push(tf("{} von {} Dateien", &[&fsops::group_thousands(w.files.0), &fsops::group_thousands(w.files.1)]));
                        }
                        line.extend(w.notes.iter().cloned());
                    }
                    ui.add(egui::Label::new(muted(line.join("  ·  "))).truncate());
                });
            });
        });
        ui.add_space(12.0);
    });
    stop
}

/// A waiting job: its headline and a cross that takes it off the queue.
fn waiting_row(ui: &mut Ui, w: &Waiting) -> bool {
    let mut stop = false;
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        let (r, _) = ui.allocate_exact_size(vec2(132.0, 26.0), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, t("wartet"), FontId::proportional(12.0), c_muted());
        ui.add_space(28.0);
        ui.allocate_ui_with_layout(vec2(TEXT, 26.0), Layout::right_to_left(Align::Center), |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), on_button());
            if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(4), c_track());
            }
            let (c, d) = (r.center(), 4.0);
            let stroke = Stroke::new(1.4_f32, if resp.hovered() { c_text() } else { c_muted() });
            ui.painter().line_segment([c - vec2(d, d), c + vec2(d, d)], stroke);
            ui.painter().line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
            stop = resp.on_hover_text(t("Abbrechen")).clicked();
            ui.add_space(6.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(headline(w.what, &w.values, 13.0, 22)).truncate());
            });
        });
    });
    stop
}

/// Bar of a folded job; a piece of it goes along while nothing is known yet.
fn mini_bar(ui: &Ui, rect: Rect, w: &Work) {
    if w.known() {
        return bar(ui, rect, w.part());
    }
    ui.ctx().request_repaint_after(Duration::from_millis(33));
    bar(ui, rect, 0.0);
    let k = (ui.input(|i| i.time) as f32 * 0.7).fract();
    let (len, h) = (rect.width() * 0.25, rect.height());
    let from = rect.min.x + h / 2.0 + (rect.width() - h - len) * (1.0 - (k * std::f32::consts::TAU).cos()) / 2.0;
    let y = rect.center().y;
    ui.painter().line_segment([pos2(from, y), pos2(from + len, y)], Stroke::new(h, blue(0.5)));
    ui.painter().circle_filled(pos2(from, y), h / 2.0, blue(0.5));
    ui.painter().circle_filled(pos2(from + len, y), h / 2.0, blue(0.5));
}

/// The button that folds the window to bars and back.
fn fold_button(ui: &Ui, center: egui::Pos2, mini: bool) -> bool {
    let r = Rect::from_center_size(center, vec2(26.0, 22.0));
    let resp = ui.interact(r, ui.id().with("fold"), on_button());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(4), c_track());
    }
    let (c, d) = (r.center(), if mini { 1.0 } else { -1.0 });
    let stroke = Stroke::new(1.6_f32, if resp.hovered() { c_text() } else { c_muted() });
    ui.painter().add(egui::Shape::line(vec![c + vec2(-5.0, -2.5 * d), c + vec2(0.0, 2.5 * d), c + vec2(5.0, -2.5 * d)], stroke));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t(if mini { "Ausklappen" } else { "Einklappen" })));
    // No room for a hint in the folded window.
    if mini { resp } else { resp.on_hover_text(t("Nur den Fortschritt zeigen")) }.clicked()
}

// ------------------------------------------------------------------ window

/// Whether the window is folded (setting `progress_mini`).
pub(super) static MINI: AtomicBool = AtomicBool::new(false);

/// The window among egui's viewports.
pub(super) fn viewport() -> ViewportId {
    ViewportId::from_hash_of("progress")
}

/// Opened hidden, with nothing but the close button; the content goes up to the upper edge.
pub(super) fn builder() -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(t("Fortschritt"))
        .with_inner_size([WIDTH, 260.0])
        .with_resizable(false)
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false)
        .with_active(false)
        .with_visible(false)
}

struct Jobs {
    running: Vec<Work>,
    waiting: Vec<Waiting>,
}

/// What the Challenger windows and the progress window tell each other.
#[derive(Default)]
struct Board {
    /// Per window.
    jobs: BTreeMap<u32, Jobs>,
    /// Windows that show a question.
    asking: Vec<u32>,
    stops: Vec<(u32, Stop)>,
    meters: HashMap<Instant, Meter>,
    /// There were jobs to show: the window is needed from now on.
    wanted: bool,
    visible: bool,
    /// Shown for the jobs there are: it stays where it is until all are done.
    placed: bool,
    /// Closed by the user: stays away until everything is done.
    closed: bool,
    /// Frames spent on getting the window to the size of its content.
    sizing: u32,
    /// Folded or unfolded just now: the button stays where it is.
    keep_right: bool,
    /// Under way out of a button of a Challenger window.
    opening: Option<Opening>,
    /// What it showed last and since when it is hidden, for fading out.
    last: BTreeMap<u32, Jobs>,
    hidden: Option<Instant>,
    /// Test aid: where to save a picture of the window.
    shot: Option<PathBuf>,
}

struct Opening {
    win: u32,
    /// Where it will be, in that window.
    at: Rect,
    since: Instant,
    arrived: bool,
}

impl Board {
    fn hide(&mut self) {
        (self.visible, self.hidden) = (false, Some(Instant::now()));
        crate::mac::hide_panel(if crate::mac::reduce_motion() { 0.0 } else { popup::POPPING.secs * popup::CLOSING });
    }
}

static BOARD: LazyLock<Mutex<Board>> = LazyLock::new(Default::default);

/// The jobs of window `win` to show; what the user wants to stop of them. `asks`: the window shows
/// a question, which must not be covered.
pub(super) fn post(ctx: &egui::Context, win: u32, running: Vec<Work>, waiting: Vec<Waiting>, asks: bool) -> Vec<Stop> {
    let mut b = BOARD.lock().unwrap();
    b.asking.retain(|w| *w != win);
    if asks {
        b.asking.push(win);
    }
    let old = b.jobs.remove(&win);
    let had = old.is_some();
    if !running.is_empty() {
        b.jobs.insert(win, Jobs { running, waiting });
        if !b.wanted && !filmed() {
            b.wanted = true;
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
    if b.jobs.is_empty() {
        (b.closed, b.placed, b.opening) = (false, false, None);
        if let Some(old) = old {
            b.last = BTreeMap::from([(win, old)]);
        }
        if b.visible {
            b.hide();
        }
    }
    if had || !b.jobs.is_empty() {
        ctx.request_repaint_after_for(Duration::from_millis(40), viewport());
    }
    let (mine, others) = std::mem::take(&mut b.stops).into_iter().partition(|(w, _)| *w == win);
    b.stops = others;
    let mine: Vec<(u32, Stop)> = mine;
    mine.into_iter().map(|(_, s)| s).collect()
}

/// Whether the window has to exist.
pub(super) fn wanted() -> bool {
    BOARD.lock().unwrap().wanted
}

/// While the user has closed the window: what runs and how far it is (None: not known yet), for
/// the status bar.
pub(super) fn closed_progress() -> Option<(String, Option<f32>)> {
    let b = BOARD.lock().unwrap();
    if !b.closed {
        return None;
    }
    let all: Vec<&Work> = b.jobs.values().flat_map(|j| &j.running).collect();
    let jobs = all.len() + b.jobs.values().map(|j| j.waiting.len()).sum::<usize>();
    let part = all.iter().all(|w| w.known()).then(|| all.iter().map(|w| w.part()).sum::<f32>() / all.len().max(1) as f32);
    Some((title(all.first()?, jobs), part))
}

/// … and brings it back (test aid: or takes it away).
pub(super) fn show(ctx: &egui::Context, on: bool) {
    BOARD.lock().unwrap().closed = !on;
    ctx.request_repaint_of(viewport());
}

/// In the status bar (from the right): how far it is, while the user has closed the window.
pub(super) fn status(ui: &mut Ui) {
    let Some((title, part)) = closed_progress() else { return };
    ui.ctx().request_repaint_after(Duration::from_millis(250));
    ui.add_space(10.0);
    let text = match part {
        Some(p) => format!("{title}  {}", tf("{} %", &[&((p * 100.0).floor() as u32)])),
        None => title,
    };
    let text = ui.painter().layout_no_wrap(text, FontId::proportional(12.0), c_text());
    let (r, resp) = ui.allocate_exact_size(vec2(text.size().x + 112.0, 22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(4), c_track());
    }
    ui.painter().galley(pos2(r.min.x + 8.0, r.center().y - text.size().y / 2.0), text, c_text());
    let track = Rect::from_min_max(pos2(r.max.x - 90.0, r.center().y - 3.0), pos2(r.max.x - 8.0, r.center().y + 3.0));
    bar(ui, track, part.unwrap_or(0.0));
    if resp.on_hover_text(t("Fortschritt wieder anzeigen")).clicked() {
        show(ui.ctx(), true);
    }
}

fn filmed() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("CHALLENGER_FILM").is_some());
    *ON
}

/// Test aid (`film.rs`): stays in the Challenger window as it looks while it opens there.
fn film(ctx: &egui::Context, b: &mut Board, layer: egui::LayerId) {
    const BAR: f32 = 28.0;
    let Some(win) = b.jobs.keys().next().copied() else { return };
    let screen = ctx.content_rect();
    let start = || Rect::from_center_size(screen.center() + vec2(60.0, 0.0), vec2(WIDTH, 200.0));
    let o = b.opening.get_or_insert_with(|| Opening { win, at: start(), since: Instant::now(), arrived: false });
    let mini = MINI.load(Relaxed);
    let area = egui::Area::new(layer.id).order(layer.order).fade_in(false).fixed_pos(o.at.min).constrain(false);
    let shown = area.show(ctx, |ui| {
        ui.painter().add(window_frame(ctx).corner_radius(CORNER).paint(o.at));
        ui.set_clip_rect(o.at);
        ui.painter().circle_filled(o.at.min + vec2(20.0, BAR / 2.0), 7.0, c_border());
        ui.scope_builder(egui::UiBuilder::new().max_rect(o.at), |ui| contents(ui, &b.jobs, &mut b.meters, mini, BAR)).inner
    });
    popup::note(ctx, layer, o.at, None);
    if shown.inner.fold {
        MINI.store(!mini, Relaxed);
    } else {
        // As large as its content from the next frame on, the upper right corner stays.
        o.at = Rect::from_min_size(pos2(o.at.max.x - shown.inner.size.x, o.at.min.y), shown.inner.size);
    }
}

/// Test aid: what it shows in a film: up to three made-up jobs, the first one running for `secs`.
pub(super) fn film_jobs(n: usize, secs: f64) -> (Vec<Work>, Vec<Waiting>) {
    let name = |s: &str| (s.to_string(), true);
    let mut copy = one("copy", secs);
    // Not quite even, like a real one.
    copy.bytes.0 = (copy.bytes.1 as f64 * ((secs + 0.12 * (secs * 2.1).sin()) / 8.0).clamp(0.0, 1.0)) as u64;
    (copy.values, copy.current) = (vec![name("Norway"), name("Documents")], "Hike.mov".into());
    let mut pack = one("pack", secs - 7.0);
    pack.values = vec![("7".into(), false), name("Pictures"), name("Pictures.zip")];
    let mut upload = one("upload", secs - 8.0);
    (pack.current, upload.current) = ("Aurora.jpg".into(), "Red houses.jpg".into());
    let running = vec![copy, pack, upload];
    (running.into_iter().take(n).collect(), vec![])
}

/// Test aid: the panel saves a picture of itself there and ends the program.
pub(super) fn take_shot(ctx: &egui::Context, path: PathBuf) {
    BOARD.lock().unwrap().shot = Some(path);
    ctx.request_repaint_of(viewport());
}

/// Test aid: presses its button to fold it.
pub(super) fn fold(ctx: &egui::Context) {
    MINI.fetch_xor(true, Relaxed);
    BOARD.lock().unwrap().keep_right = true;
    ctx.request_repaint_of(viewport());
}

fn title(first: &Work, jobs: usize) -> String {
    if jobs == 1 {
        first.title.to_string()
    } else {
        tf("{} Vorgänge", &[&jobs])
    }
}

/// A frame of the window.
pub(super) fn panel(ctx: &egui::Context) {
    if !crate::mac::enter_panel() {
        ctx.request_repaint();
        return;
    }
    if let Some(img) = screenshot_in(ctx) {
        save_screenshot(&img, &BOARD.lock().unwrap().shot.clone().unwrap_or_default());
    }
    let mut board = BOARD.lock().unwrap();
    let b = &mut *board;
    if ctx.input(|i| i.viewport().close_requested() || (i.modifiers.command && i.key_pressed(Key::W))) {
        (b.closed, b.opening) = (true, None);
        b.hide();
        // The status bar tells from now on.
        crate::mac::wake_ui();
    }
    let mini = MINI.load(Relaxed);
    let bar = crate::mac::panel_title_height().unwrap_or(28.0);
    see_through(ctx);
    if b.jobs.is_empty() || b.closed {
        // Fades out.
        let jobs = if b.jobs.is_empty() { &b.last } else { &b.jobs };
        if b.hidden.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) && !jobs.is_empty() {
            draw(ctx, jobs, &mut b.meters, mini, bar);
        }
        return;
    }
    crate::mac::float_panel(b.asking.first().copied());
    let running: Vec<Instant> = b.jobs.values().flat_map(|j| &j.running).map(|w| w.started).collect();
    b.meters.retain(|started, _| running.contains(started));
    let drawn = draw(ctx, &b.jobs, &mut b.meters, mini, bar);
    for (win, stop) in drawn.stops {
        b.stops.push((win, stop));
        ctx.request_repaint_of(windows::viewport_of(win));
    }
    if drawn.drag {
        if std::env::var_os("CHALLENGER_WINDOWS_DO").is_some() {
            eprintln!("PROGRESS dragged");
        }
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drawn.fold {
        MINI.store(!mini, Relaxed);
        b.keep_right = true;
        // Each window saves the setting.
        crate::mac::wake_ui();
        ctx.request_repaint();
        return;
    }
    let off = drawn.size - ctx.content_rect().size();
    if off.abs().max_elem() > 0.5 && b.sizing < 10 {
        b.sizing += 1;
        crate::mac::size_panel(drawn.size.x, drawn.size.y, b.keep_right);
        ctx.request_repaint();
        return;
    }
    if off.abs().max_elem() <= 0.5 {
        (b.sizing, b.keep_right) = (0, false);
    }
    if !b.visible {
        let still = crate::mac::reduce_motion();
        if b.opening.is_none() {
            let over = b.jobs.keys().next().copied().filter(|_| !std::mem::replace(&mut b.placed, true));
            crate::mac::place_panel(over);
            crate::mac::panel_glass((!crate::mac::reduce_transparency()).then_some(popup::BLUR));
            let at = over.filter(|w| !still && !b.asking.contains(w) && ctx.zoom_factor() == 1.0).and_then(|w| Some((w, crate::mac::panel_in_window(w)?)));
            if let Some((win, (x, y))) = at {
                b.opening = Some(Opening { win, at: Rect::from_min_size(pos2(x, y), drawn.size), since: Instant::now(), arrived: false });
                ctx.request_repaint_of(windows::viewport_of(win));
            }
        }
        let arrived = b.opening.as_ref().is_some_and(|o| o.arrived);
        // Long over, if that window is drawn at all.
        if b.opening.as_ref().is_some_and(|o| !o.arrived && o.since.elapsed() < Duration::from_millis(800)) {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        (b.visible, b.hidden) = (true, None);
        crate::mac::show_panel(if arrived || still { 0.0 } else { popup::POPPING.secs });
        ctx.request_repaint();
    } else if b.shot.is_some() {
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
        ctx.request_repaint();
    }
}

/// What the window draws see-through is see-through on the screen.
fn see_through(ctx: &egui::Context) {
    let clear = |_: egui::PaintCallbackInfo, painter: &eframe::egui_glow::Painter| {
        use eframe::glow::HasContext;
        crate::mac::gl_see_through();
        // SAFETY: eframe made its context current to paint.
        unsafe {
            painter.gl().clear_color(0.0, 0.0, 0.0, 0.0);
            painter.gl().clear(eframe::glow::COLOR_BUFFER_BIT);
        }
    };
    let callback = egui::PaintCallback { rect: ctx.content_rect(), callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(clear)) };
    ctx.layer_painter(egui::LayerId::background()).add(callback);
}

/// A frame of Challenger window `win`, before `pops` moves its windows: the progress window opens
/// there until the real one stands in its place.
pub(super) fn opens_in(ctx: &egui::Context, win: u32, pops: &mut popup::Pops) {
    let mut board = BOARD.lock().unwrap();
    let b = &mut *board;
    let area = egui::Area::new(egui::Id::new("progress_opens")).order(egui::Order::Tooltip).interactable(false).fade_in(false);
    let layer = area.layer();
    if filmed() {
        return film(ctx, b, layer);
    }
    let Some(o) = b.opening.as_mut().filter(|o| o.win == win) else { return };
    if b.visible {
        b.opening = None;
        return pops.forget(layer);
    }
    let (mini, bar) = (MINI.load(Relaxed), crate::mac::panel_title_height().unwrap_or(28.0));
    area.fixed_pos(o.at.min).constrain(false).show(ctx, |ui| {
        let frame = window_frame(ctx).corner_radius(CORNER);
        ui.painter().add(frame.paint(o.at));
        ui.set_clip_rect(o.at);
        if let Some((x, y, size)) = crate::mac::panel_button() {
            ui.painter().circle_filled(o.at.min + vec2(x, y), size / 2.0, c_border());
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(o.at), |ui| contents(ui, &b.jobs, &mut b.meters, mini, bar));
    });
    popup::note(ctx, layer, o.at, None);
    if pops.opened(layer) {
        o.arrived = true;
        ctx.request_repaint_of(viewport());
    }
    ctx.request_repaint();
}

struct Drawn {
    /// Of the whole content.
    size: egui::Vec2,
    stops: Vec<(u32, Stop)>,
    fold: bool,
    /// The user drags the window by its background.
    drag: bool,
}

const WIDTH: f32 = 588.0;
const MINI_WIDTH: f32 = 260.0;
/// Of a macOS window.
const CORNER: f32 = 16.0;

/// Draws the jobs; `bar`: height of the title bar, whose buttons lie on the content.
fn draw(ctx: &egui::Context, jobs: &BTreeMap<u32, Jobs>, meters: &mut HashMap<Instant, Meter>, mini: bool, bar: f32) -> Drawn {
    let fill = window_frame(ctx).fill;
    egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ctx, |ui| contents(ui, jobs, meters, mini, bar)).inner
}

fn contents(ui: &mut Ui, jobs: &BTreeMap<u32, Jobs>, meters: &mut HashMap<Instant, Meter>, mini: bool, bar: f32) -> Drawn {
    let running: Vec<(u32, &Work)> = jobs.iter().flat_map(|(win, j)| j.running.iter().map(|w| (*win, w))).collect();
    let waiting: Vec<(u32, &Waiting)> = jobs.iter().flat_map(|(win, j)| j.waiting.iter().map(|w| (*win, w))).collect();
    let mut out = Drawn { size: vec2(if mini { MINI_WIDTH } else { WIDTH }, 0.0), stops: vec![], fold: false, drag: false };
    let screen = ui.max_rect();
    // Below everything else: the background moves the window.
    out.drag = ui.interact(screen, ui.id().with("move"), Sense::drag()).drag_started_by(PointerButton::Primary);
    ui.style_mut().interaction.selectable_labels = false;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // As high as it needs to be, not as the window is now.
    let all = Rect::from_min_size(screen.min, vec2(out.size.x, 10_000.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(all), |ui| {
        let button = pos2(all.max.x - 20.0, all.min.y + bar / 2.0);
        out.fold = fold_button(ui, button, mini);
        if mini {
            mini_rows(ui, &running, waiting.len(), bar);
        } else {
            full(ui, &running, &waiting, bar, meters, &mut out.stops);
        }
        out.size.y = ui.min_rect().height().ceil();
    });
    if out.stops.iter().any(|(_, s)| *s == Stop::All) {
        out.stops = jobs.keys().map(|win| (*win, Stop::All)).collect();
    }
    out
}

/// Folded: a bar and the percentage for each job, the first beside the window's close button.
fn mini_rows(ui: &mut Ui, running: &[(u32, &Work)], waiting: usize, bar: f32) {
    const ROW: f32 = 22.0;
    /// Right of the close button.
    const LEFT: f32 = 38.0;
    let rows = running.len() + usize::from(waiting > 0);
    for (i, (_, w)) in running.iter().enumerate() {
        // All bars are the same distance apart.
        let height = if rows == 1 { bar } else if i == 0 { (bar + ROW) / 2.0 } else { ROW };
        let (r, _) = ui.allocate_exact_size(vec2(MINI_WIDTH, height), Sense::hover());
        let y = r.min.y + if i == 0 { bar } else { ROW } / 2.0;
        mini_bar(ui, Rect::from_min_max(pos2(r.min.x + LEFT, y - 3.5), pos2(r.max.x - 84.0, y + 3.5)), w);
        let percent = if w.known() { tf("{} %", &[&((w.part() * 100.0).floor() as u32)]) } else { "…".into() };
        ui.painter().text(pos2(r.max.x - 40.0, y), Align2::RIGHT_CENTER, percent, FontId::proportional(13.0), if w.cancelling { c_muted() } else { c_text() });
    }
    if waiting > 0 {
        let (r, _) = ui.allocate_exact_size(vec2(MINI_WIDTH, ROW), Sense::hover());
        let text = if waiting == 1 { t("1 wartet").to_string() } else { tf("{} warten", &[&waiting]) };
        ui.painter().text(r.min + vec2(LEFT, r.height() / 2.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), c_muted());
    }
    if rows > 1 {
        ui.add_space(4.0);
    }
}

fn full(ui: &mut Ui, running: &[(u32, &Work)], waiting: &[(u32, &Waiting)], bar: f32, meters: &mut HashMap<Instant, Meter>, stops: &mut Vec<(u32, Stop)>) {
    /// More waiting jobs than this are only counted.
    const ROWS: usize = 4;
    let Some((_, first)) = running.first() else { return };
    let jobs = running.len() + waiting.len();
    let (head, _) = ui.allocate_exact_size(vec2(WIDTH, bar), Sense::hover());
    ui.painter().text(head.center(), Align2::CENTER_CENTER, title(first, jobs), FontId::proportional(13.5), c_text());
    ui.painter().hline(head.x_range(), head.max.y, Stroke::new(1.0_f32, c_border()));
    let rule = |ui: &mut Ui| {
        let (r, _) = ui.allocate_exact_size(vec2(WIDTH, 17.0), Sense::hover());
        ui.painter().hline(r.x_range().shrink(16.0), r.center().y, Stroke::new(1.0_f32, c_border()));
    };
    // Many jobs on a small screen scroll.
    let screen = ui.input(|i| i.viewport().monitor_size).map_or(900.0, |s| s.y);
    egui::ScrollArea::vertical().max_height((screen - 220.0).max(300.0)).show(ui, |ui| {
        ui.add_space(12.0);
        for (i, (win, w)) in running.iter().enumerate() {
            if i > 0 {
                rule(ui);
            }
            let meter = meters.entry(w.started).or_default();
            if ui.push_id(i, |ui| section(ui, meter, w, running.len() > 1)).inner {
                stops.push((*win, Stop::Running(w.job, w.started)));
            }
        }
        if !waiting.is_empty() {
            rule(ui);
        }
        for (i, (win, w)) in waiting.iter().take(ROWS).enumerate() {
            if ui.push_id(("waits", i), |ui| waiting_row(ui, w)).inner {
                stops.push((*win, Stop::Waiting(w.job, w.id)));
            }
        }
        ui.add_space(8.0);
    });
    if jobs > 1 {
        ui.horizontal(|ui| {
            ui.add_space(178.0);
            ui.allocate_ui_with_layout(vec2(TEXT, 28.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(t("Alle abbrechen")).sense(on_button()).min_size(vec2(92.0, 26.0))).clicked() {
                    stops.push((0, Stop::All));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if waiting.len() > ROWS {
                        ui.label(egui::RichText::new(tf("und {} weitere", &[&(waiting.len() - ROWS)])).color(c_muted()).size(12.0));
                    }
                });
            });
        });
        ui.add_space(12.0);
    } else {
        ui.add_space(4.0);
    }
}

/// Test aid: CHALLENGER_SHOT_PROGRESS=copy|move|delete|pack|finish|unpack|count|cancel|upload shows the window with
/// made-up numbers (nothing is copied), `=queue` with waiting jobs, `=server` with two running, `=all` with
/// several running and waiting; `CHALLENGER_SHOT_MINI` folded.
pub(super) fn sample(kind: &str, time: f64) -> (Vec<Work>, Vec<Waiting>) {
    let wait = |n: usize| {
        let all = [
            ("{} Elemente von {} nach {} kopieren", vec![("7".to_string(), false), ("Bilder".to_string(), true), ("AMPDAC2020".to_string(), true)]),
            ("1 Element von {} nach {} verschieben", vec![("Downloads".to_string(), true), ("Ein Ordner mit einem wirklich sehr langen Namen, den niemand braucht".to_string(), true)]),
            ("{} nach {} entpacken", vec![("Sicherung.7z".to_string(), true), ("Downloads".to_string(), true)]),
        ];
        (0..n).map(|id| Waiting { job: Kind::Copy, id, what: all[id % 3].0, values: all[id % 3].1.clone() }).collect()
    };
    match kind {
        "queue" => (vec![one("copy", time)], wait(2)),
        "all" => (vec![one("copy", time), one("pack", time), one("unpack", time)], wait(6)),
        "server" => (vec![one("upload", time), one("count", time)], vec![]),
        _ => (vec![one(kind, time)], vec![]),
    }
}

fn one(kind: &str, time: f64) -> Work {
    let mb = |v: f64| (v * 1048576.0) as u64;
    let done = mb(1180.0 + 125.0 * time);
    let name = |s: &str| (s.to_string(), true);
    // Each kind of sample is one job.
    static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);
    let mut w = Work {
        job: Kind::Copy,
        started: *STARTED + Duration::from_secs(kind.bytes().map(u64::from).sum()),
        title: t("Kopieren …"),
        what: "1 Element von {} nach {} kopieren",
        values: vec![name("Videos"), name("AMPDAC2020")],
        bytes: (done, mb(1900.0)),
        files: (0, 1),
        counting: false,
        phase: "",
        current: "Urlaub 2026 – Teil 1.mov".into(),
        notes: vec![],
        cancelling: false,
    };
    match kind {
        "move" => {
            w.title = t("Verschieben …");
            w.what = "{} Elemente von {} nach {} verschieben";
            w.values = vec![("12".into(), false), name("Ein Ordner mit einem wirklich sehr langen Namen, den niemand braucht"), name("Sicherung der Bilder und Filme vom Sommer 2026")];
            w.files = (1234, 5678);
        }
        "delete" => {
            w.title = t("Löschen …");
            w.what = "{} Elemente aus {} endgültig löschen";
            w.values = vec![("3".into(), false), name("video")];
            w.bytes = (0, 0);
            w.files = (400 + (time * 180.0) as u64, 12000);
        }
        "pack" | "finish" => {
            w.job = Kind::Pack;
            w.title = t("Packen …");
            w.what = "{} Elemente aus {} in {} packen";
            w.values = vec![("7".into(), false), name("Dokumente"), name("Dokumente.zip")];
            w.files = (41, 63);
            w.notes = vec![tf("{} im Archiv", &[&fsops::size_human(mb(812.0))])];
            if kind == "finish" {
                (w.bytes.0, w.files.0) = (w.bytes.1, 63);
                w.phase = "Archiv wird abgeschlossen …";
            }
        }
        "unpack" => {
            w.job = Kind::Unpack;
            w.title = t("Entpacken …");
            w.what = "{} nach {} entpacken";
            w.values = vec![name("ideogram_download_2026-11-25.zip"), name("Downloads")];
            w.files = (18, 24);
        }
        "upload" => {
            w.job = Kind::Transfer;
            w.title = t("Hochladen …");
            (w.what, w.values) = transfer_words(true, "arcade.example.net".into());
            w.files = (18, 24);
        }
        "count" => w.counting = true,
        "cancel" => w.cancelling = true,
        _ => {}
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two windows with jobs: one runs and two wait in the first, one runs in the second.
    fn jobs() -> BTreeMap<u32, Jobs> {
        let (running, waiting) = sample("queue", 1.0);
        let more = sample("pack", 1.0);
        BTreeMap::from([(0, Jobs { running, waiting }), (3, Jobs { running: more.0, waiting: more.1 })])
    }

    /// Draws the window with these mouse events.
    fn frame(ctx: &egui::Context, jobs: &BTreeMap<u32, Jobs>, mini: bool, events: Vec<egui::Event>) -> Drawn {
        let time = ctx.input(|i| i.time) + 0.1;
        let size = vec2(if mini { MINI_WIDTH } else { WIDTH }, 600.0);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), time: Some(time), events, ..Default::default() };
        let mut drawn = None;
        let _ = ctx.run(input, |ctx| drawn = Some(draw(ctx, jobs, &mut HashMap::new(), mini, 32.0)));
        drawn.unwrap()
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    fn click(ctx: &egui::Context, jobs: &BTreeMap<u32, Jobs>, mini: bool, pos: egui::Pos2) -> Drawn {
        frame(ctx, jobs, mini, vec![egui::Event::PointerMoved(pos)]);
        let pressed = frame(ctx, jobs, mini, vec![button(pos, true)]);
        let released = frame(ctx, jobs, mini, vec![button(pos, false)]);
        let hit = released.fold || !released.stops.is_empty();
        assert!(!(hit && pressed.drag), "pressing a button must not drag the window: {pos:?}");
        released
    }

    #[test]
    fn folding_leaves_a_bar_for_each_job() {
        let (ctx, all) = (egui::Context::default(), jobs());
        let full = frame(&ctx, &all, false, vec![]).size;
        assert!(full.x == WIDTH && full.y > 300.0, "{full:?}");
        // Two bars and the line with the waiting ones.
        let mini = frame(&ctx, &all, true, vec![]).size;
        assert!(mini.x == MINI_WIDTH && mini.y < 90.0, "{mini:?}");
        let (running, waiting) = sample("copy", 1.0);
        let one = BTreeMap::from([(0, Jobs { running, waiting })]);
        assert_eq!(frame(&ctx, &one, true, vec![]).size, vec2(MINI_WIDTH, 32.0));
        for (mini, width) in [(false, WIDTH), (true, MINI_WIDTH)] {
            assert!(click(&ctx, &all, mini, pos2(width - 20.0, 16.0)).fold);
        }
    }

    #[test]
    fn the_background_moves_the_window() {
        let (ctx, all) = (egui::Context::default(), jobs());
        // At the title, on a text, beside the folded bars.
        for (mini, at) in [(false, pos2(200.0, 12.0)), (false, pos2(230.0, 62.0)), (true, pos2(60.0, 40.0))] {
            frame(&ctx, &all, mini, vec![egui::Event::PointerMoved(at)]);
            assert!(frame(&ctx, &all, mini, vec![button(at, true)]).drag, "{at:?}");
            // macOS moves the window and may keep the release to itself; buttons work all the same.
            assert!(click(&ctx, &all, mini, pos2(if mini { MINI_WIDTH } else { WIDTH } - 20.0, 16.0)).fold);
        }
    }

    #[test]
    fn stopping_reaches_the_right_job() {
        let (ctx, all) = (egui::Context::default(), jobs());
        let height = frame(&ctx, &all, false, vec![]).size.y;
        // "Alle abbrechen" goes to every window.
        assert_eq!(click(&ctx, &all, false, pos2(540.0, height - 26.0)).stops, [(0, Stop::All), (3, Stop::All)]);
        // Everything the pointer can hit on the right, from top to bottom.
        let mut hit = vec![];
        for y in (40..height as i32 - 45).step_by(8) {
            for stop in click(&ctx, &all, false, pos2(556.0, y as f32)).stops {
                if hit.last() != Some(&stop) {
                    hit.push(stop);
                }
            }
        }
        let started = |win: u32| all[&win].running[0].started;
        let want = [(0, Stop::Running(Kind::Copy, started(0))), (3, Stop::Running(Kind::Pack, started(3))), (0, Stop::Waiting(Kind::Copy, 0)), (0, Stop::Waiting(Kind::Copy, 1))];
        assert_eq!(hit, want);
    }

    #[test]
    fn waiting_jobs_keep_their_number() {
        let mut q = Queue::default();
        ["a", "b", "c", "d"].into_iter().for_each(|x| q.push_back(x));
        // The window shows "c" as number 2; meanwhile "a" starts.
        assert_eq!(q.pop_front(), Some("a"));
        q.remove(2);
        // A second click on the same cross, and one on a job that runs already.
        q.remove(2);
        q.remove(0);
        q.push_back("e");
        assert_eq!(q.iter().collect::<Vec<_>>(), [(1, &"b"), (3, &"d"), (4, &"e")]);
    }

    #[test]
    fn speed_follows_the_last_seconds() {
        let mut m = Meter::default();
        assert_eq!(m.speed(10.0, 0), None);
        assert_eq!(m.speed(10.3, 30), None);
        assert_eq!(m.speed(11.0, 100), Some(100.0));
        // Shown unchanged for half a second.
        assert_eq!(m.speed(11.2, 900), Some(100.0));
        // Slower now: the fast start is forgotten after a few seconds.
        for i in 0..100 {
            m.speed(12.0 + i as f64 * 0.1, 1000 + i);
        }
        let v = m.speed(22.0, 1100).unwrap();
        assert!((v - 10.0).abs() < 1.0, "{v}");
        // The next job starts from nothing.
        assert_eq!(m.speed(22.1, 5), None);
    }

    #[test]
    fn time_left_is_rounded() {
        // Whatever the language of the test machine: the numbers.
        let number = |s: f64| time_left(s).chars().filter(|c| c.is_ascii_digit() || *c == ' ').collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        for (secs, want) in [(0.2, "1"), (7.1, "8"), (31.0, "35"), (59.0, "1"), (170.0, "3"), (4800.0, "1 20")] {
            assert_eq!(number(secs), want, "{secs}");
        }
    }

    #[test]
    fn long_names_keep_both_ends() {
        assert_eq!(shorten("Videos", 36), "Videos");
        let s = shorten("Ein Ordner mit einem wirklich sehr langen Namen 2026", 36);
        assert!(s.starts_with("Ein Ordner mit") && s.ends_with("2026") && s.chars().count() <= 36, "{s}");
    }
}
