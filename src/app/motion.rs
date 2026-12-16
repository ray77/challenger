//! How a side pane comes and goes (`Pane::show` instead of `egui::SidePanel::show`). Needs nothing
//! but egui: the lab (`examples/lab`) shows the same file with all its effects.
//!
//! While a pane moves, its content is drawn in its final width (nothing wraps anew), the drawn
//! shapes are taken back and put on the screen shifted, faded or bent as a mesh. A pane that has
//! arrived is an ordinary `SidePanel` the user can resize.

use eframe::egui::{
    self, epaint::shape_transform::adjust_colors, epaint::ClippedShape, epaint::Primitive, epaint::Vertex, pos2, vec2, Color32, Context, Id, LayerId, Mesh, Order, Pos2, Rangef,
    Rect, Shape, Ui, UiBuilder,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Cut,
    Slide,
    Depth,
    Spring,
    Cascade,
    Door,
    Genie,
}

impl Effect {
    pub const ALL: [Effect; 7] = [Effect::Cut, Effect::Slide, Effect::Depth, Effect::Spring, Effect::Cascade, Effect::Door, Effect::Genie];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Ohne",
            Effect::Slide => "Gleiten",
            Effect::Depth => "Tiefe",
            Effect::Spring => "Feder",
            Effect::Cascade => "Kaskade",
            Effect::Door => "Klapptür",
            Effect::Genie => "Flaschengeist",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute: Der Bereich ist sofort da oder weg.",
            Effect::Slide => "Der Bereich schiebt sich vom Rand herein und bremst weich ab. Ruhig, wie bei Apples eigenen Programmen.",
            Effect::Depth => "Der Bereich liegt hinter der Dateiliste: Sie gibt ihn frei, er kommt nach vorn und wird sichtbar.",
            Effect::Spring => "Wie Gleiten, schwingt am Ende aber leicht nach.",
            Effect::Cascade => "Die Einträge kommen einer nach dem anderen von der Seite, oben zuerst.",
            Effect::Door => "Der Bereich klappt am Fensterrand wie eine Tür auf, mit Perspektive.",
            Effect::Genie => "Der Bereich strömt aus seinem Knopf im Menüband und wird wieder hineingesogen, wie ein Fenster ins Dock.",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub effect: Effect,
    /// Until it has settled.
    pub secs: f32,
    /// Held there by hand (0 = away, 1 = arrived), for looking at it closely.
    pub held: Option<f32>,
}

/// What became of a pane in this frame.
pub struct Shown {
    pub moving: bool,
    /// How wide the user has made it, once it has arrived.
    pub width: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// A side pane.
pub struct Pane {
    pub id: Id,
    pub side: Side,
    pub width: f32,
    pub range: Rangef,
    pub frame: egui::Frame,
    /// What it shows; when that changes the new content fades in.
    pub content: u64,
    /// The button that opens it (`Effect::Genie`).
    pub button: Option<Rect>,
}

/// Runs after its target; interrupted half-way it turns round without a jolt.
#[derive(Clone, Copy)]
pub(super) struct Spring {
    pub(super) x: f32,
    pub(super) v: f32,
}

impl Spring {
    pub(super) fn run(&mut self, target: f32, dt: f32, secs: f32, bounce: bool) {
        // Within 1 % of the target after `secs`.
        let (damping, speed) = if bounce { (0.62, 4.6 / (0.62 * secs)) } else { (1.0, 6.64 / secs) };
        let steps = (dt * 2000.0).ceil().max(1.0);
        let h = dt / steps;
        for _ in 0..steps as usize {
            self.v += (speed * speed * (target - self.x) - 2.0 * damping * speed * self.v) * h;
            self.x += self.v * h;
        }
        if (self.x - target).abs() < 0.002 && self.v.abs() < 0.05 || (target == 0.0 && self.x <= 0.0) {
            *self = Spring { x: target, v: 0.0 };
        }
    }
}

impl Pane {
    /// Draws the pane, nothing when it is away. Where it is in the first frame it does not move;
    /// while it goes away the caller must still know what it showed.
    pub fn show(self, ctx: &Context, open: bool, motion: Motion, add: impl FnOnce(&mut Ui)) -> Shown {
        let target = if open { 1.0 } else { 0.0 };
        // A slow first frame (a picture to load) must not swallow the motion.
        let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0);
        let key = self.id.with("spring");
        let mut s = ctx.data(|d| d.get_temp(key)).unwrap_or(Spring { x: target, v: 0.0 });
        match motion.held {
            Some(x) => s = Spring { x, v: 0.0 },
            None if motion.effect == Effect::Cut => s = Spring { x: target, v: 0.0 },
            None => s.run(target, dt, motion.secs, motion.effect == Effect::Spring),
        }
        ctx.data_mut(|d| d.insert_temp(key, s));

        // Other content in an open pane.
        let key = self.id.with("content");
        let (was, mut fade) = ctx.data(|d| d.get_temp(key)).unwrap_or((self.content, Spring { x: 1.0, v: 0.0 }));
        if was != self.content && motion.effect != Effect::Cut && s.x > 0.5 {
            fade = Spring { x: 0.0, v: 0.0 };
        }
        fade.run(1.0, dt, motion.secs, false);
        ctx.data_mut(|d| d.insert_temp(key, (self.content, fade)));
        let opacity = fade.x;
        let add = |ui: &mut Ui| {
            ui.multiply_opacity(opacity);
            add(ui);
        };

        let moving = motion.held.is_none() && (s.x != target || s.v != 0.0);
        if moving || opacity < 1.0 {
            ctx.request_repaint();
        }
        let mut width = None;
        if s.x == 1.0 && !moving {
            width = Some(self.arrived(ctx, add));
        } else if s.x > 0.0 {
            self.under_way(ctx, s.x, motion.effect, add);
        }
        Shown { moving: moving || opacity < 1.0, width }
    }

    fn content_id(&self) -> Id {
        self.id.with("inside")
    }

    fn panel(&self, id: Id) -> egui::SidePanel {
        match self.side {
            Side::Left => egui::SidePanel::left(id),
            Side::Right => egui::SidePanel::right(id),
        }
    }

    fn arrived(self, ctx: &Context, add: impl FnOnce(&mut Ui)) -> f32 {
        let shown = self.panel(self.id).resizable(true).default_width(self.width).width_range(self.range).frame(self.frame).show(ctx, |ui| {
            // The same ids as under way, so nothing scrolls back.
            ui.scope_builder(UiBuilder::new().id(self.content_id()), add);
        });
        let width = shown.response.rect.width();
        ctx.data_mut(|d| d.insert_temp(self.id.with("width"), width));
        width
    }

    fn under_way(self, ctx: &Context, x: f32, effect: Effect, add: impl FnOnce(&mut Ui)) {
        let full: f32 = ctx.data(|d| d.get_temp(self.id.with("width"))).unwrap_or(self.width);
        let room = ctx.available_rect();
        // Outwards: to the edge of the window the pane belongs to.
        let (out, docked) = match self.side {
            Side::Left => (-1.0, Rect::from_min_max(room.min, pos2(room.min.x + full, room.max.y))),
            Side::Right => (1.0, Rect::from_min_max(pos2(room.max.x - full, room.min.y), room.max)),
        };
        let door = Door::new(x, docked, out);
        let width = if effect == Effect::Door { door.width() } else { full * x };

        // The room it takes from the file list now.
        let fill = self.frame.fill;
        let behind = if effect == Effect::Door { fill.lerp_to_gamma(Color32::BLACK, 0.45) } else { fill };
        let strip = if width >= 1.0 {
            self.panel(self.id.with("moving")).resizable(false).exact_width(width).frame(egui::Frame::new().fill(behind)).show(ctx, |_| {}).response.rect
        } else {
            Rect::from_min_size(docked.min, vec2(0.0, 0.0))
        };

        // Drawn where it will be in the end, in a layer of its own (nothing there can be clicked) …
        let layer = LayerId::new(Order::Middle, self.id.with("moving"));
        let mut ui = Ui::new(ctx.clone(), self.id.with("sheet"), UiBuilder::new().layer_id(layer).max_rect(docked));
        ui.painter().rect_filled(docked, 0.0, fill);
        let inside = docked - self.frame.inner_margin;
        ui.scope_builder(UiBuilder::new().id(self.content_id()).max_rect(inside), add);
        if matches!(effect, Effect::Door | Effect::Genie) {
            // Otherwise the sheet is hard to tell from the file list.
            let line = ui.visuals().widgets.noninteractive.bg_stroke;
            ui.painter().rect_stroke(docked, 0.0, line, egui::StrokeKind::Inside);
        }
        // … then taken back and drawn the way the effect wants it.
        let shapes = take_back(ctx, layer, 0);

        let mut drawn: Vec<(Rect, Shape)> = vec![];
        match effect {
            Effect::Cut | Effect::Slide | Effect::Spring => {
                let by = egui::emath::TSTransform::from_translation(vec2(out * (1.0 - x) * full, 0.0));
                for mut s in shapes {
                    s.shape.transform(by);
                    drawn.push(((by * s.clip_rect).intersect(strip), s.shape));
                }
            }
            Effect::Depth => {
                let x = x.min(1.0);
                let size = 0.93 + 0.07 * x;
                let c = docked.center();
                let by = egui::emath::TSTransform::new(c.to_vec2() * (1.0 - size) + vec2(out * (1.0 - x) * full * 0.3, 0.0), size);
                for (i, mut s) in shapes.into_iter().enumerate() {
                    // The first one is the background.
                    if i > 0 {
                        s.shape.transform(by);
                        fade_shape(&mut s.shape, x);
                        drawn.push(((by * s.clip_rect).intersect(strip), s.shape));
                    }
                }
                // Shadow of the file list lying above it.
                let inner = if out < 0.0 { strip.max.x } else { strip.min.x };
                let dark = Color32::from_black_alpha((150.0 * (1.0 - x).min(1.0).sqrt()) as u8);
                drawn.push((strip, shadow(strip, inner, inner + out * 34.0, dark)));
            }
            Effect::Cascade => {
                for (i, mut s) in shapes.into_iter().enumerate() {
                    if i == 0 {
                        continue;
                    }
                    let at = s.shape.visual_bounding_rect();
                    if !at.is_finite() {
                        continue;
                    }
                    // 0 at the top, 1 at the bottom: the lower, the later.
                    let down = ((at.center().y - docked.min.y) / docked.height()).clamp(0.0, 1.0);
                    let k = (x * 1.9 - down * 0.9).clamp(0.0, 1.0);
                    let k = k * k * (3.0 - 2.0 * k);
                    let by = egui::emath::TSTransform::from_translation(vec2(out * (1.0 - k) * 70.0, 0.0));
                    s.shape.transform(by);
                    fade_shape(&mut s.shape, k);
                    drawn.push(((by * s.clip_rect).intersect(strip), s.shape));
                }
            }
            Effect::Door => drawn.extend(bend(ctx, shapes, |p| door.map(p), door.light()).into_iter().map(|s| (room, s))),
            Effect::Genie => {
                let to = self.button.unwrap_or_else(|| Rect::from_center_size(if out < 0.0 { docked.left_top() } else { docked.right_top() }, vec2(30.0, 4.0)));
                let genie = Genie::new(1.0 - x.min(1.0), docked, to);
                drawn.extend(bend(ctx, shapes, |p| genie.map(p), 1.0).into_iter().map(|mut s| {
                    fade_shape(&mut s, (x * 10.0).min(1.0));
                    (ctx.content_rect(), s)
                }));
            }
        }
        // Among the window's panels, below its dialogs; only the genie leaves its place.
        let layer = if effect == Effect::Genie { layer } else { LayerId::background() };
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            for (clip, shape) in drawn {
                list.add(clip, shape);
            }
        });
    }
}

/// Takes the shapes drawn into `layer` since `from` (`PaintList::next_idx`) off the screen again.
pub fn take_back(ctx: &Context, layer: LayerId, from: usize) -> Vec<ClippedShape> {
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        let mut all = vec![];
        for i in from..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                all.push(ClippedShape { clip_rect: s.clip_rect, shape: std::mem::replace(&mut s.shape, Shape::Noop) });
            });
        }
        all
    })
}

/// Makes it see-through (1 = as it is).
pub fn fade_shape(shape: &mut Shape, k: f32) {
    match shape {
        // `adjust_colors` would copy the whole text.
        Shape::Text(t) => return t.opacity_factor *= k,
        // … and leaves pictures alone.
        Shape::Mesh(m) => {
            let m = std::sync::Arc::make_mut(m);
            return m.vertices.iter_mut().for_each(|v| v.color = v.color.gamma_multiply(k));
        }
        _ => {}
    }
    adjust_colors(shape, move |c| {
        if *c != Color32::PLACEHOLDER {
            *c = c.gamma_multiply(k);
        }
    });
}

/// Dark at `from`, nothing at `to`.
fn shadow(strip: Rect, from: f32, to: f32, dark: Color32) -> Shape {
    let mut m = Mesh::default();
    for (x, c) in [(from, dark), (to, Color32::TRANSPARENT)] {
        m.colored_vertex(pos2(x, strip.min.y), c);
        m.colored_vertex(pos2(x, strip.max.y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    Shape::mesh(m)
}

/// A sheet turning about the edge of the window, away from the viewer.
struct Door {
    hinge: f32,
    middle: f32,
    out: f32,
    full: f32,
    sin: f32,
    cos: f32,
}

impl Door {
    const DISTANCE: f32 = 900.0;

    fn new(x: f32, docked: Rect, out: f32) -> Door {
        let (sin, cos) = ((1.0 - x.min(1.0)) * std::f32::consts::FRAC_PI_2).sin_cos();
        Door { hinge: if out < 0.0 { docked.min.x } else { docked.max.x }, middle: docked.center().y, out, full: docked.width(), sin, cos }
    }
    /// How far `d` from the hinge is seen, and how large things look there.
    fn at(&self, d: f32) -> (f32, f32) {
        let size = Self::DISTANCE / (Self::DISTANCE + d * self.sin);
        (d * self.cos * size, size)
    }
    fn width(&self) -> f32 {
        self.at(self.full).0
    }
    fn map(&self, p: Pos2) -> Pos2 {
        let (d, size) = self.at((p.x - self.hinge).abs());
        pos2(self.hinge - self.out * d, self.middle + (p.y - self.middle) * size)
    }
    fn light(&self) -> f32 {
        0.3 + 0.7 * self.cos
    }
}

/// A sheet sucked into a button above it: first its sides bend towards the button, then it flows
/// through the funnel.
pub(super) struct Genie {
    sheet: Rect,
    to: Rect,
    bent: f32,
    gone: f32,
}

impl Genie {
    pub(super) fn new(p: f32, sheet: Rect, to: Rect) -> Genie {
        let smooth = |k: f32| {
            let k = k.clamp(0.0, 1.0);
            k * k * (3.0 - 2.0 * k)
        };
        Genie { sheet, to, bent: smooth(p / 0.5), gone: smooth((p - 0.2) / 0.8) }
    }
    pub(super) fn map(&self, p: Pos2) -> Pos2 {
        let (top, bottom) = (self.to.center().y, self.sheet.max.y);
        let y = (p.y - self.gone * (bottom - top)).max(top);
        let down = ((y - top) / (bottom - top)).clamp(0.0, 1.0);
        let down = down * down * (3.0 - 2.0 * down);
        let side = |button: f32, sheet: f32| {
            let funnel = button + (sheet - button) * down;
            sheet + (funnel - sheet) * self.bent
        };
        let (left, right) = (side(self.to.min.x, self.sheet.min.x), side(self.to.max.x, self.sheet.max.x));
        pos2(left + (right - left) * (p.x - self.sheet.min.x) / self.sheet.width(), y)
    }
}

/// The shapes as meshes with every point moved by `to`; `light` darkens them (1 = as they are).
pub fn bend(ctx: &Context, shapes: Vec<ClippedShape>, to: impl Fn(Pos2) -> Pos2, light: f32) -> Vec<Shape> {
    /// Longer edges are split, so that straight lines can bend.
    const EDGE: f32 = 22.0;
    let mut out = vec![];
    for part in ctx.tessellate(shapes, ctx.pixels_per_point()) {
        let Primitive::Mesh(mesh) = part.primitive else { continue };
        let mut bent = Mesh::with_texture(mesh.texture_id);
        let whole = part.clip_rect.contains_rect(mesh.calc_bounds());
        // One triangle after the other: the later ones lie on top.
        for t in mesh.indices.chunks_exact(3) {
            let t = [0, 1, 2].map(|i| mesh.vertices[t[i] as usize]);
            let mut todo: Vec<[Vertex; 3]> = vec![];
            if whole {
                todo.push(t);
            } else {
                let cut = clip(&t, part.clip_rect);
                todo.extend((2..cut.len()).map(|i| [cut[0], cut[i - 1], cut[i]]));
            }
            while let Some(t) = todo.pop() {
                let long = |i: usize| (t[i].pos - t[(i + 1) % 3].pos).length_sq();
                let i = (0..3).max_by(|a, b| long(*a).total_cmp(&long(*b))).unwrap_or(0);
                if long(i) > EDGE * EDGE {
                    let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
                    let m = between(&a, &b, 0.5);
                    todo.push([a, m, c]);
                    todo.push([m, b, c]);
                    continue;
                }
                let first = bent.vertices.len() as u32;
                bent.vertices.extend(t.map(|v| Vertex { pos: to(v.pos), uv: v.uv, color: darker(v.color, light) }));
                bent.indices.extend([first, first + 1, first + 2]);
            }
        }
        out.push(Shape::mesh(bent));
    }
    out
}

fn darker(c: Color32, k: f32) -> Color32 {
    let m = |v: u8| (v as f32 * k) as u8;
    Color32::from_rgba_premultiplied(m(c.r()), m(c.g()), m(c.b()), c.a())
}

fn between(a: &Vertex, b: &Vertex, k: f32) -> Vertex {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    let (p, q) = (a.color, b.color);
    Vertex {
        pos: a.pos + (b.pos - a.pos) * k,
        uv: a.uv + (b.uv - a.uv) * k,
        color: Color32::from_rgba_premultiplied(mix(p.r(), q.r()), mix(p.g(), q.g()), mix(p.b(), q.b()), mix(p.a(), q.a())),
    }
}

/// What of the triangle lies inside `r` (a convex polygon, maybe empty).
fn clip(t: &[Vertex; 3], r: Rect) -> Vec<Vertex> {
    let mut poly = t.to_vec();
    // Distance to each side, positive inside.
    let sides: [fn(Pos2, Rect) -> f32; 4] = [|p, r| p.x - r.min.x, |p, r| r.max.x - p.x, |p, r| p.y - r.min.y, |p, r| r.max.y - p.y];
    for side in sides {
        let mut next = vec![];
        for (i, a) in poly.iter().enumerate() {
            let b = &poly[(i + 1) % poly.len()];
            let (da, db) = (side(a.pos, r), side(b.pos, r));
            if da >= 0.0 {
                next.push(*a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                next.push(between(a, b, da / (da - db)));
            }
        }
        poly = next;
    }
    poly
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs frames until the pane rests; how many it took and what is left for the file list.
    fn run(ctx: &Context, open: bool, effect: Effect, clock: &mut f64) -> (usize, f32) {
        for n in 0..1000 {
            *clock += 1.0 / 120.0;
            let input = egui::RawInput { time: Some(*clock), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
            let mut seen = (false, 0.0);
            let _ = ctx.run(input, |ctx| {
                let pane = Pane {
                    id: Id::new("pane"),
                    side: Side::Left,
                    width: 200.0,
                    range: Rangef::new(100.0, 300.0),
                    frame: egui::Frame::new().fill(Color32::WHITE),
                    content: 0,
                    button: None,
                };
                let shown = pane.show(ctx, open, Motion { effect, secs: 0.5, held: None }, |ui| {
                    // egui makes a panel as narrow as what is in it.
                    ui.set_min_width(ui.available_width());
                    ui.label("text");
                });
                seen = (shown.moving, ctx.available_rect().width());
            });
            if !seen.0 {
                return (n, seen.1);
            }
        }
        panic!("{effect:?} never rests");
    }

    #[test]
    fn panes_come_to_rest() {
        for effect in Effect::ALL {
            let (ctx, mut clock) = (Context::default(), 0.0);
            assert_eq!(run(&ctx, true, effect, &mut clock), (0, 600.0), "{effect:?}: no motion at the start");
            let (frames, room) = run(&ctx, false, effect, &mut clock);
            assert_eq!(room, 800.0, "{effect:?}");
            assert!(effect == Effect::Cut || (20..200).contains(&frames), "{effect:?}: {frames} frames");
            let (frames, room) = run(&ctx, true, effect, &mut clock);
            assert_eq!(room, 600.0, "{effect:?}");
            assert!(effect == Effect::Cut || (20..200).contains(&frames), "{effect:?}: {frames} frames");
        }
    }
}
