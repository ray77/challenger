//! Hand-drawn vector icons (no external artwork).

use crate::fsops::Kind;
use eframe::egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

pub const ACCENT: Color32 = Color32::from_rgb(0, 95, 184);

fn s(r: Rect) -> f32 {
    r.width().min(r.height())
}

pub fn folder(p: &Painter, r: Rect) {
    folder_in(p, r, &YELLOW);
}

/// The colours of a folder: behind, in front, its light upper edge, the shade below.
struct FolderColors {
    back: Color32,
    front: Color32,
    edge: Color32,
    shade: Color32,
}

const YELLOW: FolderColors = FolderColors {
    back: Color32::from_rgb(232, 176, 44),
    front: Color32::from_rgb(255, 205, 77),
    edge: Color32::from_rgba_premultiplied(200, 185, 133, 200),
    shade: Color32::from_rgba_premultiplied(59, 41, 5, 70),
};

const BLUE: FolderColors = FolderColors {
    back: Color32::from_rgb(26, 100, 192),
    front: Color32::from_rgb(74, 158, 240),
    edge: Color32::from_rgb(168, 212, 255),
    shade: Color32::from_rgba_premultiplied(4, 28, 62, 70),
};

/// The user's desktop: blue among the yellow folders, to find it at a glance.
pub fn desktop(p: &Painter, r: Rect) {
    desktop_in(p, r, Color32::from_rgb(10, 58, 128));
}

/// With its screen in that colour.
pub fn desktop_in(p: &Painter, r: Rect, ink: Color32) {
    folder_in(p, r, &BLUE);
    let w = s(r);
    let c = pos2(r.center().x, r.center().y + w * 0.13);
    let st = Stroke::new((w * 0.055).max(1.2), ink);
    let g = w * 0.36;
    let screen = Rect::from_center_size(c - vec2(0.0, g * 0.12), vec2(g, g * 0.64));
    p.rect_stroke(screen, CornerRadius::same((g * 0.1) as u8), st, StrokeKind::Middle);
    let foot = screen.max.y + g * 0.2;
    p.line_segment([pos2(c.x, screen.max.y), pos2(c.x, foot)], st);
    p.line_segment([pos2(c.x - g * 0.27, foot), pos2(c.x + g * 0.27, foot)], st);
}

fn folder_in(p: &Painter, r: Rect, &FolderColors { back, front, edge, shade: dark }: &FolderColors) {
    let w = s(r);
    let r = Rect::from_center_size(r.center(), vec2(w, w * 0.8));
    let tab = Rect::from_min_size(r.min, vec2(w * 0.42, w * 0.2));
    p.rect_filled(tab, CornerRadius::same((w * 0.06) as u8), back);
    let body = Rect::from_min_max(pos2(r.min.x, r.min.y + w * 0.1), r.max);
    p.rect_filled(body, CornerRadius::same((w * 0.07) as u8), back);
    let fr = Rect::from_min_max(pos2(r.min.x, r.min.y + w * 0.24), r.max);
    p.rect_filled(fr, CornerRadius::same((w * 0.07) as u8), front);
    // Light top edge and a slightly darker bottom: a bit of depth.
    let k = (w * 0.07).max(1.0);
    p.line_segment([pos2(fr.min.x + k, fr.min.y + 0.5), pos2(fr.max.x - k, fr.min.y + 0.5)], Stroke::new((w * 0.03).max(1.0), edge));
    let shade = Rect::from_min_max(pos2(fr.min.x, fr.max.y - w * 0.1), fr.max);
    p.rect_filled(shade, CornerRadius { nw: 0, ne: 0, sw: (w * 0.07) as u8, se: (w * 0.07) as u8 }, dark);
}

/// Sheet of paper with a folded corner (file icons); returns the area for the
/// file kind's picture (where pictures show their thumbnail).
pub fn paper(p: &Painter, r: Rect) -> Rect {
    let w = s(r);
    let h = w;
    let pw = w * 0.76;
    let r = Rect::from_center_size(r.center(), vec2(pw, h));
    let fold = w * 0.24;
    let pts = vec![
        r.min,
        pos2(r.max.x - fold, r.min.y),
        pos2(r.max.x, r.min.y + fold),
        r.max,
        pos2(r.min.x, r.max.y),
    ];
    let border = Color32::from_rgb(150, 150, 150);
    p.add(Shape::convex_polygon(pts, Color32::WHITE, Stroke::new(1.0_f32, border)));
    p.add(Shape::convex_polygon(
        vec![pos2(r.max.x - fold, r.min.y), pos2(r.max.x, r.min.y + fold), pos2(r.max.x - fold, r.min.y + fold)],
        Color32::from_rgb(225, 225, 225),
        Stroke::new(1.0_f32, border),
    ));
    Rect::from_min_max(pos2(r.min.x + w * 0.12, r.min.y + w * 0.38), pos2(r.max.x - w * 0.12, r.max.y - w * 0.12))
}

pub fn file(p: &Painter, r: Rect, kind: Kind) {
    let w = s(r);
    let inner = paper(p, r);
    let (color, lines) = match kind {
        Kind::Image => (Color32::from_rgb(46, 160, 67), false),
        Kind::Audio => (Color32::from_rgb(224, 82, 145), false),
        Kind::Video => (Color32::from_rgb(130, 80, 210), false),
        Kind::Archive => (Color32::from_rgb(200, 150, 40), false),
        Kind::Text => (Color32::from_rgb(110, 110, 110), true),
        Kind::Code => (Color32::from_rgb(30, 120, 200), true),
        Kind::Pdf => (Color32::from_rgb(210, 50, 40), false),
        Kind::Doc => (Color32::from_rgb(40, 90, 180), true),
        Kind::Program => (Color32::from_rgb(70, 70, 70), false),
        _ => (Color32::from_rgb(170, 170, 170), false),
    };
    if lines {
        let n = 4;
        for i in 0..n {
            let y = inner.min.y + i as f32 * inner.height() / n as f32;
            let x2 = if i == n - 1 { inner.center().x } else { inner.max.x };
            p.line_segment([pos2(inner.min.x, y), pos2(x2, y)], Stroke::new((w * 0.05).max(1.0), color));
        }
    } else if kind == Kind::Image {
        p.rect_filled(inner, CornerRadius::same(1), Color32::from_rgb(200, 230, 250));
        p.add(Shape::convex_polygon(
            vec![pos2(inner.min.x, inner.max.y), pos2(inner.center().x - w * 0.05, inner.min.y + inner.height() * 0.3), pos2(inner.max.x, inner.max.y)],
            color,
            Stroke::NONE,
        ));
    } else if kind == Kind::Audio {
        note(p, inner, color);
    } else if kind == Kind::Video {
        reel(p, inner, color);
    } else if kind != Kind::Other {
        p.rect_filled(
            Rect::from_center_size(inner.center(), vec2(inner.width() * 0.8, inner.height() * 0.55)),
            CornerRadius::same(2),
            color,
        );
    }
}

/// Points of an ellipse turned by `angle` (radians), for convex_polygon.
fn ellipse(c: Pos2, rx: f32, ry: f32, angle: f32) -> Vec<Pos2> {
    let (sa, ca) = angle.sin_cos();
    (0..20)
        .map(|i| {
            let t = i as f32 / 20.0 * std::f32::consts::TAU;
            let (x, y) = (rx * t.cos(), ry * t.sin());
            pos2(c.x + x * ca - y * sa, c.y + x * sa + y * ca)
        })
        .collect()
}

/// Two beamed eighth notes (audio files), filling the square in `a`.
fn note(p: &Painter, a: Rect, col: Color32) {
    let g = a.width().min(a.height()) * 1.08;
    let a = Rect::from_center_size(a.center(), vec2(g, g));
    let (rx, ry, tilt) = (g * 0.17, g * 0.12, -0.38);
    let sw = (g * 0.08).max(1.0);
    let beam = (g * 0.17).max(1.5);
    let h1 = pos2(a.min.x + g * 0.2, a.max.y - g * 0.15);
    let h2 = pos2(a.max.x - g * 0.24, a.max.y - g * 0.27);
    // Stems on the right side of each head, up to a slanted beam.
    let x1 = h1.x + rx * 0.86 - sw / 2.0;
    let x2 = h2.x + rx * 0.86 - sw / 2.0;
    let (y1, y2) = (a.min.y + g * 0.12, a.min.y + g * 0.02);
    for (h, x, y) in [(h1, x1, y1), (h2, x2, y2)] {
        p.add(Shape::convex_polygon(ellipse(h, rx, ry, tilt), col, Stroke::NONE));
        p.rect_filled(Rect::from_min_max(pos2(x - sw / 2.0, y + beam * 0.5), pos2(x + sw / 2.0, h.y - ry * 0.3)), 0.0, col);
    }
    p.add(Shape::convex_polygon(
        vec![pos2(x1 - sw / 2.0, y1), pos2(x2 + sw / 2.0, y2), pos2(x2 + sw / 2.0, y2 + beam), pos2(x1 - sw / 2.0, y1 + beam)],
        col,
        Stroke::NONE,
    ));
}

/// A film reel with the film running off it (video files), filling the square in `a`.
fn reel(p: &Painter, a: Rect, col: Color32) {
    let g = a.width().min(a.height()) * 1.08;
    let a = Rect::from_center_size(a.center(), vec2(g, g));
    let r = g * 0.36;
    let c = pos2(a.min.x + r, a.min.y + g * 0.42);
    let paper = Color32::WHITE;
    // Film leaving the bottom of the reel to the right, with sprocket holes when there is room.
    let strip = Rect::from_min_max(pos2(c.x, c.y + r - g * 0.19), pos2(a.max.x, c.y + r));
    p.rect_filled(strip, 0.0, col);
    p.circle_filled(c, r, col);
    if g >= 14.0 {
        let hole = vec2(g * 0.06, g * 0.06);
        let mut x = c.x + r + g * 0.04;
        while x + hole.x <= strip.max.x {
            p.rect_filled(Rect::from_min_size(pos2(x, strip.min.y + g * 0.035), hole), 0.0, paper);
            p.rect_filled(Rect::from_min_size(pos2(x, strip.max.y - g * 0.035 - hole.y), hole), 0.0, paper);
            x += g * 0.1;
        }
    }
    // Five holes around a small hub.
    let n = if g >= 10.0 { 5 } else { 3 };
    for i in 0..n {
        let t = -std::f32::consts::FRAC_PI_2 + i as f32 / n as f32 * std::f32::consts::TAU;
        p.circle_filled(pos2(c.x + r * 0.56 * t.cos(), c.y + r * 0.56 * t.sin()), (r * 0.22).max(0.9), paper);
    }
    p.circle_filled(c, (r * 0.1).max(0.6), paper);
}

pub fn for_kind(p: &Painter, r: Rect, kind: Kind) {
    if kind == Kind::Folder {
        folder(p, r)
    } else {
        file(p, r, kind)
    }
}

pub fn home(p: &Painter, r: Rect) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.4, ACCENT);
    let roof = [pos2(c.x - w * 0.45, c.y), pos2(c.x, c.y - w * 0.42), pos2(c.x + w * 0.45, c.y)];
    p.line_segment([roof[0], roof[1]], st);
    p.line_segment([roof[1], roof[2]], st);
    let body = Rect::from_min_max(pos2(c.x - w * 0.32, c.y - w * 0.1), pos2(c.x + w * 0.32, c.y + w * 0.42));
    p.rect_stroke(body, CornerRadius::ZERO, st, StrokeKind::Middle);
    p.rect_filled(Rect::from_min_max(pos2(c.x - w * 0.08, c.y + w * 0.12), pos2(c.x + w * 0.08, c.y + w * 0.42)), CornerRadius::ZERO, ACCENT);
}

pub fn pc(p: &Painter, r: Rect) {
    let w = s(r);
    let c = r.center();
    let screen = Rect::from_center_size(pos2(c.x, c.y - w * 0.08), vec2(w * 0.9, w * 0.6));
    p.rect_filled(screen, CornerRadius::same(2), Color32::from_rgb(60, 140, 220));
    p.rect_stroke(screen, CornerRadius::same(2), Stroke::new(1.0, Color32::from_rgb(30, 70, 120)), StrokeKind::Inside);
    p.line_segment([pos2(c.x, screen.max.y), pos2(c.x, c.y + w * 0.38)], Stroke::new(1.5, Color32::from_rgb(150, 150, 150)));
    p.line_segment([pos2(c.x - w * 0.22, c.y + w * 0.4), pos2(c.x + w * 0.22, c.y + w * 0.4)], Stroke::new(1.5, Color32::from_rgb(150, 150, 150)));
}

pub fn drive(p: &Painter, r: Rect) {
    let w = s(r);
    let c = r.center();
    let body = Rect::from_center_size(pos2(c.x, c.y + w * 0.1), vec2(w * 0.95, w * 0.42));
    p.rect_filled(body, CornerRadius::same(3), Color32::from_rgb(200, 205, 212));
    p.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.0, Color32::from_rgb(120, 125, 130)), StrokeKind::Inside);
    p.circle_filled(pos2(body.max.x - w * 0.15, body.center().y), w * 0.05, Color32::from_rgb(60, 200, 90));
    p.line_segment(
        [pos2(body.min.x + w * 0.1, body.center().y), pos2(body.center().x, body.center().y)],
        Stroke::new(1.2, Color32::from_rgb(110, 110, 110)),
    );
}

/// Drive that is plugged in: a USB stick.
pub fn usb(p: &Painter, r: Rect) {
    let w = s(r);
    let c = r.center();
    let edge = Stroke::new(1.0_f32, Color32::from_rgb(120, 125, 130));
    let plug = Rect::from_min_max(pos2(c.x + w * 0.16, c.y - w * 0.15), pos2(c.x + w * 0.46, c.y + w * 0.15));
    p.rect_filled(plug, CornerRadius::same(1), Color32::from_rgb(225, 229, 234));
    p.rect_stroke(plug, CornerRadius::same(1), edge, StrokeKind::Inside);
    for y in [-0.06, 0.06] {
        p.circle_filled(pos2(c.x + w * 0.33, c.y + w * y), w * 0.032, Color32::from_rgb(90, 95, 102));
    }
    let body = Rect::from_min_max(pos2(c.x - w * 0.48, c.y - w * 0.24), pos2(c.x + w * 0.18, c.y + w * 0.24));
    p.rect_filled(body, CornerRadius::same(3), Color32::from_rgb(40, 130, 215));
    p.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.0_f32, Color32::from_rgb(24, 84, 148)), StrokeKind::Inside);
    p.circle_filled(pos2(body.min.x + w * 0.15, c.y), w * 0.055, Color32::from_rgb(120, 240, 150));
}

/// Disk image opened in Challenger: a drive with a disc in front of it.
pub fn disk_image(p: &Painter, r: Rect) {
    let w = s(r);
    let c = r.center();
    let body = Rect::from_center_size(pos2(c.x - w * 0.06, c.y - w * 0.04), vec2(w * 0.86, w * 0.4));
    p.rect_filled(body, CornerRadius::same(3), Color32::from_rgb(200, 205, 212));
    p.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.0_f32, Color32::from_rgb(120, 125, 130)), StrokeKind::Inside);
    p.line_segment(
        [pos2(body.min.x + w * 0.1, body.center().y), pos2(body.center().x - w * 0.05, body.center().y)],
        Stroke::new(1.2_f32, Color32::from_rgb(110, 110, 110)),
    );
    let disc = pos2(c.x + w * 0.24, c.y + w * 0.2);
    let rad = w * 0.25;
    p.circle_filled(disc, rad, Color32::from_rgb(120, 175, 230));
    p.circle_stroke(disc, rad, Stroke::new(1.0_f32, Color32::from_rgb(40, 100, 170)));
    p.circle_stroke(disc, rad * 0.62, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)));
    p.circle_filled(disc, rad * 0.2, Color32::from_rgb(245, 247, 250));
    p.circle_stroke(disc, rad * 0.2, Stroke::new(1.0_f32, Color32::from_rgb(40, 100, 170)));
}

/// Server ("Mit Server verbinden"): two rack units with status lights.
pub fn server(p: &Painter, r: Rect) {
    let w = s(r);
    let c = r.center();
    let unit_h = w * 0.36;
    for (k, dy) in [-0.21f32, 0.21].into_iter().enumerate() {
        let u = Rect::from_center_size(pos2(c.x, c.y + w * dy), vec2(w * 0.9, unit_h));
        p.rect_filled(u, CornerRadius::same(2), Color32::from_rgb(110, 125, 145));
        p.rect_stroke(u, CornerRadius::same(2), Stroke::new(1.0_f32, Color32::from_rgb(70, 82, 98)), StrokeKind::Inside);
        let light = if k == 0 { Color32::from_rgb(60, 200, 90) } else { Color32::from_rgb(40, 150, 235) };
        p.circle_filled(pos2(u.max.x - w * 0.14, u.center().y), w * 0.055, light);
        p.line_segment(
            [pos2(u.min.x + w * 0.1, u.center().y), pos2(u.center().x + w * 0.05, u.center().y)],
            Stroke::new(1.2_f32, Color32::from_rgb(215, 222, 230)),
        );
    }
}

/// Eject symbol (triangle over a bar).
pub fn eject(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let tri = vec![pos2(c.x, c.y - w * 0.38), pos2(c.x + w * 0.36, c.y + w * 0.06), pos2(c.x - w * 0.36, c.y + w * 0.06)];
    p.add(Shape::convex_polygon(tri, color, Stroke::NONE));
    p.rect_filled(Rect::from_min_max(pos2(c.x - w * 0.36, c.y + w * 0.2), pos2(c.x + w * 0.36, c.y + w * 0.34)), CornerRadius::same(1), color);
}

pub fn trash(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3_f32, color);
    p.line_segment([pos2(c.x - w * 0.4, c.y - w * 0.3), pos2(c.x + w * 0.4, c.y - w * 0.3)], st);
    p.line_segment([pos2(c.x - w * 0.12, c.y - w * 0.42), pos2(c.x + w * 0.12, c.y - w * 0.42)], st);
    let pts = [
        pos2(c.x - w * 0.3, c.y - w * 0.3),
        pos2(c.x - w * 0.24, c.y + w * 0.42),
        pos2(c.x + w * 0.24, c.y + w * 0.42),
        pos2(c.x + w * 0.3, c.y - w * 0.3),
    ];
    p.line_segment([pts[0], pts[1]], st);
    p.line_segment([pts[1], pts[2]], st);
    p.line_segment([pts[2], pts[3]], st);
    p.line_segment([pos2(c.x, c.y - w * 0.15), pos2(c.x, c.y + w * 0.28)], st);
}

pub fn copy(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    let a = Rect::from_min_size(pos2(c.x - w * 0.38, c.y - w * 0.4), vec2(w * 0.5, w * 0.6));
    let b = a.translate(vec2(w * 0.24, w * 0.2));
    p.rect_stroke(a, CornerRadius::same(2), st, StrokeKind::Middle);
    p.rect_stroke(b, CornerRadius::same(2), st, StrokeKind::Middle);
}

pub fn paste(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    let board = Rect::from_center_size(pos2(c.x, c.y + w * 0.05), vec2(w * 0.7, w * 0.8));
    p.rect_stroke(board, CornerRadius::same(2), st, StrokeKind::Middle);
    let clip = Rect::from_center_size(pos2(c.x, board.min.y), vec2(w * 0.32, w * 0.16));
    p.rect_filled(clip, CornerRadius::same(2), color);
}

pub fn cut(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    p.circle_stroke(pos2(c.x - w * 0.2, c.y + w * 0.28), w * 0.13, st);
    p.circle_stroke(pos2(c.x + w * 0.2, c.y + w * 0.28), w * 0.13, st);
    p.line_segment([pos2(c.x - w * 0.12, c.y + w * 0.18), pos2(c.x + w * 0.22, c.y - w * 0.42)], st);
    p.line_segment([pos2(c.x + w * 0.12, c.y + w * 0.18), pos2(c.x - w * 0.22, c.y - w * 0.42)], st);
}

pub fn rename(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    let b = Rect::from_center_size(c, vec2(w * 0.9, w * 0.5));
    p.rect_stroke(b, CornerRadius::same(2), st, StrokeKind::Middle);
    p.line_segment([pos2(c.x + w * 0.1, c.y - w * 0.42), pos2(c.x + w * 0.1, c.y + w * 0.42)], st);
    p.line_segment([pos2(c.x - w * 0.3, c.y), pos2(c.x - w * 0.05, c.y)], st);
}

pub fn plus(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.6, color);
    p.circle_stroke(c, w * 0.42, Stroke::new(1.2, color));
    p.line_segment([pos2(c.x - w * 0.22, c.y), pos2(c.x + w * 0.22, c.y)], st);
    p.line_segment([pos2(c.x, c.y - w * 0.22), pos2(c.x, c.y + w * 0.22)], st);
}

pub fn sort(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    p.line_segment([pos2(c.x - w * 0.2, c.y - w * 0.4), pos2(c.x - w * 0.2, c.y + w * 0.4)], st);
    p.line_segment([pos2(c.x - w * 0.38, c.y + w * 0.2), pos2(c.x - w * 0.2, c.y + w * 0.4)], st);
    p.line_segment([pos2(c.x - w * 0.02, c.y + w * 0.2), pos2(c.x - w * 0.2, c.y + w * 0.4)], st);
    p.line_segment([pos2(c.x + w * 0.2, c.y + w * 0.4), pos2(c.x + w * 0.2, c.y - w * 0.4)], st);
    p.line_segment([pos2(c.x + w * 0.02, c.y - w * 0.2), pos2(c.x + w * 0.2, c.y - w * 0.4)], st);
    p.line_segment([pos2(c.x + w * 0.38, c.y - w * 0.2), pos2(c.x + w * 0.2, c.y - w * 0.4)], st);
}

pub fn view(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    for i in 0..3 {
        let y = c.y - w * 0.3 + i as f32 * w * 0.3;
        p.rect_stroke(Rect::from_center_size(pos2(c.x - w * 0.28, y), vec2(w * 0.16, w * 0.16)), CornerRadius::ZERO, st, StrokeKind::Middle);
        p.line_segment([pos2(c.x - w * 0.06, y), pos2(c.x + w * 0.42, y)], st);
    }
}

pub fn dots(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    for i in -1..=1 {
        p.circle_filled(pos2(c.x + i as f32 * w * 0.3, c.y), w * 0.07, color);
    }
}

pub fn chevron(p: &Painter, c: Pos2, size: f32, dir: Dir, color: Color32) {
    let h = size * 0.5;
    let q = size * 0.25;
    let st = Stroke::new(1.3, color);
    let pts = match dir {
        Dir::Left => [pos2(c.x + q, c.y - h), pos2(c.x - q, c.y), pos2(c.x + q, c.y + h)],
        Dir::Right => [pos2(c.x - q, c.y - h), pos2(c.x + q, c.y), pos2(c.x - q, c.y + h)],
        Dir::Up => [pos2(c.x - h, c.y + q), pos2(c.x, c.y - q), pos2(c.x + h, c.y + q)],
        Dir::Down => [pos2(c.x - h, c.y - q), pos2(c.x, c.y + q), pos2(c.x + h, c.y - q)],
    };
    p.line_segment([pts[0], pts[1]], st);
    p.line_segment([pts[1], pts[2]], st);
}

#[derive(Clone, Copy)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

pub fn arrow(p: &Painter, r: Rect, dir: Dir, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.4, color);
    let l = w * 0.38;
    let (a, b) = match dir {
        Dir::Left => (pos2(c.x + l, c.y), pos2(c.x - l, c.y)),
        Dir::Right => (pos2(c.x - l, c.y), pos2(c.x + l, c.y)),
        Dir::Up => (pos2(c.x, c.y + l), pos2(c.x, c.y - l)),
        Dir::Down => (pos2(c.x, c.y - l), pos2(c.x, c.y + l)),
    };
    p.line_segment([a, b], st);
    let d = (b - a).normalized() * w * 0.28;
    let n = vec2(-d.y, d.x);
    p.line_segment([b, b - d + n], st);
    p.line_segment([b, b - d - n], st);
}

pub fn refresh(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let rad = w * 0.36;
    let n = 20;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = 0.6 + (i as f32 / n as f32) * 5.0;
            pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
        })
        .collect();
    let end = *pts.last().unwrap();
    p.add(Shape::line(pts, Stroke::new(1.3, color)));
    p.line_segment([end, end + vec2(w * 0.05, -w * 0.25)], Stroke::new(1.3, color));
    p.line_segment([end, end + vec2(w * 0.25, w * 0.02)], Stroke::new(1.3, color));
}

pub fn search(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.3, color);
    p.circle_stroke(pos2(c.x - w * 0.08, c.y - w * 0.08), w * 0.28, st);
    p.line_segment([pos2(c.x + w * 0.12, c.y + w * 0.12), pos2(c.x + w * 0.4, c.y + w * 0.4)], st);
}

pub fn star(p: &Painter, r: Rect, color: Color32) {
    let c = r.center();
    let w = s(r);
    let pts: Vec<Pos2> = (0..10)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            let rad = if i % 2 == 0 { w * 0.45 } else { w * 0.2 };
            pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
        })
        .collect();
    p.add(Shape::closed_line(pts, Stroke::new(1.2, color)));
}

pub fn pin(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let c = r.center();
    let st = Stroke::new(1.2, color);
    // Head (tilted rectangle) and needle.
    let head = [
        pos2(c.x + w * 0.05, c.y - w * 0.42),
        pos2(c.x + w * 0.42, c.y - w * 0.05),
        pos2(c.x + w * 0.12, c.y + w * 0.1),
        pos2(c.x - w * 0.1, c.y - w * 0.12),
    ];
    p.add(Shape::convex_polygon(head.to_vec(), color, Stroke::NONE));
    p.line_segment([pos2(c.x - w * 0.22, c.y - w * 0.02), pos2(c.x + w * 0.02, c.y + w * 0.22)], st);
    p.line_segment([pos2(c.x - w * 0.08, c.y + w * 0.08), pos2(c.x - w * 0.4, c.y + w * 0.4)], st);
}

/// Small coloured badge drawn over a folder for well-known folders.
/// Special folders: the symbol is embossed into the front of the folder
/// (darker amber with a light edge below), centred and inside the folder.
pub fn folder_badge(p: &Painter, r: Rect, which: &str) {
    let w = s(r);
    let fr = Rect::from_center_size(r.center(), vec2(w, w * 0.8));
    let front = Rect::from_min_max(pos2(fr.min.x, fr.min.y + w * 0.24), fr.max);
    let c0 = pos2(front.center().x, front.center().y + w * 0.01);
    let g = w * 0.34; // glyph size
    let sw = (w * 0.05).max(1.2);
    // The Desktop's screen is blue, to find it at a glance.
    let ink = if which == "Desktop" { Color32::from_rgb(10, 96, 200) } else { Color32::from_rgb(178, 118, 10) };
    let light = Color32::from_rgba_unmultiplied(255, 240, 200, 170);
    for (off, col) in [(vec2(0.0, w * 0.025), light), (vec2(0.0, 0.0), ink)] {
        let c = c0 + off;
        let st = Stroke::new(sw, col);
        let gr = Rect::from_center_size(c, vec2(g, g));
        match which {
            "Desktop" => {
                let scr = Rect::from_min_max(pos2(gr.min.x, gr.min.y + g * 0.08), pos2(gr.max.x, gr.min.y + g * 0.7));
                p.rect_stroke(scr, CornerRadius::same((g * 0.1) as u8), st, StrokeKind::Middle);
                p.line_segment([pos2(c.x, scr.max.y), pos2(c.x, gr.max.y - g * 0.08)], st);
                p.line_segment([pos2(c.x - g * 0.25, gr.max.y - g * 0.08), pos2(c.x + g * 0.25, gr.max.y - g * 0.08)], st);
            }
            "Downloads" => {
                p.line_segment([pos2(c.x, gr.min.y), pos2(c.x, gr.min.y + g * 0.62)], st);
                p.add(Shape::line(vec![pos2(c.x - g * 0.27, gr.min.y + g * 0.38), pos2(c.x, gr.min.y + g * 0.65), pos2(c.x + g * 0.27, gr.min.y + g * 0.38)], st));
                p.add(Shape::line(vec![pos2(gr.min.x, gr.max.y - g * 0.2), pos2(gr.min.x, gr.max.y), pos2(gr.max.x, gr.max.y), pos2(gr.max.x, gr.max.y - g * 0.2)], st));
            }
            "Dokumente" | "Documents" => {
                let d = Rect::from_center_size(c, vec2(g * 0.74, g));
                let fold = g * 0.24;
                p.add(Shape::closed_line(
                    vec![d.min, pos2(d.max.x - fold, d.min.y), pos2(d.max.x, d.min.y + fold), d.max, pos2(d.min.x, d.max.y)],
                    st,
                ));
                for i in 0..3 {
                    let y = d.min.y + g * (0.42 + i as f32 * 0.18);
                    p.line_segment([pos2(d.min.x + g * 0.16, y), pos2(d.max.x - g * 0.16, y)], Stroke::new(sw * 0.8, col));
                }
            }
            "Bilder" | "Pictures" => {
                let f = Rect::from_center_size(c, vec2(g * 1.1, g * 0.86));
                p.rect_stroke(f, CornerRadius::same((g * 0.08) as u8), st, StrokeKind::Middle);
                p.add(Shape::line(
                    vec![pos2(f.min.x + g * 0.08, f.max.y - g * 0.1), pos2(f.min.x + g * 0.42, f.min.y + g * 0.4), pos2(f.min.x + g * 0.65, f.max.y - g * 0.3), pos2(f.min.x + g * 0.8, f.min.y + g * 0.52), pos2(f.max.x - g * 0.06, f.max.y - g * 0.1)],
                    st,
                ));
                p.circle_filled(pos2(f.max.x - g * 0.26, f.min.y + g * 0.24), g * 0.09, col);
            }
            "Musik" | "Music" => {
                let h1 = pos2(c.x - g * 0.3, gr.max.y - g * 0.14);
                let h2 = pos2(c.x + g * 0.3, gr.max.y - g * 0.24);
                p.circle_filled(h1, g * 0.15, col);
                p.circle_filled(h2, g * 0.15, col);
                let t1 = pos2(h1.x + g * 0.13, gr.min.y + g * 0.12);
                let t2 = pos2(h2.x + g * 0.13, gr.min.y + g * 0.02);
                p.line_segment([pos2(h1.x + g * 0.13, h1.y), t1], st);
                p.line_segment([pos2(h2.x + g * 0.13, h2.y), t2], st);
                p.line_segment([t1, t2], Stroke::new(sw * 1.6, col));
            }
            "Videos" => {
                let f = Rect::from_center_size(c, vec2(g * 1.1, g * 0.8));
                p.rect_stroke(f, CornerRadius::same((g * 0.14) as u8), st, StrokeKind::Middle);
                p.add(Shape::convex_polygon(
                    vec![pos2(c.x - g * 0.14, c.y - g * 0.2), pos2(c.x + g * 0.22, c.y), pos2(c.x - g * 0.14, c.y + g * 0.2)],
                    col,
                    Stroke::NONE,
                ));
            }
            // Applications: a grid of four app tiles.
            "Programme" | "Applications" => {
                let tile = g * 0.4;
                for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let tc = pos2(c.x + dx * g * 0.26, c.y + dy * g * 0.26);
                    p.rect_stroke(Rect::from_center_size(tc, vec2(tile, tile)), CornerRadius::same((g * 0.1) as u8), st, StrokeKind::Middle);
                }
            }
            _ => {}
        }
    }
}

pub fn checkbox(p: &Painter, r: Rect, on: bool, color: Color32) {
    let b = Rect::from_center_size(r.center(), vec2(13.0, 13.0));
    p.rect_stroke(b, CornerRadius::ZERO, Stroke::new(1.0, color), StrokeKind::Inside);
    if on {
        let st = Stroke::new(1.6, color);
        p.line_segment([pos2(b.min.x + 2.5, b.center().y), pos2(b.min.x + 5.5, b.max.y - 3.0)], st);
        p.line_segment([pos2(b.min.x + 5.5, b.max.y - 3.0), pos2(b.max.x - 2.5, b.min.y + 3.0)], st);
    }
}

pub fn panes(p: &Painter, r: Rect, which: u8, color: Color32) {
    let w = s(r);
    let b = Rect::from_center_size(r.center(), vec2(w, w * 0.8));
    p.rect_filled(b, CornerRadius::ZERO, Color32::WHITE);
    let blue = Color32::from_rgb(40, 130, 220);
    match which {
        0 => {
            p.rect_filled(Rect::from_min_max(b.min, pos2(b.min.x + b.width() * 0.4, b.max.y)), CornerRadius::ZERO, blue);
        }
        _ => {
            p.rect_filled(Rect::from_min_max(pos2(b.max.x - b.width() * 0.4, b.min.y), b.max), CornerRadius::ZERO, blue);
        }
    }
    p.rect_stroke(b, CornerRadius::ZERO, Stroke::new(1.0, color), StrokeKind::Inside);
}

/// A dark window with a prompt, the terminal pane.
pub fn terminal(p: &Painter, r: Rect, line: Color32) {
    let b = Rect::from_center_size(r.center(), vec2(r.width(), r.width() * 0.8));
    p.rect_filled(b, CornerRadius::ZERO, Color32::from_rgb(24, 28, 34));
    p.rect_stroke(b, CornerRadius::ZERO, Stroke::new(1.0_f32, line), StrokeKind::Inside);
    let u = b.width() / 16.0;
    let at = |x: f32, y: f32| b.min + vec2(x, y) * u;
    let pen = Stroke::new(1.4 * u, Color32::from_rgb(90, 170, 255));
    p.line(vec![at(3.5, 3.5), at(6.3, 6.3), at(3.5, 9.1)], pen);
    p.line_segment([at(7.8, 9.4), at(12.0, 9.4)], Stroke::new(1.4 * u, Color32::WHITE));
}

pub fn zip(p: &Painter, r: Rect) {
    folder(p, r);
    let c = r.center();
    let w = s(r);
    for i in 0..4 {
        let y = c.y - w * 0.15 + i as f32 * w * 0.12;
        p.rect_filled(Rect::from_center_size(pos2(c.x + if i % 2 == 0 { -w * 0.04 } else { w * 0.04 }, y), vec2(w * 0.08, w * 0.06)), CornerRadius::ZERO, Color32::from_rgb(90, 90, 90));
    }
}

pub fn props(p: &Painter, r: Rect, color: Color32) {
    let w = s(r);
    let b = Rect::from_center_size(r.center(), vec2(w * 0.8, w * 0.9));
    p.rect_filled(b, CornerRadius::same(1), Color32::WHITE);
    p.rect_stroke(b, CornerRadius::same(1), Stroke::new(1.0, color), StrokeKind::Inside);
    p.circle_filled(pos2(b.max.x - w * 0.1, b.max.y - w * 0.1), w * 0.18, Color32::from_rgb(220, 50, 40));
    for i in 1..4 {
        let y = b.min.y + b.height() * i as f32 / 4.5;
        p.line_segment([pos2(b.min.x + 3.0, y), pos2(b.center().x + w * 0.1, y)], Stroke::new(1.0, Color32::from_rgb(120, 120, 120)));
    }
}

pub fn star_filled(p: &Painter, r: Rect, color: Color32) {
    let c = r.center();
    let w = s(r);
    let pts: Vec<Pos2> = (0..10)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            let rad = if i % 2 == 0 { w * 0.5 } else { w * 0.22 };
            pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
        })
        .collect();
    // Star is concave: draw as triangle fan from the centre.
    for i in 0..10 {
        p.add(Shape::convex_polygon(vec![c, pts[i], pts[(i + 1) % 10]], color, Stroke::NONE));
    }
}

/// Cloud like the Windows "Nur online verfügbar" status: blue outline, light inside.
/// `half` (folder partly in the cloud) fills the lower half blue.
pub fn cloud(p: &Painter, r: Rect, color: Color32, half: bool) {
    use eframe::egui::epaint::{Mesh, Vertex, WHITE_UV};
    let w = r.width();
    let h = r.height();
    let base = r.max.y - h * 0.08;
    let circles = [
        (pos2(r.min.x + w * 0.27, base - h * 0.3), h * 0.3),
        (pos2(r.min.x + w * 0.52, base - h * 0.5), h * 0.4),
        (pos2(r.min.x + w * 0.76, base - h * 0.3), h * 0.3),
    ];
    let body = Rect::from_min_max(pos2(r.min.x + w * 0.27, base - h * 0.3), pos2(r.min.x + w * 0.76, base));
    let inside_shape = |q: Pos2| body.contains(q) || circles.iter().any(|(c, rad)| c.distance(q) <= *rad);
    // Exact outline of the cloud: from a point inside, cast rays and find the edge.
    let c0 = pos2(body.center().x, base - h * 0.32);
    let n = 72;
    let outline: Vec<Pos2> = (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let d = vec2(a.cos(), a.sin());
            let (mut lo, mut hi) = (0.0f32, w);
            for _ in 0..18 {
                let mid = (lo + hi) * 0.5;
                if inside_shape(c0 + d * mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            c0 + d * lo
        })
        .collect();
    let fan = |pts: &[Pos2], center: Pos2, col: Color32| {
        if pts.len() < 3 {
            return;
        }
        let mut m = Mesh::default();
        m.vertices.push(Vertex { pos: center, uv: WHITE_UV, color: col });
        for q in pts {
            m.vertices.push(Vertex { pos: *q, uv: WHITE_UV, color: col });
        }
        let k = pts.len() as u32;
        for i in 0..k {
            m.indices.extend_from_slice(&[0, 1 + i, 1 + (i + 1) % k]);
        }
        p.add(m);
    };
    fan(&outline, c0, Color32::from_rgb(235, 245, 252));
    if half {
        // Lower part filled, following the cloud's edge exactly (clip at a line).
        let cut = base - h * 0.24;
        let mut lower: Vec<Pos2> = vec![];
        for i in 0..outline.len() {
            let a = outline[i];
            let b = outline[(i + 1) % outline.len()];
            let (ia, ib) = (a.y >= cut, b.y >= cut);
            if ia {
                lower.push(a);
            }
            if ia != ib {
                let t = (cut - a.y) / (b.y - a.y);
                lower.push(pos2(a.x + (b.x - a.x) * t, cut));
            }
        }
        let center = pos2(body.center().x, (cut + base) * 0.5);
        fan(&lower, center, color);
    }
    p.add(Shape::closed_line(outline, Stroke::new(1.3, color)));
}

/// Cloud marker in the lower left corner of a file/folder icon.
pub fn cloud_badge(p: &Painter, icon: Rect, state: crate::fsops::Cloud) {
    if state == crate::fsops::Cloud::Local {
        return;
    }
    let sz = (icon.width() * 0.45).clamp(10.0, 28.0);
    let r = Rect::from_min_size(pos2(icon.min.x - sz * 0.15, icon.max.y - sz * 0.7), vec2(sz, sz * 0.75));
    cloud(p, r, Color32::from_rgb(0, 120, 212), state == crate::fsops::Cloud::Partial);
}

/// Shortcut arrow (bottom left of the icon) for aliases and symbolic links.
pub fn link_badge(p: &Painter, icon: Rect, link: crate::fsops::Link) {
    if link == crate::fsops::Link::None {
        return;
    }
    let sz = (icon.width() * 0.42).clamp(8.0, 26.0);
    let b = Rect::from_min_size(pos2(icon.min.x, icon.max.y - sz), vec2(sz, sz));
    p.rect_filled(b, CornerRadius::same(1), Color32::WHITE);
    p.rect_stroke(b, CornerRadius::same(1), Stroke::new(1.0, Color32::from_rgb(120, 120, 120)), StrokeKind::Inside);
    // Curved arrow pointing up-right.
    let blue = Color32::from_rgb(20, 100, 200);
    let st = Stroke::new((sz * 0.13).max(1.3), blue);
    let a = pos2(b.min.x + sz * 0.28, b.max.y - sz * 0.2);
    let c = pos2(b.min.x + sz * 0.3, b.min.y + sz * 0.38);
    let e = pos2(b.max.x - sz * 0.25, b.min.y + sz * 0.3);
    let pts: Vec<Pos2> = (0..=10)
        .map(|k| {
            let t = k as f32 / 10.0;
            let u = 1.0 - t;
            pos2(u * u * a.x + 2.0 * u * t * c.x + t * t * e.x, u * u * a.y + 2.0 * u * t * c.y + t * t * e.y)
        })
        .collect();
    p.add(Shape::line(pts, st));
    let h = sz * 0.22;
    p.add(Shape::convex_polygon(vec![e + vec2(h * 0.6, 0.0), e + vec2(-h * 0.5, -h * 0.75), e + vec2(-h * 0.5, h * 0.75)], blue, Stroke::NONE));
}

/// Generic app icon (when the real one isn't available): rounded blue tile.
pub fn app(p: &Painter, r: Rect) {
    let w = s(r) * 0.92;
    let t = Rect::from_center_size(r.center(), vec2(w, w));
    let rad = CornerRadius::same((w * 0.22) as u8);
    p.rect_filled(t, rad, Color32::from_rgb(40, 110, 225));
    p.rect_filled(Rect::from_min_max(t.min, pos2(t.max.x, t.center().y)), CornerRadius { nw: rad.nw, ne: rad.ne, sw: 0, se: 0 }, Color32::from_rgba_unmultiplied(255, 255, 255, 30));
    let g = w * 0.17;
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let c = t.center() + vec2(dx * g * 0.7, dy * g * 0.7);
        p.rect_filled(Rect::from_center_size(c, vec2(g, g)), CornerRadius::same((g * 0.25) as u8), Color32::WHITE);
    }
}

/// Envelope (E-Mail).
pub fn mail(p: &Painter, r: Rect) {
    let w = s(r);
    let b = Rect::from_center_size(r.center(), vec2(w * 0.86, w * 0.6));
    p.rect_filled(b, CornerRadius::same(2), Color32::from_rgb(235, 240, 248));
    p.rect_stroke(b, CornerRadius::same(2), Stroke::new(1.2, Color32::from_rgb(40, 110, 200)), StrokeKind::Inside);
    let st = Stroke::new(1.4, Color32::from_rgb(40, 110, 200));
    let mid = pos2(b.center().x, b.min.y + b.height() * 0.58);
    p.line_segment([b.left_top() + vec2(1.5, 1.5), mid], st);
    p.line_segment([b.right_top() + vec2(-1.5, 1.5), mid], st);
}

/// AirDrop-like symbol: rings of waves above a dot (own drawing).
pub fn airdrop(p: &Painter, r: Rect) {
    let w = s(r);
    let c = pos2(r.center().x, r.center().y + w * 0.12);
    let blue = Color32::from_rgb(30, 140, 230);
    p.circle_filled(c, w * 0.08, blue);
    for (i, rad) in [0.2f32, 0.32, 0.44].iter().enumerate() {
        let rad = w * rad;
        let n = 16;
        let a0 = std::f32::consts::PI * 1.15;
        let a1 = std::f32::consts::PI * 1.85;
        let pts: Vec<Pos2> = (0..=n).map(|k| {
            let a = a0 + (a1 - a0) * k as f32 / n as f32;
            pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
        }).collect();
        let alpha = 255 - i as u8 * 55;
        p.add(Shape::line(pts, Stroke::new(1.8, Color32::from_rgba_unmultiplied(30, 140, 230, alpha))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The see-through colours are written multiplied (only those can be constants).
    #[test]
    fn folder_colors() {
        assert_eq!(YELLOW.edge, Color32::from_rgba_unmultiplied(255, 236, 170, 200));
        assert_eq!(YELLOW.shade, Color32::from_rgba_unmultiplied(214, 150, 20, 70));
    }
}
