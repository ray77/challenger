//! Challenger's colours and ribbon buttons, as in `src/app.rs`.

use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, CornerRadius, FontId, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub static DARK: AtomicBool = AtomicBool::new(true);

fn pick(dark: (u8, u8, u8), light: (u8, u8, u8)) -> Color32 {
    let (r, g, b) = if DARK.load(Relaxed) { dark } else { light };
    Color32::from_rgb(r, g, b)
}
pub fn bar() -> Color32 {
    pick((43, 43, 43), (240, 242, 245))
}
pub fn bg() -> Color32 {
    pick((25, 25, 25), (255, 255, 255))
}
pub fn border() -> Color32 {
    pick((62, 62, 62), (160, 166, 174))
}
pub fn hover() -> Color32 {
    pick((50, 50, 50), (217, 236, 255))
}
pub fn sel() -> Color32 {
    pick((68, 68, 68), (187, 222, 251))
}
pub fn sel_border() -> Color32 {
    pick((110, 110, 110), (38, 120, 200))
}
pub fn text() -> Color32 {
    pick((255, 255, 255), (0, 0, 0))
}
pub fn muted() -> Color32 {
    pick((170, 170, 170), (68, 68, 68))
}

pub fn apply(ctx: &Context) {
    ctx.set_visuals(if DARK.load(Relaxed) { egui::Visuals::dark() } else { egui::Visuals::light() });
}

/// A button of the ribbon: large with the text below, or small with the text beside the icon.
pub fn ribbon_button(ui: &mut Ui, label: &str, on: bool, large: bool, paint: impl FnOnce(&Painter, Rect)) -> Response {
    let text = ui.painter().layout(label.into(), FontId::proportional(13.0), self::text(), 200.0);
    let size = if large { vec2(text.size().x + 18.0, 84.0) } else { vec2(text.size().x + 34.0, 28.0) };
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(r, CornerRadius::ZERO, sel());
        p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, sel_border()), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(r, CornerRadius::ZERO, hover());
    }
    if large {
        paint(p, Rect::from_center_size(pos2(r.center().x, r.min.y + 26.0), vec2(34.0, 34.0)));
        p.galley(pos2(r.center().x - text.size().x / 2.0, r.min.y + 49.0), text, self::text());
    } else {
        paint(p, Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(16.0, 16.0)));
        p.galley(pos2(r.min.x + 28.0, r.center().y - text.size().y / 2.0), text, self::text());
    }
    resp
}

/// A line of the navigation pane or the file list.
pub fn row(ui: &mut Ui, indent: f32, height: f32, selected: bool, label: &str, paint: impl FnOnce(&Painter, Rect)) -> Rect {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if selected || resp.hovered() {
        ui.painter().rect_filled(r.shrink2(vec2(2.0, 1.0)), CornerRadius::same(4), if selected { sel() } else { hover() });
    }
    let c = pos2(r.min.x + indent + 10.0, r.center().y);
    paint(ui.painter(), Rect::from_center_size(c, vec2(17.0, 17.0)));
    ui.painter().text(c + vec2(16.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(13.5), text());
    r
}

/// Address field and search field.
pub fn field(ui: &mut Ui, width: f32, label: &str, paint: impl FnOnce(&Painter, Rect)) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    ui.painter().rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, border()), StrokeKind::Inside);
    paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + 17.0, r.center().y), vec2(16.0, 16.0)));
    ui.painter().text(pos2(r.min.x + 34.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.5), text());
}
