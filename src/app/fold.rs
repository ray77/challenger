//! How the ribbon folds and unfolds, and how its tabs change (`show` around its body; Challenger
//! uses `Effect::Slide`, 180 ms). Needs
//! nothing but egui: the lab (`examples/lab`) shows the same file with all its effects.
//!
//! The body is drawn where it belongs in the end; while something moves its shapes are taken back
//! and put on the screen shifted, faded or bent as a mesh. The room it takes grows along, so
//! everything below moves with it. Icon and text of a button stay together: what lies on the same
//! widget moves as one.

use super::motion::{bend, fade_shape, take_back, Genie, Spring};
use eframe::egui::{emath::TSTransform, epaint::ClippedShape, pos2, vec2, Color32, Context, Id, Pos2, Rect, Sense, Shape, Ui, UiBuilder};
use std::sync::Arc;

/// All of them are in the lab; Challenger uses `Slide`.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Cut,
    Slide,
    Curtain,
    Spring,
    Cascade,
    Fly,
    Map,
    Flap,
    Genie,
}

#[allow(dead_code)]
impl Effect {
    pub const ALL: [Effect; 9] =
        [Effect::Cut, Effect::Slide, Effect::Curtain, Effect::Spring, Effect::Cascade, Effect::Fly, Effect::Map, Effect::Flap, Effect::Genie];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Ohne",
            Effect::Slide => "Gleiten",
            Effect::Curtain => "Vorhang",
            Effect::Spring => "Feder",
            Effect::Cascade => "Kaskade",
            Effect::Fly => "Fliegen",
            Effect::Map => "Faltplan",
            Effect::Flap => "Klappe",
            Effect::Genie => "Flaschengeist",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute: Das Menüband ist sofort da oder weg.",
            Effect::Slide => "Das Menüband kommt wie eine Schublade unter den Reitern hervor.",
            Effect::Curtain => "Die Knöpfe stehen still, die Unterkante gibt sie frei. Am ruhigsten.",
            Effect::Spring => "Wie Gleiten, federt am Ende aber leicht nach.",
            Effect::Cascade => "Die Knöpfe fallen von links nach rechts einer nach dem anderen an ihren Platz. Passt zu den Bereichen.",
            Effect::Fly => "Die Knöpfe fliegen aus dem angeklickten Reiter an ihren Platz und zurück. Passt zum Wechsel der Ansicht.",
            Effect::Map => "Das Menüband faltet sich auf wie ein Stadtplan, mit Licht und Schatten.",
            Effect::Flap => "Das Menüband klappt an der Kante unter den Reitern auf, mit Perspektive.",
            Effect::Genie => "Das Menüband strömt aus dem angeklickten Reiter und wird wieder hineingesogen.",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub effect: Effect,
    /// Until it has settled.
    pub secs: f32,
    /// Held there by hand (0 = folded, 1 = open; after another tab: 0 = the old one, 1 = the new one).
    pub held: Option<f32>,
}

/// The body of the ribbon.
pub struct Body {
    pub open: bool,
    pub height: f32,
    pub fill: Color32,
    /// Which tab it shows (counted from the left) and where that tab is.
    pub tab: usize,
    pub button: Rect,
}

#[derive(Clone)]
struct State {
    fold: Spring,
    open: bool,
    tab: usize,
    /// Another tab: how far, which way (1 = to one further right), what was seen before.
    change: Spring,
    way: f32,
    old: Option<Arc<Vec<ClippedShape>>>,
    /// What was seen in the last frame.
    last: Arc<Vec<ClippedShape>>,
}

/// Something that moves as one.
struct Part {
    shape: ClippedShape,
    /// Middle of the button it belongs to.
    at: Pos2,
}

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// Draws the body below what `ui` has shown so far (nothing while it is folded); true while it
/// moves. In the first frame it does not.
pub fn show(ui: &mut Ui, id: Id, body: Body, motion: Motion, add: impl FnOnce(&mut Ui)) -> bool {
    let ctx = ui.ctx().clone();
    let effect = motion.effect;
    let target = if body.open { 1.0 } else { 0.0 };
    // A slow first frame must not swallow the motion.
    let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0);
    let still = Spring { x: 1.0, v: 0.0 };
    let mut st = ctx
        .data(|d| d.get_temp::<State>(id))
        .unwrap_or(State { fold: Spring { x: target, v: 0.0 }, open: body.open, tab: body.tab, change: still, way: 1.0, old: None, last: Arc::default() });
    if st.tab != body.tab {
        // While it is (nearly) folded there is nothing to change from.
        if st.fold.x > 0.3 && effect != Effect::Cut {
            st.old = Some(st.last.clone());
            st.way = if body.tab > st.tab { 1.0 } else { -1.0 };
            st.change = Spring { x: 0.0, v: 0.0 };
        }
        st.tab = body.tab;
    }
    if st.open != body.open {
        (st.open, st.change, st.old) = (body.open, still, None);
    }
    match motion.held {
        Some(x) if st.old.is_some() => (st.fold, st.change) = (still, Spring { x, v: 0.0 }),
        Some(x) => st.fold = Spring { x, v: 0.0 },
        None if effect == Effect::Cut => (st.fold, st.change) = (Spring { x: target, v: 0.0 }, still),
        None => {
            st.fold.run(target, dt, motion.secs, effect == Effect::Spring);
            st.change.run(1.0, dt, motion.secs, false);
        }
    }
    let free = motion.held.is_none();
    if free && st.change.x >= 1.0 {
        st.old = None;
    }
    let folding = free && (st.fold.x != target || st.fold.v != 0.0);
    let moving = folding || free && st.change.x < 1.0;
    if moving {
        ctx.request_repaint();
    }
    let x = st.fold.x;
    if x > 0.0 {
        let full = Rect::from_min_size(ui.available_rect_before_wrap().min, vec2(ui.available_width(), body.height));
        let pose = Pose::new(effect, x, full, body.button);
        let (strip, _) = ui.allocate_exact_size(vec2(full.width(), pose.height), Sense::hover());
        let flat = !matches!(effect, Effect::Map | Effect::Flap | Effect::Genie);
        // Where the bent sheet leaves room its own shadow lies.
        let fill = if flat || x == 1.0 { body.fill } else { body.fill.lerp_to_gamma(Color32::BLACK, 0.45) };
        // With the strip as clip: a panel's own clip is that of its last frame.
        ctx.graphics_mut(|g| g.entry(ui.layer_id()).add(strip, Shape::rect_filled(strip, 0.0, fill)));

        let layer = ui.layer_id();
        let from = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
        let mut inside = ui.new_child(UiBuilder::new().id(id.with("body")).max_rect(full));
        inside.set_clip_rect(full);
        add(&mut inside);
        // Nobody can aim at a button that is somewhere else; at the end of opening, when the buttons
        // are within a few points of their places, they can be clicked already.
        if folding && (!body.open || x < 0.97) {
            ui.interact(full, id.with("cover"), Sense::click_and_drag());
        }
        if x == 1.0 && st.old.is_none() {
            if effect != Effect::Cut {
                st.last = Arc::new(ctx.graphics(|g| g.get(layer).map_or(vec![], |l| l.all_entries().skip(from).cloned().collect())));
            }
        } else {
            let shapes = take_back(&ctx, layer, from);
            st.last = Arc::new(shapes.clone());
            let mut parts = parts(ui, shapes);
            if let Some(old) = &st.old {
                parts = changed(parts, old, effect, st.change.x.clamp(0.0, 1.0), st.way, full, body.button);
            }
            let drawn = if x == 1.0 { parts.into_iter().map(|p| p.shape).collect() } else { pose.place(ui, parts, body.fill, strip) };
            ctx.graphics_mut(|g| {
                let list = g.entry(layer);
                for s in drawn {
                    list.add(s.clip_rect, s.shape);
                }
            });
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, st));
    moving
}

/// Is any of the body to be seen (the tab stays marked until it has folded)?
pub fn seen(ctx: &Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<State>(id)).is_some_and(|s| s.fold.x > 0.0)
}

/// Finds the button each shape lies on.
fn parts(ui: &Ui, shapes: Vec<ClippedShape>) -> Vec<Part> {
    let layer = ui.layer_id();
    let buttons: Vec<Rect> = ui.ctx().viewport(|v| v.this_pass.widgets.get_layer(layer).filter(|w| w.sense.senses_click()).map(|w| w.rect).collect());
    shapes
        .into_iter()
        .filter(|s| s.shape.visual_bounding_rect().is_finite())
        .map(|shape| {
            let c = shape.shape.visual_bounding_rect().center();
            // The smallest one: what covers everything while it moves is no button.
            let on = buttons.iter().filter(|r| r.contains(c) && r.width() < 400.0).min_by(|a, b| a.area().total_cmp(&b.area()));
            Part { at: on.map_or(c, |r| r.center()), shape }
        })
        .collect()
}

impl Part {
    fn change(&mut self, by: TSTransform, fade: f32) {
        self.shape.shape.transform(by);
        self.shape.clip_rect = by * self.shape.clip_rect;
        if fade < 1.0 {
            fade_shape(&mut self.shape.shape, fade);
        }
    }
    /// Smaller (`size`) about the middle of its button, which lies at `to`.
    fn bring(&mut self, to: Pos2, size: f32, fade: f32) {
        self.change(TSTransform::new(to.to_vec2() - self.at.to_vec2() * size, size), fade);
    }
}

/// On the way from the buttons of one tab to those of another.
fn changed(new: Vec<Part>, old: &[ClippedShape], effect: Effect, c: f32, way: f32, full: Rect, button: Rect) -> Vec<Part> {
    let old = old.iter().cloned().map(|shape| Part { at: Pos2::ZERO, shape });
    let gone = (1.0 - c * 2.2).max(0.0);
    let mut out = vec![];
    match effect {
        Effect::Curtain => {
            // An edge runs across in the direction of the new tab.
            let edge = if way > 0.0 { full.max.x - full.width() * c } else { full.min.x + full.width() * c };
            let (left, right) = full.split_left_right_at_x(edge);
            let (seen, hidden) = if way > 0.0 { (right, left) } else { (left, right) };
            for (parts, side) in [(old.collect::<Vec<_>>(), hidden), (new, seen)] {
                out.extend(parts.into_iter().map(|mut p| {
                    p.shape.clip_rect = p.shape.clip_rect.intersect(side);
                    p
                }));
            }
            return out;
        }
        Effect::Cascade => {
            out.extend(old.map(|mut p| {
                p.change(TSTransform::from_translation(vec2(0.0, 26.0 * c)), gone);
                p
            }));
            for mut p in new {
                let k = fall(c, &p, full);
                p.change(TSTransform::from_translation(vec2(0.0, (k - 1.0) * 46.0)), k);
                out.push(p);
            }
        }
        Effect::Fly => {
            out.extend(old.map(|mut p| {
                p.change(TSTransform::IDENTITY, gone);
                p
            }));
            out.extend(new.into_iter().map(|p| fly(p, c, full, button)));
        }
        _ => {
            out.extend(old.map(|mut p| {
                p.change(TSTransform::from_translation(vec2(-way * 90.0 * c, 0.0)), gone);
                p
            }));
            out.extend(new.into_iter().map(|mut p| {
                p.change(TSTransform::from_translation(vec2(way * 90.0 * (1.0 - c), 0.0)), smooth(c * 1.3 - 0.3));
                p
            }));
        }
    }
    for p in &mut out {
        p.shape.clip_rect = p.shape.clip_rect.intersect(full);
    }
    out
}

/// How far a button has fallen: the further right, the later.
fn fall(x: f32, p: &Part, full: Rect) -> f32 {
    let across = ((p.at.x - full.min.x) / full.width()).clamp(0.0, 1.0);
    smooth(x * 1.9 - across * 0.9)
}

/// From the tab to its place: the further away, the later.
fn fly(mut p: Part, x: f32, full: Rect, button: Rect) -> Part {
    let start = pos2(button.center().x, full.min.y);
    let far = ((p.at.x - start.x).abs() / full.width()).min(1.0);
    let k = smooth(x * 1.5 - far * 0.5);
    let to = start + (p.at - start) * k;
    p.bring(to, 0.25 + 0.75 * k, (k * 1.4).min(1.0));
    p
}

/// The body between folded (0) and open (1).
struct Pose {
    effect: Effect,
    x: f32,
    full: Rect,
    button: Rect,
    /// Room it takes now.
    height: f32,
}

impl Pose {
    /// Folds of the map, how far away the eye is.
    const FOLDS: usize = 4;
    const DISTANCE: f32 = 420.0;

    fn new(effect: Effect, x: f32, full: Rect, button: Rect) -> Pose {
        let mut p = Pose { effect, x, full, button, height: 0.0 };
        // The buttons of these two come later than the room for them.
        let early = 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(2);
        p.height = match effect {
            _ if x == 1.0 => full.height(),
            Effect::Cascade | Effect::Fly => full.height() * early,
            Effect::Map | Effect::Flap | Effect::Genie => p.bent(full.left_bottom()).y - full.min.y,
            _ => full.height() * x,
        }
        .max(0.0);
        p
    }

    fn angle(&self) -> (f32, f32) {
        ((1.0 - self.x.min(1.0)) * std::f32::consts::FRAC_PI_2).sin_cos()
    }

    fn genie(&self) -> Genie {
        // Into the lower edge of the tab.
        Genie::new(1.0 - self.x.min(1.0), self.full, Rect::from_min_max(pos2(self.button.min.x, self.full.min.y), pos2(self.button.max.x, self.full.min.y)))
    }

    /// Where a point of the sheet is seen.
    fn bent(&self, p: Pos2) -> Pos2 {
        let (sin, cos) = self.angle();
        let middle = self.full.center().x;
        let down = p.y - self.full.min.y;
        match self.effect {
            Effect::Flap => {
                let size = Self::DISTANCE / (Self::DISTANCE + down * sin);
                pos2(middle + (p.x - middle) * size, self.full.min.y + down * cos * size)
            }
            Effect::Map => {
                let fold = self.full.height() / Self::FOLDS as f32;
                // Every second fold lies further back.
                let back = fold - (down.rem_euclid(2.0 * fold) - fold).abs();
                let size = Self::DISTANCE / (Self::DISTANCE + back * sin);
                pos2(middle + (p.x - middle) * size, self.full.min.y + down * cos)
            }
            _ => self.genie().map(p),
        }
    }

    fn place(&self, ui: &Ui, parts: Vec<Part>, fill: Color32, strip: Rect) -> Vec<ClippedShape> {
        let (x, full) = (self.x, self.full);
        let flat = |mut p: Part| {
            p.shape.clip_rect = p.shape.clip_rect.intersect(strip);
            p.shape
        };
        match self.effect {
            Effect::Cut | Effect::Curtain => parts.into_iter().map(flat).collect(),
            Effect::Slide | Effect::Spring => {
                let by = TSTransform::from_translation(vec2(0.0, (x - 1.0) * full.height()));
                parts
                    .into_iter()
                    .map(|mut p| {
                        p.change(by, 1.0);
                        flat(p)
                    })
                    .collect()
            }
            Effect::Cascade => parts
                .into_iter()
                .map(|mut p| {
                    let k = fall(x, &p, full);
                    p.change(TSTransform::from_translation(vec2(0.0, (k - 1.0) * 70.0)), k);
                    flat(p)
                })
                .collect(),
            Effect::Fly => parts.into_iter().map(|p| flat(fly(p, x, full, self.button))).collect(),
            Effect::Map | Effect::Flap | Effect::Genie => {
                let mut sheet = vec![ClippedShape { clip_rect: full, shape: Shape::rect_filled(full, 0.0, fill) }];
                sheet.extend(parts.into_iter().map(|p| p.shape));
                let (sin, _) = self.angle();
                let folds = if self.effect == Effect::Map { Self::FOLDS } else { 1 };
                let mut out = vec![];
                for i in 0..folds {
                    // Each fold has its own light.
                    let top = full.min.y + full.height() * i as f32 / folds as f32;
                    let part = Rect::from_min_size(pos2(full.min.x, top), vec2(full.width(), full.height() / folds as f32));
                    let light = match self.effect {
                        Effect::Genie => 1.0,
                        Effect::Map if i % 2 == 1 => 1.0 - 0.2 * sin,
                        _ => 1.0 - 0.6 * sin,
                    };
                    let cut = sheet.iter().filter_map(|s| {
                        let clip_rect = s.clip_rect.intersect(part);
                        (clip_rect.is_positive() && clip_rect.intersects(s.shape.visual_bounding_rect())).then(|| ClippedShape { clip_rect, shape: s.shape.clone() })
                    });
                    out.extend(bend(ui.ctx(), cut.collect(), |p| self.bent(p), light).into_iter().map(|shape| ClippedShape { clip_rect: strip, shape }));
                }
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    const HEADER: f32 = 30.0;

    /// Runs frames until the ribbon rests; how many it took and how high it is then.
    fn run(ctx: &Context, open: bool, tab: usize, effect: Effect, clock: &mut f64) -> (usize, f32) {
        for n in 0..1000 {
            *clock += 1.0 / 120.0;
            let input = egui::RawInput { time: Some(*clock), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
            let mut seen = (false, 0.0);
            let _ = ctx.run(input, |ctx| {
                egui::TopBottomPanel::top("ribbon").frame(egui::Frame::new()).show_separator_line(false).show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
                    let body = Body { open, height: 118.0, fill: Color32::GRAY, tab, button: Rect::from_min_size(header.min, vec2(60.0, HEADER)) };
                    seen.0 = show(ui, Id::new("fold"), body, Motion { effect, secs: 0.4, held: None }, |ui| {
                        ui.horizontal(|ui| (0..6).for_each(|i| drop(ui.button(format!("{tab} {i}")))));
                    });
                });
                seen.1 = 600.0 - ctx.available_rect().height() - HEADER;
            });
            if !seen.0 {
                return (n, seen.1);
            }
        }
        panic!("{effect:?} never rests");
    }

    #[test]
    fn ribbon_comes_to_rest() {
        for effect in Effect::ALL {
            let (ctx, mut clock) = (Context::default(), 0.0);
            let took = |frames: usize| assert!(effect == Effect::Cut && frames == 0 || (15..200).contains(&frames), "{effect:?}: {frames} frames");
            assert_eq!(run(&ctx, true, 0, effect, &mut clock), (0, 118.0), "{effect:?}: no motion at the start");
            let (frames, height) = run(&ctx, false, 0, effect, &mut clock);
            took(frames);
            assert_eq!(height, 0.0, "{effect:?}");
            let (frames, height) = run(&ctx, true, 1, effect, &mut clock);
            took(frames);
            assert_eq!(height, 118.0, "{effect:?}");
            // Another tab: as high as before.
            let (frames, height) = run(&ctx, true, 2, effect, &mut clock);
            took(frames);
            assert_eq!(height, 118.0, "{effect:?}");
        }
    }
}
