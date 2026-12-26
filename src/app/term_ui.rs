//! The terminal (`term.rs`) as the third pane on the right: where the shell is, "Folgen", "Im Ordner
//! anwenden" and the screen below. One per window; the shell starts when the pane opens for the
//! first time, runs on while the pane is closed and ends with the window.

use super::*;
use term::{Refused, Term};

/// The pane's; narrower its buttons have no room.
pub(super) const WIDTHS: egui::Rangef = egui::Rangef { min: 320.0, max: 900.0 };

#[derive(Default)]
pub(super) struct TermPane {
    term: Option<Term>,
    /// Why it could not start.
    failed: Option<String>,
    /// Goes along whenever another folder is opened (setting `terminal_follow`).
    pub follow: bool,
    /// Which of `term_look::SIZES` (setting `terminal_font`, the same in all windows).
    pub size: usize,
    /// Setting `terminal_design`, also the same in all windows.
    pub skin: term_look::Skin,
    /// The folder it went to last by itself.
    followed: Option<PathBuf>,
    note: Option<Refused>,
    /// Keys of this frame (`terminal_keys`).
    keys: Vec<egui::Event>,
    /// The program that keeps the window from closing: asks.
    ends: Option<String>,
    /// Files named in it, to be dragged out.
    files: term_files::Finder,
    /// Files are dragged over it: the folder it offers to put them into.
    offers: Option<PathBuf>,
}

/// The window's colours for the terminal.
pub(super) fn ink() -> term_look::Ink {
    term_look::Ink { back: c_bg(), text: c_text(), muted: c_muted(), border: c_border(), hover: c_hover(), accent: ACCENT }
}

/// The same place: the shell knows it without links ("/tmp" is "/private/tmp"). Nothing is looked
/// up on the drive, this runs in every frame.
fn same(shell: &Path, folder: &Path) -> bool {
    let (a, b) = (fsops::shown_path(shell), fsops::shown_path(folder));
    a == b || a.strip_prefix("/private").is_some_and(|a| a == b)
}

impl ChallengerApp {
    fn terminal_id(&self) -> egui::Id {
        self.own_id("terminal")
    }

    /// Start of a frame: while the terminal has the keyboard its keys are taken out, so nothing
    /// else acts on them (⌫, ⏎ on a question that has just opened). Some ⌘-keys stay Challenger's.
    pub(super) fn terminal_keys(&mut self, ctx: &egui::Context) {
        self.terminal.keys = term::take_keys(ctx, self.terminal_id(), |key| matches!(key, Key::N | Key::W | Key::F1 | Key::Comma | Key::Q));
    }

    pub(super) fn terminal_pane(&mut self, ui: &mut Ui) {
        // Test aid: the question of a window that is closed while a program runs.
        if self.frame_count == 150 && std::env::var_os("CHALLENGER_SHOT_TERMINAL_ASK").is_some() {
            self.terminal_keeps_open();
        }
        let folder = self.tab().loc.path().map(Path::to_path_buf);
        let id = self.terminal_id();
        let win = self.win;
        // A window that is not shown (start at login) needs no shell yet.
        let visible = self.screenshot.is_some() || crate::mac::open_windows().iter().any(|w| w.id == win);
        let pane = &mut self.terminal;
        if pane.term.is_none() && pane.failed.is_none() {
            if !visible {
                return;
            }
            let ctx = ui.ctx().clone();
            let start = folder.clone().or_else(dirs::home_dir).unwrap_or_else(|| "/".into());
            match Term::start(&start, (24, 60), &config_dir_path().join("terminal"), move || ctx.request_repaint_of(windows::viewport_of(win))) {
                Ok(t) => (pane.term, pane.followed) = (Some(t), folder.clone()),
                Err(e) => pane.failed = Some(e.to_string()),
            }
        }
        let keys = std::mem::take(&mut pane.keys);
        let Some(term) = &mut pane.term else {
            ui.add_space(24.0);
            let why = pane.failed.clone().unwrap_or_default();
            ui.add(egui::Label::new(tf("Das Terminal konnte nicht gestartet werden: {}", &[&why])).wrap());
            ui.add_space(6.0);
            if ui.button(t("Neu starten")).clicked() {
                pane.failed = None;
            }
            return;
        };
        let (ended, busy, at) = (term.ended(), term.busy(), term.folder());
        let there = at.as_ref().zip(folder.as_ref()).is_some_and(|(a, f)| same(a, f));
        let mut apply = None;
        // Waits while a program runs.
        if pane.follow && folder.is_some() && pane.followed != folder && busy.is_none() && !ended {
            pane.followed = folder.clone();
            apply = folder.clone().filter(|_| !there);
        }
        if there || matches!(pane.note, Some(Refused::Busy(_))) && busy.is_none() {
            pane.note = None;
        }

        let mut clicked = false;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
            let can = folder.is_some() && !there && !ended;
            let text = egui::RichText::new(t("Im Ordner anwenden")).size(13.0).color(if can { Color32::WHITE } else { c_muted() });
            let button = egui::Button::new(text).min_size(vec2(0.0, 26.0));
            clicked = ui.add_enabled(can, if can { button.fill(ACCENT) } else { button }).on_hover_text(t("Bringt das Terminal in den geöffneten Ordner")).clicked();
            if ui.checkbox(&mut pane.follow, t("Folgen")).on_hover_text(t("Das Terminal geht bei jedem Ordnerwechsel mit")).changed() {
                // Switched on it comes at once.
                pane.followed = None;
                term.take_focus();
            }
            let hints = [t("Kleine Schrift"), t("Mittlere Schrift"), t("Große Schrift")];
            if term_look::letters(ui, &mut pane.size, term_look::LETTERS, &ink(), hints) {
                term.take_focus();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 28.0), Sense::hover());
                icons::terminal(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), c_muted());
                // Without room for a few letters even the "…" would lie over what is on the right.
                if let Some(at) = at.as_ref().filter(|_| ui.available_width() > 30.0) {
                    let name = if at.parent().is_none() { "/".into() } else { fsops::shown_name(at) };
                    ui.add(egui::Label::new(egui::RichText::new(name).size(13.0).color(c_text())).truncate()).on_hover_text(fsops::shown_path(at));
                }
            });
        });
        if clicked {
            pane.followed = folder.clone();
            apply = folder;
        }
        if let Some(to) = apply {
            pane.note = term.go_to(&to).err();
            if clicked {
                term.take_focus();
            }
        }
        let note = match &pane.note {
            Some(Refused::Busy(program)) => Some(tf("Im Terminal läuft noch „{}“. Erst beenden, dann anwenden.", &[program])),
            Some(Refused::Name) => Some(t("Der Name dieses Ordners enthält Steuerzeichen; das Terminal kann ihn nicht öffnen.").into()),
            _ => None,
        };
        if let Some(note) = note {
            ui.add_space(2.0);
            ui.add(egui::Label::new(egui::RichText::new(note).size(12.5).color(Color32::from_rgb(230, 140, 50))).wrap());
        }
        ui.add_space(6.0);
        if ended {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(t("Die Shell wurde beendet.")).color(c_muted()));
                ui.add_space(6.0);
                if ui.button(t("Neu starten")).clicked() {
                    pane.term = None;
                }
            });
            return;
        }
        term.steady = crate::mac::reduce_motion();
        let resp = term.show(ui, id, term_look::SIZES[pane.size], pane.skin.colors(there, &ink()), keys);
        let ctx = ui.ctx().clone();
        pane.files.update(term, move || ctx.request_repaint_of(windows::viewport_of(win)));
        let (pulled, area) = (term.pulled.clone(), resp.rect);
        // Where a command was typed: the prompt itself is only ">".
        if let Some(at) = &term.over {
            resp.on_hover_text_at_pointer(fsops::shown_path(at));
        }
        self.terminal_drag(pulled);
        self.terminal_offers(ui, area, at);
    }

    /// Files dragged over the terminal: above they go into the folder it is in, below their paths
    /// are typed. Files that are there already can only be typed.
    fn terminal_offers(&mut self, ui: &Ui, area: Rect, at: Option<PathBuf>) {
        let (mut above, mut below) = area.split_top_bottom_at_fraction(0.6);
        (above.max.y, below.min.y) = (above.max.y - 3.0, below.min.y + 3.0);
        let icon = Rect::from_center_size(above.center() - vec2(0.0, 14.0), vec2(48.0, 48.0));
        let mut here = false;
        if self.dnd_hover {
            let into = at.filter(|f| self.drop_op(&self.dnd_paths.1, &DropDest::Dir(f.clone())).is_some());
            here = into.is_some() && self.dnd_at.is_some_and(|p| area.contains(p));
            let whole = ui.max_rect().intersect(ui.clip_rect());
            match into {
                Some(f) => {
                    self.drop_zones.push((below, Rect::NOTHING, DropDest::Terminal));
                    self.drop_zones.push((above, icon, DropDest::Dir(f.clone())));
                    self.terminal.offers = Some(f);
                }
                None => self.drop_zones.push((whole, Rect::NOTHING, DropDest::Terminal)),
            }
        }
        let secs = if crate::mac::reduce_motion() { 0.0 } else { 0.2 };
        let k = ui.ctx().animate_bool_with_time(self.own_id("terminal offers"), here, secs);
        let Some(folder) = self.terminal.offers.as_ref().filter(|_| k > 0.0) else { return };
        let p = ui.painter().with_clip_rect(area);
        p.rect_filled(area, CornerRadius::ZERO, Color32::from_black_alpha(200).gamma_multiply(k));
        for r in [above, below] {
            p.rect(r.shrink(4.0), CornerRadius::same(6), Color32::from_white_alpha(10).gamma_multiply(k), Stroke::new(1.0_f32, Color32::from_white_alpha(50).gamma_multiply(k)), StrokeKind::Inside);
        }
        let text = Color32::from_gray(230).gamma_multiply(k);
        let mut faded = p.clone();
        faded.multiply_opacity(k);
        super::folder_icon(&faded, icon, folder);
        let line = |y: f32, words: String| {
            let galley = p.layout(words, FontId::proportional(13.5), text, area.width() - 40.0);
            p.galley(pos2(area.center().x - galley.size().x / 2.0, y), galley, text);
        };
        line(icon.max.y + 8.0, tf("In „{}“ ablegen", &[&display_name(folder)]));
        p.text(below.center() - vec2(0.0, 12.0), Align2::CENTER_CENTER, ">_", FontId::monospace(20.0), Color32::from_rgb(90, 200, 90).gamma_multiply(k));
        line(below.center().y + 6.0, t("Pfad eintippen").into());
    }

    /// Files were dropped on it.
    pub(super) fn terminal_takes(&mut self, paths: &[PathBuf]) {
        if let Some(t) = &mut self.terminal.term {
            t.type_paths(paths);
        }
    }

    /// Opens or closes the pane; opened it has the keyboard.
    pub(super) fn toggle_terminal(&mut self) {
        self.pane = if self.pane == Some(Pane::Terminal) { None } else { Some(Pane::Terminal) };
        if let Some(t) = self.terminal.term.as_mut().filter(|_| self.pane.is_some()) {
            t.take_focus();
        }
    }

    /// The window is to be closed though a program runs in its terminal: asks first. Without one
    /// the shell ends here.
    pub(super) fn terminal_keeps_open(&mut self) -> bool {
        self.terminal.ends = self.terminal.term.as_ref().and_then(|t| t.busy());
        if self.terminal.ends.is_none() {
            self.terminal.term = None;
        }
        self.terminal.ends.is_some()
    }

    /// "Schließen": the program and the shell end, then the window closes.
    pub(super) fn terminal_ends(&mut self, ctx: &egui::Context) {
        (self.terminal.term, self.terminal.ends) = (None, None);
        ctx.send_viewport_cmd_to(windows::viewport_of(self.win), egui::ViewportCommand::Close);
    }

    /// Test aid (`CHALLENGER_WINDOWS_DO`): opens the pane, types a line; what it asks and runs.
    pub(super) fn terminal_test(&mut self, line: &str) -> String {
        if self.pane != Some(Pane::Terminal) {
            self.toggle_terminal();
        }
        if let Some(t) = self.terminal.term.as_mut().filter(|_| !line.is_empty()) {
            t.send(format!("{line}\r"));
        }
        format!("asks {:?}, runs {:?}", self.terminal.ends, self.terminal.term.as_ref().map(|t| t.busy()))
    }

    pub(super) fn terminal_dialog(&mut self, ctx: &egui::Context) {
        let Some(program) = &self.terminal.ends else { return };
        let (mut close, mut cancel) = (false, ctx.input(|i| i.key_pressed(Key::Escape)));
        modal(ctx, t("Fenster schließen?"), |ui| {
            let text = tf("Im Terminal läuft noch „{}“. Mit dem Fenster wird es beendet.", &[program]);
            ui.add(egui::Label::new(egui::RichText::new(text).size(13.5)).wrap());
            ui.add_space(14.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                cancel |= ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked();
                close = ui.add(egui::Button::new(egui::RichText::new(t("Schließen")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(100.0, 28.0))).clicked();
            });
        });
        if close {
            self.terminal_ends(ctx);
        } else if cancel {
            self.terminal.ends = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_place() {
        assert!(same(Path::new("/private/tmp/x"), Path::new("/tmp/x")) && same(Path::new("/a"), Path::new("/a")));
        // Decomposed and composed.
        assert!(same(Path::new("/Gro\u{308}ße"), Path::new("/Größe")));
        assert!(!same(Path::new("/a/b"), Path::new("/a")) && !same(Path::new("/privat"), Path::new("/")));
    }
}
