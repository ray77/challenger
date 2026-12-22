//! Experiment: the folder "Desktop" in blue, to find it at a glance (chosen: `Look::Tone` = `icons::desktop`). All looks side by side (large,
//! as a tile and in the navigation pane's size, next to its neighbours), the chosen one in the
//! navigation pane on the left too.
//!
//! `LAB_EFFECT=0..4` (look), `LAB_COMPARE=0` (the files instead of the looks).

use crate::window::Window;
use crate::{icons, look, pressed, step, var, Experiment, Timing};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, CornerRadius, FontId, Id, Key, Painter, Rect, Sense, Stroke, StrokeKind, Ui};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Today,
    White,
    Tone,
    Large,
    Screen,
}

impl Look {
    pub const ALL: [Look; 5] = [Look::Today, Look::White, Look::Tone, Look::Large, Look::Screen];

    fn name(self) -> &'static str {
        match self {
            Look::Today => "Wie bisher",
            Look::White => "Blau mit Weiß",
            Look::Tone => "Blau in Blau",
            Look::Large => "Großer Bildschirm",
            Look::Screen => "Schreibtischfläche",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Look::Today => "Wie bisher: Der Ordner ist gelb wie alle, nur der kleine Bildschirm darauf ist blau.",
            Look::White => "Der ganze Ordner ist blau, der Bildschirm darauf weiß.",
            Look::Tone => "Der ganze Ordner ist blau, der Bildschirm darauf dunkelblau, wie bei den Ordnern von macOS.",
            Look::Large => "Der Ordner bleibt gelb, davor steht ein großer, gefüllter blauer Bildschirm.",
            Look::Screen => "Kein Ordner: eine blaue Schreibtischfläche mit Symbolen und Leiste. („Dieser Rechner“ ist ein Bildschirm mit Fuß.)",
        }
    }
}

/// The chosen one, for the navigation pane (its icons are plain functions).
static NOW: AtomicUsize = AtomicUsize::new(2);

pub fn chosen(p: &Painter, r: Rect) {
    draw(p, r, Look::ALL[NOW.load(Relaxed)]);
}

/// A folder of the navigation pane as Challenger draws it.
pub fn badged(p: &Painter, r: Rect, name: &str) {
    icons::folder(p, r);
    icons::folder_badge(p, r, name);
}

/// The folder "Desktop" in this look.
pub fn draw(p: &Painter, r: Rect, look: Look) {
    let w = r.width().min(r.height());
    let r = Rect::from_center_size(r.center(), vec2(w, w));
    // Where Challenger's badges are.
    let c = pos2(r.center().x, r.center().y + w * 0.13);
    match look {
        Look::Today => badged(p, r, "Desktop"),
        Look::White => icons::desktop_in(p, r, Color32::WHITE),
        Look::Tone => icons::desktop(p, r),
        Look::Large => {
            icons::folder(p, r);
            let g = w * 0.58;
            let screen = Rect::from_center_size(c - vec2(0.0, g * 0.06), vec2(g, g * 0.6));
            p.rect_filled(screen.expand(w * 0.035), CornerRadius::same((g * 0.12) as u8), Color32::from_rgb(16, 74, 150));
            p.rect_filled(screen, CornerRadius::same((g * 0.07) as u8), Color32::from_rgb(64, 156, 245));
            foot(p, screen.expand(w * 0.035), g * 0.8, Stroke::new((w * 0.06).max(1.2), Color32::from_rgb(16, 74, 150)));
        }
        Look::Screen => {
            let all = Rect::from_center_size(r.center(), vec2(w, w * 0.78));
            let round = CornerRadius::same((w * 0.08) as u8);
            p.rect_filled(all, round, Color32::from_rgb(20, 84, 168));
            let area = all.shrink((w * 0.05).max(1.0));
            p.rect_filled(area, CornerRadius::same((w * 0.04) as u8), Color32::from_rgb(64, 152, 240));
            let bar = area.with_min_y(area.max.y - w * 0.14);
            p.rect_filled(bar, CornerRadius::ZERO, Color32::from_rgb(14, 60, 124));
            for row in 0..2 {
                let at = area.min + vec2(w * 0.12, w * (0.12 + 0.2 * row as f32));
                p.rect_filled(Rect::from_min_size(at, vec2(w * 0.12, w * 0.12)), CornerRadius::same((w * 0.02) as u8), Color32::WHITE);
            }
        }
    }
}

fn foot(p: &Painter, screen: Rect, wide: f32, st: Stroke) {
    let (x, y) = (screen.center().x, screen.max.y + wide * 0.2);
    p.line_segment([pos2(x, screen.max.y), pos2(x, y)], st);
    p.line_segment([pos2(x - wide * 0.27, y), pos2(x + wide * 0.27, y)], st);
}

pub struct Desktops {
    timing: Timing,
    look: Look,
    compare: bool,
}

impl Desktops {
    pub fn new(window: &mut Window, chosen: bool) -> Desktops {
        if chosen {
            // More room for the cards.
            window.right = None;
        }
        let look = var::<usize>("LAB_EFFECT").filter(|_| chosen).map_or(Look::Tone, |e| Look::ALL[e.min(4)]);
        Desktops { timing: Timing::new(0.0, None), look, compare: !(chosen && var::<u32>("LAB_COMPARE") == Some(0)) }
    }
}

impl Experiment for Desktops {
    fn name(&self) -> &'static str {
        "Desktop-Symbol"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut self.look, Look::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.compare, "Alle nebeneinander");
            ui.separator();
            crate::dark_switch(ui);
            ui.separator();
            if ui.button(if self.timing.copied { "Kopiert" } else { "Einstellung kopieren" }).clicked() {
                ui.ctx().copy_text(format!("Desktop-Symbol: {}", self.look.name()));
                self.timing.copied = true;
            }
        });
        crate::keys(ui, "Pfeile links/rechts Variante, Leertaste alle nebeneinander oder Dateiliste; ein Klick auf eine Karte wählt sie. Links im Navigationsbereich steht die gewählte");
        w.desktop_cards = self.compare.then_some(self.look);
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        if pressed(ctx, Key::Space) {
            self.compare = !self.compare;
        }
        if let Some(clicked) = w.desktop_clicked.take() {
            (self.look, self.timing.copied) = (clicked, false);
        }
        self.look = step(ctx, self.look, &Look::ALL);
        NOW.store(self.look as usize, Relaxed);
        w.desktop_cards = self.compare.then_some(self.look);
        w.nav = true;
    }

    /// Nothing moves here.
    fn bench(&mut self, _: &Context, _: &mut Window) -> bool {
        false
    }
}

/// One card for each look; the one that was clicked.
pub fn cards(ui: &mut Ui, chosen: Look) -> Option<Look> {
    let area = ui.max_rect().shrink(6.0);
    let size = vec2(area.width() / 2.0, area.height() / 3.0);
    let mut clicked = None;
    for (i, look) in Look::ALL.into_iter().enumerate() {
        let card = Rect::from_min_size(area.min + vec2((i % 2) as f32 * size.x, (i / 2) as f32 * size.y), size).shrink(5.0);
        let resp = ui.interact(card, Id::new(("desktops", i)), Sense::click());
        if resp.clicked() {
            clicked = Some(look);
        }
        let on = look == chosen;
        let p = ui.painter().with_clip_rect(card.expand(2.0));
        let color = if on { look::sel_border() } else if resp.hovered() { look::muted() } else { look::border() };
        p.rect_filled(card, CornerRadius::same(5), look::bg());
        p.rect_stroke(card, CornerRadius::same(5), Stroke::new(if on { 2.0_f32 } else { 1.0 }, color), StrokeKind::Inside);
        p.text(card.min + vec2(14.0, 15.0), Align2::LEFT_CENTER, look.name(), FontId::proportional(13.5), if on { look::text() } else { look::muted() });
        let middle = card.center().y + 12.0;
        let large = (card.height() - 50.0).min(96.0);
        draw(&p, Rect::from_center_size(pos2(card.min.x + 20.0 + large / 2.0, middle), vec2(large, large)), look);
        draw(&p, Rect::from_center_size(pos2(card.min.x + 62.0 + large, middle), vec2(48.0, 48.0)), look);
        // As in the navigation pane.
        for (k, name) in ["Desktop", "Downloads", "Dokumente", "Bilder"].into_iter().enumerate() {
            let at = pos2(card.min.x + 118.0 + large, middle + (k as f32 - 1.5) * 26.0);
            let r = Rect::from_center_size(at, vec2(16.0, 16.0));
            if k == 0 {
                draw(&p, r, look);
            } else {
                badged(&p, r, name);
            }
            p.text(at + vec2(16.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), look::text());
        }
    }
    clicked
}
