//! Experiment: the mouse pointer of an old computer over the files of its disks turns into
//! macOS's arrow when the mouse leaves them (`src/app/pointer.rs`), with the real pointer. The
//! card at the bottom right shows it enlarged.
//!
//! `LAB_EFFECT=0..9`, `LAB_AT=0..1` (held there by hand: 0 = arrow), `LAB_KIND=c64`, `LAB_DOTS=n`
//! (dots per pixel).

use crate::pointer::{Effect, Kind, Pictures, Want};
use crate::window::Window;
use crate::{look, pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, CornerRadius, FontId, Key, Rect, RichText, Stroke, StrokeKind, TextureHandle, Ui};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, msg_send_id};

/// The lab's only window.
pub fn lab_window() -> Option<Retained<AnyObject>> {
    // SAFETY: AppKit getters on the main thread.
    unsafe {
        let app: Retained<AnyObject> = msg_send_id![class!(NSApplication), sharedApplication];
        let all: Retained<AnyObject> = msg_send_id![&app, windows];
        let count: usize = msg_send![&all, count];
        let mut windows = (0..count).map(|i| -> Retained<AnyObject> { msg_send_id![&all, objectAtIndex: i] });
        windows.find(|w| msg_send![w, isVisible])
    }
}

pub struct Pointers {
    timing: Timing,
    bench: Bench,
    kind: Kind,
    /// Dots per pixel chosen by hand; what it is by itself.
    dots: Option<i32>,
    usual: i32,
    /// The card plays by itself: how far it is and where it goes (0 = arrow, 1 = the old one).
    card: (f32, f32),
    texture: Option<TextureHandle>,
}

impl Pointers {
    pub fn new(window: &mut Window, chosen: bool) -> Pointers {
        let pointer = &mut window.pointer;
        if let Some(e) = var::<usize>("LAB_EFFECT").filter(|_| chosen) {
            pointer.motion.effect = Effect::ALL[e.min(9)];
        }
        let kind = if chosen && var::<String>("LAB_KIND").is_some_and(|k| k == "c64") { Kind::C64 } else { Kind::Amiga };
        let timing = Timing::new(pointer.motion.secs, var("LAB_AT").filter(|_| chosen));
        Pointers { timing, bench: Bench::default(), kind, dots: var("LAB_DOTS").filter(|_| chosen), usual: 1, card: (1.0, 1.0), texture: None }
    }

    /// The pointer enlarged, in the corner of the files.
    fn show_card(&mut self, ctx: &Context, w: &mut Window) {
        let Some(window) = lab_window() else { return };
        w.pointer.dots = None;
        self.usual = w.pointer.pictures(&window, self.kind).map_or(1, Pictures::dots);
        w.pointer.dots = self.dots;
        let effect = w.pointer.motion.effect;
        // What the mouse does, unless the card plays by itself.
        let over = w.pointer.at();
        let x = self.timing.held.unwrap_or(if self.card != (1.0, 1.0) { self.card.0 } else if w.files.is_positive() && over > 0.0 { over } else { 1.0 });
        let Some(p) = w.pointer.pictures(&window, self.kind) else { return };
        let picture = p.at(effect, x);
        let side = picture.width() as usize;
        let image = egui::ColorImage::from_rgba_unmultiplied([side, side], picture.as_raw());
        let texture = self.texture.get_or_insert_with(|| ctx.load_texture("pointer", image.clone(), egui::TextureOptions::NEAREST));
        texture.set(image, egui::TextureOptions::NEAREST);
        let card = Rect::from_min_size(w.files.max - vec2(304.0, 324.0), vec2(290.0, 310.0));
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("pointer card"))).with_clip_rect(card);
        painter.rect(card, CornerRadius::same(6), look::bar(), Stroke::new(1.0_f32, look::border()), StrokeKind::Inside);
        painter.text(pos2(card.center().x, card.max.y - 14.0), Align2::CENTER_CENTER, "vergrößert", FontId::proportional(12.0), look::muted());
        // Whole dots of the screen for each dot, else it looks uneven.
        let dot = (if p.dots() > 3 { 2.5 } else { 4.0 } * ctx.pixels_per_point() / 2.0).round().max(1.0) / ctx.pixels_per_point();
        // Both pointers are below or around the tip.
        let place = Rect::from_center_size(card.center() - vec2(30.0, 50.0), vec2(1.0, 1.0) * side as f32 * dot);
        painter.image(texture.id(), place, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }

    fn turn_card(&mut self) {
        self.card.1 = 1.0 - self.card.1;
        if self.card.1 == 0.0 && self.card.0 == 0.0 {
            self.card.0 = 1.0;
        }
    }
}

impl Experiment for Pointers {
    fn name(&self) -> &'static str {
        "Mauszeiger"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.pointer.motion.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        ui.horizontal(|ui| {
            ui.label("Laufwerk");
            for (kind, name) in [(Kind::Amiga, "Amiga"), (Kind::C64, "C64")] {
                if ui.add(egui::Button::new(RichText::new(name)).selected(self.kind == kind)).clicked() {
                    (self.kind, self.dots, self.timing.copied) = (kind, None, false);
                }
            }
            ui.separator();
            ui.label("Größe");
            for n in 1..=8 {
                let chosen = self.dots.unwrap_or(self.usual) == n;
                if ui.add(egui::Button::new(n.to_string()).selected(chosen)).clicked() {
                    (self.dots, self.timing.copied) = (Some(n), false);
                }
            }
            ui.label(RichText::new("Bildschirmpunkte je Pixel, immer scharf").color(Color32::from_gray(190)));
        });
        ui.add_space(4.0);
        let kind = if self.kind == Kind::Amiga { "Amiga" } else { "C64" };
        self.timing.more = format!(", {kind} Größe {}", self.dots.unwrap_or(self.usual));
        self.timing.controls(ui, &format!("Mauszeiger {}", w.pointer.motion.effect.name()));
        crate::keys(ui, "Maus über die Dateien und wieder hinaus bewegen (Navigation, Menüband oder ganz aus dem Fenster). Leertaste spielt es in der Karte unten rechts, A wechselt Amiga und C64, Pfeile links/rechts Effekt");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        if pressed(ctx, Key::A) {
            self.kind = if self.kind == Kind::Amiga { Kind::C64 } else { Kind::Amiga };
            self.dots = None;
        }
        if pressed(ctx, Key::Space) || self.timing.due(ctx) {
            self.turn_card();
        }
        let p = &mut w.pointer;
        p.motion.effect = step(ctx, p.motion.effect, &Effect::ALL);
        (p.motion.secs, p.held, p.dots) = (self.timing.secs(), self.timing.held, self.dots);
        let by = ctx.input(|i| i.stable_dt).min(1.0 / 30.0) / p.motion.secs;
        let (at, to) = self.card;
        self.card.0 = if at < to { (at + by).min(to) } else { (at - by).max(to) };
        w.card_moving = self.card.0 != to;
        if w.card_moving {
            ctx.request_repaint();
        }
        w.disk = Some(self.kind);
        self.show_card(ctx, w);
    }

    /// Each effect there and back, twice, in the card.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        let turned = std::cell::Cell::new(false);
        let more = self.bench.run(ctx, &Effect::ALL, 4, w, |w, e, _| {
            w.pointer.motion.effect = e;
            turned.set(true);
        });
        if turned.get() {
            self.turn_card();
        }
        more
    }
}

/// Once in every frame, after everything is drawn: the pointer for where the mouse is.
pub fn show(ctx: &Context, w: &mut Window) -> bool {
    let Some(window) = lab_window() else { return false };
    crate::pointer::install(&window);
    let over = w.disk.filter(|_| ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| w.files.contains(p)));
    let want = match (ctx.output(|o| o.cursor_icon), over) {
        (egui::CursorIcon::Default, Some(kind)) => Want::Old(kind),
        (egui::CursorIcon::Default, None) => Want::Arrow,
        (_, over) => Want::Other(over),
    };
    w.pointer.frame(ctx, &window, want)
}
