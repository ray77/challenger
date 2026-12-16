//! Experiment: windows inside Challenger's window opening and closing: the copy window, the
//! keyboard shortcuts ("?"), a question and the settings (the effects: `src/app/popup.rs`).
//!
//! `LAB_EFFECT=0..11`, `LAB_TURN=degrees` (Eindrehen), `LAB_MS=100..1200`, `LAB_AT=0..1` (held there by hand), `LAB_OPEN=copy|keys|ask|settings`
//! (open at the start), `LAB_GLASS=0..90` (see-through, percent: the background; negative: the
//! whole window), `LAB_BLUR=0..40` (how far what lies behind is blurred then, points).

use crate::dialogs::Popup;
use crate::popup::Effect;
use crate::window::Window;
use crate::{pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{self, Color32, Context, Key, Ui};

pub struct Popups {
    timing: Timing,
    bench: Bench,
    /// Opened in the first frame.
    open: Option<Popup>,
}

impl Popups {
    pub fn new(window: &mut Window, chosen: bool) -> Popups {
        let number = |name| var::<usize>(name).filter(|_| chosen);
        if let Some(e) = number("LAB_EFFECT") {
            window.popping.effect = Effect::ALL[e.min(Effect::ALL.len() - 1)];
        }
        if let Some(g) = var::<f32>("LAB_GLASS").filter(|_| chosen) {
            window.glass = (g.abs() / 100.0).min(0.9);
            window.glass_whole = g < 0.0;
        }
        if let Some(ms) = var::<f32>("LAB_MS").filter(|_| chosen) {
            window.popping.secs = (ms / 1000.0).clamp(0.1, 1.2);
        }
        if let Some(t) = var::<f32>("LAB_TURN").filter(|_| chosen) {
            window.popping.turn = t;
        }
        if let Some(b) = var::<f32>("LAB_BLUR").filter(|_| chosen) {
            window.blur = b.clamp(0.0, 40.0);
        }
        let open = std::env::var("LAB_OPEN").ok().filter(|_| chosen).and_then(|n| Popup::from_name(&n));
        if chosen {
            // "Kopieren" and "Löschen" are on it.
            window.tab = 0;
        }
        Popups { timing: Timing::new(window.popping.secs, var("LAB_AT").filter(|_| chosen)), bench: Bench::default(), open }
    }
}

impl Experiment for Popups {
    fn name(&self) -> &'static str {
        "Fenster aufgehen"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.popping.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        ui.horizontal(|ui| {
            ui.label("Öffnen");
            for p in Popup::ALL {
                if ui.add(egui::Button::new(p.name()).selected(w.shown.contains(&p))).clicked() {
                    w.toggle_popup(ui.ctx(), p);
                }
            }
            ui.separator();
            if ui.button("Alle schließen").clicked() {
                w.shown.clear();
            }
            ui.label(egui::RichText::new("oder im Menüband: Start › Kopieren, Start › Löschen, das ? oben rechts").color(Color32::GRAY));
        });
        ui.horizontal(|ui| {
            ui.label("Transparenz");
            let mut percent = w.glass * 100.0;
            if ui.add(egui::Slider::new(&mut percent, 0.0..=90.0).step_by(5.0).suffix(" %")).changed() {
                (w.glass, self.timing.copied) = (percent / 100.0, false);
            }
            if ui.checkbox(&mut w.glass_whole, "Ganzes Fenster, auch Text").changed() {
                self.timing.copied = false;
            }
            ui.label(egui::RichText::new("sonst nur der Hintergrund").color(Color32::GRAY));
            ui.separator();
            ui.add_enabled_ui(w.glass > 0.0, |ui| {
                ui.label("Unschärfe");
                if ui.add(egui::Slider::new(&mut w.blur, 0.0..=40.0).step_by(1.0).fixed_decimals(0).suffix(" pt")).changed() {
                    self.timing.copied = false;
                }
            });
        });
        let spins = w.popping.effect == Effect::Spin;
        if spins {
            ui.horizontal(|ui| {
                ui.label("Drehung");
                if ui.add(egui::Slider::new(&mut w.popping.turn, -720.0..=720.0).step_by(15.0).fixed_decimals(0).suffix("°")).changed() {
                    self.timing.copied = false;
                }
                ui.label(egui::RichText::new("360° ist einmal ganz herum, unter 0 dreht es gegen den Uhrzeigersinn").color(Color32::GRAY));
            });
        }
        let turn = if spins { format!(", Drehung {:.0}°", w.popping.turn) } else { String::new() };
        self.timing.more = turn + &match (w.glass > 0.0, w.glass_whole) {
            (false, _) => String::new(),
            (true, whole) => format!(", Transparenz {:.0} %{}, Unschärfe {:.0} pt", w.glass * 100.0, if whole { " ganzes Fenster" } else { " Hintergrund" }, w.blur),
        };
        ui.add_space(4.0);
        self.timing.controls(ui, &format!("Fenster {}", w.popping.effect.name()));
        crate::keys(ui, "Leertaste öffnen und schließen, 1 Kopieren, 2 Tastenkürzel, 3 Frage, 4 Einstellungen, Escape schließt das oberste, Pfeile links/rechts Effekt. Schließen dauert 70 % der Zeit");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        if let Some(p) = self.open.take() {
            w.open_popup(ctx, p);
        }
        w.popping.effect = step(ctx, w.popping.effect, &Effect::ALL);
        (w.popping.secs, w.popping.held) = (self.timing.secs(), self.timing.held);
        for (key, p) in [(Key::Num1, Popup::Copy), (Key::Num2, Popup::Keys), (Key::Num3, Popup::Ask), (Key::Num4, Popup::Settings)] {
            if pressed(ctx, key) {
                w.toggle_popup(ctx, p);
            }
        }
        if pressed(ctx, Key::Space) || self.timing.due(ctx) {
            let p = w.last_popup;
            w.toggle_popup(ctx, p);
        }
        if pressed(ctx, Key::Escape) {
            w.shown.pop();
        }
        // By hand there must be one to hold.
        if self.timing.held.is_some() && w.shown.is_empty() {
            let p = w.last_popup;
            w.open_popup(ctx, p);
        }
    }

    /// Each effect: every window opened and closed.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        let busy = w.pops.moving();
        self.bench.run(ctx, &Effect::ALL, 8, w, |w, e, n| {
            w.popping.effect = e;
            if !busy {
                let p = Popup::ALL[n as usize / 2 % 4];
                w.toggle_popup(ctx, p);
            }
        })
    }
}
