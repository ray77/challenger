//! Experiment: a terminal of our own as a third pane on the right (`src/app/term.rs`), with a real
//! shell in it. Ways to bring it to the folder of the window ("Im Ordner anwenden") and colours to
//! choose from (Challenger has `Head::Both`, `src/app/term_ui.rs`), and three font sizes to
//! tick (`src/app/term_look.rs`). The folders are made up, but they are there: in the temporary folder.
//!
//! `LAB_EFFECT=0..2` (look of the three letters), `LAB_SIZE=0..2` (the one ticked), `LAB_HEAD=0..3`, `LAB_SKIN=0..3` (colours), `LAB_FOLDER=1` (the other folder is open),
//! `LAB_TYPE=text` (typed after a moment, `\r` = Enter), `LAB_APPLY=1` (then clicked).

use crate::term::{Refused, Term};
use crate::term_look::{self, Look, Skin};
use crate::window::{Window, FILES, LONG};
use crate::{look, step, var, Experiment, Timing};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Context, CornerRadius, FontId, Id, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use std::path::PathBuf;

const ACCENT: Color32 = Color32::from_rgb(0, 95, 184);
const APPLY: &str = "Im Ordner anwenden";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Head {
    Button,
    Wide,
    Follow,
    Both,
}

impl Head {
    const ALL: [Head; 4] = [Head::Button, Head::Wide, Head::Follow, Head::Both];

    fn name(self) -> &'static str {
        match self {
            Head::Button => "Knopf",
            Head::Wide => "Breiter Knopf",
            Head::Follow => "Schalter",
            Head::Both => "Knopf und Folgen",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Head::Button => "Links steht, wo das Terminal gerade ist. Der Knopf bringt es in den offenen Ordner; ist es schon dort, ist er grau.",
            Head::Wide => "Ein Knopf über die ganze Breite, darunter der Ordner, in den es geht.",
            Head::Follow => "Angehakt geht das Terminal bei jedem Ordnerwechsel von selbst mit.",
            Head::Both => "Der Knopf für einmal, daneben „Folgen“ für immer.",
        }
    }
}

/// Challenger's colours.
fn ink() -> term_look::Ink {
    term_look::Ink { back: look::bg(), text: look::text(), muted: look::muted(), border: look::border(), hover: look::hover(), accent: ACCENT }
}

/// The pane: the terminal and what is above it.
pub struct Side {
    pub head: Head,
    pub skin: Skin,
    pub letters: Look,
    pub sizes: [f32; 3],
    /// Which of them.
    pub size: usize,
    /// The folders of the window; which is open.
    pub folders: [PathBuf; 2],
    pub open: usize,
    pub follow: bool,
    term: Option<Term>,
    /// The folder it followed to last.
    followed: Option<usize>,
    note: String,
}

impl Side {
    pub fn new() -> Side {
        let root = std::env::temp_dir().join("Challenger-Labor");
        Side {
            head: Head::Both,
            skin: Skin::Black,
            letters: term_look::LETTERS,
            sizes: term_look::SIZES,
            size: 0,
            folders: [root.join("Sommer 2026"), root.join("Kurz & Lang")],
            open: 0,
            follow: false,
            term: None,
            followed: None,
            note: String::new(),
        }
    }

    pub fn name(&self) -> String {
        self.folders[self.open].file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The files of the made-up window, empty.
    fn make_folders(&self) -> std::io::Result<()> {
        for (folder, files) in self.folders.iter().zip([&FILES[..], &LONG[..]]) {
            std::fs::create_dir_all(folder)?;
            for (name, kind, ..) in files {
                let path = folder.join(name);
                if *kind == crate::fsops::Kind::Folder {
                    std::fs::create_dir_all(path)?;
                } else if !path.exists() {
                    std::fs::File::create(path)?;
                }
            }
        }
        Ok(())
    }

    pub fn apply(&mut self) {
        let Some(t) = &mut self.term else { return };
        self.note = match t.go_to(&self.folders[self.open]) {
            Ok(()) => String::new(),
            Err(Refused::Busy(program)) => format!("Im Terminal läuft noch „{program}“. Erst beenden, dann anwenden."),
            Err(Refused::Name) => "Der Name dieses Ordners enthält Steuerzeichen, das Terminal kann ihn nicht öffnen.".into(),
            Err(Refused::Ended) => String::new(),
        };
        t.take_focus();
    }

    pub fn send(&mut self, text: &str) {
        if let Some(t) = &mut self.term {
            t.send(text);
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        if self.term.is_none() {
            let ctx = ui.ctx().clone();
            let start = self.make_folders().and_then(|()| Term::start(&self.folders[self.open], (24, 60), &std::env::temp_dir().join("Challenger-Labor-Shell"), move || ctx.request_repaint()));
            match start {
                Ok(t) => (self.term, self.followed) = (Some(t), Some(self.open)),
                Err(e) => {
                    ui.label(format!("Das Terminal konnte nicht gestartet werden: {e}"));
                    return;
                }
            }
        }
        let follows = matches!(self.head, Head::Follow | Head::Both) && self.follow;
        if follows && self.followed != Some(self.open) && self.term.as_ref().is_some_and(|t| t.busy().is_none()) {
            self.followed = Some(self.open);
            self.apply();
        }
        let ended = self.term.as_ref().is_some_and(|t| t.ended());
        let at = self.term.as_ref().and_then(|t| t.folder());
        // The temporary folder has two names.
        let there = at.is_some() && at == self.folders[self.open].canonicalize().ok();
        if there {
            self.note.clear();
        }
        let at = at.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "Macintosh HD".into());
        self.head(ui, &at, there, ended);
        if !self.note.is_empty() {
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(&self.note).size(12.5).color(Color32::from_rgb(230, 140, 50)));
            });
        }
        ui.add_space(6.0);
        if ended {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Die Shell wurde beendet.").color(look::muted()));
                ui.add_space(6.0);
                if button(ui, "Neu starten", true).clicked() {
                    self.term = None;
                }
            });
            return;
        }
        let colors = self.skin.colors(there, &ink());
        if let Some(t) = &mut self.term {
            let id = Id::new("terminal");
            let keys = crate::term::take_keys(ui.ctx(), id, |_| false);
            let resp = t.show(ui, id, self.sizes[self.size], colors, keys);
            if let Some(at) = &t.over {
                resp.on_hover_text_at_pointer(at.display().to_string());
            }
        }
    }

    fn head(&mut self, ui: &mut Ui, at: &str, there: bool, ended: bool) {
        let can = !there && !ended;
        let place = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(18.0, 28.0), Sense::hover());
            crate::icons::terminal(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), look::muted());
            ui.add(egui::Label::new(RichText::new(at).size(13.0).color(look::text())).truncate());
        };
        let mut apply = false;
        match self.head {
            Head::Wide => {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), if can { Sense::click() } else { Sense::hover() });
                let p = ui.painter();
                let (fill, line) = if !can { (look::bar(), look::border()) } else if resp.hovered() { (ACCENT.gamma_multiply(0.85), ACCENT) } else { (ACCENT, ACCENT) };
                p.rect_filled(r, CornerRadius::same(3), fill);
                p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0_f32, line), StrokeKind::Inside);
                let (top, below) = if can { (Color32::WHITE, Color32::from_white_alpha(190)) } else { (look::muted(), look::muted()) };
                p.text(pos2(r.center().x, r.min.y + 13.0), Align2::CENTER_CENTER, APPLY, FontId::proportional(13.5), top);
                let name = if can { format!("{at}  →  {}", self.name()) } else { at.to_string() };
                p.with_clip_rect(r.shrink(6.0)).text(pos2(r.center().x, r.min.y + 29.0), Align2::CENTER_CENTER, name, FontId::proportional(12.0), below);
                apply = resp.clicked();
            }
            Head::Button | Head::Both => {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                    apply = button(ui, APPLY, can).clicked();
                    if self.head == Head::Both && ui.checkbox(&mut self.follow, "Folgen").changed() {
                        self.followed = None;
                    }
                    if term_look::letters(ui, &mut self.size, self.letters, &ink(), ["Kleine Schrift", "Mittlere Schrift", "Große Schrift"]) {
                        if let Some(t) = &mut self.term {
                            t.take_focus();
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), place);
                });
            }
            Head::Follow => {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                    if ui.checkbox(&mut self.follow, APPLY).changed() {
                        self.followed = None;
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), place);
                });
            }
        }
        if apply {
            self.apply();
        }
    }
}

fn button(ui: &mut Ui, label: &str, can: bool) -> egui::Response {
    let text = RichText::new(label).size(13.0).color(if can { Color32::WHITE } else { look::muted() });
    let b = egui::Button::new(text).min_size(vec2(0.0, 26.0)).corner_radius(3);
    ui.add_enabled(can, if can { b.fill(ACCENT) } else { b.fill(look::bar()) })
}

pub struct Terminals {
    timing: Timing,
    first: bool,
    started: Option<std::time::Instant>,
    tests: Vec<(f32, Test)>,
}

enum Test {
    Folder,
    Type(String),
    Apply,
}

impl Terminals {
    pub fn new(w: &mut Window, chosen: bool) -> Terminals {
        let mut tests = vec![];
        if chosen {
            let t = &mut w.terminal;
            t.head = Head::ALL[var("LAB_HEAD").unwrap_or(3usize).min(3)];
            t.letters = var::<usize>("LAB_EFFECT").map_or(t.letters, |e| Look::ALL[e.min(2)]);
            t.size = var("LAB_SIZE").unwrap_or(0usize).min(2);
            t.skin = Skin::ALL[var("LAB_SKIN").unwrap_or(0usize).min(3)];
            t.follow = var::<u32>("LAB_FOLLOW") == Some(1);
            if var::<u32>("LAB_FOLDER") == Some(1) {
                tests.push((1.5, Test::Folder));
            }
            if let Some(text) = var::<String>("LAB_TYPE") {
                tests.push((1.0, Test::Type(text.replace("\\r", "\r"))));
            }
            if var::<u32>("LAB_APPLY") == Some(1) {
                tests.push((2.0, Test::Apply));
            }
        }
        Terminals { timing: Timing::new(0.0, None), first: true, started: None, tests }
    }
}

impl Experiment for Terminals {
    fn name(&self) -> &'static str {
        "Terminal"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        let t = &mut w.terminal;
        crate::effects(ui, &mut t.letters, Look::ALL.map(|l| (l, l.name(), l.hint())), &mut self.timing);
        ui.horizontal(|ui| {
            ui.label("Schriftgrößen: klein");
            for (i, name) in ["", "mittel", "groß"].into_iter().enumerate() {
                if i > 0 {
                    ui.label(name);
                }
                let least = if i == 0 { 8.0 } else { t.sizes[i - 1] + 0.5 };
                let most = t.sizes.get(i + 1).map_or(24.0, |s| s - 0.5);
                if ui.add(egui::DragValue::new(&mut t.sizes[i]).range(least..=most).speed(0.1).fixed_decimals(1).suffix(" pt")).changed() {
                    (t.sizes[i], t.size, self.timing.copied) = ((t.sizes[i] * 2.0).round() / 2.0, i, false);
                }
            }
            ui.label(RichText::new("– zum Ändern auf der Zahl ziehen oder doppelklicken").color(Color32::GRAY));
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label("Kopf");
            for h in Head::ALL {
                if ui.selectable_label(t.head == h, h.name()).on_hover_text(h.hint()).clicked() {
                    t.head = h;
                }
            }
            ui.separator();
            ui.label("Farben");
            for skin in Skin::ALL {
                if ui.selectable_label(t.skin == skin, skin.name()).clicked() {
                    (t.skin, self.timing.copied) = (skin, false);
                }
            }
            ui.separator();
            crate::dark_switch(ui);
            ui.separator();
            if ui.button(if self.timing.copied { "Kopiert" } else { "Einstellung kopieren" }).clicked() {
                let [small, medium, large] = t.sizes;
                ui.ctx().copy_text(format!("Terminal-Schrift AAA: {}, {small} / {medium} / {large}", t.letters.name()));
                self.timing.copied = true;
            }
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label("Offener Ordner im Fenster");
            for i in 0..2 {
                let name = t.folders[i].file_name().unwrap_or_default().to_string_lossy().into_owned();
                if ui.selectable_label(t.open == i, name).clicked() {
                    t.open = i;
                }
            }
            ui.label(RichText::new("– hier wechseln, dann oben im Terminal anwenden").color(Color32::GRAY));
        });
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        if std::mem::take(&mut self.first) {
            w.toggle_to(3);
        }
        w.terminal.letters = step(ctx, w.terminal.letters, &Look::ALL);
        w.in_terminal = true;
        (w.tab, w.open) = (2, true);
        // Test aids.
        if !self.tests.is_empty() {
            ctx.request_repaint();
            let now = self.started.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f32();
            let mut i = 0;
            while i < self.tests.len() {
                if now < self.tests[i].0 {
                    i += 1;
                    continue;
                }
                match self.tests.remove(i).1 {
                    Test::Folder => w.terminal.open = 1,
                    Test::Type(text) => w.terminal.send(&text),
                    Test::Apply => w.terminal.apply(),
                }
            }
        }
    }

    /// Nothing moves here.
    fn bench(&mut self, _: &Context, _: &mut Window) -> bool {
        false
    }
}
