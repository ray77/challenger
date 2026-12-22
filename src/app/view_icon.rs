//! The symbols of the eight views in the ribbon's field "Layout" (`LAYOUT`, chosen in the lab,
//! `examples/lab/symbols.rs`, which shows all looks). Drawn on a grid of 16 × 16 whole points, so they are
//! sharp on a screen without Retina too. Needs only egui.

use eframe::egui::{self, emath::GuiRounding, pos2, vec2, Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind};

#[allow(dead_code)] // The lab shows them all.
pub const LAYOUT: Look = Look::Grid;

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// Until 0.8.8.
    Before,
    Steps,
    Names,
    Grid,
    Outline,
    Picture,
    Folder,
}

#[allow(dead_code)]
impl Look {
    pub const ALL: [Look; 7] = [Look::Before, Look::Steps, Look::Names, Look::Grid, Look::Outline, Look::Picture, Look::Folder];

    pub fn name(self) -> &'static str {
        match self {
            Look::Before => "Wie heute",
            Look::Steps => "Stufen",
            Look::Names => "Mit Namen",
            Look::Grid => "Raster",
            Look::Outline => "Umriss",
            Look::Picture => "Bildchen",
            Look::Folder => "Ordner",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Look::Before => "Zum Vergleich: drei Symbole für acht Ansichten.",
            Look::Steps => "Am nächsten an heute: derselbe Rahmen, das Blau darin wird kleiner. Die übrigen Ansichten bekommen je ein eigenes Symbol.",
            Look::Names => "Das Blau wird kleiner, darunter steht ein Strich als Dateiname, wie in der Ansicht selbst.",
            Look::Grid => "Je kleiner die Symbole, desto mehr passen hinein: 1, 4, 9, 16.",
            Look::Outline => "Wie Raster, aber nur Umrisse; blau ist jeweils nur das erste. Am ruhigsten.",
            Look::Picture => "Ein kleines Bild mit Berg und Sonne in drei Größen.",
            Look::Folder => "Gelbe Ordner in drei Größen, passend zu den Ordnern der Dateiliste.",
        }
    }
}

struct Pen<'a> {
    p: &'a Painter,
    /// Top left of the grid and points per step of it.
    at: egui::Pos2,
    unit: f32,
    line: Color32,
    fill: Color32,
}

impl Pen<'_> {
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at + vec2(x, y) * self.unit, vec2(w, h) * self.unit)
    }

    fn block(&self, x: f32, y: f32, w: f32, h: f32) {
        self.p.rect_filled(self.rect(x, y, w, h), CornerRadius::ZERO, self.fill);
    }

    fn bar(&self, x: f32, y: f32, w: f32, h: f32) {
        self.p.rect_filled(self.rect(x, y, w, h), CornerRadius::ZERO, self.line);
    }

    fn frame(&self, x: f32, y: f32, w: f32, h: f32) {
        self.p.rect_stroke(self.rect(x, y, w, h), CornerRadius::ZERO, Stroke::new(self.unit, self.line), StrokeKind::Inside);
    }

    /// Mountain and sun in a frame.
    fn picture(&self, x: f32, y: f32, w: f32, h: f32) {
        self.frame(x, y, w, h);
        let c = |dx: f32, dy: f32| self.at + vec2(x + dx * w, y + dy * h) * self.unit;
        let foot = 1.0 - 2.0 / h;
        self.p.add(egui::Shape::convex_polygon(vec![c(2.0 / w, foot), c(0.42, 0.42), c(0.62, 0.62), c(0.72, 0.52), c(1.0 - 2.0 / w, foot)], self.fill, Stroke::NONE));
        if w > 7.0 {
            self.p.circle_filled(c(0.72, 0.3), w * 0.09 * self.unit, self.line);
        }
    }

    fn folder(&self, x: f32, y: f32, w: f32, h: f32) {
        const DARK: Color32 = Color32::from_rgb(214, 158, 46);
        const LIGHT: Color32 = Color32::from_rgb(247, 200, 90);
        let tab = (h / 5.0).round().max(1.0);
        let p = self.p;
        p.rect_filled(self.rect(x, y, (w * 0.45).round(), tab + 1.0), CornerRadius::ZERO, DARK);
        p.rect_filled(self.rect(x, y + tab, w, h - tab), CornerRadius::ZERO, DARK);
        p.rect_filled(self.rect(x, y + 2.0 * tab, w, h - 2.0 * tab), CornerRadius::ZERO, LIGHT);
    }

    /// `n` × `n` squares of `side`, `gap` between them.
    fn grid(&self, n: usize, side: f32, gap: f32, outline: bool) {
        let whole = n as f32 * side + (n as f32 - 1.0) * gap;
        let edge = ((16.0 - whole) / 2.0).floor();
        for k in 0..n * n {
            let (x, y) = (edge + (k % n) as f32 * (side + gap), edge + (k / n) as f32 * (side + gap));
            if outline && k > 0 {
                self.frame(x, y, side, side);
            } else {
                self.block(x, y, side, side);
            }
        }
    }

    /// The views with text beside the symbols; they tell rows, columns and lines apart.
    fn small(&self) {
        for y in [2.0, 7.0, 12.0] {
            for x in [0.0, 8.0] {
                self.block(x, y, 3.0, 3.0);
                self.bar(x + 4.0, y + 1.0, 3.0, 1.0);
            }
        }
    }

    fn list(&self) {
        for y in [1.0, 5.0, 9.0, 13.0] {
            self.block(1.0, y, 2.0, 2.0);
            self.bar(5.0, y, 10.0, 1.0);
        }
    }

    fn details(&self) {
        // The head of the columns, then rows in three columns.
        self.bar(0.0, 1.0, 16.0, 2.0);
        for y in [6.0, 10.0, 14.0] {
            self.block(0.0, y - 1.0, 2.0, 2.0);
            self.bar(3.0, y - 1.0, 5.0, 1.0);
            self.bar(9.0, y - 1.0, 3.0, 1.0);
            self.bar(13.0, y - 1.0, 3.0, 1.0);
        }
    }

    fn tiles(&self) {
        for y in [1.0, 9.0] {
            self.block(0.0, y, 6.0, 6.0);
            self.bar(8.0, y + 1.0, 8.0, 1.0);
            self.bar(8.0, y + 4.0, 5.0, 1.0);
        }
    }

    fn content(&self) {
        // One below the other over the whole width, with a line between them.
        for y in [2.0, 10.0] {
            self.block(0.0, y, 4.0, 4.0);
            self.bar(6.0, y, 6.0, 1.0);
            self.bar(6.0, y + 3.0, 4.0, 1.0);
            self.bar(14.0, y, 2.0, 1.0);
        }
        self.p.rect_filled(self.rect(0.0, 8.0, 16.0, 1.0), CornerRadius::ZERO, self.line.gamma_multiply(0.5));
    }
}

/// View `k` in the order of the ribbon (extra large, large, medium, small symbols, list, details,
/// tiles, content), centred in `r`, as large as `r` is high.
pub fn draw(p: &Painter, r: Rect, k: usize, look: Look, line: Color32, fill: Color32) {
    if look == Look::Before {
        return before(p, Rect::from_center_size(r.center(), vec2(15.0, 15.0) * r.height() / 16.0), k, line, fill);
    }
    let unit = r.height() / 16.0;
    let at = (r.center() - vec2(8.0, 8.0) * unit).round_to_pixels(p.pixels_per_point());
    let pen = Pen { p, at, unit, line, fill };
    match (k, look) {
        (0..=2, Look::Steps) => {
            pen.frame(1.0, 1.0, 14.0, 14.0);
            let side = [10.0, 6.0, 4.0][k];
            pen.block(8.0 - side / 2.0, 8.0 - side / 2.0, side, side);
        }
        (0..=2, Look::Names) => {
            let side = [12.0, 8.0, 6.0][k];
            let top = [0.0, 3.0, 4.0][k];
            pen.block(8.0 - side / 2.0, top, side, side);
            pen.bar(8.0 - side / 2.0, top + side + 2.0, side, 1.0);
        }
        (0..=2, Look::Grid | Look::Outline) => {
            let (side, gap) = [(14.0, 0.0), (6.0, 2.0), (4.0, 1.0)][k];
            pen.grid(k + 1, side, gap, look == Look::Outline);
        }
        (3, Look::Grid | Look::Outline) => pen.grid(4, 3.0, 1.0, look == Look::Outline),
        (0, Look::Picture) => pen.picture(0.0, 1.0, 16.0, 14.0),
        (1, Look::Picture) => pen.picture(2.0, 3.0, 12.0, 10.0),
        (2, Look::Picture) => pen.picture(4.0, 4.0, 8.0, 8.0),
        (0, Look::Folder) => pen.folder(0.0, 1.0, 16.0, 13.0),
        (1, Look::Folder) => pen.folder(2.0, 3.0, 12.0, 10.0),
        (2, Look::Folder) => pen.folder(4.0, 4.0, 8.0, 7.0),
        (3, _) => pen.small(),
        (4, _) => pen.list(),
        (5, _) => pen.details(),
        (6, _) => pen.tiles(),
        _ => pen.content(),
    }
}

fn before(p: &Painter, r: Rect, k: usize, line: Color32, fill: Color32) {
    let st = Stroke::new(r.height() / 15.0, line);
    let u = r.height() / 15.0;
    match k {
        0..=2 => {
            p.rect_stroke(r.shrink(u), CornerRadius::ZERO, st, StrokeKind::Inside);
            p.rect_filled(r.shrink(4.0 * u), CornerRadius::ZERO, fill);
        }
        3 | 6 => {
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                p.rect_filled(Rect::from_min_size(r.min + vec2(x, y) * r.size() / 2.0 + vec2(u, u), r.size() / 2.0 - vec2(2.0, 2.0) * u), CornerRadius::ZERO, fill);
            }
        }
        _ => {
            for i in 0..4 {
                let y = r.min.y + 2.0 * u + i as f32 * (r.height() - 4.0 * u) / 3.0;
                p.rect_filled(Rect::from_center_size(pos2(r.min.x + 3.0 * u, y), vec2(3.0, 3.0) * u), CornerRadius::ZERO, fill);
                p.line_segment([pos2(r.min.x + 7.0 * u, y), pos2(r.max.x, y)], st);
            }
        }
    }
}
