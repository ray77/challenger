//! Experiment: dragging files (drag and drop). How what is dragged follows the mouse, how the
//! folder it would land in shows, how it lands there or flies back (the effects: `src/app/drag.rs`).
//! Drag any file of the window with the mouse onto a folder (or next to one, or press Escape).
//!
//! `LAB_EFFECT=0..8`, `LAB_AT=0..1` (the demo held there: up to 0.8 on its way, then it lands),
//! `LAB_COUNT=1..5` (how many files are dragged), `LAB_VIEW=0..7` (in the order of the ribbon, more
//! room for it), `LAB_SLOW=1` (slow motion), `LAB_ENDLESS=1` (the demo again and again).

use crate::drag::{Drag, Effect, Style};
use crate::window::{View, Window};
use crate::{pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{self, vec2, Color32, Context, Key, Pos2, Ui};

/// Where the demo goes: from file `DEMO.0` to folder `DEMO.1`, in seconds.
pub const DEMO: (usize, usize, f32) = (6, 0, 1.4);

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

pub struct Dragging {
    timing: Timing,
    bench: Bench,
}

impl Dragging {
    pub fn new(window: &mut Window, chosen: bool) -> Dragging {
        let number = |name| var::<usize>(name).filter(|_| chosen);
        if let Some(e) = number("LAB_EFFECT") {
            window.dragging.effect = Effect::ALL[e.min(Effect::ALL.len() - 1)];
        }
        if let Some(n) = number("LAB_COUNT") {
            window.count = n.clamp(1, 5);
        }
        if let Some(v) = number("LAB_VIEW") {
            (window.view, window.right) = (View::ALL[v.min(7)], None);
        }
        let mut timing = Timing::new(window.dragging.secs, var("LAB_AT").filter(|_| chosen));
        timing.slow = number("LAB_SLOW").is_some();
        timing.endless = number("LAB_ENDLESS").map(|_| 0.0);
        Dragging { timing, bench: Bench::default() }
    }
}

/// The demo's pointer after `s` (0..1) of its way: out to the right, then into the folder.
fn demo_pointer(w: &Window, s: f32) -> Option<Pos2> {
    let a = w.places.iter().find(|p| p.0 == DEMO.0)?.2.center();
    let b = w.places.iter().find(|p| p.0 == DEMO.1)?.2.center();
    let e = smooth(s);
    Some(a + (b - a) * e + vec2(340.0 * (std::f32::consts::PI * s).sin(), -60.0 * (std::f32::consts::TAU * s).sin()))
}

/// Starts the demo's drag.
fn demo_start(w: &mut Window) -> bool {
    let Some(a) = w.places.iter().find(|p| p.0 == DEMO.0).map(|p| p.2.center()) else { return false };
    w.carried = (0..w.count).map(|i| DEMO.0 + i).collect();
    w.drag.start(w.count, Some(a), a);
    true
}

impl Experiment for Dragging {
    fn name(&self) -> &'static str {
        "Ziehen und Ablegen"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.dragging.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        ui.horizontal(|ui| {
            ui.label("Dateien");
            for n in 1..=5 {
                ui.selectable_value(&mut w.count, n, n.to_string());
            }
            ui.separator();
            ui.checkbox(&mut w.dragging.digits, "0 und 1");
            ui.separator();
            if ui.button("Vorführen").clicked() {
                w.demo = Some(0.0);
            }
            ui.label(egui::RichText::new("oder selbst eine Datei auf einen Ordner ziehen").color(Color32::GRAY));
        });
        ui.add_space(4.0);
        self.timing.controls(ui, &format!("Ziehen {}", w.dragging.effect.name()));
        crate::keys(ui, "Leertaste vorführen, Escape beim Ziehen bricht ab, Pfeile links/rechts Effekt. „Dauer“ ist das Ablegen, „Von Hand“ hält die Vorführung an einer Stelle");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        w.dragging.effect = step(ctx, w.dragging.effect, &Effect::ALL);
        w.dragging.secs = self.timing.secs;
        w.dragging.pace = if self.timing.slow { 1.0 / 6.0 } else { 1.0 };
        // (In slow motion the way to the folder takes longer than the time between two.)
        let idle = w.demo.is_none() && !w.drag.moving();
        if pressed(ctx, Key::Space) || idle && self.timing.due(ctx) {
            w.demo = Some(0.0);
        }
        w.drag_by_lab = false;
        // Held there: the demo played up to that point, frame by frame, every frame anew.
        if let Some(at) = self.timing.held {
            let style = Style { pace: 1.0, ..w.dragging };
            let mut drag = Drag::default();
            std::mem::swap(&mut drag, &mut w.drag);
            if demo_start(w) {
                let way = at.min(0.8) / 0.8 * DEMO.2;
                let landing = ((at - 0.8) / 0.2).max(0.0) * (style.secs * 1.6 + if style.digits { 1.0 } else { 0.0 });
                let (mut t, dt) = (0.0, 1.0 / 120.0);
                while t < way + landing {
                    let s = (t / DEMO.2).min(1.0);
                    let down = t < DEMO.2 || at < 0.8;
                    w.drag_step(dt, demo_pointer(w, s), down, false, style);
                    t += dt;
                }
            } else {
                w.drag = drag;
            }
            w.drag_by_lab = true;
            w.demo = None;
            return;
        }
        if let Some(t) = w.demo {
            if t == 0.0 && !demo_start(w) {
                w.demo = None;
                return;
            }
            let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0) * w.dragging.pace;
            let s = t / DEMO.2;
            let style = w.dragging;
            w.drag_step(dt / w.dragging.pace, demo_pointer(w, s.min(1.0)), s < 1.0, false, style);
            w.drag_by_lab = true;
            w.demo = if w.drag.moving() { Some(t + dt) } else { None };
        }
    }

    /// Each effect: the demo twice.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        let busy = w.demo.is_some();
        self.bench.run(ctx, &Effect::ALL, 2, w, |w, e, _| {
            w.dragging.effect = e;
            if !busy {
                w.demo = Some(0.0);
            }
        })
    }
}
