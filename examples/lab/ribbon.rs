//! Experiment: the ribbon folds, unfolds and changes its tab (`src/app/fold.rs`).
//!
//! `LAB_EFFECT=0..8`, `LAB_AT=0..1` (held there by hand), `LAB_FROM=0..2` (tab), `LAB_TO=0..2`
//! (another tab a few frames later; `LAB_AT` then holds that change).

use crate::fold::Effect;
use crate::window::Window;
use crate::{pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{Context, Key, Ui};

pub struct Ribbon {
    timing: Timing,
    bench: Bench,
    to: Option<usize>,
    frame: u32,
}

impl Ribbon {
    pub fn new(window: &mut Window, chosen: bool) -> Ribbon {
        let number = |name| var::<usize>(name).filter(|_| chosen);
        if let Some(e) = number("LAB_EFFECT") {
            window.folding.effect = Effect::ALL[e.min(8)];
        }
        if let Some(tab) = number("LAB_FROM") {
            window.tab = tab.min(2);
        }
        Ribbon { timing: Timing::new(window.folding.secs, var("LAB_AT").filter(|_| chosen)), bench: Bench::default(), to: number("LAB_TO"), frame: 0 }
    }
}

impl Experiment for Ribbon {
    fn name(&self) -> &'static str {
        "Menüband aufklappen"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.folding.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        self.timing.controls(ui, &format!("Menüband {}", w.folding.effect.name()));
        crate::keys(ui, "Leertaste auf- und zuklappen, 1 Start, 2 Freigeben, 3 Ansicht, Pfeile links/rechts Effekt. Mit der Maus wie in Challenger: Reiter oder Pfeil oben rechts");
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        self.frame += 1;
        if let Some(tab) = self.to.filter(|_| self.frame == 8) {
            w.pick_tab(tab.min(2));
        }
        for (key, tab) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
            if pressed(ctx, key) {
                w.pick_tab(tab);
            }
        }
        if pressed(ctx, Key::Space) || self.timing.due(ctx) {
            w.open = !w.open;
        }
        w.folding.effect = step(ctx, w.folding.effect, &Effect::ALL);
        (w.folding.secs, w.folding.held) = (self.timing.secs(), self.timing.held);
    }

    /// Each effect: folded and open twice, then another tab twice.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        self.bench.run(ctx, &Effect::ALL, 6, w, |w, e, n| {
            w.folding.effect = e;
            match n {
                0..4 => w.open = n % 2 == 1,
                _ => w.tab = (w.tab + 1) % 3,
            }
        })
    }
}
