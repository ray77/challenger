//! Experiment: the files change from one view to another (`src/app/switch.rs`).
//!
//! `LAB_EFFECT=0..7`, `LAB_FROM=0..7` and `LAB_TO=0..7` (views in the order of the ribbon),
//! `LAB_AT=0..1` (held there by hand).

use crate::switch::Effect;
use crate::window::{View, Window};
use crate::{pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{Context, Key, Ui};

pub struct Views {
    timing: Timing,
    bench: Bench,
    /// The view before this one, for the space bar.
    before: View,
    now: View,
    /// `LAB_TO`, taken once the first view has been drawn.
    to: Option<usize>,
    frame: u32,
}

impl Views {
    pub fn new(window: &mut Window, chosen: bool) -> Views {
        let var = |name| var::<usize>(name).filter(|_| chosen);
        let at = crate::var("LAB_AT").filter(|_| chosen);
        if let Some(e) = var("LAB_EFFECT") {
            window.views.effect = Effect::ALL[e.min(7)];
        }
        if let Some(v) = var("LAB_FROM") {
            window.view = View::ALL[v.min(7)];
        }
        Views { timing: Timing::new(window.views.secs, at), bench: Bench::default(), before: View::List, now: window.view, to: var("LAB_TO"), frame: 0 }
    }
}

impl Experiment for Views {
    fn name(&self) -> &'static str {
        "Ansicht wechseln"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.views.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        self.timing.controls(ui, w.views.effect.name());
        crate::keys(ui, &format!("1 bis 8 Ansicht, Leertaste zurück zu „{}“, Pfeile links/rechts Effekt", self.before.name()));
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        self.frame += 1;
        if self.frame == 5 {
            if let Some(v) = self.to {
                w.view = View::ALL[v.min(7)];
            }
        }
        let keys = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];
        for (key, view) in keys.into_iter().zip(View::ALL) {
            if pressed(ctx, key) {
                w.view = view;
            }
        }
        if pressed(ctx, Key::Space) {
            w.view = self.before;
        }
        if self.timing.due(ctx) {
            w.view = View::ALL[(w.view as usize + 5) % 8];
        }
        if w.view != self.now {
            (self.before, self.now) = (self.now, w.view);
        }
        w.views.effect = step(ctx, w.views.effect, &Effect::ALL);
        (w.views.secs, w.views.held) = (self.timing.secs(), self.timing.held);
    }

    /// Each effect through all views.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        self.bench.run(ctx, &Effect::ALL, 8, w, |w, e, n| {
            w.views.effect = e;
            w.view = View::ALL[(n as usize * 5 + 5) % 8];
        })
    }
}
