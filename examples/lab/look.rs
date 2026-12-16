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
/// Tabs of the ribbon.
pub fn tab() -> Color32 {
    bg()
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
/// Every second row.
pub fn stripe() -> Color32 {
    pick((36, 36, 36), (242, 244, 247))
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
    let mut v = if DARK.load(Relaxed) { egui::Visuals::dark() } else { egui::Visuals::light() };
    // Challenger's windows.
    v.window_corner_radius = egui::CornerRadius::same(2);
    v.window_highlight_topmost = false;
    v.window_fill = pick((43, 43, 43), (255, 255, 255));
    v.window_stroke = Stroke::new(1.0_f32, border());
    v.window_shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if DARK.load(Relaxed) { 120 } else { 70 }) };
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, text());
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border());
    ctx.set_visuals(v);
}

/// Buttons of the ribbon with their title below and a line after them.
pub fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let top = ui.max_rect().min.y;
    let title = ui.painter().layout_no_wrap(title.into(), FontId::proportional(12.5), muted());
    let least = (title.size().x + 8.0).max(40.0);
    // At least as wide as the title; narrower buttons (as wide as in the last frame) are centred.
    let id = ui.id().with(("group", title.text()));
    let buttons: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(least);
    let pad = ((least - buttons) / 2.0).max(0.0);
    let r = ui.vertical(|ui| {
        let w = ui
            .horizontal(|ui| {
                ui.set_min_height(88.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(pad);
                add(ui);
            })
            .response
            .rect
            .width();
        ui.data_mut(|d| d.insert_temp(id, w - pad));
        let (r, _) = ui.allocate_exact_size(vec2(w.max(least), 22.0), Sense::hover());
        ui.painter().galley(r.center() - title.size() / 2.0, title, muted());
    });
    ui.add_space(4.0);
    ui.painter().vline(r.response.rect.max.x + 2.0, top + 2.0..=top + 104.0, Stroke::new(1.0_f32, border()));
    ui.add_space(6.0);
}

/// A button of the ribbon: large with the text below, or small with the text beside the icon.
pub fn ribbon_button(ui: &mut Ui, label: &str, on: bool, large: bool, paint: impl FnOnce(&Painter, Rect)) -> Response {
    let mut job = egui::text::LayoutJob::simple(label.into(), FontId::proportional(13.0), self::text(), 200.0);
    if large {
        job.halign = egui::Align::Center;
    }
    let text = ui.painter().layout_job(job);
    let size = if large { vec2((text.size().x + 14.0).max(52.0), 88.0) } else { vec2(text.size().x + 34.0, 28.0) };
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(r, CornerRadius::ZERO, sel());
        p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, sel_border()), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(r, CornerRadius::ZERO, hover());
    }
    if large {
        paint(p, Rect::from_center_size(pos2(r.center().x, r.min.y + 24.0), vec2(34.0, 34.0)));
        p.galley(pos2(r.center().x, r.min.y + 46.0), text, self::text());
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
