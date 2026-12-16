//! How files get from one view to another (details, list, large icons …). Needs nothing but egui
//! and `motion.rs`: the lab (`examples/lab`) shows the same file with all its effects.
//!
//! The view is drawn as always; `Items` only notes which shapes belong to which file. When the
//! view changes, the last picture of the old one and the new one are mixed file by file until the
//! new one stands by itself. It can be clicked from the first moment on, and a further change
//! half-way starts from what is on the screen then.

use super::motion::{bend, fade_shape, take_back};
use eframe::egui::{self, emath::TSTransform, epaint::ClippedShape, pos2, vec2, Id, LayerId, Rect, Shape, Ui, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Cut,
    Fade,
    Fly,
    Swarm,
    Cascade,
    Zoom,
    Flip,
    Pile,
}

impl Effect {
    pub const ALL: [Effect; 8] = [Effect::Cut, Effect::Fade, Effect::Fly, Effect::Swarm, Effect::Cascade, Effect::Zoom, Effect::Flip, Effect::Pile];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Ohne",
            Effect::Fade => "Überblenden",
            Effect::Fly => "Fliegen",
            Effect::Swarm => "Schwarm",
            Effect::Cascade => "Kaskade",
            Effect::Zoom => "Zoom",
            Effect::Flip => "Anzeigetafel",
            Effect::Pile => "Kartenstapel",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute: Die neue Ansicht ist sofort da.",
            Effect::Fade => "Die alte Ansicht wird durchsichtig, die neue erscheint.",
            Effect::Fly => "Jede Datei fliegt geradewegs an ihren neuen Platz, ihr Symbol wächst oder schrumpft dabei mit.",
            Effect::Swarm => "Wie Fliegen, aber eine nach der anderen und im Bogen.",
            Effect::Cascade => "Wie bei den Bereichen: Die Einträge kommen einer nach dem anderen, oben zuerst.",
            Effect::Zoom => "Zu größeren Symbolen geht es hinein, zu kleineren wieder heraus.",
            Effect::Flip => "Die Einträge klappen um wie auf einer alten Anzeigetafel am Bahnhof, von oben nach unten.",
            Effect::Pile => "Alle Symbole sammeln sich auf einem Stapel und werden neu ausgeteilt.",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub effect: Effect,
    pub secs: f32,
    /// Held there by hand (0 = old view, 1 = new view).
    pub held: Option<f32>,
}

/// A file in a view.
#[derive(Clone)]
struct Item {
    key: u64,
    name: String,
    place: Rect,
    icon: Rect,
    /// Nothing when it lies outside of what is seen.
    shapes: Vec<ClippedShape>,
}

/// What is on the screen: the files, and the rest (column titles, scroll bar).
#[derive(Clone, Default)]
struct Picture {
    items: Vec<Item>,
    rest: Vec<ClippedShape>,
}

#[derive(Clone)]
struct State {
    /// The folder shown, the frame it was last drawn in: another one, or a gap, and nothing moves.
    folder: u64,
    pass: u64,
    view: u64,
    /// As it is on the screen, and the view as it would be without any motion.
    now: Arc<Picture>,
    whole: Arc<Picture>,
    /// Where the last change started; None: there was none yet.
    from: Option<Arc<Picture>>,
    /// 0 = just changed, 1 = done.
    clock: f32,
}

/// A file, and from where to where the shapes are its own.
struct Noted {
    key: u64,
    name: String,
    place: Rect,
    icon: Rect,
    shapes: std::ops::Range<usize>,
}

/// Notes the files while a view is drawn.
pub struct Items {
    layer: LayerId,
    list: Vec<Noted>,
    from: usize,
}

impl Items {
    fn next(&self, ui: &Ui) -> usize {
        ui.ctx().graphics_mut(|g| g.entry(self.layer).next_idx().0)
    }
    /// What is drawn from here on belongs to a file …
    pub fn start(&mut self, ui: &Ui) {
        self.from = self.next(ui);
    }
    /// … and up to here, to this one. `name` as it is drawn.
    pub fn done(&mut self, ui: &Ui, key: u64, name: &str, place: Rect, icon: Rect) {
        let shapes = self.from..self.next(ui);
        self.list.push(Noted { key, name: name.into(), place, icon, shapes });
    }
    /// A file outside of what is seen: it can come from there or go there. Those far away
    /// (`near`) are not worth noting, they just appear.
    pub fn unseen(&mut self, key: u64, place: Rect, icon: Rect) {
        self.list.push(Noted { key, name: String::new(), place, icon, shapes: 0..0 });
    }
    pub fn near(ui: &Ui, place: Rect) -> bool {
        ui.clip_rect().expand(1200.0).intersects(place)
    }

    /// Sorts the shapes drawn since `start` to their files.
    fn picture(self, start: usize, shapes: Vec<ClippedShape>) -> Picture {
        let count = shapes.len();
        let mut shapes: Vec<Option<ClippedShape>> = shapes.into_iter().map(Some).collect();
        let mut take = |range: std::ops::Range<usize>| -> Vec<ClippedShape> {
            range.filter_map(|i| shapes.get_mut(i.checked_sub(start)?)?.take()).filter(|s| s.shape != Shape::Noop).collect()
        };
        let items = self.list.into_iter().map(|n| Item { key: n.key, name: n.name, place: n.place, icon: n.icon, shapes: take(n.shapes) }).collect();
        Picture { items, rest: take(start..start + count) }
    }
}

/// The keys of the files seen in `folder` when it was last drawn.
pub fn seen(ctx: &egui::Context, id: Id, folder: u64) -> std::collections::HashSet<u64> {
    let state = ctx.data(|d| d.get_temp::<State>(id)).filter(|s| s.folder == folder);
    state.iter().flat_map(|s| &s.whole.items).filter(|i| !i.shapes.is_empty()).map(|i| i.key).collect()
}

/// Draws the view `view` of `folder` (any numbers that tell them apart); true while it changes.
pub fn show(ui: &mut Ui, id: Id, folder: u64, view: u64, motion: Motion, draw: impl FnOnce(&mut Ui, &mut Items)) -> bool {
    let ctx = ui.ctx().clone();
    let pass = ctx.cumulative_pass_nr();
    let (layer, area) = (ui.layer_id(), ui.max_rect().intersect(ui.clip_rect()));
    let next = || ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
    let start = next();
    let mut items = Items { layer, list: vec![], from: start };
    draw(ui, &mut items);

    let known = ctx.data(|d| d.get_temp::<State>(id)).filter(|s| s.folder == folder && pass.saturating_sub(s.pass) <= 1);
    let mut state = known.unwrap_or_else(|| State { folder, pass, view, now: Default::default(), whole: Default::default(), from: None, clock: 1.0 });
    state.pass = pass;
    if state.view != view {
        // Held by hand, 0 is to be the old view and not what was on the screen.
        let from = if motion.held.is_some() { &state.whole } else { &state.now };
        (state.view, state.from, state.clock) = (view, Some(from.clone()), 0.0);
    } else if state.clock < 1.0 {
        // A slow frame (pictures to load) must not swallow the motion.
        state.clock += ctx.input(|i| i.stable_dt).min(1.0 / 30.0) / motion.secs;
    }
    if motion.effect == Effect::Cut {
        state.clock = 1.0;
    }
    let clock = motion.held.unwrap_or(state.clock);
    match state.from.as_ref().filter(|_| clock < 1.0 && motion.effect != Effect::Cut) {
        None => {
            let shapes = ctx.graphics_mut(|g| g.entry(layer).all_entries().skip(start).cloned().collect());
            state.now = Arc::new(items.picture(start, shapes));
            state.whole = state.now.clone();
        }
        Some(old) => {
            let new = items.picture(start, take_back(&ctx, layer, start));
            let mixed = Mix { ctx: &ctx, area, t: clock.max(0.0), old, new: &new }.draw(motion.effect);
            ctx.graphics_mut(|g| {
                let list = g.entry(layer);
                // The box of a selected file lies below all the others.
                let is_box = |i: &Item, s: &ClippedShape| matches!(s.shape, Shape::Rect(_)) && s.shape.visual_bounding_rect().width() > i.icon.width() + 8.0;
                let boxes = mixed.items.iter().flat_map(|i| i.shapes.iter().filter(move |s| is_box(i, s)));
                let others = mixed.items.iter().flat_map(|i| i.shapes.iter().filter(move |s| !is_box(i, s)));
                for s in mixed.rest.iter().chain(boxes).chain(others) {
                    list.add(s.clip_rect.intersect(area), s.shape.clone());
                }
            });
            (state.now, state.whole) = (Arc::new(mixed), Arc::new(new));
        }
    }
    let moving = motion.held.is_none() && state.clock < 1.0;
    if moving {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, state));
    moving
}

struct Mix<'a> {
    ctx: &'a egui::Context,
    area: Rect,
    t: f32,
    old: &'a Picture,
    new: &'a Picture,
}

/// 0 before `from`, 1 after `to`, smooth in between.
fn ramp(t: f32, from: f32, to: f32) -> f32 {
    let k = ((t - from) / (to - from)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// Leaves at once and brakes softly, like the spring of the side panes.
fn brake(t: f32) -> f32 {
    let f = |t: f32| 1.0 - (1.0 + 6.64 * t) * (-6.64 * t).exp();
    f(t.clamp(0.0, 1.0)) / f(1.0)
}

/// Everyone's own clock: who has `order` 0 starts first, who has 1 arrives last.
fn turn(t: f32, order: f32, spread: f32) -> f32 {
    (t * (1.0 + spread) - order * spread).clamp(0.0, 1.0)
}

fn mix(a: Rect, b: Rect, k: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * k, a.max + (b.max - a.max) * k)
}

/// Moves `a` onto `b` (by its width).
fn onto(a: Rect, b: Rect) -> TSTransform {
    let size = if a.width() > 0.0 { b.width() / a.width() } else { 1.0 };
    TSTransform::new(b.center().to_vec2() - a.center().to_vec2() * size, size)
}

fn moved(s: &ClippedShape, by: TSTransform, opacity: f32, area: Rect) -> Option<ClippedShape> {
    if opacity < 0.004 {
        return None;
    }
    let mut s = s.clone();
    // What only the edge of the view cut off is whole again elsewhere.
    let c = s.clip_rect;
    let free = Rect::from_min_max(
        pos2(if c.min.x <= area.min.x { f32::NEG_INFINITY } else { c.min.x }, f32::NEG_INFINITY),
        pos2(if c.max.x >= area.max.x { f32::INFINITY } else { c.max.x }, f32::INFINITY),
    );
    s.clip_rect = Rect::from_min_max(by * free.min, by * free.max);
    if by != TSTransform::IDENTITY {
        s.shape.transform(by);
    }
    if opacity < 1.0 {
        fade_shape(&mut s.shape, opacity);
    }
    Some(s)
}

/// The shapes of a file by what they are.
struct Parts<'a> {
    /// The box of a selected file, lines.
    ground: Vec<&'a ClippedShape>,
    icon: Vec<&'a ClippedShape>,
    /// The first one is the name.
    text: Vec<&'a ClippedShape>,
}

impl Item {
    fn parts(&self) -> Parts<'_> {
        let mut p = Parts { ground: vec![], icon: vec![], text: vec![] };
        // With its badges.
        let near = self.icon.expand(4.0 + self.icon.width() * 0.1);
        for s in &self.shapes {
            if matches!(s.shape, Shape::Text(_)) {
                p.text.push(s);
            } else if near.contains_rect(s.shape.visual_bounding_rect()) {
                p.icon.push(s);
            } else {
                p.ground.push(s);
            }
        }
        // A column may stand before the name.
        let is_name = |s: &&ClippedShape| matches!(&s.shape, Shape::Text(t) if t.galley.text() == self.name);
        if let Some(i) = p.text.iter().position(is_name) {
            p.text.swap(0, i);
        }
        p
    }
}

impl Mix<'_> {
    /// 0 at the top left, 1 at the bottom right.
    fn order(&self, r: Rect) -> f32 {
        let d = (r.center() - self.area.min) / self.area.size();
        (d.y * 0.8 + d.x * 0.2).clamp(0.0, 1.0)
    }

    fn draw(&self, effect: Effect) -> Picture {
        let t = self.t;
        match effect {
            Effect::Cut | Effect::Fade => self.both(|_| (TSTransform::IDENTITY, 1.0 - ramp(t, 0.1, 0.9)), |_| (TSTransform::IDENTITY, ramp(t, 0.0, 0.8))),
            Effect::Zoom => {
                let size = |p: &Picture| p.items.first().map_or(1.0, |i| i.icon.width());
                // Into larger icons the old view comes closer, into smaller ones it moves away.
                let dir = if size(self.new) >= size(self.old) { 1.0 } else { -1.0 };
                let k = brake(t);
                let c = self.area.center().to_vec2();
                let about = |s: f32| TSTransform::new(c * (1.0 - s), s);
                let (old, new) = (about(1.0 + dir * 0.35 * k), about(1.0 - dir * 0.25 * (1.0 - k)));
                self.both(|_| (old, 1.0 - ramp(t, 0.0, 0.45)), |_| (new, ramp(t, 0.1, 0.6)))
            }
            Effect::Cascade => self.both(
                |_| (TSTransform::IDENTITY, 1.0 - ramp(t, 0.0, 0.3)),
                |i| {
                    let Some(i) = i else { return (TSTransform::IDENTITY, ramp(t, 0.2, 0.6)) };
                    let k = ramp(turn((t - 0.12) / 0.88, self.order(i.place), 1.1), 0.0, 1.0);
                    (TSTransform::from_translation(vec2(0.0, (1.0 - k) * 46.0)), k)
                },
            ),
            Effect::Flip => self.flip(),
            Effect::Fly => self.each(0.35, |old, new, _| {
                let k = brake(t);
                (mix(old, new, k), k)
            }),
            Effect::Swarm => self.each(0.35, |old, new, n| {
                let k = brake(turn(t, self.order(old), 0.9));
                let way = new.center() - old.center();
                let bow = way.rot90() * (std::f32::consts::PI * k).sin() * if n % 2 == 0 { 0.16 } else { -0.16 };
                (mix(old, new, k).translate(bow), k)
            }),
            Effect::Pile => {
                const CARD: f32 = 76.0;
                let count = self.new.items.len().max(1) as f32;
                self.each(0.2, |old, new, n| {
                    let fan = vec2((n * 7 % 9) as f32 - 4.0, (n * 5 % 7) as f32 - 3.0) * 5.0;
                    let pile = Rect::from_center_size(self.area.center() + fan, Vec2::splat(CARD));
                    let there = brake(turn(t / 0.5, self.order(old), 0.6));
                    let back = brake(turn((t - 0.45) / 0.55, (n as f32 / count).min(1.0), 0.6));
                    let r = mix(mix(old, pile, there), new, back);
                    (r, there * 0.5 + back * 0.5)
                })
            }
        }
    }

    /// Both views as a whole or entry by entry, each moved and faded its own way (None = the rest).
    fn both(&self, old: impl Fn(Option<&Item>) -> (TSTransform, f32), new: impl Fn(Option<&Item>) -> (TSTransform, f32)) -> Picture {
        let mut out = Picture::default();
        let mut add = |p: &Picture, how: &dyn Fn(Option<&Item>) -> (TSTransform, f32)| {
            let (by, opacity) = how(None);
            out.rest.extend(p.rest.iter().filter_map(|s| moved(s, by, opacity, self.area)));
            for i in &p.items {
                let (by, opacity) = how(Some(i));
                let shapes = i.shapes.iter().filter_map(|s| moved(s, by, opacity, self.area)).collect();
                out.items.push(Item { key: i.key, name: i.name.clone(), place: by * i.place, icon: by * i.icon, shapes });
            }
        };
        add(self.old, &old);
        add(self.new, &new);
        out
    }

    /// Every file goes its own way: `way` gives the place of its icon and how far it has come
    /// (from the old place, the new one and its number). Texts change within `soft` of half-way.
    fn each(&self, soft: f32, way: impl Fn(Rect, Rect, usize) -> (Rect, f32)) -> Picture {
        let t = self.t;
        let still = TSTransform::IDENTITY;
        let mut out = Picture::default();
        out.rest.extend(self.old.rest.iter().filter_map(|s| moved(s, still, 1.0 - ramp(t, 0.0, 0.35), self.area)));
        out.rest.extend(self.new.rest.iter().filter_map(|s| moved(s, still, ramp(t, 0.5, 1.0), self.area)));
        // An interrupted motion may have left a file twice; the later one lies on top.
        let before: HashMap<u64, &Item> = self.old.items.iter().map(|i| (i.key, i)).collect();
        for (n, new) in self.new.items.iter().enumerate() {
            let Some(old) = before.get(&new.key) else {
                // Nobody knows where it comes from.
                let k = ramp(t, 0.4, 1.0);
                let by = onto(new.icon, new.icon.scale_from_center(0.7 + 0.3 * k));
                out.items.push(Item { shapes: new.shapes.iter().filter_map(|s| moved(s, by, k, self.area)).collect(), ..new.clone() });
                continue;
            };
            if old.shapes.is_empty() && new.shapes.is_empty() {
                out.items.push(new.clone());
                continue;
            }
            let (icon, k) = way(old.icon, new.icon, n);
            let shapes = self.pair(old, new, icon, k, soft);
            out.items.push(Item { place: mix(old.place, new.place, k), icon, shapes, ..new.clone() });
        }
        let after: std::collections::HashSet<u64> = self.new.items.iter().map(|i| i.key).collect();
        for old in self.old.items.iter().filter(|i| !after.contains(&i.key)) {
            let k = 1.0 - ramp(t, 0.0, 0.6);
            let by = onto(old.icon, old.icon.scale_from_center(0.7 + 0.3 * k));
            out.items.push(Item { shapes: old.shapes.iter().filter_map(|s| moved(s, by, k, self.area)).collect(), ..old.clone() });
        }
        out
    }

    /// One file between its two places, its icon at `icon`.
    fn pair(&self, old: &Item, new: &Item, icon: Rect, k: f32, soft: f32) -> Vec<ClippedShape> {
        let k = k.clamp(0.0, 1.0);
        let (a, b) = (old.parts(), new.parts());
        let (gone, come) = (1.0 - ramp(k, 0.5 - soft, 0.5 + soft * 0.3), ramp(k, 0.5 - soft * 0.3, 0.5 + soft));
        // How far it is off the straight way.
        let shift = icon.center() - mix(old.icon, new.icon, k).center();
        let mut out = vec![];
        // The box of a selected file changes its shape, everything else fades.
        let first = |p: &Parts| p.ground.first().and_then(|s| if let Shape::Rect(r) = &s.shape { Some(r.clone()) } else { None });
        let boxes = first(&a).zip(first(&b));
        let now = boxes.as_ref().map(|(old, new)| mix(old.rect, new.rect, k).translate(shift));
        for (ground, opacity, new) in [(&a.ground, 1.0 - ramp(k, 0.0, 0.4), false), (&b.ground, ramp(k, 0.6, 1.0), true)] {
            for (i, s) in ground.iter().enumerate() {
                let Some(((x, y), now)) = boxes.as_ref().zip(now).filter(|_| matches!(s.shape, Shape::Rect(_))) else {
                    out.extend(moved(s, TSTransform::IDENTITY, opacity, self.area));
                    continue;
                };
                // The box itself is drawn once, its outline goes with it.
                let its = if new { y.rect } else { x.rect };
                let Shape::Rect(mut r) = s.shape.clone() else { unreachable!() };
                let own = r.rect == its;
                if i == 0 && !new {
                    continue;
                }
                if own {
                    r.rect = now;
                }
                let mut shape = Shape::Rect(r);
                if i > 0 {
                    fade_shape(&mut shape, opacity);
                }
                out.push(ClippedShape { clip_rect: if own { Rect::EVERYTHING } else { s.clip_rect }, shape });
            }
        }
        // The icon grows or shrinks. Both are drawn at first, since one may be a thumbnail.
        let (by_old, by_new) = (onto(old.icon, icon), onto(new.icon, icon));
        let alike = (0.8..1.25).contains(&(old.icon.width() / new.icon.width().max(1.0)));
        if a.icon.is_empty() || (alike && !b.icon.is_empty()) {
            out.extend(b.icon.iter().filter_map(|s| moved(s, by_new, 1.0, self.area)));
        } else if b.icon.is_empty() {
            out.extend(a.icon.iter().filter_map(|s| moved(s, by_old, 1.0, self.area)));
        } else {
            out.extend(a.icon.iter().filter_map(|s| moved(s, by_old, 1.0 - ramp(k, 0.4, 0.75), self.area)));
            out.extend(b.icon.iter().filter_map(|s| moved(s, by_new, ramp(k, 0.1, 0.5), self.area)));
        }
        // The names travel with it, from one place beside or below it to the other.
        let name = |p: &Parts| p.text.first().map(|s| s.shape.visual_bounding_rect());
        let (from, to) = (name(&a), name(&b));
        let same = match (a.text.first().map(|s| &s.shape), b.text.first().map(|s| &s.shape)) {
            (Some(Shape::Text(x)), Some(Shape::Text(y))) => x.galley.text() == y.galley.text() && (x.galley.rect.size() - y.galley.rect.size()).abs().max_elem() < 1.0,
            _ => false,
        };
        let way = match (from, to) {
            (Some(a), Some(b)) => if same { b.left_center() - a.left_center() } else { b.center() - a.center() },
            _ => new.icon.center() - old.icon.center(),
        };
        let (by_old, by_new) = (TSTransform::from_translation(way * k + shift), TSTransform::from_translation(way * (k - 1.0) + shift));
        for (i, s) in a.text.iter().enumerate() {
            if !(i == 0 && same) {
                out.extend(moved(s, by_old, if i == 0 { gone } else { 1.0 - ramp(k, 0.0, 0.3) }, self.area));
            }
        }
        for (i, s) in b.text.iter().enumerate() {
            out.extend(moved(s, by_new, if i == 0 && same { 1.0 } else if i == 0 { come } else { ramp(k, 0.7, 1.0) }, self.area));
        }
        out
    }

    /// Entries turning about their horizontal middle, the old ones away, then the new ones here.
    fn flip(&self) -> Picture {
        let still = TSTransform::IDENTITY;
        let mut out = Picture::default();
        out.rest.extend(self.old.rest.iter().filter_map(|s| moved(s, still, 1.0 - ramp(self.t, 0.0, 0.3), self.area)));
        out.rest.extend(self.new.rest.iter().filter_map(|s| moved(s, still, ramp(self.t, 0.7, 1.0), self.area)));
        for (picture, old) in [(self.old, true), (self.new, false)] {
            for i in &picture.items {
                let at = turn(self.t, self.order(i.place), 1.2);
                let open = if old { 1.0 - at * 2.0 } else { at * 2.0 - 1.0 };
                let shapes = if open <= 0.0 || i.shapes.is_empty() {
                    vec![]
                } else if open >= 1.0 {
                    i.shapes.clone()
                } else {
                    let (sin, cos) = ((1.0 - open) * std::f32::consts::FRAC_PI_2).sin_cos();
                    let c = i.place.center();
                    let turned = |p: egui::Pos2| {
                        let d = p - c;
                        // The upper half comes closer when it goes, the lower one when it comes.
                        let size = 1.0 + d.y * sin * if old { -1.0 } else { 1.0 } / 500.0;
                        c + vec2(d.x * size, d.y * cos * size)
                    };
                    bend(self.ctx, i.shapes.clone(), turned, 0.45 + 0.55 * cos).into_iter().map(|shape| ClippedShape { clip_rect: Rect::EVERYTHING, shape }).collect()
                };
                out.items.push(Item { shapes, ..i.clone() });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Align2, Color32, Context, FontId, RawInput, Sense};

    /// One frame with ten files, as rows (view 0) or as large icons (view 1): whether something
    /// moves and all that is drawn.
    fn frame(ctx: &Context, clock: &mut f64, folder: u64, view: u64, effect: Effect) -> (bool, Vec<ClippedShape>) {
        *clock += 1.0 / 120.0;
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let mut moving = false;
        let out = ctx.run(RawInput { time: Some(*clock), screen_rect: Some(screen), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                moving = show(ui, Id::new("files"), folder, view, Motion { effect, secs: 0.34, held: None }, |ui, items| {
                    ui.painter().text(pos2(20.0, 10.0), Align2::LEFT_CENTER, "Name", FontId::proportional(12.0), Color32::GRAY);
                    for k in 0..10 {
                        let (place, icon) = if view == 0 {
                            let r = Rect::from_min_size(pos2(10.0, 30.0 + k as f32 * 26.0), vec2(700.0, 26.0));
                            (r, Rect::from_center_size(pos2(24.0, r.center().y), Vec2::splat(17.0)))
                        } else {
                            let r = Rect::from_min_size(pos2(10.0 + (k % 5) as f32 * 140.0, 10.0 + (k / 5) as f32 * 150.0), vec2(136.0, 148.0));
                            (r, Rect::from_center_size(pos2(r.center().x, r.min.y + 56.0), Vec2::splat(96.0)))
                        };
                        items.start(ui);
                        ui.interact(place, Id::new(k), Sense::click());
                        ui.painter().rect_filled(icon, 2.0, Color32::YELLOW);
                        let name = format!("File {k}");
                        let at = if view == 0 { pos2(40.0, place.center().y) } else { pos2(place.min.x, place.max.y - 20.0) };
                        ui.painter().text(at, Align2::LEFT_CENTER, &name, FontId::proportional(13.0), Color32::WHITE);
                        items.done(ui, k, &name, place, icon);
                    }
                });
            });
        });
        (moving, out.shapes.into_iter().filter(|s| s.shape != Shape::Noop).collect())
    }

    #[test]
    fn views_come_to_rest() {
        for effect in Effect::ALL {
            let (ctx, mut clock) = (Context::default(), 0.0);
            assert!(!frame(&ctx, &mut clock, 0, 1, effect).0, "{effect:?}: no motion at the start");
            let plain = frame(&ctx, &mut clock, 0, 1, effect).1;
            frame(&ctx, &mut clock, 0, 0, effect);
            while frame(&ctx, &mut clock, 0, 0, effect).0 {}
            let frames = (0..1000).find(|_| !frame(&ctx, &mut clock, 0, 1, effect).0).unwrap_or_else(|| panic!("{effect:?} never rests"));
            assert!(effect == Effect::Cut || (20..60).contains(&frames), "{effect:?}: {frames} frames");
            // In the end the view is as if nothing had happened.
            assert!(frame(&ctx, &mut clock, 0, 1, effect).1 == plain, "{effect:?}");
        }
    }

    #[test]
    fn another_folder_does_not_fly() {
        let (ctx, mut clock) = (Context::default(), 0.0);
        frame(&ctx, &mut clock, 0, 0, Effect::Fly);
        assert!(frame(&ctx, &mut clock, 0, 1, Effect::Fly).0);
        // Opened half-way, also with another view.
        assert!(!frame(&ctx, &mut clock, 7, 1, Effect::Fly).0);
        assert!(!frame(&ctx, &mut clock, 8, 0, Effect::Fly).0);
        assert_eq!(seen(&ctx, Id::new("files"), 8).len(), 10);
        assert!(seen(&ctx, Id::new("files"), 7).is_empty());
    }
}
