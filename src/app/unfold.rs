//! How a branch of the navigation pane opens and closes: its arrow turns, its rows come out from
//! under the row they belong to, and everything below makes room (Challenger uses
//! `Effect::Cascade`, 280 ms). Needs nothing but egui and `motion.rs`: the lab (`examples/lab`)
//! shows the same file with all its effects.
//!
//! `Unfolding::step` says how far a branch is, `show` draws its rows. Under way they are drawn
//! where they belong in the end, their shapes are taken back and put on the screen moved, faded
//! or bent as a mesh. A branch at rest is drawn as always; branches inside a moving one may move
//! too.

use super::motion::{bend, fade_shape, take_back, Genie, Spring};
use eframe::egui::{
    emath::TSTransform, epaint::ClippedShape, pos2, vec2, Color32, Context, CornerRadius, Id, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder,
};
use std::collections::HashMap;

/// All of them are in the lab; Challenger uses `Cascade`.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Cut,
    Slide,
    Spring,
    Cascade,
    Cards,
    Accordion,
    Blinds,
    Fan,
    Roll,
    Genie,
}

#[allow(dead_code)]
impl Effect {
    pub const ALL: [Effect; 10] = [
        Effect::Cut,
        Effect::Slide,
        Effect::Spring,
        Effect::Cascade,
        Effect::Cards,
        Effect::Accordion,
        Effect::Blinds,
        Effect::Fan,
        Effect::Roll,
        Effect::Genie,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Ohne",
            Effect::Slide => "Gleiten",
            Effect::Spring => "Feder",
            Effect::Cascade => "Kaskade",
            Effect::Cards => "Karten",
            Effect::Accordion => "Ziehharmonika",
            Effect::Blinds => "Jalousie",
            Effect::Fan => "Fächer",
            Effect::Roll => "Rolle",
            Effect::Genie => "Flaschengeist",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute: Die Einträge sind sofort da oder weg.",
            Effect::Slide => "Die Einträge kommen wie eine Schublade unter ihrem Ordner hervor. Ruhig, passt zum Menüband.",
            Effect::Spring => "Wie Gleiten, am Ende dehnt sich die Liste kurz und zieht sich wieder zusammen.",
            Effect::Cascade => "Es wird Platz, dann kommen die Einträge einer nach dem anderen von links. Passt zu den Bereichen.",
            Effect::Cards => "Ein Stapel fährt nach unten und legt einen Eintrag nach dem anderen ab.",
            Effect::Accordion => "Die Liste zieht sich auseinander wie ein gefalteter Papierstreifen, mit Licht und Schatten.",
            Effect::Blinds => "Jeder Eintrag dreht sich wie eine Lamelle in den Blick, oben zuerst.",
            Effect::Fan => "Die Einträge schwenken um den Pfeil herum an ihren Platz.",
            Effect::Roll => "Eine Papierrolle läuft nach unten und rollt die Liste ab.",
            Effect::Genie => "Die Liste strömt aus dem Pfeil und wird wieder hineingesogen. Passt zu den Fenstern.",
        }
    }
}

/// The branches that are opening or closing.
pub struct Unfolding {
    pub effect: Effect,
    /// Until it has settled.
    pub secs: f32,
    /// The branch turned last is held there by hand (0 = closed, 1 = open).
    pub held: Option<f32>,
    /// With the frame they were drawn in last: one inside a branch that has closed is not drawn
    /// any more.
    moving: HashMap<Id, (Spring, u64)>,
    last: Option<Id>,
}

impl Unfolding {
    pub fn new(effect: Effect, secs: f32) -> Unfolding {
        Unfolding { effect, secs, held: None, moving: HashMap::new(), last: None }
    }

    /// How far branch `id` was open when it was drawn last (`open`: where it rests), for its arrow.
    pub fn at(&self, id: Id, open: bool) -> f32 {
        let rest = if open { 1.0 } else { 0.0 };
        self.held.filter(|_| self.last == Some(id)).or(self.moving.get(&id).map(|(spring, _)| spring.x)).unwrap_or(rest)
    }

    /// How far branch `id` is open now (0 to 1, a little more with `Effect::Spring`); `turned`: it
    /// was opened or closed in this frame. Only then something moves.
    pub fn step(&mut self, ctx: &Context, id: Id, open: bool, turned: bool) -> f32 {
        let target = if open { 1.0 } else { 0.0 };
        let frame = ctx.cumulative_pass_nr();
        let cut = self.effect == Effect::Cut;
        self.moving.retain(|_, (_, drawn)| !cut && *drawn + 2 > frame);
        if turned {
            self.last = Some(id);
            if !cut {
                self.moving.entry(id).or_insert((Spring { x: 1.0 - target, v: 0.0 }, frame));
            }
        }
        if let Some(x) = self.held.filter(|_| self.last == Some(id)) {
            return x;
        }
        let Some((spring, drawn)) = self.moving.get_mut(&id) else { return target };
        *drawn = frame;
        // A slow first frame must not swallow the motion.
        spring.run(target, ctx.input(|i| i.stable_dt).min(1.0 / 30.0), self.secs, self.effect == Effect::Spring);
        let now = *spring;
        if now.x == target && now.v == 0.0 {
            self.moving.remove(&id);
        }
        ctx.request_repaint();
        now.x
    }

    #[allow(dead_code)]
    pub fn moving(&self) -> bool {
        self.held.is_none() && !self.moving.is_empty()
    }
}

/// The arrow of a branch: to the right when it is closed, down when it is open.
pub fn arrow(p: &Painter, c: Pos2, size: f32, x: f32, color: Color32) {
    let (sin, cos) = (x * std::f32::consts::FRAC_PI_2).sin_cos();
    let at = |dx: f32, dy: f32| c + vec2(dx * cos - dy * sin, dx * sin + dy * cos);
    let (h, q) = (size * 0.5, size * 0.25);
    let st = Stroke::new(1.3_f32, color);
    p.line_segment([at(-q, -h), at(q, 0.0)], st);
    p.line_segment([at(q, 0.0), at(-q, h)], st);
}

/// What the rows look like.
#[derive(Clone, Copy)]
pub struct Rows {
    pub height: f32,
    /// Behind them.
    pub fill: Color32,
    /// Middle of the arrow that opened them.
    pub arrow: Pos2,
}

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// Draws the rows of a branch below what `ui` has shown so far, `x` = how far it is open.
pub fn show(ui: &mut Ui, id: Id, effect: Effect, x: f32, rows: Rows, add: impl FnOnce(&mut Ui)) {
    // What comes below keeps its ids (a click on it counts) whether this is open, closed or under
    // way: always two are used up.
    if x <= 0.0 {
        ui.skip_ahead_auto_ids(2);
        return;
    }
    let inside = UiBuilder::new().id(id.with("rows"));
    if x == 1.0 {
        ui.scope_builder(inside, add);
        ui.skip_ahead_auto_ids(1);
        return;
    }
    let ctx = ui.ctx().clone();
    let (layer, window) = (ui.layer_id(), ui.clip_rect());
    let from = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
    let place = ui.available_rect_before_wrap();
    let mut child = ui.new_child(inside.max_rect(place));
    add(&mut child);
    let full = Rect::from_min_size(place.min, vec2(place.width(), child.min_rect().height()));
    // A long branch moves as if it ended at the edge of the window: the rest is never seen.
    let reach = Rect::from_min_max(full.min, pos2(full.max.x, full.max.y.min(window.max.y).max(full.min.y)));
    // Nobody can aim at a row that is somewhere else.
    ui.interact(reach, id.with("cover"), Sense::click_and_drag());
    let shapes: Vec<ClippedShape> = take_back(&ctx, layer, from).into_iter().filter(|s| s.shape.visual_bounding_rect().is_finite()).collect();

    let pose = Pose { effect, x, reach, rows };
    let room = pose.room();
    ui.allocate_exact_size(vec2(full.width(), room), Sense::hover());
    let strip = Rect::from_min_size(full.min, vec2(full.width(), room)).intersect(window);
    let drawn = pose.place(&ctx, shapes, strip, window);
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for s in drawn {
            list.add(s.clip_rect, s.shape);
        }
    });
}

/// The rows between closed (0) and open (1).
struct Pose {
    effect: Effect,
    x: f32,
    /// Where they are in the end, as far as they are seen.
    reach: Rect,
    rows: Rows,
}

impl Pose {
    /// How far away the eye is.
    const DISTANCE: f32 = 260.0;

    fn room(&self) -> f32 {
        let full = self.reach.height();
        let x = self.x;
        match self.effect {
            // The rows of these come later than the room for them.
            Effect::Cascade | Effect::Blinds | Effect::Fan => full * (1.0 - (1.0 - x.min(1.0)).powi(2)),
            Effect::Genie => (self.genie().map(self.reach.left_bottom()).y - self.reach.min.y).clamp(0.0, full),
            _ => full * x,
        }
    }

    fn genie(&self) -> Genie {
        Genie::new(1.0 - self.x.min(1.0), self.reach, Rect::from_center_size(self.rows.arrow, vec2(8.0, 4.0)))
    }

    /// Number of the row at `y`.
    fn row(&self, y: f32) -> usize {
        ((y - self.reach.min.y) / self.rows.height).max(0.0) as usize
    }

    /// How far row `i` is if one comes after the other, the lower the later.
    fn turn(&self, i: usize) -> f32 {
        let count = (self.reach.height() / self.rows.height).max(1.0);
        smooth(self.x * 1.9 - (i as f32 / count).min(1.0) * 0.9)
    }

    fn place(&self, ctx: &Context, shapes: Vec<ClippedShape>, strip: Rect, window: Rect) -> Vec<ClippedShape> {
        let (top, x) = (self.reach.min.y, self.x);
        let row_of = |s: &ClippedShape| self.row(s.shape.visual_bounding_rect().center().y);
        let moved = |mut s: ClippedShape, by: TSTransform, fade: f32| {
            s.shape.transform(by);
            if fade < 1.0 {
                fade_shape(&mut s.shape, fade);
            }
            ClippedShape { clip_rect: (by * s.clip_rect).intersect(strip), shape: s.shape }
        };
        let shift = |by: f32| TSTransform::from_translation(vec2(0.0, by));
        let bar = |r: Rect, c: Color32| ClippedShape { clip_rect: strip, shape: Shape::rect_filled(r, CornerRadius::ZERO, c) };
        match self.effect {
            // Pulled out too far the rows spread.
            Effect::Spring if x > 1.0 => shapes
                .into_iter()
                .map(|s| {
                    let down = (row_of(&s) as f32 + 0.5) * self.rows.height;
                    moved(s, shift(down * (x - 1.0)), 1.0)
                })
                .collect(),
            Effect::Cut | Effect::Slide | Effect::Spring => shapes.into_iter().map(|s| moved(s, shift((x - 1.0) * self.reach.height()), 1.0)).collect(),
            Effect::Cascade => shapes
                .into_iter()
                .map(|s| {
                    let k = self.turn(row_of(&s));
                    moved(s, TSTransform::from_translation(vec2((k - 1.0) * 46.0, 0.0)), k)
                })
                .collect(),
            Effect::Cards => {
                // The pile's upper edge; what it has passed lies in its place.
                let h = self.rows.height;
                let pile = self.reach.height() * x - h;
                let next = ((pile / h).floor() + 1.0).max(0.0) as usize;
                let last = (self.reach.height() / h).ceil() as usize;
                let (mut lying, mut card) = (vec![], vec![]);
                for s in shapes {
                    let i = row_of(&s);
                    if i < next {
                        lying.push(moved(s, TSTransform::IDENTITY, 1.0));
                    } else if i == next {
                        card.push(moved(s, shift(pile - i as f32 * h), 1.0));
                    }
                }
                if next < last {
                    let r = Rect::from_min_size(pos2(self.reach.min.x, top + pile), vec2(self.reach.width(), h));
                    lying.push(ClippedShape { clip_rect: strip, shape: shade(Rect::from_min_max(pos2(r.min.x, r.min.y - 9.0), r.right_top()), Color32::TRANSPARENT, Color32::from_black_alpha(90)) });
                    lying.push(bar(r, lighter(self.rows.fill, 0.1)));
                    // The edges of the cards below it.
                    for k in 0..(last - next - 1).min(3) {
                        let y = r.max.y - 1.0 - k as f32 * 2.0;
                        lying.push(bar(Rect::from_min_max(pos2(r.min.x, y), pos2(r.max.x, y + 1.0)), lighter(self.rows.fill, 0.35)));
                    }
                }
                lying.extend(card);
                lying
            }
            Effect::Roll => {
                let edge = top + self.reach.height() * x;
                let mut out: Vec<_> = shapes.into_iter().map(|s| moved(s, TSTransform::IDENTITY, 1.0)).collect();
                // The less paper is left, the thinner.
                let thick = 5.0 + 9.0 * (1.0 - x).max(0.0).sqrt();
                let roll = Rect::from_min_max(pos2(self.reach.min.x + 2.0, edge - thick), pos2(self.reach.max.x - 2.0, edge));
                let (light, dark) = (lighter(self.rows.fill, 0.42), lighter(self.rows.fill, 0.1));
                let above = Rect::from_min_max(pos2(roll.min.x, roll.min.y - 8.0), roll.right_top());
                out.push(ClippedShape { clip_rect: strip, shape: shade(above, Color32::TRANSPARENT, Color32::from_black_alpha(80)) });
                let shine = roll.min.y + thick * 0.35;
                out.push(ClippedShape { clip_rect: strip, shape: shade(Rect::from_min_max(roll.min, pos2(roll.max.x, shine)), dark, light) });
                out.push(ClippedShape { clip_rect: strip, shape: shade(Rect::from_min_max(pos2(roll.min.x, shine), roll.max), light, dark) });
                out
            }
            Effect::Accordion | Effect::Blinds => {
                let accordion = self.effect == Effect::Accordion;
                let mut out = vec![];
                let mut by_row: Vec<Vec<ClippedShape>> = vec![];
                for s in shapes {
                    let i = row_of(&s);
                    if by_row.len() <= i {
                        by_row.resize_with(i + 1, Vec::new);
                    }
                    by_row[i].push(s);
                }
                let h = self.rows.height;
                let middle = self.reach.center().x;
                for (i, mut row) in by_row.into_iter().enumerate() {
                    let r = Rect::from_min_size(pos2(self.reach.min.x, top + i as f32 * h), vec2(self.reach.width(), h));
                    if r.min.y >= self.reach.max.y {
                        break;
                    }
                    // How far it has turned towards the eye.
                    let k = if accordion { x.clamp(0.0, 1.0) } else { self.turn(i) };
                    if k <= 0.0 {
                        continue;
                    }
                    let away = (1.0 - k * k).max(0.0).sqrt();
                    // The paper itself is only seen while it is folded.
                    let paper = lighter(self.rows.fill, if i % 2 == 0 { 0.16 } else { 0.07 }).gamma_multiply((away * 2.0).min(1.0));
                    row.insert(0, ClippedShape { clip_rect: r, shape: Shape::rect_filled(r, CornerRadius::ZERO, paper) });
                    let light = if accordion { 1.0 - away * if i % 2 == 0 { 0.1 } else { 0.4 } } else { 0.35 + 0.65 * k };
                    let to = |p: Pos2| {
                        let f = (p.y - r.min.y) / h;
                        let (y, deep) = if accordion {
                            // Every second fold lies at the back.
                            (top + (i as f32 + f) * h * k, if i % 2 == 0 { f } else { 1.0 - f } * h * away)
                        } else {
                            (r.center().y + (f - 0.5) * h * k, (0.5 - f) * h * away)
                        };
                        let size = Self::DISTANCE / (Self::DISTANCE + deep);
                        pos2(middle + (p.x - middle) * size, y)
                    };
                    out.extend(bend(ctx, row, to, light).into_iter().map(|shape| ClippedShape { clip_rect: strip, shape }));
                }
                out
            }
            Effect::Fan => {
                let pivot = self.rows.arrow;
                let mut out = vec![];
                for s in shapes {
                    let k = self.turn(row_of(&s));
                    if k <= 0.0 {
                        continue;
                    }
                    let (sin, cos) = (-(1.0 - k) * 1.1).sin_cos();
                    let to = |p: Pos2| {
                        let d = p - pivot;
                        pivot + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
                    };
                    out.extend(bend(ctx, vec![s], to, 1.0).into_iter().map(|mut shape| {
                        fade_shape(&mut shape, k);
                        ClippedShape { clip_rect: strip, shape }
                    }));
                }
                out
            }
            Effect::Genie => {
                let genie = self.genie();
                let mut sheet = vec![ClippedShape { clip_rect: self.reach, shape: Shape::rect_filled(self.reach, CornerRadius::ZERO, lighter(self.rows.fill, 0.12 * (1.0 - x).clamp(0.0, 1.0).sqrt())) }];
                sheet.extend(shapes.into_iter().map(|mut s| {
                    s.clip_rect = s.clip_rect.intersect(self.reach);
                    s
                }));
                bend(ctx, sheet, |p| genie.map(p), 1.0)
                    .into_iter()
                    .map(|mut shape| {
                        fade_shape(&mut shape, (x * 8.0).min(1.0));
                        ClippedShape { clip_rect: window, shape }
                    })
                    .collect()
            }
        }
    }
}

/// Towards the other end of the scale: lighter if it is dark, darker if it is light.
fn lighter(c: Color32, k: f32) -> Color32 {
    let to = if c.r() < 128 { Color32::WHITE } else { Color32::BLACK };
    c.lerp_to_gamma(to, k * if c.r() < 128 { 1.0 } else { 0.6 })
}

/// From one colour above to another below.
fn shade(r: Rect, above: Color32, below: Color32) -> Shape {
    let mut m = Mesh::default();
    for (y, c) in [(r.min.y, above), (r.max.y, below)] {
        m.colored_vertex(pos2(r.min.x, y), c);
        m.colored_vertex(pos2(r.max.x, y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    Shape::mesh(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    /// A branch with five rows (one of them a branch with three) and a row below. How many frames
    /// it moves and where the row below is then; `most`: the furthest down it was.
    fn run(ctx: &Context, u: &mut Unfolding, open: [bool; 2], mut turned: [bool; 2], clock: &mut f64) -> (usize, f32, f32) {
        let mut most = 0.0_f32;
        for n in 0..1000 {
            *clock += 1.0 / 120.0;
            let input = egui::RawInput { time: Some(*clock), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))), ..Default::default() };
            let mut below = 0.0;
            let mut id = None;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let row = |ui: &mut Ui, name: &str| {
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                        ui.painter().text(r.min, egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), Color32::WHITE);
                        r
                    };
                    let rows = |r: Rect| Rows { height: 20.0, fill: Color32::BLACK, arrow: r.left_center() };
                    let top = row(ui, "branch");
                    let (a, b) = (Id::new("a"), Id::new("b"));
                    let x = u.step(ctx, a, open[0], turned[0]);
                    show(ui, a, u.effect, x, rows(top), |ui| {
                        (0..4).for_each(|_| _ = row(ui, "row"));
                        let inner = row(ui, "inside");
                        let x = u.step(ctx, b, open[1], turned[1]);
                        show(ui, b, u.effect, x, rows(inner), |ui| (0..3).for_each(|_| _ = row(ui, "deep")));
                    });
                    below = row(ui, "below").min.y;
                    id = Some(ui.next_auto_id());
                });
            });
            assert_eq!(id, ctx.data_mut(|d| *d.get_temp_mut_or(Id::new("below"), id)), "{:?}: a click on the row below gets lost", u.effect);
            turned = [false; 2];
            most = most.max(below);
            if !u.moving() {
                return (n, below, most);
            }
        }
        panic!("{:?} never rests", u.effect);
    }

    #[test]
    fn branches_come_to_rest() {
        for effect in Effect::ALL {
            let (ctx, mut clock, mut u) = (Context::default(), 0.0, Unfolding::new(effect, 0.3));
            let cut = effect == Effect::Cut;
            let mut go = |open, turned| run(&ctx, &mut u, open, turned, &mut clock);
            assert_eq!(go([false, false], [false; 2]), (0, 20.0, 20.0), "{effect:?}");
            let (frames, below, most) = go([true, false], [true, false]);
            assert_eq!(below, 120.0, "{effect:?}");
            assert!(cut || (15..120).contains(&frames), "{effect:?}: {frames} frames");
            assert!(most <= if effect == Effect::Spring { 135.0 } else { 120.5 }, "{effect:?}: {most}");
            // One inside it, then both at once; the inner one is gone before it has arrived.
            assert_eq!(go([true, true], [false, true]).1, 180.0, "{effect:?}");
            assert_eq!(go([false, false], [true, true]).1, 20.0, "{effect:?}");
            assert_eq!(go([true, true], [true, true]).1, 180.0, "{effect:?}");
            assert_eq!(go([false, true], [true, false]).1, 20.0, "{effect:?}");
            assert_eq!(go([true, true], [false, false]).1, 180.0, "{effect:?}: opened by something else it does not move");
        }
    }
}
