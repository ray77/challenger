//! Files dragged inside a window: a card with the first file's name (and how many there are) follows
//! the pointer instead of macOS's drag image. `mac` empties that image while the pointer is over a
//! Challenger window, for its own drags and for files from Finder or other programs; outside, macOS
//! draws its own again. Challenger's effect is `DRAGGING`: rubber band and magnet. The band ties the card
//! to where the files are, the card springs after the pointer, a folder under it glows and pulls it over;
//! dropped, it flies on into the folder's icon, refused, it snaps back. Files from elsewhere have no place
//! here: the card springs without a band.
//!
//! Nothing starts, stops or jumps at once: the springs run in small fixed steps (the same at every
//! frame rate), a landing goes on at the speed the card had, and everything is drawn as meshes, whose
//! places are not rounded to whole pixels as egui does with text.
//!
//! Needs only egui (the lab shows all effects, `examples/lab/dragging.rs`). Like `motion`, the card is
//! drawn once, its shapes are taken back and added again where each picture of it is.

use super::long_name;
use super::motion::{bend, fade_shape, take_back};
use crate::fsops::Kind;
use crate::icons;
use eframe::egui::{
    epaint::ClippedShape, pos2, vec2, Align2, Color32, Context, CornerRadius, FontId, Id, LayerId, Mesh, Order, Painter, Pos2, Rect, Shape, Stroke,
    StrokeKind, Vec2,
};
use std::collections::VecDeque;

/// How what is dragged looks.
#[allow(dead_code)] // the others are tried out in the lab
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    /// Like macOS's own picture: stuck to the pointer, gone when let go.
    Cut,
    Trail,
    Blur,
    Rubber,
    Snake,
    Comet,
    Swing,
    Magnet,
    /// The rubber band, and the folder under the pointer pulls.
    Both,
}

impl Effect {
    fn has_band(self) -> bool {
        matches!(self, Effect::Rubber | Effect::Both)
    }

    fn has_magnet(self) -> bool {
        matches!(self, Effect::Magnet | Effect::Both)
    }
}

#[allow(dead_code)] // the lab's
impl Effect {
    pub const ALL: [Effect; 9] =
        [Effect::Cut, Effect::Trail, Effect::Blur, Effect::Rubber, Effect::Snake, Effect::Comet, Effect::Swing, Effect::Magnet, Effect::Both];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute",
            Effect::Trail => "Schweif",
            Effect::Blur => "Unschärfe",
            Effect::Rubber => "Gummiband",
            Effect::Snake => "Schlange",
            Effect::Comet => "Komet",
            Effect::Swing => "Pendel",
            Effect::Magnet => "Magnet",
            Effect::Both => "Gummiband + Magnet",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Wie heute: Ein Bild der Dateien hängt starr am Zeiger, beim Loslassen ist es einfach weg.",
            Effect::Trail => "Eine Linie zieht hinter dem Zeiger her und verblasst. Beim Ablegen fließt sie mit in den Ordner.",
            Effect::Blur => "Was gezogen wird, verwischt in Bewegungsrichtung, je schneller, desto mehr. Steht der Zeiger, ist es scharf.",
            Effect::Rubber => "Ein Gummiband hält die Dateien an ihrem Platz; sie federn dem Zeiger nach und dehnen sich. Daneben losgelassen schnalzen sie zurück.",
            Effect::Snake => "Mehrere Dateien folgen einander auf dem Weg des Zeigers, wie eine Schlange, und schlüpfen nacheinander in den Ordner.",
            Effect::Comet => "Ein leuchtender Kopf mit Funken, die hinter ihm verglühen. Je schneller, desto mehr Funken.",
            Effect::Swing => "Die Dateien hängen am Zeiger und schwingen mit, wie ein Schild an einer Kette.",
            Effect::Magnet => "Der Ordner unter dem Zeiger zieht die Dateien zu sich und leuchtet; losgelassen fliegen sie hinein.",
            Effect::Both => "Das Gummiband hält die Dateien, und der Ordner unter dem Zeiger zieht sie zu sich. Losgelassen fliegen sie hinein, daneben schnalzen sie zurück.",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Style {
    pub effect: Effect,
    /// Landing or flying back.
    pub secs: f32,
    /// 1, slower for slow motion.
    pub pace: f32,
    /// Zeros and ones rise from the folder the files go into.
    pub digits: bool,
}

/// One of them: a 0 or 1 on its way up. Before `age` is 0 it is not there yet.
#[derive(Clone, Copy)]
struct Digit {
    at: Pos2,
    v: Vec2,
    age: f32,
    life: f32,
    one: bool,
    size: f32,
    /// How much of the text's colour is in it.
    pale: f32,
}

/// Challenger's: rubber band and magnet, landing in 430 ms, with zeros and ones.
pub const DRAGGING: Style = Style { effect: Effect::Both, secs: 0.43, pace: 1.0, digits: true };

/// What is dragged: the first few files (name, how many bytes of its end stay whole, kind) and how
/// many there are in all.
pub struct Card {
    pub files: Vec<(String, usize, Kind)>,
    pub count: usize,
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub card: Color32,
    pub text: Color32,
    pub border: Color32,
}

/// Where the files go when let go.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Land {
    /// Into the folder with this icon.
    Into(Rect),
    /// Into the open folder, right there.
    Here,
    /// Back where they came from (refused or called off); `Fade` if that is not in this window.
    Back,
    Fade,
}

/// Blue of the lines, the glow and the sparks.
const ACCENT: Color32 = Color32::from_rgb(52, 152, 230);
/// How much of the rubber band is to be seen: what lies below shows through.
const BAND: f32 = 0.5;
/// How long the trail is (seconds of the way); the part right behind the pointer lies below the card.
const TRAIL: f32 = 0.5;
/// How long the ring after landing lasts.
const RING: f32 = 0.7;
/// The springs run in steps of this many seconds at most.
const STEP: f32 = 0.002;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    Dragging,
    Landing { to: Land, t: f32 },
}

#[derive(Clone, Copy)]
struct Spark {
    at: Pos2,
    v: Vec2,
    age: f32,
    life: f32,
}

/// One picture of what is dragged.
#[derive(Clone, Copy)]
struct Pose {
    grip: Pos2,
    size: f32,
    fade: f32,
    /// Turned about `grip + pivot` (radians, clockwise).
    turn: f32,
    pivot: Vec2,
    /// Longer along this direction, by its length.
    stretch: Vec2,
}

impl Pose {
    fn at(grip: Pos2) -> Pose {
        Pose { grip, size: 1.0, fade: 1.0, turn: 0.0, pivot: Vec2::ZERO, stretch: Vec2::ZERO }
    }
}

#[derive(Clone)]
pub struct Drag {
    phase: Phase,
    count: usize,
    /// Where they came from (middle of the icon), if that is in this window.
    origin: Option<Pos2>,
    pointer: Pos2,
    clock: f32,
    /// Places of the grip in the last moments (time, place), newest last.
    path: VecDeque<(f32, Pos2)>,
    /// The pointer's speed and how it changes, smoothed.
    speed: Vec2,
    push: Vec2,
    /// Rubber band: where the files are and how fast.
    ghost: Pos2,
    ghost_v: Vec2,
    /// Pendulum.
    angle: f32,
    spin: f32,
    /// Magnet: how strongly the folder pulls (springs from 0 to 1), the point it pulls to and how
    /// large it glows (both follow the icon), the folder's icon now and the last one.
    pull: f32,
    pull_v: f32,
    anchor: Pos2,
    reach: f32,
    target: Option<Rect>,
    last: Rect,
    sparks: Vec<Spark>,
    digits: Vec<Digit>,
    seed: u32,
    /// Where each picture was when the button was let go, and how fast.
    left: Vec<Pose>,
    left_v: Vec2,
    /// A ring where they landed: middle, radius, age.
    ring: Option<(Pos2, f32, f32)>,
}

impl Default for Drag {
    fn default() -> Drag {
        Drag {
            phase: Phase::Idle,
            count: 1,
            origin: None,
            pointer: Pos2::ZERO,
            clock: 0.0,
            path: VecDeque::new(),
            speed: Vec2::ZERO,
            push: Vec2::ZERO,
            ghost: Pos2::ZERO,
            ghost_v: Vec2::ZERO,
            angle: 0.0,
            spin: 0.0,
            pull: 0.0,
            pull_v: 0.0,
            anchor: Pos2::ZERO,
            reach: 0.0,
            target: None,
            last: Rect::NOTHING,
            sparks: vec![],
            digits: vec![],
            seed: 7,
            left: vec![],
            left_v: Vec2::ZERO,
            ring: None,
        }
    }
}

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    (k * k * (3.0 - 2.0 * k)).min(1.0)
}

/// Like `smooth`, but it also speeds up and slows down softly.
fn soft(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    // (Rounded it can get a trace past 1, and "1 - soft" is used as a colour's strength.)
    (k * k * k * (k * (6.0 * k - 15.0) + 10.0)).min(1.0)
}

/// What is left of the speed at the start on the way (`soft` for the rest of it).
fn coast(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k - k * k * k * (6.0 - 8.0 * k + 3.0 * k * k)
}

impl Drag {
    /// `count` files come under the pointer at `pointer`, from `origin` if that is in this window.
    pub fn start(&mut self, count: usize, origin: Option<Pos2>, pointer: Pos2) {
        let (seed, ring, sparks, digits) = (self.seed, self.ring, std::mem::take(&mut self.sparks), std::mem::take(&mut self.digits));
        *self = Drag { phase: Phase::Dragging, count: count.max(1), origin, pointer, ghost: origin.unwrap_or(pointer), seed, ring, sparks, digits, ..Drag::default() };
    }

    pub fn dragging(&self) -> bool {
        self.phase == Phase::Dragging
    }

    /// Dragged or landing (not the ring and sparks after).
    #[allow(dead_code)] // the lab's
    pub fn away(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Still to be seen (on its way, landing, a glow, a ring, sparks or digits).
    pub fn moving(&self) -> bool {
        self.phase != Phase::Idle || self.pull > 0.02 || self.ring.is_some() || !self.sparks.is_empty() || !self.digits.is_empty()
    }

    /// Gone at once: the pointer left the window, macOS draws them now.
    pub fn vanish(&mut self) {
        self.phase = Phase::Idle;
        self.target = None;
    }

    /// Let go: they go `to` there.
    pub fn land(&mut self, to: Land, style: Style) {
        if self.phase != Phase::Dragging {
            return;
        }
        self.target = None;
        if style.effect == Effect::Cut {
            self.phase = Phase::Idle;
            return;
        }
        self.left = self.poses(style);
        self.left_v = if style.effect.has_band() { self.ghost_v * style.secs } else { Vec2::ZERO };
        self.left_v *= (700.0 / self.left_v.length().max(1.0)).min(1.0);
        let to = if to == Land::Back && self.origin.is_none() { Land::Fade } else { to };
        self.phase = Phase::Landing { to, t: 0.0 };
    }

    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Where the files are held: the pointer, or where the band or magnet takes them.
    fn grip(&self, style: Style) -> Pos2 {
        match style.effect {
            Effect::Rubber | Effect::Both => self.ghost,
            Effect::Magnet => self.drawn(self.pointer),
            _ => self.pointer,
        }
    }

    /// Where the magnet takes what is held at `p`.
    fn drawn(&self, p: Pos2) -> Pos2 {
        let d = self.anchor - p;
        p + d.normalized() * (d.length() * 0.8).min(90.0) * self.pull
    }

    /// The magnet's spring for `dt` seconds: snaps a little past and back.
    fn magnet(&mut self, on: bool, dt: f32) {
        let (goal, k) = (if on { 1.0 } else { 0.0 }, 300.0);
        self.pull_v += ((goal - self.pull) * k - self.pull_v * (2.0 * k.sqrt() * 0.75)) * dt;
        self.pull += self.pull_v * dt;
    }

    /// One frame of `dt` seconds: the pointer (if known) and the icon of the folder the files would
    /// land in now.
    pub fn step(&mut self, dt: f32, pointer: Option<Pos2>, target: Option<Rect>, style: Style) {
        let dt = dt * style.pace;
        self.clock += dt;
        for s in &mut self.sparks {
            s.age += dt;
            s.at += s.v * dt;
            s.v = s.v * (1.0 - 2.5 * dt) + vec2(0.0, 90.0 * dt);
        }
        self.sparks.retain(|s| s.age < s.life);
        for d in &mut self.digits {
            d.age += dt;
            if d.age > 0.0 {
                d.at += d.v * dt;
                d.v *= (-1.6 * dt).exp();
            }
        }
        self.digits.retain(|d| d.age < d.life);
        if let Some((_, _, age)) = &mut self.ring {
            *age += dt;
        }
        self.ring = self.ring.filter(|r| r.2 < RING);
        let steps = (dt / STEP).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        // What held them lets go: when they are in the folder, else at once.
        if self.phase != Phase::Dragging {
            let holds = matches!(self.phase, Phase::Landing { to: Land::Into(_), t } if t < 0.7);
            (0..steps).for_each(|_| self.magnet(holds, h));
        }
        match self.phase {
            Phase::Idle => {}
            Phase::Dragging => {
                let before = self.pointer;
                if let Some(p) = pointer {
                    let v = (p - self.pointer) / dt.max(1e-4);
                    let speed = self.speed + (v - self.speed) * (dt * 30.0).min(1.0);
                    self.push += ((speed - self.speed) / dt.max(1e-4) - self.push) * (dt * 14.0).min(1.0);
                    (self.speed, self.pointer) = (speed, p);
                }
                if let Some(t) = target {
                    if self.pull < 0.05 {
                        (self.anchor, self.reach) = (t.center(), t.size().max_elem() * 0.5);
                    }
                    self.last = t;
                }
                self.target = target;
                for i in 0..steps {
                    self.magnet(target.is_some(), h);
                    // From one folder to the next smoothly (none yet: `last` is nothing).
                    if self.last.is_positive() {
                        let k = 1.0 - (-h * 18.0).exp();
                        self.anchor += (self.last.center() - self.anchor) * k;
                        self.reach += (self.last.size().max_elem() * 0.5 - self.reach) * k;
                    }
                    // The band: a spring that swings a little, after the pointer on its way since
                    // the last frame.
                    let at = before + (self.pointer - before) * ((i + 1) as f32 / steps as f32);
                    let at = if style.effect == Effect::Both { self.drawn(at) } else { at };
                    let k = 230.0;
                    self.ghost_v += ((at - self.ghost) * k - self.ghost_v * (2.0 * k.sqrt() * 0.72)) * h;
                    self.ghost += self.ghost_v * h;
                    // The pendulum: pushed by how the pointer speeds up.
                    let push = self.push.x.clamp(-6000.0, 6000.0);
                    self.spin += (-70.0 * self.angle - 4.5 * self.spin + push * 0.012) * h;
                    self.angle = (self.angle + self.spin * h).clamp(-1.1, 1.1);
                }
                if style.effect == Effect::Comet {
                    let fast = self.speed.length();
                    let n = ((70.0 + fast * 0.3) * dt + self.random()) as usize;
                    for _ in 0..n {
                        let (a, r) = (self.random() * std::f32::consts::TAU, 30.0 + self.random() * 70.0);
                        let v = -self.speed * (0.1 + 0.2 * self.random()) + vec2(a.cos(), a.sin()) * r;
                        let life = 0.3 + 0.35 * self.random();
                        let at = self.pointer + vec2(self.random() * 12.0 - 6.0, self.random() * 12.0 - 6.0);
                        self.sparks.push(Spark { at, v, age: 0.0, life });
                    }
                }
                let grip = self.grip(style);
                self.path.push_back((self.clock, grip));
            }
            Phase::Landing { to, t } => {
                let before = t;
                let t = t + dt / style.secs.max(0.05);
                // Half in it comes apart.
                if let (Land::Into(icon), true) = (to, style.digits && before < 0.55 && t >= 0.55) {
                    self.dissolve(icon);
                }
                let all = self.stagger(style) * (self.left.len().max(1) - 1) as f32;
                // The ring takes over while the last one goes in.
                if let (Land::Into(icon), true) = (to, before < 0.8 + all && t >= 0.8 + all) {
                    self.ring = Some((icon.center(), (icon.size().max_elem() * 0.5).max(9.0), 0.0));
                }
                self.phase = Phase::Landing { to, t };
                if let Some(head) = self.poses(style).last() {
                    self.path.push_back((self.clock, head.grip));
                }
                // The last one lands later.
                if t >= 1.0 + all {
                    self.phase = Phase::Idle;
                } else if to == Land::Here && before == 0.0 {
                    self.ring = self.left.last().map(|p| (p.grip + self.left_v * 0.1, 12.0, 0.0));
                }
            }
        }
        while self.path.front().is_some_and(|p| self.clock - p.0 > TRAIL.max(1.2)) {
            self.path.pop_front();
        }
    }

    /// The files go into `icon` as zeros and ones, which rise from it one after the other.
    fn dissolve(&mut self, icon: Rect) {
        let wide = icon.width().clamp(16.0, 110.0);
        for i in 0..8 + (wide * 0.1) as usize + 3 * self.count.min(5) {
            let side = self.random() * 2.0 - 1.0;
            let at = icon.center() + vec2(side * wide * 0.42, -self.random() * wide * 0.3);
            // They fan out: near a small icon there is no room for all.
            let v = vec2(side * (46.0 + wide * 0.25) + (self.random() - 0.5) * 20.0, -(80.0 + self.random() * 90.0 + wide * 0.75));
            let (life, size) = (0.7 + 0.5 * self.random(), 10.0 + 4.0 * self.random() + wide * 0.05);
            let (one, pale) = (self.random() < 0.5, self.random() * 0.7);
            self.digits.push(Digit { at, v, age: -0.022 * i as f32, life, one, size, pale });
        }
    }

    fn stagger(&self, style: Style) -> f32 {
        if style.effect == Effect::Snake { 0.18 } else { 0.0 }
    }

    /// The place `distance` points back along the way the grip came (the oldest one known if the
    /// way is shorter): standing still, the snake coils up.
    fn back_along(&self, distance: f32) -> Pos2 {
        let mut last = self.path.back().map_or(self.pointer, |p| p.1);
        let mut left = distance;
        for (_, p) in self.path.iter().rev().skip(1) {
            let step = (*p - last).length();
            if step >= left {
                return last + (*p - last) * (left / step.max(1e-3));
            }
            left -= step;
            last = *p;
        }
        last
    }

    /// The pictures of what is dragged, back to front (the first file last).
    fn poses(&self, style: Style) -> Vec<Pose> {
        let n = self.count;
        match self.phase {
            Phase::Idle => vec![],
            Phase::Landing { to, t } => self
                .left
                .iter()
                .enumerate()
                .map(|(i, from)| {
                    // The front one lands first.
                    let k = (t - self.stagger(style) * (self.left.len() - 1 - i) as f32).clamp(0.0, 1.0);
                    let mut pose = *from;
                    let e = soft(k);
                    match to {
                        Land::Into(icon) => {
                            pose.grip = from.grip + (icon.center() - from.grip) * e + self.left_v * coast(k);
                            pose.size = from.size * (1.0 - 0.85 * e);
                            pose.fade = from.fade * (1.0 - smooth((k - 0.55) / 0.45));
                        }
                        Land::Here => {
                            pose.grip = from.grip + self.left_v * coast(k);
                            pose.size = from.size * (1.0 - 0.45 * e);
                            pose.fade = from.fade * (1.0 - e);
                        }
                        Land::Back => {
                            let home = self.origin.unwrap_or(from.grip);
                            pose.grip = if style.effect.has_band() {
                                // The band pulls it home, a little past it and back; it takes a
                                // moment to pull with all its strength.
                                let spring = |k: f32| ((-6.0 * k).exp(), (6.0 * k).sin(), (6.0 * k).cos());
                                let (left, sin, cos) = spring(k - 0.14 * (1.0 - (-k / 0.14).exp()));
                                let (slower, swing, _) = spring(k);
                                home + (from.grip - home) * left * (cos + sin) + self.left_v * slower * swing / 6.0
                            } else {
                                from.grip + (home - from.grip) * (1.0 - (1.0 - k).powi(3))
                            };
                            pose.size = from.size * (1.0 - 0.35 * e);
                            pose.fade = from.fade * (1.0 - smooth((k - 0.6) / 0.4));
                        }
                        Land::Fade => {
                            pose.grip = from.grip + self.left_v * coast(k);
                            pose.size = from.size * (1.0 - 0.2 * e);
                            pose.fade = from.fade * (1.0 - smooth(k * 1.6));
                        }
                    }
                    pose.turn = from.turn * (1.0 - e);
                    pose.stretch = from.stretch * (1.0 - e);
                    pose
                })
                .collect(),
            Phase::Dragging => {
                let grip = self.grip(style);
                let mut main = Pose::at(grip);
                match style.effect {
                    Effect::Snake => {
                        // Each one where the first was a moment before.
                        return (0..n.min(5)).rev().map(|i| Pose { size: 1.0 - 0.07 * i as f32, fade: 1.0 - 0.13 * i as f32, ..Pose::at(self.back_along(i as f32 * 40.0)) }).collect();
                    }
                    Effect::Rubber | Effect::Both => {
                        let v = self.ghost_v;
                        main.stretch = v.normalized() * 0.36 * (v.length() / 2600.0).tanh();
                        // At rest on whole pixels: the name is sharp there.
                        let rest = 1.0 - smooth(v.length() / 30.0);
                        main.grip += (grip.round() - grip) * rest;
                    }
                    Effect::Swing => {
                        // It hangs from the pointer at its upper edge.
                        main.grip = self.pointer + vec2(4.0, 17.0);
                        main.pivot = vec2(-4.0, -17.0);
                        main.turn = self.angle;
                    }
                    _ => {}
                }
                if style.effect.has_magnet() {
                    let close = 1.0 - smooth((self.anchor - self.pointer).length() / 150.0);
                    main.size = 1.0 - 0.22 * self.pull.clamp(0.0, 1.0) * close;
                }
                if style.effect != Effect::Cut {
                    // It comes out of the file.
                    main.size *= 0.6 + 0.4 * soft(self.clock / 0.22);
                    main.fade = smooth(self.clock / 0.14);
                }
                // More than one: a small pile behind the first.
                let mut out: Vec<Pose> = (1..n.min(3)).rev().map(|i| Pose { grip: main.grip + vec2(5.0, 5.0) * i as f32, fade: main.fade * (0.75 - 0.2 * i as f32), ..main }).collect();
                out.push(main);
                out
            }
        }
    }

    /// Draws all of it above the window.
    pub fn draw(&self, ctx: &Context, card: &Card, colors: Colors, style: Style) {
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("drag ghost")));
        if let Some((c, r, age)) = self.ring {
            let k = age / RING;
            // Fast at first, then slower and slower while it fades.
            let (out, light) = (1.0 - (1.0 - k).powi(3), (1.0 - k).powi(2) * smooth(age / 0.12));
            painter.circle_stroke(c, r + 36.0 * out, Stroke::new(3.5 * (1.0 - k) + 0.5, ACCENT.gamma_multiply(light)));
        }
        for s in &self.sparks {
            let k = s.age / s.life;
            let color = Color32::WHITE.lerp_to_gamma(ACCENT, (k * 1.6).min(1.0)).gamma_multiply(1.0 - k);
            painter.circle_filled(s.at, 0.8 + 3.2 * (1.0 - k), color);
        }
        let sheet = LayerId::new(Order::Tooltip, Id::new("drag sheet"));
        if self.digits.iter().any(|d| d.age > 0.0) {
            painter.extend(self.risen(ctx, sheet, colors));
        }
        // The folder that pulls, also while it lets go.
        if style.effect.has_magnet() && self.pull > 0.02 && self.last.is_positive() {
            let (c, s) = (self.anchor, smooth(self.pull));
            let beat = (self.clock * 5.0).sin() * 0.5 + 0.5;
            painter.add(glow(c, self.reach * 1.8 + 14.0, (0.35 + 0.15 * beat) * s));
            painter.circle_stroke(c, self.reach * 1.4 + 4.0 + 3.0 * beat, Stroke::new(1.5_f32, ACCENT.gamma_multiply(0.9 * s)));
        }
        let poses = self.poses(style);
        let Some(head) = poses.last().copied() else { return };
        if card.files.is_empty() {
            return;
        }
        match style.effect {
            Effect::Trail => {
                painter.add(self.trail());
            }
            Effect::Rubber | Effect::Both => {
                if self.origin.is_some() {
                    painter.add(self.band(head.grip, head.fade));
                    painter.circle_filled(self.ghost_home(), 3.5, ACCENT.gamma_multiply(1.4 * BAND * head.fade));
                }
            }
            Effect::Comet if self.phase == Phase::Dragging => {
                painter.add(glow(head.grip, 30.0 + (self.speed.length() * 0.012).min(26.0), 0.42));
            }
            Effect::Magnet if self.phase == Phase::Dragging && self.pull > 0.03 => {
                dotted(&painter, head.grip, self.anchor, ACCENT.gamma_multiply(smooth(self.pull)));
            }
            _ => {}
        }
        // The card once, taken back, then put where each picture is.
        let from = ctx.content_rect().center().round();
        let (front, width) = take_back_card(ctx, sheet, from, &card.files[0], card.count, None, colors);
        // The snake shows each file; a pile is empty cards as wide as the first.
        let others: Vec<Vec<ClippedShape>> = if style.effect == Effect::Snake {
            (1..poses.len()).map(|i| take_back_card(ctx, sheet, from, &card.files[i.min(card.files.len() - 1)], 1, None, colors).0).collect()
        } else {
            vec![take_back_card(ctx, sheet, from, &card.files[0], 1, Some(width), colors).0]
        };
        let mut shapes = vec![];
        for (i, pose) in poses.iter().enumerate() {
            let last = i == poses.len() - 1;
            let behind = poses.len() - 1 - i;
            let base = if last { &front } else { &others[(behind.max(1) - 1).min(others.len() - 1)] };
            if style.effect == Effect::Blur && self.phase == Phase::Dragging && last {
                // Copies along the way it came, fainter further back.
                let length = (self.speed.length() * 0.055).min(120.0);
                let back = -self.speed.normalized() * length;
                let n = if length < 2.0 { 1 } else { 12 };
                for j in (0..n).rev() {
                    let k = j as f32 / n as f32;
                    let fade = if j == 0 { 0.8 } else { 0.28 * (1.0 - k) };
                    put(ctx, base, from, &Pose { grip: pose.grip + back * k, fade: pose.fade * fade, ..*pose }, &mut shapes);
                }
            } else {
                // Like macOS's drag image, else solid.
                let fade = if style.effect == Effect::Cut { 0.75 } else { 1.0 };
                put(ctx, base, from, &Pose { fade: pose.fade * fade, ..*pose }, &mut shapes);
            }
        }
        for s in shapes {
            painter.add(s);
        }
    }

    /// The zeros and ones on their way up: one of each is drawn and taken back, all are copies of it.
    fn risen(&self, ctx: &Context, sheet: LayerId, colors: Colors) -> Vec<Shape> {
        const SIZE: f32 = 16.0;
        let from = ctx.content_rect().center().round();
        let glyphs = ["0", "1"].map(|text| {
            let first = ctx.graphics_mut(|g| g.entry(sheet).next_idx().0);
            ctx.layer_painter(sheet).text(from, Align2::CENTER_CENTER, text, FontId::monospace(SIZE), Color32::WHITE);
            bend(ctx, take_back(ctx, sheet, first), |p| p, 1.0)
        });
        let mut out = vec![];
        for d in self.digits.iter().filter(|d| d.age > 0.0) {
            let k = d.age / d.life;
            let fade = smooth(d.age / 0.14) * (1.0 - soft((k - 0.3) / 0.7));
            let color = ACCENT.lerp_to_gamma(colors.text, d.pale).gamma_multiply(fade);
            let size = d.size / SIZE * (0.5 + 0.5 * soft(d.age / 0.25));
            // They sway a little, each in its own time.
            let at = d.at + vec2(4.0 * k * (d.age * 4.0 + d.pale * 40.0).sin(), 0.0);
            // With a shadow, for the yellow of the folder.
            for (by, color) in [(1.0, Color32::from_black_alpha(130).gamma_multiply(fade)), (0.0, color)] {
                for shape in &glyphs[d.one as usize] {
                    let Shape::Mesh(mesh) = shape else { continue };
                    let mut mesh = Mesh::clone(mesh);
                    for v in &mut mesh.vertices {
                        (v.pos, v.color) = (at + vec2(by, by) + (v.pos - from) * size, v.color * color);
                    }
                    out.push(Shape::mesh(mesh));
                }
            }
        }
        out
    }

    fn ghost_home(&self) -> Pos2 {
        self.origin.unwrap_or(self.pointer)
    }

    /// The line behind the pointer: thick and bright at the head, thin and gone at the tail.
    fn trail(&self) -> Shape {
        let points: Vec<(Pos2, f32)> = self.path.iter().filter(|p| self.clock - p.0 < TRAIL).map(|(t, p)| (*p, 1.0 - (self.clock - t) / TRAIL)).collect();
        let mut mesh = Mesh::default();
        // A faint wide glow below the line.
        for (width, alpha) in [(16.0, 0.12), (5.0, 0.9)] {
            strip(&mut mesh, &points, |k| (width * k.powf(0.8), ACCENT.gamma_multiply(alpha * k.powf(1.3))));
        }
        Shape::mesh(mesh)
    }

    /// From home to the files: sags a little, thinner the longer it is.
    fn band(&self, to: Pos2, fade: f32) -> Shape {
        let from = self.ghost_home();
        let length = (to - from).length();
        let bend = (from + (to - from) * 0.5) + vec2(0.0, length * 0.16) - self.ghost_v * 0.035;
        let thin = (230.0 / length.max(1.0)).clamp(0.35, 1.0);
        let points: Vec<(Pos2, f32)> = (0..=28)
            .map(|i| {
                let t = i as f32 / 28.0;
                let p = from.to_vec2() * (1.0 - t) * (1.0 - t) + bend.to_vec2() * 2.0 * t * (1.0 - t) + to.to_vec2() * t * t;
                (p.to_pos2(), t)
            })
            .collect();
        let mut mesh = Mesh::default();
        strip(&mut mesh, &points, |t| ((3.6 - 1.6 * t) * thin, ACCENT.gamma_multiply(BAND * fade)));
        Shape::mesh(mesh)
    }
}

/// A band through `points`, as wide and coloured as `look` says for each (it gets the point's
/// number between 0 and 1), with soft edges.
fn strip(mesh: &mut Mesh, points: &[(Pos2, f32)], look: impl Fn(f32) -> (f32, Color32)) {
    /// Half as wide as the edge that fades.
    const EDGE: f32 = 0.5;
    if points.len() < 2 {
        return;
    }
    let first = mesh.vertices.len() as u32;
    for (i, (p, k)) in points.iter().enumerate() {
        let (a, b) = (points[i.saturating_sub(1)].0, points[(i + 1).min(points.len() - 1)].0);
        let along = (b - a).normalized();
        let across = vec2(-along.y, along.x);
        let (width, color) = look(*k);
        for (out, color) in [(width / 2.0 + EDGE, Color32::TRANSPARENT), ((width / 2.0 - EDGE).max(0.0), color), ((EDGE - width / 2.0).min(0.0), color), (-width / 2.0 - EDGE, Color32::TRANSPARENT)] {
            mesh.colored_vertex(*p + across * out, color);
        }
    }
    for i in 0..points.len() as u32 - 1 {
        for side in 0..3 {
            let v = first + 4 * i + side;
            mesh.add_triangle(v, v + 1, v + 4);
            mesh.add_triangle(v + 1, v + 4, v + 5);
        }
    }
}

/// Light that fades towards its edge.
fn glow(c: Pos2, radius: f32, alpha: f32) -> Shape {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, ACCENT.gamma_multiply(alpha));
    let n = 40;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(c + vec2(a.cos(), a.sin()) * radius, Color32::TRANSPARENT);
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    Shape::mesh(mesh)
}

fn dotted(p: &Painter, from: Pos2, to: Pos2, color: Color32) {
    let n = ((to - from).length() / 9.0) as usize;
    for i in 1..n {
        p.circle_filled(from + (to - from) * (i as f32 / n as f32), 1.6, color);
    }
}

/// Draws the card of a file (with how many there are) with its icon at `grip`, and takes it back;
/// `blank`: an empty card that wide. Also gives its width.
fn take_back_card(ctx: &Context, layer: LayerId, grip: Pos2, (name, keep, kind): &(String, usize, Kind), count: usize, blank: Option<f32>, colors: Colors) -> (Vec<ClippedShape>, f32) {
    let from = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
    let p = ctx.layer_painter(layer);
    let font = FontId::proportional(13.0);
    let width = blank.unwrap_or_else(|| p.layout_no_wrap(name.clone(), font.clone(), colors.text).size().x.min(190.0) + 46.0);
    let r = Rect::from_min_size(grip - vec2(17.0, 15.0), vec2(width, 30.0));
    p.rect_filled(r.translate(vec2(0.0, 4.0)).expand(3.0), CornerRadius::same(9), Color32::from_black_alpha(45));
    p.rect_filled(r, CornerRadius::same(6), colors.card);
    p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0_f32, colors.border), StrokeKind::Inside);
    if blank.is_none() {
        icons::for_kind(&p, Rect::from_center_size(grip, vec2(18.0, 18.0)), *kind);
        long_name::draw(&p, pos2(grip.x + 15.0, grip.y), width - 36.0, name, *keep, font, colors.text, long_name::NAMES);
        if count > 1 {
            let c = r.right_top() + vec2(-3.0, 2.0);
            let label = if count > 999 { "999+".to_string() } else { count.to_string() };
            let w = p.layout_no_wrap(label.clone(), FontId::proportional(12.0), Color32::WHITE).size().x;
            p.rect_filled(Rect::from_center_size(c, vec2((w + 9.0).max(20.0), 20.0)), CornerRadius::same(10), Color32::from_rgb(220, 60, 50));
            p.text(c, Align2::CENTER_CENTER, label, FontId::proportional(12.0), Color32::WHITE);
        }
    }
    (take_back(ctx, layer, from), width)
}

/// The shapes drawn with their grip at `from`, as `pose` wants them.
fn put(ctx: &Context, base: &[ClippedShape], from: Pos2, pose: &Pose, out: &mut Vec<Shape>) {
    if pose.fade <= 0.01 || pose.size <= 0.01 {
        return;
    }
    let (sin, cos) = pose.turn.sin_cos();
    let (dir, amount) = (pose.stretch.normalized(), pose.stretch.length());
    let (pivot_from, pivot) = (from + pose.pivot, pose.grip + pose.pivot * pose.size);
    let map = |p: Pos2| {
        let d = (p - pivot_from) * pose.size;
        // Longer along the way, a little narrower across.
        let along = d.dot(dir);
        let d = d + dir * along * amount - (d - dir * along) * amount * 0.4;
        pivot + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
    };
    for mut s in bend(ctx, base.to_vec(), map, 1.0) {
        fade_shape(&mut s, pose.fade);
        out.push(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon() -> Rect {
        Rect::from_center_size(pos2(100.0, 100.0), vec2(17.0, 17.0))
    }

    /// The magnet pulls towards the folder and lets go again; landing ends with a ring.
    #[test]
    fn magnet_pulls_and_lands() {
        const MAGNET: Style = Style { effect: Effect::Magnet, secs: 0.43, pace: 1.0, digits: false };
        let mut d = Drag::default();
        d.start(3, Some(pos2(10.0, 10.0)), pos2(150.0, 100.0));
        for _ in 0..60 {
            d.step(1.0 / 60.0, Some(pos2(150.0, 100.0)), Some(icon()), MAGNET);
        }
        let held = d.grip(MAGNET);
        assert!(held.x < 115.0 && held.x > 100.0, "pulled to the icon: {held:?}");
        for _ in 0..60 {
            d.step(1.0 / 60.0, Some(pos2(150.0, 100.0)), None, MAGNET);
        }
        assert!((d.grip(MAGNET).x - 150.0).abs() < 1.0, "let go: {:?}", d.grip(MAGNET));
        d.step(1.0 / 60.0, Some(pos2(150.0, 100.0)), Some(icon()), MAGNET);
        d.land(Land::Into(icon()), MAGNET);
        let mut frames = 0;
        while d.dragging() || matches!(d.phase, Phase::Landing { .. }) {
            d.step(1.0 / 60.0, None, None, MAGNET);
            frames += 1;
        }
        assert!((25..=27).contains(&frames), "430 ms: {frames} frames");
        assert!(d.ring.is_some_and(|r| r.0 == icon().center()));
        while d.moving() {
            d.step(1.0 / 60.0, None, None, MAGNET);
        }
    }

    /// The band lets the card come after the pointer, past it and to it; refused, it snaps past its
    /// place and lands there.
    #[test]
    fn band_springs_and_snaps_back() {
        let home = pos2(10.0, 100.0);
        let mut d = Drag::default();
        d.start(1, Some(home), home);
        let to = pos2(300.0, 100.0);
        let mut seen = vec![];
        for _ in 0..120 {
            d.step(1.0 / 60.0, Some(to), None, DRAGGING);
            seen.push(d.grip(DRAGGING).x);
        }
        assert!(seen[0] < 60.0 && seen.iter().any(|x| *x > 303.0) && (seen[119] - 300.0).abs() < 1.0, "{seen:?}");
        d.land(Land::Back, DRAGGING);
        let (mut frames, mut least) = (0, f32::MAX);
        while let Phase::Landing { .. } = d.phase {
            least = d.poses(DRAGGING).last().map_or(least, |p| least.min(p.grip.x));
            d.step(1.0 / 60.0, None, None, DRAGGING);
            frames += 1;
        }
        assert!((25..=27).contains(&frames) && least < home.x - 3.0, "430 ms: {frames} frames, {least}");
    }

    /// Let go while it flies: no jump and no jolt, whatever happens to it, at 60 and 120 pictures a
    /// second, which also show the same way.
    #[test]
    fn nothing_jolts() {
        let way = |s: f32| pos2(100.0 + 500.0 * smooth(s / 0.5), 300.0 - 200.0 * smooth(s / 0.5));
        let folder = Rect::from_center_size(pos2(640.0, 90.0), vec2(60.0, 60.0));
        for to in [Land::Into(folder), Land::Here, Land::Back] {
            let mut ends = vec![];
            for rate in [60usize, 120] {
                let dt = 1.0 / rate as f32;
                let mut d = Drag::default();
                d.start(2, Some(way(0.0)), way(0.0));
                let (mut places, mut at_half) = (vec![], Pos2::ZERO);
                for i in 1..=rate {
                    let s = i as f32 * dt;
                    // Let go at 0.4 s, in the middle of the way, the folder under the pointer since 0.3 s.
                    let over = (s > 0.3 && matches!(to, Land::Into(_))).then_some(folder);
                    if s <= 0.4 + 1e-4 {
                        d.step(dt, Some(way(s)), over, DRAGGING);
                        if s >= 0.4 - 1e-4 {
                            d.land(to, DRAGGING);
                        }
                    } else {
                        d.step(dt, None, None, DRAGGING);
                    }
                    let Some(p) = d.poses(DRAGGING).last().copied() else { break };
                    places.push(p.grip);
                    if i == rate / 2 {
                        at_half = p.grip;
                    }
                }
                // How much its speed changes from one picture to the next.
                let speed: Vec<Vec2> = places.windows(2).map(|p| (p[1] - p[0]) / dt).collect();
                let jolt = speed.windows(2).map(|v| (v[1] - v[0]).length() / dt).fold(0.0, f32::max);
                // The band snaps.
                let most = if to == Land::Back { 65_000.0 } else { 25_000.0 };
                assert!(jolt < most, "{to:?} at {rate}: {jolt}");
                ends.push(at_half);
            }
            assert!((ends[0] - ends[1]).length() < 6.0, "{to:?}: {ends:?}");
        }
    }

    #[test]
    fn never_past_the_end() {
        for i in 0..=2_000_000 {
            let k = i as f32 / 2_000_000.0;
            assert!((0.0..=1.0).contains(&soft(k)) && (0.0..=1.0).contains(&smooth(k)), "{k}");
        }
    }

    /// Both: the band's card is drawn to the folder, and stays with the pointer without one.
    #[test]
    fn band_and_magnet() {
        let mut d = Drag::default();
        let hold = pos2(150.0, 100.0);
        d.start(1, Some(pos2(10.0, 10.0)), hold);
        for (over, near) in [(Some(icon()), icon().center() + vec2(10.0, 0.0)), (None, hold)] {
            for _ in 0..90 {
                d.step(1.0 / 60.0, Some(hold), over, DRAGGING);
            }
            assert!((d.grip(DRAGGING) - near).length() < 2.0, "{over:?}: {:?}", d.grip(DRAGGING));
        }
        assert!(d.pull < 0.02);
    }

    /// Zeros and ones rise from the folder and are gone after a moment; only when files go into one.
    #[test]
    fn digits_rise_and_fade() {
        for (to, some) in [(Land::Into(icon()), true), (Land::Here, false), (Land::Back, false)] {
            let mut d = Drag::default();
            d.start(3, Some(pos2(10.0, 10.0)), pos2(100.0, 100.0));
            d.step(1.0 / 60.0, Some(pos2(100.0, 100.0)), Some(icon()), DRAGGING);
            d.land(to, DRAGGING);
            let (mut most, mut highest, mut frames, mut kinds) = (0, f32::MAX, 0, [false; 2]);
            while d.moving() {
                d.step(1.0 / 60.0, None, None, DRAGGING);
                most = most.max(d.digits.len());
                for x in &d.digits {
                    highest = highest.min(x.at.y);
                    kinds[x.one as usize] = true;
                }
                frames += 1;
                assert!(frames < 140, "still moving");
            }
            assert_eq!((most > 12, highest < 70.0, kinds), (some, some, [some; 2]), "{to:?}");
        }
    }

    /// No folder yet: the card is at the pointer (files from Finder: after a moment).
    #[test]
    fn no_folder_no_pull() {
        let mut d = Drag::default();
        d.start(2, None, pos2(50.0, 50.0));
        for _ in 0..90 {
            d.step(1.0 / 60.0, Some(pos2(60.0, 70.0)), None, DRAGGING);
        }
        assert!(d.poses(DRAGGING).last().is_some_and(|p| (p.grip - pos2(60.0, 70.0)).length() < 0.5));
    }

    /// Refused without a home in this window: it fades where it is.
    #[test]
    fn back_without_home_fades() {
        let mut d = Drag::default();
        d.start(1, None, pos2(50.0, 50.0));
        d.step(1.0 / 60.0, Some(pos2(60.0, 50.0)), None, DRAGGING);
        d.land(Land::Back, DRAGGING);
        assert!(matches!(d.phase, Phase::Landing { to: Land::Fade, .. }));
    }
}
