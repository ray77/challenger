//! Experiment: navigation pane, preview pane and details pane come and go (`src/app/motion.rs`).
//!
//! `LAB_EFFECT=0..6`, `LAB_AT=0..1` (held there by hand), `LAB_RIGHT=details`.

use crate::motion::Effect;
use crate::window::Window;
use crate::{pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{Context, Key, Ui};

pub struct Panes {
    timing: Timing,
    bench: Bench,
}

impl Panes {
    pub fn new(window: &mut Window, chosen: bool) -> Panes {
        let var = |name| var::<String>(name).filter(|_| chosen);
        if let Some(e) = var("LAB_EFFECT").and_then(|v| v.parse::<usize>().ok()) {
            window.panes.effect = Effect::ALL[e.min(6)];
        }
        if var("LAB_RIGHT").as_deref() == Some("details") {
            (window.right, window.last) = (Some(2), 2);
        }
        Panes { timing: Timing::new(window.panes.secs, var("LAB_AT").and_then(|v| v.parse().ok())), bench: Bench::default() }
    }
}

impl Experiment for Panes {
    fn name(&self) -> &'static str {
        "Bereiche ein- und ausblenden"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.panes.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        self.timing.controls(ui, w.panes.effect.name());
        crate::keys(ui, "1 Navigationsbereich, 2 Vorschaufenster, 3 Detailbereich, Leertaste alle, Pfeile links/rechts Effekt");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        for (key, n) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
            if pressed(ctx, key) {
                w.toggle(n);
            }
        }
        if pressed(ctx, Key::Space) || self.timing.due(ctx) {
            w.all(!(w.nav || w.right.is_some()));
        }
        w.panes.effect = step(ctx, w.panes.effect, &Effect::ALL);
        (w.panes.secs, w.panes.held) = (self.timing.secs(), self.timing.held);
    }

    /// Each effect: away and back, three times.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        self.bench.run(ctx, &Effect::ALL, 6, w, |w, e, n| {
            w.panes.effect = e;
            w.all(n % 2 == 1);
        })
    }
}
