//! Experiment: symbols for the eight views in the ribbon's field "Layout" that can be told apart
//! (`src/app/view_icon.rs`), all looks side by side in their real size, the chosen one in the
//! ribbon and enlarged.
//!
//! `LAB_EFFECT=0..6` (look), `LAB_COMPARE=0` (the files instead of the looks).

use crate::view_icon::{draw, Look};
use crate::window::{View, Window};
use crate::{look, pressed, step, var, Experiment, Timing};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, CornerRadius, FontId, Id, Key, Painter, Rect, Sense, Stroke, StrokeKind, Ui};

const BLUE: Color32 = Color32::from_rgb(70, 140, 210);

pub struct Symbols {
    timing: Timing,
    compare: bool,
}

impl Symbols {
    pub fn new(window: &mut Window, chosen: bool) -> Symbols {
        if let Some(e) = var::<usize>("LAB_EFFECT").filter(|_| chosen) {
            window.symbols = Look::ALL[e.min(6)];
        }
        Symbols { timing: Timing::new(0.0, None), compare: !(chosen && var::<u32>("LAB_COMPARE") == Some(0)) }
    }
}

impl Experiment for Symbols {
    fn name(&self) -> &'static str {
        "Symbole"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.symbols, Look::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.compare, "Alle nebeneinander");
            ui.separator();
            crate::dark_switch(ui);
            ui.separator();
            if ui.button(if self.timing.copied { "Kopiert" } else { "Einstellung kopieren" }).clicked() {
                ui.ctx().copy_text(format!("Layout-Symbole: {}", w.symbols.name()));
                self.timing.copied = true;
            }
        });
        crate::keys(ui, "Leertaste alle nebeneinander oder Dateiliste, Pfeile links/rechts Variante; ein Klick auf eine Karte wählt sie");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        if pressed(ctx, Key::Space) {
            self.compare = !self.compare;
        }
        w.symbols = step(ctx, w.symbols, &Look::ALL);
        w.symbol_cards = self.compare;
        // The field is in this tab.
        w.tab = 2;
        w.open = true;
    }

    /// Nothing moves here.
    fn bench(&mut self, _: &Context, _: &mut Window) -> bool {
        false
    }
}

/// The symbol of a view in the ribbon.
pub fn view(p: &Painter, center: egui::Pos2, view: View, chosen: Look) {
    draw(p, Rect::from_center_size(center, vec2(16.0, 16.0)), view as usize, chosen, look::muted(), BLUE);
}

/// The whole field once for each look, and the chosen one enlarged.
pub fn cards(ui: &mut Ui, chosen: &mut Look, now: View) {
    let area = ui.max_rect().shrink(6.0);
    let size = vec2(area.width() / 2.0, area.height() / 4.0);
    let place = |i: usize| Rect::from_min_size(area.min + vec2((i % 2) as f32 * size.x, (i / 2) as f32 * size.y), size).shrink(5.0);
    for (i, look) in Look::ALL.into_iter().enumerate() {
        let card = place(i);
        let resp = ui.interact(card, Id::new(("symbols", i)), Sense::click());
        if resp.clicked() {
            *chosen = look;
        }
        let on = look == *chosen;
        let p = ui.painter().with_clip_rect(card.expand(2.0));
        let color = if on { look::sel_border() } else if resp.hovered() { look::muted() } else { look::border() };
        p.rect_filled(card, CornerRadius::same(5), look::bar());
        p.rect_stroke(card, CornerRadius::same(5), Stroke::new(if on { 2.0_f32 } else { 1.0 }, color), StrokeKind::Inside);
        p.text(card.min + vec2(14.0, 15.0), Align2::LEFT_CENTER, look.name(), FontId::proportional(13.5), if on { look::text() } else { look::muted() });
        let column = ((card.width() - 20.0) / 3.0).min(172.0);
        for (k, view) in View::ALL.into_iter().enumerate() {
            let r = Rect::from_min_size(card.min + vec2(10.0 + (k / 3) as f32 * column, 28.0 + (k % 3) as f32 * 27.0), vec2(column - 2.0, 26.0));
            if view == now {
                p.rect_filled(r, CornerRadius::ZERO, look::sel());
                p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, look::sel_border()), StrokeKind::Inside);
            }
            self::view(&p, pos2(r.min.x + 13.0, r.center().y), view, look);
            p.text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, view.name(), FontId::proportional(13.0), look::text());
        }
    }
    let card = place(Look::ALL.len());
    let p = ui.painter();
    p.text(card.min + vec2(14.0, 15.0), Align2::LEFT_CENTER, format!("{}, vergrößert", chosen.name()), FontId::proportional(13.5), look::muted());
    let step = (card.width() - 20.0) / 8.0;
    // Whole points for each step of the grid.
    let side = 16.0 * (step * 0.8 / 16.0).floor().max(1.0);
    for k in 0..8 {
        draw(p, Rect::from_center_size(pos2(card.min.x + 10.0 + (k as f32 + 0.5) * step, card.center().y + 10.0), vec2(side, side)), k, *chosen, look::muted(), BLUE);
    }
}
