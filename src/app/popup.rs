//! Windows inside a Challenger window (questions, settings, "?" …) opening and closing. Every
//! window is drawn as always and noted (`note`), then `Pops::frame` (after all of them) takes its
//! shapes back and puts them on the screen again scaled, moved, faded, cut or bent. A closed window
//! is no longer drawn: its last picture plays the motion backwards. Needs nothing but egui: the lab
//! (`examples/lab`) shows the same file with all its effects. Challenger's are `POPPING`,
//! `SEE_THROUGH` and `BLUR`.
//!
//! Windows that move this way must not fade by themselves: `Window::fade_in(false)` and
//! `fade_out(false)` (egui would keep a closing window for a moment and fade it).

use super::glass::{self, Glass};
use super::motion::{bend, fade_shape, take_back, Genie};
use eframe::egui::{self, emath::{Rot2, TSTransform}, epaint::{ClippedShape, Vertex, WHITE_UV}, pos2, vec2, Color32, Context, Id, LayerId, Mesh, Pos2, Rect, Shape, TextureId, Vec2};
use std::sync::Arc;

/// Chosen in the lab.
pub const POPPING: Motion = Motion { effect: Effect::Genie, secs: 0.15, held: None, turn: 180.0 };
/// How much of what lies behind a window shows through its background …
pub const SEE_THROUGH: f32 = 0.5;
/// … and how far that is blurred, in points.
pub const BLUR: f32 = 7.0;

/// All of them are in the lab.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Cut,
    Fade,
    Zoom,
    Spring,
    Drop,
    Rise,
    Button,
    Tilt,
    Unroll,
    Genie,
    Spin,
    Water,
}

#[allow(dead_code)]
impl Effect {
    #[rustfmt::skip]
    pub const ALL: [Effect; 12] = [
        Effect::Cut, Effect::Fade, Effect::Zoom, Effect::Spring, Effect::Drop, Effect::Rise,
        Effect::Button, Effect::Tilt, Effect::Unroll, Effect::Genie, Effect::Spin, Effect::Water,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Ohne",
            Effect::Fade => "Einblenden",
            Effect::Zoom => "Zoom",
            Effect::Spring => "Feder",
            Effect::Drop => "Fallen",
            Effect::Rise => "Aufsteigen",
            Effect::Button => "Aus dem Knopf",
            Effect::Tilt => "Kippen",
            Effect::Unroll => "Entrollen",
            Effect::Genie => "Flaschengeist",
            Effect::Spin => "Eindrehen",
            Effect::Water => "Wassertropfen",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute: Das Fenster ist sofort da und sofort weg.",
            Effect::Fade => "Das Fenster wird sichtbar und verblasst wieder. Am ruhigsten.",
            Effect::Zoom => "Das Fenster wächst ein wenig aus seiner Mitte und blendet dabei ein, wie Hinweise in macOS.",
            Effect::Spring => "Wie Zoom, das Fenster schwingt aber leicht über seine Größe hinaus und zurück.",
            Effect::Drop => "Das Fenster fällt von oben an seinen Platz.",
            Effect::Rise => "Das Fenster steigt von unten an seinen Platz.",
            Effect::Button => "Das Fenster wächst aus dem Knopf, der es geöffnet hat, und schrumpft beim Schließen dorthin zurück.",
            Effect::Tilt => "Das Fenster klappt an seiner Oberkante nach vorn auf, mit Perspektive und Licht.",
            Effect::Unroll => "Das Fenster rollt sich von seiner Titelleiste nach unten aus.",
            Effect::Genie => "Das Fenster strömt aus dem Knopf, der es geöffnet hat, und wird wieder hineingesogen.",
            Effect::Spin => "Das Fenster dreht sich um seine Mitte herein und wächst dabei. Beim Schließen dreht es sich wieder hinaus.",
            Effect::Water => "Ein Tropfen fällt: Sein Wellenring gibt das Fenster frei, läuft weiter und verzerrt, was dahinter liegt, wie Wasser. Schön ab etwa 600 ms.",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub effect: Effect,
    /// Opening; closing takes `CLOSING` of it.
    pub secs: f32,
    /// Held there by hand (0 = closed, 1 = open).
    pub held: Option<f32>,
    /// `Effect::Spin`: how far the window turns until it is there, in degrees (clockwise).
    pub turn: f32,
}

/// Closing is quicker: what goes away is not looked at any more.
pub const CLOSING: f32 = 0.7;

/// Where the window grows from when no button opened it (keys): a small rect in its middle.
const BUTTON: f32 = 16.0;

struct Pop {
    layer: LayerId,
    /// The shade behind a question, which fades along.
    shade: Option<LayerId>,
    rect: Rect,
    /// The button that opened it.
    from: Option<Rect>,
    /// 0 = closed, 1 = open (time, not yet eased).
    t: f32,
    /// What it showed last, for closing.
    last: Arc<Vec<ClippedShape>>,
    last_shade: Arc<Vec<ClippedShape>>,
}

/// The windows of one Challenger window.
#[derive(Default)]
pub struct Pops {
    /// How see-through the windows are as a whole, text too (0 = not at all). Only the background:
    /// `window_fill` with alpha.
    pub see_through: f32,
    /// How far what lies behind them is blurred, in points (0 = not at all; only worth it when
    /// they are see-through).
    pub blur: f32,
    /// How far the waves of `Effect::Water` may run (nothing: the whole Challenger window).
    pub room: Option<Rect>,
    glass: Glass,
    water: Glass,
    pops: Vec<Pop>,
    /// Where the pointer was pressed last, and when: windows open from there.
    press: Option<(Rect, f64)>,
}

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3)
}

/// Goes past 1 and comes back (`k`: how far).
fn back_out(t: f32, k: f32) -> f32 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + u * u * ((k + 1.0) * u + k)
}

/// Turned about `middle`, `turn` degrees before its place, and small; upright and full size at
/// `e` = 1.
fn spin(middle: Pos2, e: f32, turn: f32) -> impl Fn(Pos2) -> Pos2 {
    let by = Rot2::from_angle(-turn.to_radians() * (1.0 - e)) * (0.15 + 0.85 * e);
    move |p| middle + by * (p - middle)
}

fn put(ctx: &Context, layer: LayerId, shapes: impl IntoIterator<Item = ClippedShape>) {
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for s in shapes {
            list.add(s.clip_rect, s.shape);
        }
    });
}

fn fade(shapes: &mut [ClippedShape], k: f32) {
    if k < 1.0 {
        shapes.iter_mut().for_each(|s| fade_shape(&mut s.shape, k));
    }
}

/// Draws what lies behind the window, blurred: how its points come to the screen (in how many
/// parts, if bent), how visible, cut off where.
type Behind<'a> = &'a mut dyn FnMut(&dyn Fn(Pos2) -> Pos2, u32, &dyn Fn(Pos2) -> f32, Rect);

/// The ring of waves a drop makes in the middle of a window, at `x` (0..1) of its time.
struct Ripple {
    middle: Pos2,
    /// How far the foremost wave has come, and how high they are.
    front: f32,
    high: f32,
}

impl Ripple {
    /// From wave to wave, how high at first (higher ones would tip over), how far behind the front
    /// there are any.
    const LENGTH: f32 = 80.0;
    const HIGH: f32 = 9.0;
    const TRAIL: f32 = 3.5 * Ripple::LENGTH;
    /// How softly the front uncovers the window.
    const EDGE: f32 = 40.0;

    fn new(window: Rect, x: f32) -> Ripple {
        let x = x.clamp(0.0, 1.0);
        // In the end beyond the window and its shadow.
        let far = window.size().length() / 2.0 + 220.0;
        Ripple { middle: window.center(), front: far * (1.0 - (1.0 - x).powf(1.6)), high: Ripple::HIGH * (1.0 - x) }
    }

    /// How far outwards the water pushes what is `r` away from the middle.
    fn push(&self, r: f32) -> f32 {
        let behind = self.front - r;
        if !(0.0..=Ripple::TRAIL).contains(&behind) {
            return 0.0;
        }
        let k = behind / Ripple::LENGTH;
        self.high * (std::f32::consts::TAU * k).sin() * (-k / 1.6).exp() * (1.0 - behind / Ripple::TRAIL) * (r / 40.0).min(1.0)
    }

    fn map(&self, p: Pos2) -> Pos2 {
        let d = p - self.middle;
        p + d.normalized() * self.push(d.length())
    }

    /// How much of the window is uncovered there.
    fn uncovered(&self, p: Pos2) -> f32 {
        smooth((self.front - (p - self.middle).length()) / Ripple::EDGE)
    }

    /// The waves as rings around the middle: what lies below (picture `image`), bent, or the
    /// light and shadow on them (no picture).
    fn rings(&self, screen: Rect, image: Option<TextureId>) -> Mesh {
        const AROUND: u32 = 96;
        const STEP: f32 = 5.0;
        let mut mesh = Mesh { texture_id: image.unwrap_or_default(), ..Default::default() };
        let inner = (self.front - Ripple::TRAIL).max(0.0);
        let rings = ((self.front - inner) / STEP).ceil().max(1.0) as u32;
        for i in 0..=rings {
            let r = inner + (self.front - inner) * i as f32 / rings as f32;
            let push = self.push(r);
            let slope = self.push(r - 1.0) - self.push(r + 1.0);
            for j in 0..AROUND {
                let (sin, cos) = (std::f32::consts::TAU * j as f32 / AROUND as f32).sin_cos();
                let pos = self.middle + vec2(cos, sin) * r;
                let (uv, color) = if image.is_some() {
                    (glass::place(screen, self.middle + vec2(cos, sin) * (r - push)), Color32::WHITE)
                } else {
                    // The light comes from above, a little from the left.
                    let light = slope * (0.35 - 0.3 * cos - 0.55 * sin);
                    let a = (light.abs() * 110.0).min(90.0) as u8;
                    (WHITE_UV, if light > 0.0 { Color32::from_white_alpha(a) } else { Color32::from_black_alpha(a) })
                };
                mesh.vertices.push(Vertex { pos, uv, color });
            }
        }
        for i in 0..rings {
            for j in 0..AROUND {
                let (a, b) = (i * AROUND + j, i * AROUND + (j + 1) % AROUND);
                mesh.add_triangle(a, b, a + AROUND);
                mesh.add_triangle(b, a + AROUND, b + AROUND);
            }
        }
        mesh
    }
}

/// Layer, rect, shade.
type Seen = Vec<(LayerId, Rect, Option<LayerId>)>;

/// egui's memory is one for all of Challenger's windows.
fn seen_id(ctx: &Context) -> Id {
    Id::new(("popups seen", ctx.viewport_id()))
}

/// A window drawn in this frame: its layer (`response.layer_id` of what `Window::show` gives back),
/// its rect and the layer of the shade behind it.
pub fn note(ctx: &Context, layer: LayerId, rect: Rect, shade: Option<LayerId>) {
    let id = seen_id(ctx);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Seen>(id).push((layer, rect, shade)));
}

/// A window's frame, its background see-through (`k`: 0 = not at all).
pub fn frame(ctx: &Context, k: f32) -> egui::Frame {
    let mut frame = egui::Frame::window(&ctx.style());
    frame.fill = frame.fill.gamma_multiply(1.0 - k);
    frame.shadow.color = frame.shadow.color.gamma_multiply(1.0 - k / 2.0);
    frame
}

/// How strongly the cross of a window shines, `t` seconds after the pointer came over it.
fn pulse(t: f32) -> f32 {
    const SECS: f32 = 0.9;
    0.5 + 0.5 * (std::f32::consts::TAU * t / SECS).cos()
}

/// The cross that closes a window drawn in this frame (`layer`, `rect` as for `note`) pulses in
/// `color` while the pointer is over it; `still`: it only shines.
pub fn close_button(ctx: &Context, layer: LayerId, rect: Rect, color: Color32, still: bool) {
    const FADE: f32 = 0.12;
    const GLOW: f32 = 15.0;
    let size = ctx.style().spacing.icon_width;
    // egui does not say where it is: a small square at the right end of the title bar.
    let corner = Rect::from_min_max(rect.right_top() - vec2(40.0, 0.0), rect.right_top() + vec2(0.0, 40.0));
    let found = ctx.viewport(|v| {
        let cross = |w: &&egui::WidgetRect| corner.contains_rect(w.rect) && (w.rect.size() - Vec2::splat(size)).abs().max_elem() <= 1.0 && w.sense.senses_click();
        v.this_pass.widgets.get_layer(layer).find(cross).map(|w| (w.id, w.rect))
    });
    let Some((id, at)) = found else { return };
    let over = ctx.read_response(id).is_some_and(|r| r.hovered());
    let shown = ctx.animate_bool_with_time(id.with("shines"), over, if still { 0.0 } else { FADE });
    let (key, now) = (id.with("shines since"), ctx.input(|i| i.time));
    if shown <= 0.0 {
        return ctx.data_mut(|d| d.remove::<f64>(key));
    }
    let since = ctx.data_mut(|d| *d.get_temp_mut_or(key, now));
    let k = if still { 1.0 } else { pulse((now - since) as f32) };
    if !still {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    let mut glow = Mesh::default();
    let middle = at.center();
    glow.colored_vertex(middle, color.gamma_multiply(0.45 * k * shown));
    for i in 0..32 {
        // Soft: weaker and weaker towards the edge.
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / 32.0).sin_cos();
        glow.colored_vertex(middle + vec2(cos, sin) * GLOW * 0.5, color.gamma_multiply(0.16 * k * shown));
        glow.colored_vertex(middle + vec2(cos, sin) * GLOW, Color32::TRANSPARENT);
        let (a, b) = (1 + 2 * i, 1 + 2 * ((i + 1) % 32));
        glow.add_triangle(0, a, b);
        glow.add_triangle(a, a + 1, b);
        glow.add_triangle(b, a + 1, b + 1);
    }
    let stroke = egui::Stroke::new(1.0 + 1.2 * k * shown, color.gamma_multiply(1.0 - 0.5 * (1.0 - k) * shown));
    let mut glow = Some(Shape::mesh(glow));
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for i in 0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                if let Shape::LineSegment { points, stroke: own } = &mut s.shape {
                    if points.iter().all(|p| at.expand(4.0).contains(*p)) {
                        *own = stroke;
                        // Below the first of its two lines.
                        if let Some(glow) = glow.take() {
                            s.shape = Shape::Vec(vec![glow, s.shape.clone()]);
                        }
                    }
                }
            });
        }
    });
}

impl Pops {
    /// Windows opening in the next second grow out of `button` (else out of where the mouse was
    /// pressed last).
    #[allow(dead_code)]
    pub fn from(&mut self, ctx: &Context, button: Rect) {
        self.press = Some((button, ctx.input(|i| i.time)));
    }

    /// The window of this layer has opened.
    #[allow(dead_code)]
    pub fn opened(&self, layer: LayerId) -> bool {
        self.pops.iter().any(|p| p.layer == layer && p.t >= 1.0)
    }

    /// It is gone at once, without closing.
    #[allow(dead_code)]
    pub fn forget(&mut self, layer: LayerId) {
        self.pops.retain(|p| p.layer != layer);
    }

    /// A window opens or closes.
    #[allow(dead_code)]
    pub fn moving(&self) -> bool {
        self.pops.iter().any(|p| p.t < 1.0)
    }

    /// After all windows of the frame: moves those that open or close. True while one does.
    pub fn frame(&mut self, ctx: &Context, motion: Motion) -> bool {
        let now = ctx.input(|i| i.time);
        if let Some(p) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None }) {
            self.press = Some((Rect::from_center_size(p, vec2(BUTTON, BUTTON)), now));
        }
        let from = self.press.filter(|p| now - p.1 < 1.0).map(|p| p.0);
        let id = seen_id(ctx);
        let seen = ctx.data_mut(|d| d.remove_temp::<Seen>(id)).unwrap_or_default();
        let cut = motion.effect == Effect::Cut && motion.held.is_none();
        for &(layer, rect, shade) in &seen {
            match self.pops.iter_mut().find(|p| p.layer == layer) {
                Some(p) => (p.rect, p.shade) = (rect, shade),
                None => {
                    let t = if cut { 1.0 } else { 0.0 };
                    self.pops.push(Pop { layer, shade, rect, from, t, last: Arc::default(), last_shade: Arc::default() });
                }
            }
        }
        // A slow first frame must not swallow the motion.
        let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0);
        let mut moving = false;
        let (solid, blur) = (1.0 - self.see_through.clamp(0.0, 1.0), self.blur);
        let (glass, water) = (&mut self.glass, &mut self.water);
        let room = self.room.unwrap_or(ctx.content_rect());
        let mut wet = false;
        // A question that follows another one has the same shade: it is put back once, after all.
        let mut shades: Vec<(LayerId, Arc<Vec<ClippedShape>>, f32)> = vec![];
        self.pops.retain_mut(|pop| {
            let open = seen.iter().any(|s| s.0 == pop.layer);
            pop.t = match (cut, open) {
                (true, _) => open as u8 as f32,
                (false, true) => (pop.t + dt / motion.secs.max(0.01)).min(1.0),
                (false, false) => (pop.t - dt / (motion.secs * CLOSING).max(0.01)).max(0.0),
            };
            if !open && pop.t <= 0.0 {
                return false;
            }
            let x = motion.held.unwrap_or(pop.t);
            let still = open && x >= 1.0;
            if open {
                pop.last = Arc::new(take_back(ctx, pop.layer, 0));
            }
            let mut shapes = (*pop.last).clone();
            if let Some(layer) = pop.shade {
                if open {
                    pop.last_shade = Arc::new(take_back(ctx, layer, 0));
                }
                let k = if still { 1.0 } else { smooth(x) };
                match shades.iter_mut().find(|s| s.0 == layer) {
                    Some(s) => {
                        if s.1.is_empty() {
                            s.1 = pop.last_shade.clone();
                        }
                        s.2 = 1.0 - (1.0 - s.2) * (1.0 - k);
                    }
                    None => shades.push((layer, pop.last_shade.clone(), k)),
                }
            }
            fade(&mut shapes, solid);
            // In its very first frame egui only measures a window and shows nothing.
            let visible = shapes.iter().any(|s| !matches!(s.shape, Shape::Noop));
            let (layer, rect) = (pop.layer, pop.rect);
            let mut behind = |to: &dyn Fn(Pos2) -> Pos2, cells: u32, alpha: &dyn Fn(Pos2) -> f32, clip_rect: Rect| {
                if visible && blur > 0.0 {
                    let shape = glass.behind(ctx, rect, to, cells, blur, alpha);
                    put(ctx, layer, [ClippedShape { clip_rect, shape }]);
                }
            };
            if still {
                behind(&|p| p, 1, &|_| 1.0, ctx.content_rect());
                put(ctx, layer, shapes);
                return true;
            }
            moving |= motion.held.is_none();
            if motion.effect == Effect::Water && visible {
                wet = true;
                pop.waves(ctx, x, water, room);
            }
            pop.draw(ctx, motion, x, shapes, &mut behind);
            true
        });
        for (layer, shade, k) in shades {
            let mut shade = Arc::unwrap_or_clone(shade);
            fade(&mut shade, k);
            put(ctx, layer, shade);
        }
        if !wet {
            self.water.clear();
        }
        if blur <= 0.0 || self.pops.is_empty() {
            self.glass.clear();
        }
        if moving {
            ctx.request_repaint();
        }
        moving
    }
}

impl Pop {
    /// The window `x` of the way open (0 = closed).
    fn draw(&self, ctx: &Context, motion: Motion, x: f32, mut shapes: Vec<ClippedShape>, behind: Behind) {
        let r = self.rect;
        let whole = ctx.content_rect();
        let e = ease_out(x);
        let at = |s: f32, to: Pos2| TSTransform { scaling: s, translation: to.to_vec2() - r.center().to_vec2() * s };
        let affine = match motion.effect {
            Effect::Cut | Effect::Fade => Some((TSTransform::IDENTITY, smooth(x))),
            Effect::Zoom => Some((at(0.9 + 0.1 * e, r.center()), (x * 2.5).min(1.0))),
            Effect::Spring => Some((at(0.8 + 0.2 * back_out(x, 2.2), r.center()), (x * 3.0).min(1.0))),
            Effect::Drop => Some((TSTransform::from_translation(vec2(0.0, -60.0 * (1.0 - e))), (x * 2.0).min(1.0))),
            Effect::Rise => Some((TSTransform::from_translation(vec2(0.0, 60.0 * (1.0 - e))), (x * 2.0).min(1.0))),
            Effect::Button => {
                let from = self.button();
                let s0 = (from.width() / r.width()).max(from.height() / r.height()).clamp(0.02, 1.0);
                Some((at(s0 + (1.0 - s0) * e, from.center() + (r.center() - from.center()) * e), (x * 4.0).min(1.0)))
            }
            Effect::Tilt | Effect::Unroll | Effect::Genie | Effect::Spin | Effect::Water => None,
        };
        if let Some((by, alpha)) = affine {
            behind(&|p| by * p, 1, &|_| alpha, whole);
            for s in &mut shapes {
                s.transform(by);
                fade_shape(&mut s.shape, alpha);
            }
            return put(ctx, self.layer, shapes);
        }
        match motion.effect {
            Effect::Unroll => {
                // From under the title bar down; the lower edge and a little shadow go along.
                let title = 30.0_f32.min(r.height());
                let bottom = r.min.y + title + (r.height() - title) * e;
                let keep = Rect::from_min_max(r.min - vec2(60.0, 60.0), pos2(r.max.x + 60.0, bottom));
                let alpha = (x * 5.0).min(1.0);
                behind(&|p| p, 1, &|_| alpha, keep);
                for s in &mut shapes {
                    s.clip_rect = s.clip_rect.intersect(keep);
                    fade_shape(&mut s.shape, alpha);
                }
                let edge = ctx.style().visuals.window_stroke;
                let mut m = Mesh::default();
                let dark = Color32::from_black_alpha((70.0 * alpha) as u8);
                for (y, c) in [(bottom, dark), (bottom + 12.0, Color32::TRANSPARENT)] {
                    m.colored_vertex(pos2(r.min.x, y), c);
                    m.colored_vertex(pos2(r.max.x, y), c);
                }
                m.add_triangle(0, 1, 2);
                m.add_triangle(1, 2, 3);
                shapes.push(ClippedShape { clip_rect: whole, shape: Shape::mesh(m) });
                let line = Shape::line_segment([pos2(r.min.x, bottom), pos2(r.max.x, bottom)], edge);
                shapes.push(ClippedShape { clip_rect: whole, shape: line });
                put(ctx, self.layer, shapes);
            }
            Effect::Tilt => {
                // About its upper edge: lying back, it swings forward (a little past) to the viewer.
                let x = x.clamp(0.0, 1.0);
                let angle = 80.0_f32.to_radians() * (1.0 - x).powi(2) * (1.2 * std::f32::consts::PI * x).cos();
                let (sin, cos) = angle.sin_cos();
                let (top, middle, eye) = (r.min.y, r.center().x, 1200.0);
                let map = |p: Pos2| {
                    let down = p.y - top;
                    let k = eye / (eye + down * sin);
                    pos2(middle + (p.x - middle) * k, top + down * cos * k)
                };
                let alpha = (x * 2.5).min(1.0);
                behind(&map, 24, &|_| alpha, whole);
                let bent = bend(ctx, shapes, map, 1.0 - 0.4 * sin.max(0.0));
                put(ctx, self.layer, bent.into_iter().map(|mut s| {
                    fade_shape(&mut s, alpha);
                    ClippedShape { clip_rect: whole, shape: s }
                }));
            }
            Effect::Spin => {
                let map = spin(r.center(), e, motion.turn);
                let alpha = (x * 3.0).min(1.0);
                behind(&map, 1, &|_| alpha, whole);
                let bent = bend(ctx, shapes, map, 1.0);
                put(ctx, self.layer, bent.into_iter().map(|mut s| {
                    fade_shape(&mut s, alpha);
                    ClippedShape { clip_rect: whole, shape: s }
                }));
            }
            Effect::Water => {
                let ripple = Ripple::new(r, x);
                behind(&|p| ripple.map(p), 32, &|p| ripple.uncovered(p), whole);
                let wet = bend(ctx, shapes, |p| ripple.map(p), 1.0).into_iter().map(|mut s| {
                    if let Shape::Mesh(m) = &mut s {
                        // Uncovered where the front has passed.
                        for v in &mut Arc::make_mut(m).vertices {
                            v.color = v.color.gamma_multiply(ripple.uncovered(v.pos));
                        }
                    }
                    ClippedShape { clip_rect: whole, shape: s }
                });
                put(ctx, self.layer, wet);
                let light = Shape::mesh(ripple.rings(whole, None));
                put(ctx, self.layer, [ClippedShape { clip_rect: r, shape: light }]);
            }
            _ => {
                // Out of the button; one below the window pours upwards (all upside down).
                let to = self.from.unwrap_or_else(|| Rect::from_center_size(r.center_top() - vec2(0.0, 20.0), vec2(40.0, 6.0)));
                let flip = to.center().y > r.center().y;
                let turn = |p: Pos2| if flip { pos2(p.x, -p.y) } else { p };
                let turned = |q: Rect| if flip { Rect::from_min_max(pos2(q.min.x, -q.max.y), pos2(q.max.x, -q.min.y)) } else { q };
                let genie = Genie::new(1.0 - x, turned(r), turned(to));
                let alpha = (x * 10.0).min(1.0);
                let map = |p: Pos2| turn(genie.map(turn(p)));
                behind(&map, 24, &|_| alpha, whole);
                let bent = bend(ctx, shapes, map, 1.0);
                put(ctx, self.layer, bent.into_iter().map(|mut s| {
                    fade_shape(&mut s, alpha);
                    ClippedShape { clip_rect: whole, shape: s }
                }));
            }
        }
    }

    /// The waves around the window, which bend what lies below it.
    fn waves(&self, ctx: &Context, x: f32, water: &mut Glass, room: Rect) {
        let ripple = Ripple::new(self.rect, x);
        let region = Rect::from_center_size(ripple.middle, Vec2::splat(2.0 * ripple.front)).intersect(room);
        if x <= 0.0 || !region.is_positive() {
            return;
        }
        let (image, taken) = water.picture(ctx, region, 0.0);
        let screen = ctx.viewport_rect();
        let shapes = [taken, Shape::mesh(ripple.rings(screen, Some(image))), Shape::mesh(ripple.rings(screen, None))];
        put(ctx, self.layer, shapes.map(|shape| ClippedShape { clip_rect: room, shape }));
    }

    /// The button it opened from, else a small rect in its middle.
    fn button(&self) -> Rect {
        self.from.unwrap_or_else(|| Rect::from_center_size(self.rect.center(), vec2(BUTTON, BUTTON)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// egui's own window with its cross, the pointer somewhere: how wide and bright the cross is.
    fn cross(ctx: &Context, pointer: Pos2, time: f64, still: bool) -> Vec<egui::Stroke> {
        let events = vec![egui::Event::PointerMoved(pointer)];
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), time: Some(time), events, ..Default::default() };
        let mut strokes = vec![];
        let _ = ctx.run(input, |ctx| {
            let mut open = true;
            let shown = egui::Window::new("w").open(&mut open).collapsible(false).fixed_pos(pos2(100.0, 100.0)).fixed_size(vec2(300.0, 200.0)).show(ctx, |ui| {
                ui.allocate_space(vec2(300.0, 200.0));
            });
            let r = shown.unwrap().response;
            close_button(ctx, r.layer_id, r.rect, Color32::WHITE, still);
            let shapes = take_back(ctx, r.layer_id, 0);
            let near = Rect::from_min_max(r.rect.right_top() - vec2(40.0, 0.0), r.rect.right_top() + vec2(0.0, 40.0));
            let mut find = |s: &Shape| {
                if let Shape::LineSegment { points, stroke } = s {
                    if points.iter().all(|p| near.contains(*p)) {
                        strokes.push(*stroke);
                    }
                }
            };
            for s in &shapes {
                if let Shape::Vec(v) = &s.shape {
                    v.iter().for_each(&mut find);
                } else {
                    find(&s.shape);
                }
            }
        });
        strokes
    }

    #[test]
    fn the_cross_pulses_under_the_pointer() {
        for still in [false, true] {
            let ctx = Context::default();
            let away = pos2(200.0, 250.0);
            let plain = (0..5).map(|i| cross(&ctx, away, i as f64 * 0.1, still)).last().unwrap();
            assert_eq!(plain.len(), 2, "{plain:?}");
            let on = {
                let r = ctx.memory(|m| m.area_rect(egui::Id::new("w"))).unwrap();
                r.right_top() + vec2(-16.0, 16.0)
            };
            let widths: Vec<f32> = (0..60).map(|i| cross(&ctx, on, 1.0 + i as f64 * 0.05, still)[1].width).collect();
            let (least, most) = widths[20..].iter().fold((9.0_f32, 0.0_f32), |(a, b), w| (a.min(*w), b.max(*w)));
            assert!(most > 2.0, "still {still}: {widths:?}");
            assert!(if still { least == most } else { least < 1.2 }, "still {still}: {widths:?}");
            // Away again it is as before.
            let after = (0..10).map(|i| cross(&ctx, away, 5.0 + i as f64 * 0.1, still)).last().unwrap();
            assert_eq!(after, plain);
        }
    }

    #[test]
    fn eases_end_where_they_should() {
        for f in [smooth, ease_out] {
            assert_eq!(f(0.0), 0.0);
            assert_eq!(f(1.0), 1.0);
        }
        assert!((back_out(1.0, 2.2) - 1.0).abs() < 1e-6 && back_out(0.0, 2.2).abs() < 1e-6);
        // It does go past.
        assert!((0..100).map(|i| back_out(i as f32 / 100.0, 2.2)).fold(0.0_f32, f32::max) > 1.05);
    }

    #[test]
    fn water_comes_to_rest() {
        let window = Rect::from_min_size(pos2(300.0, 200.0), vec2(600.0, 500.0));
        let done = Ripple::new(window, 1.0);
        assert_eq!(done.map(window.min), window.min);
        assert_eq!(done.uncovered(window.min - vec2(20.0, 20.0)), 1.0);
        assert_eq!(Ripple::new(window, 0.0).uncovered(window.center()), 0.0);
        // The waves never tip over: what is further out stays further out.
        for x in [0.02, 0.1, 0.3, 0.6, 0.9] {
            let ripple = Ripple::new(window, x);
            let out = |r: f32| r + ripple.push(r);
            assert!((0..900).all(|r| out(r as f32 + 1.0) > out(r as f32)), "at {x}");
        }
    }

    #[test]
    fn spins_into_its_place() {
        let (middle, right) = (pos2(100.0, 100.0), pos2(200.0, 100.0));
        let near = |a: Pos2, b: Pos2| (a - b).length() < 0.01;
        assert!(near(spin(middle, 1.0, 180.0)(right), right));
        // A quarter before its place, turning clockwise: what is on the right comes from above.
        assert!(near(spin(middle, 0.0, 90.0)(right), pos2(100.0, 85.0)));
    }
}
