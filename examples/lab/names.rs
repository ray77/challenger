//! Experiment: names too long for their column run out towards its end instead of being cut off.
//!
//! `LAB_EFFECT=0..7` (variant), `LAB_COMPARE=0` (the list instead of all variants side by side).

use crate::window::Window;
use crate::{pressed, step, var, Experiment, Timing};
use eframe::egui::{self, vec2, Color32, Context, FontId, Key, Painter, Pos2, Rect, Ui};

pub use crate::long_name::{End, Style};

/// Like Challenger: what follows the last dot stays with `End::Extension`.
pub fn draw(p: &Painter, left: Pos2, width: f32, text: &str, font: FontId, color: Color32, style: Style) {
    let keep = text.rfind('.').filter(|i| *i > 0).map_or(0, |i| text.len() - i);
    crate::long_name::draw(p, left, width, text, keep, font, color, style);
}

pub struct Names {
    timing: Timing,
}

impl Names {
    pub fn new(window: &mut Window, chosen: bool) -> Names {
        if let Some(e) = var::<usize>("LAB_EFFECT").filter(|_| chosen) {
            window.names = Style::new(End::ALL[e.min(7)]);
        }
        window.compare = !(chosen && var::<u32>("LAB_COMPARE") == Some(0));
        Names { timing: Timing::new(0.0, None) }
    }
}

impl Experiment for Names {
    fn name(&self) -> &'static str {
        "Lange Namen"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        let mut end = w.names.end;
        crate::effects(ui, &mut end, End::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        if end != w.names.end {
            w.names = Style::new(end);
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut w.compare, "Alle nebeneinander");
            ui.separator();
            ui.label("Spaltenbreite");
            ui.add(egui::Slider::new(&mut w.name_width, 120.0..=460.0).step_by(1.0).show_value(false));
            ui.separator();
            ui.add_enabled_ui(w.names.length > 0.0, |ui| {
                ui.label("Länge");
                if ui.add(egui::Slider::new(&mut w.names.length, 8.0..=200.0).step_by(2.0).suffix(" Punkte")).changed() {
                    self.timing.copied = false;
                }
            });
            ui.separator();
            crate::dark_switch(ui);
            ui.separator();
            if ui.button(if self.timing.copied { "Kopiert" } else { "Einstellung kopieren" }).clicked() {
                ui.ctx().copy_text(format!("Lange Namen: {}, {:.0} Punkte", w.names.end.name(), w.names.length));
                self.timing.copied = true;
            }
        });
        crate::keys(ui, "Leertaste alle nebeneinander oder Dateiliste, Pfeile links/rechts Variante");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        if pressed(ctx, Key::Space) {
            w.compare = !w.compare;
        }
        let end = step(ctx, w.names.end, &End::ALL);
        if end != w.names.end {
            w.names = Style::new(end);
        }
    }

    /// Nothing moves here.
    fn bench(&mut self, _: &Context, _: &mut Window) -> bool {
        false
    }
}

/// Room of the cards that show a variant each.
pub fn cards(area: Rect) -> impl Iterator<Item = (End, Rect)> {
    let size = vec2(area.width() / 4.0, area.height() / 2.0);
    End::ALL.into_iter().enumerate().map(move |(i, e)| (e, Rect::from_min_size(area.min + vec2((i % 4) as f32 * size.x, (i / 4) as f32 * size.y), size).shrink(7.0)))
}
