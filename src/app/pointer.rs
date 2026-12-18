//! Pointers of old computers over the files of their disks (the Amiga's arrow, a crosshair on the
//! C64), and how they turn into macOS's arrow and back when the mouse leaves the files. Needs only egui, AppKit and `image`: the lab
//! (`examples/lab`) shows the same file with all its effects.
//!
//! `Pictures` has both pointers dot by dot for the screen at hand and mixes them (`Pictures::at`).
//! `Pointer::frame` says how far the change is and puts the picture on the screen as a real
//! NSCursor: AppKit asks the window's view for its pointer (`resetCursorRects`), `install` puts
//! ours around winit's.

use eframe::egui::Context;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Sel};
use objc2::{class, msg_send, msg_send_id, sel};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString};
use std::cell::{Cell, OnceCell, RefCell};
use std::f32::consts::{PI, TAU};

/// The Amiga's pointer (Workbench 1.x), pixel by pixel: `#` black, `r` red, `p` skin.
const AMIGA: [&str; 11] = [
    "######.....",
    "#ppppp#....",
    "#rrrrp#....",
    "#rrrp#.....",
    "#rrrrp#....",
    "#rr#rrp#...",
    ".##.#rrp#..",
    ".....#rrp#.",
    "......#rrp#",
    ".......#r#.",
    "........#..",
];

/// A crosshair as in adventures on the C64; it glows (`GLOW`).
const C64: [&str; 21] = [
    "...........#...........",
    "...........#...........",
    "...........#...........",
    "...........#...........",
    "........#..#..#........",
    ".........#####.........",
    "..........###..........",
    "...#.......#.......#...",
    "....#.............#....",
    "....##...........##....",
    "#######.........#######",
    "....##...........##....",
    "....#.............#....",
    "...#.......#.......#...",
    "..........###..........",
    ".........#####.........",
    "........#..#..#........",
    "...........#...........",
    "...........#...........",
    "...........#...........",
    "...........#...........",
];

/// The C64's shades of grey the crosshair goes through, and how long it has each.
const GLOW: [u8; 4] = [107, 165, 222, 165];
const GLOW_SECS: f64 = 0.15;

const BLACK: Dot = [0.0, 0.0, 0.0, 1.0];
const RED: Dot = [222.0 / 255.0, 32.0 / 255.0, 32.0 / 255.0, 1.0];
const SKIN: Dot = [1.0, 207.0 / 255.0, 175.0 / 255.0, 1.0];

/// Whose pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Amiga,
    C64,
}

impl Kind {
    fn rows(self) -> &'static [&'static str] {
        match self {
            Kind::Amiga => &AMIGA,
            Kind::C64 => &C64,
        }
    }

    /// The pixel it points with.
    fn tip(self) -> (i32, i32) {
        match self {
            Kind::Amiga => (0, 0),
            Kind::C64 => (11, 10),
        }
    }

    /// Its colours in turn.
    fn phases(self) -> usize {
        match self {
            Kind::Amiga => 1,
            Kind::C64 => GLOW.len(),
        }
    }

    /// Points per pixel with macOS's pointer in its normal size; it grows with that one.
    fn size(self) -> f64 {
        match self {
            // As on the Workbench, 640 pixels wide.
            Kind::Amiga => 2.0,
            Kind::C64 => 1.0,
        }
    }

    /// `d`: dots per pixel.
    fn picture(self, reach: i32, d: i32, phase: usize) -> Picture {
        let (rows, (left, top)) = (self.rows(), self.tip());
        let grey = GLOW[phase % GLOW.len()] as f32 / 255.0;
        Picture::new(reach, |x, y| {
            let row = usize::try_from(y.div_euclid(d) + top).ok().and_then(|r| rows.get(r));
            let pixel = row.zip(usize::try_from(x.div_euclid(d) + left).ok()).and_then(|(row, c)| row.as_bytes().get(c));
            match (self, pixel) {
                (Kind::Amiga, Some(b'#')) => BLACK,
                (Kind::Amiga, Some(b'r')) => RED,
                (Kind::Amiga, Some(b'p')) => SKIN,
                (Kind::C64, Some(b'#')) => [grey, grey, grey, 1.0],
                _ => CLEAR,
            }
        })
    }
}

/// All of them are in the lab; Challenger uses `Morph`.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Cut,
    Morph,
    Pixels,
    Flip,
    Spin,
    Mosaic,
    Copper,
    Boing,
    Interlace,
    Melt,
}

#[allow(dead_code)]
impl Effect {
    pub const ALL: [Effect; 10] = [
        Effect::Cut,
        Effect::Morph,
        Effect::Pixels,
        Effect::Flip,
        Effect::Spin,
        Effect::Mosaic,
        Effect::Copper,
        Effect::Boing,
        Effect::Interlace,
        Effect::Melt,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Cut => "Ohne",
            Effect::Morph => "Umformen",
            Effect::Pixels => "Pixelflug",
            Effect::Flip => "Umdrehen",
            Effect::Spin => "Wirbel",
            Effect::Mosaic => "Mosaik",
            Effect::Copper => "Copper",
            Effect::Boing => "Boing",
            Effect::Interlace => "Zeilensprung",
            Effect::Melt => "Zerlaufen",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Cut => "Der Zeiger wechselt sofort.",
            Effect::Morph => "Der Umriss fließt von der einen Form in die andere, die Farben wandern mit.",
            Effect::Pixels => "Jeder Pixel fliegt an seinen neuen Platz und färbt sich um.",
            Effect::Flip => "Der Zeiger dreht sich wie eine Münze um seine Spitze, auf der Rückseite ist der andere.",
            Effect::Spin => "Eine ganze Umdrehung um die Spitze, unterwegs wird der eine zum anderen.",
            Effect::Mosaic => "Wird zu groben Blöcken und daraus wieder scharf.",
            Effect::Copper => "Ein bunter Copper-Balken läuft durch und lässt den anderen Zeiger zurück.",
            Effect::Boing => "Wird zum rot-weißen Boing-Ball, der einmal hüpft und sich dabei dreht.",
            Effect::Interlace => "Die geraden Zeilen fahren nach links, die ungeraden nach rechts, die neuen kommen entgegen.",
            Effect::Melt => "Läuft in Spalten nach unten weg, darunter steht schon der andere.",
        }
    }
}

/// How the pointer changes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Motion {
    pub effect: Effect,
    pub secs: f32,
}

/// Chosen in the lab.
pub const POINTER: Motion = Motion { effect: Effect::Morph, secs: 0.3 };

/// Red, green, blue (multiplied by the last one) and how solid, 0 to 1.
type Dot = [f32; 4];
const CLEAR: Dot = [0.0; 4];

fn mix(a: Dot, b: Dot, t: f32) -> Dot {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn faded(a: Dot, by: f32) -> Dot {
    a.map(|v| v * by)
}

fn over(top: Dot, below: Dot) -> Dot {
    std::array::from_fn(|i| top[i] + below[i] * (1.0 - top[3]))
}

/// 0 before `from`, 1 after `to`, soft at both ends.
fn soft(x: f32, from: f32, to: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A number from 0 to 1 that looks like chance.
fn chance(n: usize) -> f32 {
    let x = (n as u32).wrapping_mul(0x9E37_79B9);
    ((x ^ (x >> 15)).wrapping_mul(0x85EB_CA6B) >> 8) as f32 / (1 << 24) as f32
}

/// A square picture with the pointer's tip in the middle; places count from there.
#[derive(Clone, PartialEq)]
struct Picture {
    reach: i32,
    dots: Vec<Dot>,
}

impl Picture {
    fn new(reach: i32, mut dot: impl FnMut(i32, i32) -> Dot) -> Picture {
        let places = (-reach..reach).flat_map(|y| (-reach..reach).map(move |x| (x, y)));
        Picture { reach, dots: places.map(|(x, y)| dot(x, y)).collect() }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (r, inside) = (self.reach, |v: i32| (-self.reach..self.reach).contains(&v));
        (inside(x) && inside(y)).then(|| ((y + r) * 2 * r + x + r) as usize)
    }

    fn get(&self, x: i32, y: i32) -> Dot {
        self.index(x, y).map_or(CLEAR, |i| self.dots[i])
    }

    /// Between the dots, whose middles are at .5.
    fn sample(&self, x: f32, y: f32) -> Dot {
        let (x, y) = (x - 0.5, y - 0.5);
        let (l, t) = (x.floor(), y.floor());
        let (c, r) = (l as i32, t as i32);
        let row = |r| mix(self.get(c, r), self.get(c + 1, r), x - l);
        mix(row(r), row(r + 1), y - t)
    }

    /// The mean of a block of dots.
    fn block(&self, x: i32, y: i32, side: i32) -> Dot {
        let mut sum = CLEAR;
        for r in y..y + side {
            for c in x..x + side {
                let dot = self.get(c, r);
                (0..4).for_each(|i| sum[i] += dot[i]);
            }
        }
        faded(sum, 1.0 / (side * side) as f32)
    }

    /// How far the edge is from every dot (negative inside) and the colour of the nearest solid one.
    fn field(&self) -> Vec<(f32, Dot)> {
        let solid: Vec<bool> = self.dots.iter().map(|d| d[3] > 0.5).collect();
        let (to_solid, to_clear) = (self.nearest(|i| solid[i]), self.nearest(|i| !solid[i]));
        let field = to_solid.into_iter().zip(to_clear);
        field
            .map(|((outside, i), (inside, _))| {
                let dot = i.map_or(CLEAR, |i| self.dots[i]);
                (outside - inside, faded(dot, 1.0 / dot[3].max(0.01)))
            })
            .collect()
    }

    /// The nearest dot that is `wanted` for each one, and how far it is: passed on from dot to dot,
    /// down and up again.
    fn nearest(&self, wanted: impl Fn(usize) -> bool) -> Vec<(f32, Option<usize>)> {
        let side = 2 * self.reach;
        let far = |from: i32, to: i32| (((from % side - to % side).pow(2) + (from / side - to / side).pow(2)) as f32).sqrt();
        let mut found: Vec<(f32, Option<usize>)> = (0..self.dots.len()).map(|i| if wanted(i) { (0.0, Some(i)) } else { (f32::MAX, None) }).collect();
        let mut ask = |x: i32, y: i32, dx: i32, dy: i32| {
            if !(0..side).contains(&(x + dx)) || !(0..side).contains(&(y + dy)) {
                return;
            }
            let here = y * side + x;
            let Some(theirs) = found[((y + dy) * side + x + dx) as usize].1 else { return };
            let d = far(here, theirs as i32);
            if d < found[here as usize].0 {
                found[here as usize] = (d, Some(theirs));
            }
        };
        for y in 0..side {
            for x in 0..side {
                [(-1, 0), (-1, -1), (0, -1), (1, -1)].into_iter().for_each(|(dx, dy)| ask(x, y, dx, dy));
            }
            for x in (0..side).rev() {
                ask(x, y, 1, 0);
            }
        }
        for y in (0..side).rev() {
            for x in (0..side).rev() {
                [(1, 0), (1, 1), (0, 1), (-1, 1)].into_iter().for_each(|(dx, dy)| ask(x, y, dx, dy));
            }
            for x in 0..side {
                ask(x, y, -1, 0);
            }
        }
        found
    }

    /// Left, top, right, bottom of what is to be seen.
    fn bounds(&self) -> [i32; 4] {
        let side = 2 * self.reach;
        let seen = self.dots.iter().enumerate().filter(|(_, d)| d[3] > 0.3).map(|(i, _)| (i as i32 % side - self.reach, i as i32 / side - self.reach));
        let all = seen.fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |[l, t, r, b], (x, y)| [l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
        if all[0] < all[2] { all } else { [0; 4] }
    }

    fn rgba(&self) -> image::RgbaImage {
        let side = 2 * self.reach as u32;
        image::RgbaImage::from_fn(side, side, |x, y| {
            let d = self.dots[(y * side + x) as usize];
            let colour = |i: usize| if d[3] > 0.0 { (d[i] / d[3] * 255.0).round() as u8 } else { 0 };
            image::Rgba([colour(0), colour(1), colour(2), (d[3] * 255.0).round() as u8])
        })
    }
}

/// Both pointers for one screen.
pub struct Pictures {
    kind: Kind,
    /// Dots of the screen per pixel of the old one: a whole number, so that none is blurred.
    pixel: i32,
    /// Dots of the screen per point of an NSCursor.
    scale: f64,
    /// In all its colours; the third one (the C64's brightest) changes into the arrow.
    old: Vec<Picture>,
    arrow: Picture,
    /// For `Effect::Morph`, made when needed.
    fields: OnceCell<[Vec<(f32, Dot)>; 2]>,
}

impl Pictures {
    /// `None`: macOS does not show its arrow.
    fn new(kind: Kind, pixel: i32, scale: f64) -> Option<Pictures> {
        let arrow = SystemArrow::get()?;
        let reach = (arrow.reach() * scale).ceil() as i32;
        // Whole points on every screen: otherwise macOS moves the picture by half a dot.
        let longest = kind.rows().iter().map(|r| r.len()).max().unwrap_or(0).max(kind.rows().len()) as i32 - kind.tip().1;
        let reach = (reach.max(pixel * longest) + 4) & !3;
        Some(Pictures::with(kind, pixel, scale, arrow.draw(reach, scale)?))
    }

    fn with(kind: Kind, pixel: i32, scale: f64, arrow: Picture) -> Pictures {
        let old = (0..kind.phases()).map(|n| kind.picture(arrow.reach, pixel, n)).collect();
        Pictures { kind, pixel, scale, old, arrow, fields: OnceCell::new() }
    }

    #[allow(dead_code)]
    pub fn dots(&self) -> i32 {
        self.pixel
    }

    /// The old one as it changes.
    fn bright(&self) -> &Picture {
        &self.old[2 % self.old.len()]
    }

    /// The pointer on its way: 0 = macOS's arrow, 1 = the old one.
    #[allow(dead_code)]
    pub fn at(&self, effect: Effect, x: f32) -> image::RgbaImage {
        self.mixed(effect, x).rgba()
    }

    fn mixed(&self, effect: Effect, x: f32) -> Picture {
        if x <= 0.0 || (effect == Effect::Cut && x < 0.5) {
            return self.arrow.clone();
        }
        if x >= 1.0 || effect == Effect::Cut {
            return self.bright().clone();
        }
        let (old, arrow, d, reach) = (self.bright(), &self.arrow, self.pixel, self.arrow.reach);
        let (pixel, far) = (d as f32, reach as f32);
        let (a, b) = (arrow.bounds(), old.bounds());
        let (top, bottom) = (a[1].min(b[1]) as f32, a[3].max(b[3]) as f32);
        // The other way round: most of them are told from the old one to macOS's.
        let (m, u) = (soft(x, 0.0, 1.0), 1.0 - x);
        let middle = |x: i32, y: i32| (x as f32 + 0.5, y as f32 + 0.5);
        match effect {
            Effect::Cut => unreachable!(),
            Effect::Morph => {
                let [a, b] = self.fields.get_or_init(|| [arrow.field(), old.field()]);
                let mut dots = a.iter().zip(b).map(|((da, ca), (db, cb))| {
                    let edge = da + (db - da) * m;
                    faded(mix(*ca, *cb, m), (0.5 - edge).clamp(0.0, 1.0))
                });
                let shape = Picture::new(reach, |_, _| dots.next().unwrap_or(CLEAR));
                // Its soft edge and shadow come at the very end.
                let settled = 1.0 - soft(x, 0.0, 0.2);
                Picture::new(reach, |x, y| mix(shape.get(x, y), arrow.get(x, y), settled))
            }
            Effect::Pixels => self.fly(u),
            Effect::Flip => {
                let (side, width) = (if m > 0.5 { old } else { arrow }, (m * PI).cos().abs().max(0.03));
                let light = 0.45 + 0.55 * width;
                Picture::new(reach, |x, y| {
                    let (x, y) = middle(x, y);
                    let [r, g, b, a] = side.sample(x / width, y);
                    [r * light, g * light, b * light, a]
                })
            }
            Effect::Spin => {
                let (sin, cos) = ((1.0 - m) * TAU).sin_cos();
                let (size, other) = (1.0 - 0.4 * (m * PI).sin(), soft(m, 0.3, 0.7));
                Picture::new(reach, |x, y| {
                    let (x, y) = middle(x, y);
                    let (x, y) = ((x * cos + y * sin) / size, (y * cos - x * sin) / size);
                    mix(arrow.sample(x, y), old.sample(x, y), other)
                })
            }
            Effect::Mosaic => {
                let side = 1 + ((x * PI).sin() * 3.0 * pixel).round() as i32;
                let other = soft(x, 0.3, 0.7);
                let mut out = Picture::new(reach, |_, _| CLEAR);
                // One block starts at the tip.
                let first = -(reach / side + 1) * side;
                for top in (first..reach).step_by(side as usize) {
                    for left in (first..reach).step_by(side as usize) {
                        let dot = mix(arrow.block(left, top, side), old.block(left, top, side), other);
                        paint(&mut out, left, top, side, dot);
                    }
                }
                out
            }
            Effect::Copper => {
                let half = 3.5 * pixel;
                let bar = top - half + u * (bottom - top + 2.0 * half);
                Picture::new(reach, |x, y| {
                    let row = y.div_euclid(d);
                    let off = (row as f32 + 0.5) * pixel - bar;
                    let (a, b) = (arrow.get(x, y), old.get(x, y));
                    if off.abs() >= half {
                        return if off < 0.0 { a } else { b };
                    }
                    let light = 1.0 - off.abs() / half;
                    let rainbow: [f32; 3] = std::array::from_fn(|i| 0.5 + 0.5 * (row as f32 * 0.7 + u * 9.0 + i as f32 * TAU / 3.0).cos());
                    let [red, green, blue] = rainbow.map(|c| c * light.min(0.6) / 0.6 + (light - 0.6).max(0.0) * 1.6);
                    faded([red.min(1.0), green.min(1.0), blue.min(1.0), 1.0], a[3].max(b[3]))
                })
            }
            Effect::Boing => {
                let (gone, there) = (soft(u, 0.0, 0.3), soft(u, 0.7, 1.0));
                let size = gone * (1.0 - there);
                let radius = 8.0 * pixel;
                // From the middle of the one to the middle of the other, with a hop.
                let between = |i: usize| ((a[i] + a[i + 2]) as f32 * (1.0 - m) + (b[i] + b[i + 2]) as f32 * m) / 2.0;
                let (cx, cy) = (between(0), between(1) - (u * PI).sin().powi(2) * 4.0 * pixel);
                let (shown, left) = if u < 0.5 { (old, 1.0 - gone) } else { (arrow, there) };
                Picture::new(reach, |x, y| {
                    let (x, y) = middle(x, y);
                    let small = if left > 0.02 { shown.sample(cx + (x - cx) / left, cy + (y - cy) / left) } else { CLEAR };
                    over(ball((x - cx) / (radius * size.max(0.01)), (y - cy) / (radius * size.max(0.01)), u * 1.5 * TAU, radius * size), small)
                })
            }
            Effect::Interlace => {
                let (gone, come) = (soft(u, 0.0, 0.7), soft(u, 0.3, 1.0));
                Picture::new(reach, |x, y| {
                    let side = if y.div_euclid(d) % 2 == 0 { -1.0 } else { 1.0 };
                    let off = |by: f32| x - (side * by * far * 0.6) as i32;
                    let left = faded(old.get(off(gone), y), 1.0 - gone.powi(3));
                    over(left, faded(arrow.get(off(come - 1.0), y), come.cbrt()))
                })
            }
            Effect::Melt => Picture::new(reach, |x, y| {
                let late = chance((x.div_euclid(d) + reach) as usize) * 0.4;
                let down = ((u - late) / 0.6).clamp(0.0, 1.0);
                let by = (down * down * (bottom - top + 2.0 * pixel)) as i32;
                let new = if y < top as i32 + by { arrow.get(x, y) } else { CLEAR };
                over(faded(old.get(x, y - by), 1.0 - soft(down, 0.75, 1.0)), new)
            }),
        }
    }

    /// `Effect::Pixels`: as many blocks as the one with more has, the other's are there twice.
    fn fly(&self, u: f32) -> Picture {
        let (d, reach) = (self.pixel, self.arrow.reach);
        let blocks = |p: &Picture| {
            let n = reach / d + 1;
            let all = (-n..n).flat_map(|r| (-n..n).map(move |c| (c, r)));
            let mut all: Vec<(i32, i32, Dot)> = all.map(|(c, r)| (c, r, p.block(c * d, r * d, d))).filter(|b| b.2[3] > 0.4).collect();
            all.sort_by_key(|(c, r, _)| (c + r, *c));
            all
        };
        let (from, to) = (blocks(self.bright()), blocks(&self.arrow));
        let n = from.len().max(to.len());
        let mut out = Picture::new(reach, |_, _| CLEAR);
        if from.is_empty() || to.is_empty() {
            return out;
        }
        for i in 0..n {
            let (a, b) = (from[i * from.len() / n], to[i * to.len() / n]);
            let t = soft(u, chance(i) * 0.3, 0.6 + chance(i) * 0.3);
            // Not straight there but in an arc to one side.
            let arc = (t * PI).sin() * (chance(i + 999) - 0.5) * 12.0;
            let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
            let long = dx.hypot(dy).max(1.0);
            let place = |from: i32, by: f32, aside: f32| ((from as f32 + by * t + aside * arc / long) * d as f32).round() as i32;
            paint(&mut out, place(a.0, dx, -dy - 0.5), place(a.1, dy, dx + 0.5), d, mix(a.2, b.2, t));
        }
        let settled = soft(u, 0.85, 1.0);
        Picture::new(reach, |x, y| mix(out.get(x, y), self.arrow.get(x, y), settled))
    }
}

fn paint(p: &mut Picture, left: i32, top: i32, side: i32, dot: Dot) {
    for y in top..top + side {
        for x in left..left + side {
            if let Some(i) = p.index(x, y) {
                p.dots[i] = over(dot, p.dots[i]);
            }
        }
    }
}

/// The Amiga's bouncing ball: `x`, `y` from -1 to 1, `turned` around its axis, which leans a bit.
fn ball(x: f32, y: f32, turned: f32, radius: f32) -> Dot {
    let far = x.hypot(y);
    let solid = ((1.0 - far) * radius + 0.5).clamp(0.0, 1.0);
    if solid == 0.0 || radius < 1.0 {
        return CLEAR;
    }
    let (x, y) = (x / far.max(1.0), y / far.max(1.0));
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    let (sin, cos) = 0.3f32.sin_cos();
    let (x, y) = (x * cos + y * sin, y * cos - x * sin);
    let (along, across) = ((x.atan2(z) + turned) / (TAU / 10.0), y.clamp(-1.0, 1.0).asin() / (PI / 6.0));
    let red = (along.floor() + across.floor()).rem_euclid(2.0) == 0.0;
    let [r, g, b, _] = if red { RED } else { [1.0; 4] };
    let light = 0.6 + 0.4 * z;
    faded([r * light, g * light, b * light, 1.0], solid)
}

// ------------------------------------------------------------------ on the screen

/// macOS's arrow as it is shown now.
struct SystemArrow {
    picture: Retained<AnyObject>,
    size: NSSize,
    tip: NSPoint,
}

impl SystemArrow {
    fn get() -> Option<SystemArrow> {
        // SAFETY: plain AppKit getters on the main thread.
        unsafe {
            let cursor: Option<Retained<AnyObject>> = msg_send_id![class!(NSCursor), arrowCursor];
            let cursor = cursor?;
            let picture: Option<Retained<AnyObject>> = msg_send_id![&cursor, image];
            let picture = picture?;
            let size: NSSize = msg_send![&picture, size];
            let tip: NSPoint = msg_send![&cursor, hotSpot];
            (size.width >= 1.0 && size.height >= 1.0).then_some(SystemArrow { picture, size, tip })
        }
    }

    /// How far it goes from its tip, in points.
    fn reach(&self) -> f64 {
        let (s, t) = (self.size, self.tip);
        t.x.max(t.y).max(s.width - t.x).max(s.height - t.y)
    }

    fn draw(&self, reach: i32, scale: f64) -> Option<Picture> {
        let side = 2 * reach as isize;
        let (middle, size) = (reach as f64, NSSize::new(self.size.width * scale, self.size.height * scale));
        // AppKit counts from the bottom.
        let place = NSRect::new(NSPoint::new(middle - self.tip.x * scale, middle + self.tip.y * scale - size.height), size);
        // SAFETY: the bitmap owns its memory (side × side × 4 bytes as asked for) and outlives the copy.
        unsafe {
            let rep: Allocated<AnyObject> = msg_send_id![class!(NSBitmapImageRep), alloc];
            let rep: Option<Retained<AnyObject>> = msg_send_id![rep,
                initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
                pixelsWide: side,
                pixelsHigh: side,
                bitsPerSample: 8isize,
                samplesPerPixel: 4isize,
                hasAlpha: true,
                isPlanar: false,
                colorSpaceName: &*NSString::from_str("NSDeviceRGBColorSpace"),
                bytesPerRow: side * 4,
                bitsPerPixel: 32isize
            ];
            let rep = rep?;
            let context: Option<Retained<AnyObject>> = msg_send_id![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*rep];
            let context = context?;
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*context];
            let _: () = msg_send![&self.picture, drawInRect: place];
            let _: () = msg_send![&context, flushGraphics];
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            let data: *const u8 = msg_send![&rep, bitmapData];
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(data, (side * side * 4) as usize);
            let mut dots = bytes.chunks_exact(4).map(|d| std::array::from_fn(|i| d[i] as f32 / 255.0));
            Some(Picture::new(reach, |_, _| dots.next().unwrap_or(CLEAR)))
        }
    }
}

/// How much larger than usual macOS shows every pointer (System Settings → Accessibility → Display).
fn enlarged() -> f64 {
    // SAFETY: reads a setting.
    let size: f64 = unsafe {
        let defaults: Allocated<AnyObject> = msg_send_id![class!(NSUserDefaults), alloc];
        let defaults: Option<Retained<AnyObject>> = msg_send_id![defaults, initWithSuiteName: &*NSString::from_str("com.apple.universalaccess")];
        defaults.map_or(1.0, |d| msg_send![&d, doubleForKey: &*NSString::from_str("mouseDriverCursorSize")])
    };
    if (1.0..=8.0).contains(&size) { size } else { 1.0 }
}

/// The same in a film, whatever the Mac is set to.
const FILMED: f64 = 1.5;

/// The picture as a pointer; `scale`: its dots per point.
fn cursor(picture: &Picture, scale: f64) -> Option<Retained<AnyObject>> {
    let mut png = std::io::Cursor::new(vec![]);
    picture.rgba().write_to(&mut png, image::ImageFormat::Png).ok()?;
    let tip = picture.reach as f64 / scale;
    let size = NSSize::new(2.0 * tip, 2.0 * tip);
    // SAFETY: plain AppKit objects; the data are a valid PNG.
    unsafe {
        let rep: Option<Retained<AnyObject>> = msg_send_id![class!(NSBitmapImageRep), imageRepWithData: &*NSData::with_bytes(&png.into_inner())];
        let rep = rep?;
        let _: () = msg_send![&rep, setSize: size];
        let image: Allocated<AnyObject> = msg_send_id![class!(NSImage), alloc];
        let image: Retained<AnyObject> = msg_send_id![image, initWithSize: size];
        let _: () = msg_send![&image, addRepresentation: &*rep];
        let cursor: Allocated<AnyObject> = msg_send_id![class!(NSCursor), alloc];
        msg_send_id![cursor, initWithImage: &*image, hotSpot: NSPoint::new(tip, tip)]
    }
}

thread_local! {
    /// The views that show a pointer of ours (AppKit and egui both run on the main thread).
    static SHOWN: RefCell<Vec<(usize, Retained<AnyObject>)>> = const { RefCell::new(vec![]) };
    /// Winit's own `resetCursorRects`.
    static WINIT: Cell<Option<ResetCursorRects>> = const { Cell::new(None) };
}

type ResetCursorRects = unsafe extern "C" fn(*mut AnyObject, Sel);

/// AppKit asks the view which pointer it wants.
unsafe extern "C" fn reset_cursor_rects(view: *mut AnyObject, name: Sel) {
    let ours = SHOWN.with_borrow(|all| all.iter().find(|(v, _)| *v == view as usize).map(|(_, c)| c.clone()));
    if let Some(cursor) = ours {
        let all: NSRect = msg_send![view, bounds];
        let _: () = msg_send![view, addCursorRect: all, cursor: &*cursor];
    } else if let Some(winit) = WINIT.get() {
        winit(view, name);
    }
}

fn view_of(window: &AnyObject) -> Option<Retained<AnyObject>> {
    // SAFETY: NSWindow getter.
    unsafe { msg_send_id![window, contentView] }
}

/// Puts `reset_cursor_rects` around winit's. Once on the main thread with any window of winit's
/// (they share the class of their views).
pub fn install(window: &AnyObject) {
    let Some(view) = view_of(window).filter(|_| WINIT.get().is_none()) else { return };
    // SAFETY: the method exists with this signature in every NSView; winit's is kept and called.
    unsafe {
        let class = objc2::ffi::object_getClass(Retained::as_ptr(&view) as *const objc2::ffi::objc_object);
        let method = objc2::ffi::class_getInstanceMethod(class, sel!(resetCursorRects).as_ptr());
        if let Some(old) = (!method.is_null()).then(|| objc2::ffi::method_getImplementation(method)).flatten() {
            WINIT.set(Some(std::mem::transmute::<unsafe extern "C" fn(), ResetCursorRects>(old)));
            objc2::ffi::method_setImplementation(method as *mut _, Some(std::mem::transmute::<ResetCursorRects, unsafe extern "C" fn()>(reset_cursor_rects)));
        }
    }
}

/// Which pointer belongs where the mouse is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    Old(Kind),
    Arrow,
    /// Text, edges of columns and panes …: egui's, at once; over the old computer's files or not.
    Other(Option<Kind>),
}

/// How far, with which effect, whose, in which of its colours, dots per pixel and per point.
type Shown = (f32, Effect, Kind, usize, i32, f64);

/// The pointer of one window.
pub struct Pointer {
    pub motion: Motion,
    /// Held there by hand over the files (the lab).
    pub held: Option<f32>,
    /// Dots per pixel chosen by hand (the lab).
    pub dots: Option<i32>,
    /// Nothing moves by itself ("Reduce motion").
    pub still: bool,
    /// Painted into a film of the window (`now`), the Mac's real pointer is left alone.
    pub filmed: bool,
    /// The old one it is or was last.
    kind: Kind,
    /// 0 = macOS's arrow, 1 = the old one.
    at: f32,
    /// On the screen now.
    shown: Option<Shown>,
    pictures: Option<Pictures>,
}

impl Pointer {
    pub fn new(motion: Motion) -> Pointer {
        Pointer { motion, held: None, dots: None, still: false, filmed: false, kind: Kind::Amiga, at: 0.0, shown: None, pictures: None }
    }

    #[allow(dead_code)]
    pub fn at(&self) -> f32 {
        self.held.filter(|_| self.at > 0.0).unwrap_or(self.at)
    }

    #[allow(dead_code)]
    pub fn pictures(&mut self, window: &AnyObject, kind: Kind) -> Option<&Pictures> {
        self.kind = kind;
        self.prepare(window);
        self.pictures.as_ref()
    }

    /// The pictures for the screen the window is on, the size of macOS's pointer and ours.
    fn prepare(&mut self, window: &AnyObject) {
        // SAFETY: NSWindow getter.
        let dots: f64 = unsafe { msg_send![window, backingScaleFactor] };
        let scale = dots.max(1.0) * if self.filmed { FILMED } else { enlarged() };
        let pixel = self.dots.unwrap_or((scale * self.kind.size()).round() as i32).max(1);
        if !self.pictures.as_ref().is_some_and(|p| p.kind == self.kind && p.pixel == pixel && p.scale == scale) {
            self.pictures = Pictures::new(self.kind, pixel, scale);
        }
    }

    /// What it looks like now, dot by dot for the window's screen, its tip in the middle.
    #[allow(dead_code)]
    pub fn now(&mut self, window: &AnyObject) -> Option<image::RgbaImage> {
        if self.pictures.is_none() {
            self.prepare(window);
        }
        let p = self.pictures.as_ref()?;
        Some(match self.shown {
            None => p.arrow.rgba(),
            Some((1.0, _, _, phase, ..)) => p.old[phase].rgba(),
            Some((x, effect, ..)) => p.mixed(effect, x).rgba(),
        })
    }

    /// Once in every frame; true while it changes.
    pub fn frame(&mut self, ctx: &Context, window: &AnyObject, want: Want) -> bool {
        let over = match want {
            Want::Old(kind) | Want::Other(Some(kind)) => Some(kind),
            _ => None,
        };
        let (goal, other) = (if over.is_some() { 1.0 } else { 0.0 }, matches!(want, Want::Other(_)));
        self.kind = over.unwrap_or(self.kind);
        // Over a text field or an edge egui's is there at once; the change goes on unseen, so that its
        // rest still shows behind the edge of a pane.
        if self.motion.effect == Effect::Cut || self.still {
            self.at = goal;
        } else {
            // A slow first frame must not swallow the motion.
            let step = ctx.input(|i| i.stable_dt).min(1.0 / 30.0) / self.motion.secs.max(0.01);
            self.at = if self.at < goal { (self.at + step).min(goal) } else { (self.at - step).max(goal) };
        }
        let moving = self.at != goal;
        if moving {
            ctx.request_repaint();
        }
        let at = self.at();
        let mut show = None;
        if at > 0.0 && (!other || self.filmed) {
            // The size of macOS's pointer is asked for when ours comes, not in every frame.
            if self.shown.is_none() || self.pictures.as_ref().is_none_or(|p| p.kind != self.kind) || self.dots.is_some() {
                self.prepare(window);
            }
            if let Some(p) = &self.pictures {
                let mut phase = 2 % p.old.len();
                if at == 1.0 && p.old.len() > 1 && !self.still {
                    let now = ctx.input(|i| i.time);
                    phase = (now / GLOW_SECS) as usize % p.old.len();
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(GLOW_SECS - now % GLOW_SECS + 0.002));
                }
                // At rest the effect makes no difference.
                let effect = if at == 1.0 { Effect::Cut } else { self.motion.effect };
                show = Some((at, effect, self.kind, phase, p.pixel, p.scale));
            }
        }
        if show != self.shown {
            if !self.filmed {
                let cursor = show.zip(self.pictures.as_ref()).and_then(|((x, effect, _, phase, ..), p)| if x == 1.0 { cursor(&p.old[phase], p.scale) } else { cursor(&p.mixed(effect, x), p.scale) });
                put(window, cursor, ctx.input(|i| i.pointer.has_pointer()));
            }
            self.shown = show;
            // Test aid: which pointer the window shows (pictures of the window have none).
            if std::env::var_os("CHALLENGER_POINTER_LOG").is_some() {
                match show {
                    None => eprintln!("POINTER normal"),
                    Some((1.0, _, kind, phase, dots, _)) => eprintln!("POINTER {kind:?} {phase}, {dots} dots per pixel"),
                    Some((x, effect, kind, ..)) => eprintln!("POINTER {kind:?} {effect:?} {x:.2}"),
                }
            }
        }
        moving
    }
}

/// The window's pointer from now on (none: winit's). `inside`: the mouse is over the window.
fn put(window: &AnyObject, cursor: Option<Retained<AnyObject>>, inside: bool) {
    let Some(view) = view_of(window) else { return };
    let key = Retained::as_ptr(&view) as usize;
    let old = SHOWN.with_borrow_mut(|all| {
        let old = all.iter().position(|(v, _)| *v == key).map(|i| all.swap_remove(i).1);
        all.extend(cursor.clone().map(|c| (key, c)));
        old
    });
    // SAFETY: AppKit on the main thread.
    unsafe {
        let _: () = msg_send![window, invalidateCursorRectsForView: &*view];
        let front: bool = msg_send![window, isKeyWindow];
        if !front {
            return;
        }
        // Outside AppKit asks nobody, and the change still has to end there. Not if something else
        // (the window's edge, another window) has set its own by now.
        let arrow: Option<Retained<AnyObject>> = msg_send_id![class!(NSCursor), arrowCursor];
        let Some(arrow) = arrow else { return };
        let now: Option<Retained<AnyObject>> = msg_send_id![class!(NSCursor), currentCursor];
        let ours = now.is_some_and(|now| [Some(arrow.clone()), old].iter().flatten().any(|c| Retained::as_ptr(c) == Retained::as_ptr(&now)));
        match cursor {
            Some(c) if inside || ours => {
                let _: () = msg_send![&c, set];
            }
            None if !inside && ours => {
                let _: () = msg_send![&arrow, set];
            }
            _ => {}
        }
    }
}

/// The window is closed.
pub fn forget(window: &AnyObject) {
    if let Some(view) = view_of(window) {
        SHOWN.with_borrow_mut(|all| all.retain(|(v, _)| *v != Retained::as_ptr(&view) as usize));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REACH: i32 = 72;

    /// A plain white arrow with a black edge, for tests without AppKit.
    fn arrow() -> Picture {
        Picture::new(REACH, |x, y| match (x, y) {
            (0..40, 0..60) if x * 3 <= y * 2 => if x < 3 || x * 3 > y * 2 - 8 || y > 56 { BLACK } else { [1.0; 4] },
            _ => CLEAR,
        })
    }

    #[test]
    fn pixels_are_whole() {
        assert!(AMIGA.iter().all(|row| row.len() == 11) && C64.iter().all(|row| row.len() == 23));
        for (kind, wanted) in [(Kind::Amiga, [0, 0, 0, 255]), (Kind::C64, [222, 222, 222, 255])] {
            for d in 1..=3 {
                let p = Pictures::with(kind, d, 2.0, arrow()).at(Effect::Cut, 1.0);
                let (left, top) = kind.tip();
                for (r, row) in kind.rows().iter().enumerate() {
                    for (c, pixel) in row.bytes().enumerate() {
                        let wanted = match pixel {
                            b'#' => wanted,
                            b'r' => [222, 32, 32, 255],
                            b'p' => [255, 207, 175, 255],
                            _ => [0; 4],
                        };
                        for i in 0..d * d {
                            let at = |n: usize, tip: i32, off: i32| (REACH + (n as i32 - tip) * d + off) as u32;
                            assert_eq!(p.get_pixel(at(c, left, i % d), at(r, top, i / d)).0, wanted, "{kind:?} {c}, {r} with {d} dots");
                        }
                    }
                }
            }
        }
    }

    /// Every effect starts and ends with the pointers as they are, without a jump.
    /// `POINTER_PNG=<file>` keeps them all in a picture, to look at.
    #[test]
    fn effects_meet_both_pointers() {
        let far = |a: &Picture, b: &Picture| a.dots.iter().zip(&b.dots).map(|(a, b)| (0..4).map(|i| (a[i] - b[i]).abs()).sum::<f32>()).sum::<f32>() / 4.0;
        let side = 2 * REACH as u32;
        let mut sheet = image::RgbaImage::from_pixel(side * 11, side * 18, image::Rgba([70, 74, 82, 255]));
        for (k, kind) in [Kind::Amiga, Kind::C64].into_iter().enumerate() {
            let p = Pictures::with(kind, 3, 3.0, arrow());
            let apart = far(&p.arrow, p.bright());
            for (r, e) in Effect::ALL.into_iter().enumerate() {
                assert!(p.mixed(e, 0.0) == p.arrow && p.mixed(e, 1.0) == *p.bright(), "{e:?}");
                if e == Effect::Cut {
                    continue;
                }
                for (x, end) in [(0.01, &p.arrow), (0.99, p.bright())] {
                    let jump = far(&p.mixed(e, x), end);
                    assert!(jump < apart * 0.35, "{kind:?} {e:?} jumps at {x}: {jump} of {apart}");
                }
                for step in 0..=20 {
                    let mid = p.mixed(e, step as f32 / 20.0);
                    assert!(mid.dots.iter().all(|d| d.iter().all(|v| (-0.001..=1.001).contains(v)) && d[3] + 0.001 >= d[0].max(d[1]).max(d[2])), "{e:?} at {step}: no colour");
                    assert!(mid.dots.iter().any(|d| d[3] > 0.5), "{kind:?} {e:?} at {step}: nothing to see");
                    if step % 2 == 0 {
                        image::imageops::overlay(&mut sheet, &mid.rgba(), ((20 - step) / 2 * side) as i64, ((r - 1 + k * 9) as u32 * side) as i64);
                    }
                }
            }
        }
        if let Ok(file) = std::env::var("POINTER_PNG") {
            sheet.save(file).unwrap();
        }
    }
}
