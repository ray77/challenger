//! The made-up windows of the lab, looking like Challenger's: the copy window, the keyboard
//! shortcuts ("?"), a question with the shade behind it and the settings.

use crate::{icons, look};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Context, CornerRadius, FontId, Id, Layout, Order, Pos2, Rect, RichText, Sense, Shape, Stroke, TextureHandle, Ui,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Popup {
    Copy,
    Keys,
    Ask,
    Settings,
}

impl Popup {
    pub const ALL: [Popup; 4] = [Popup::Copy, Popup::Keys, Popup::Ask, Popup::Settings];

    pub fn name(self) -> &'static str {
        match self {
            Popup::Copy => "Kopieren",
            Popup::Keys => "Tastenkürzel (?)",
            Popup::Ask => "Frage",
            Popup::Settings => "Einstellungen",
        }
    }

    pub fn from_name(name: &str) -> Option<Popup> {
        Some(match name {
            "copy" => Popup::Copy,
            "keys" => Popup::Keys,
            "ask" => Popup::Ask,
            "settings" => Popup::Settings,
            _ => return None,
        })
    }
}

#[derive(Default)]
pub struct State {
    logo: Option<TextureHandle>,
    tab: usize,
    checks: [bool; 4],
    language: usize,
}

/// A window drawn in this frame.
pub struct Shown {
    pub layer: egui::LayerId,
    pub rect: Rect,
    pub shade: Option<egui::LayerId>,
    /// Closed in this frame (its cross, a button).
    pub closed: bool,
}

fn link() -> Color32 {
    if look::DARK.load(std::sync::atomic::Ordering::Relaxed) {
        Color32::from_rgb(96, 180, 245)
    } else {
        Color32::from_rgb(0, 90, 180)
    }
}

/// `area`: the made-up Challenger window; `fades`: egui fades the window in by itself (as today).
pub fn show(ctx: &Context, p: Popup, area: Rect, fades: bool, st: &mut State) -> Option<Shown> {
    let window = |title: &str| {
        egui::Window::new(title.to_string())
            .id(Id::new(("lab popup", p as u8)))
            .collapsible(false)
            .resizable(false)
            .constrain_to(area)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .fade_in(fades)
            .fade_out(fades)
    };
    let mut open = true;
    let mut closed = false;
    let mut shade = None;
    let shown = match p {
        Popup::Copy => window("Kopieren …").title_bar(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 70.0)).frame(egui::Frame::window(&ctx.style()).inner_margin(0)).show(ctx, |ui| closed = copy(ui)),
        Popup::Keys => window("Tastenkürzel").open(&mut open).show(ctx, |ui| keys(ui, st)),
        Popup::Ask => {
            let layer = egui::Area::new(Id::new("modal_shade")).order(Order::Middle).fixed_pos(area.min).fade_in(fades).show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(area.size(), Sense::click());
                ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 40));
            });
            shade = Some(layer.response.layer_id);
            window("In den Papierkorb verschieben").order(Order::Foreground).min_width(380.0).max_width(520.0).default_height(10.0).show(ctx, |ui| closed = ask(ui))
        }
        Popup::Settings => window("Einstellungen").open(&mut open).min_width(470.0).show(ctx, |ui| closed = settings(ui, st)),
    }?;
    Some(Shown { layer: shown.response.layer_id, rect: shown.response.rect, shade, closed: closed || !open })
}

/// Like Challenger's progress window (its own macOS window there).
fn copy(ui: &mut Ui) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(590.0, 204.0), Sense::hover());
    let p = ui.painter();
    let blue = Color32::from_rgb(0, 120, 215);
    let track = if look::DARK.load(std::sync::atomic::Ordering::Relaxed) { Color32::from_rgb(62, 66, 74) } else { Color32::from_rgb(222, 226, 232) };
    let head = Rect::from_min_size(r.min, vec2(r.width(), 32.0));
    p.text(head.center(), Align2::CENTER_CENTER, "Kopieren …", FontId::proportional(13.5), look::text());
    icons::chevron(p, pos2(head.max.x - 22.0, head.center().y), 10.0, icons::Dir::Up, look::muted());
    p.hline(r.x_range(), head.max.y, Stroke::new(1.0_f32, look::border()));
    let done = 0.69;
    let c = pos2(r.min.x + 86.0, head.max.y + 86.0);
    p.circle_stroke(c, 60.0, Stroke::new(10.0_f32, track));
    let arc: Vec<Pos2> = (0..=90)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * done * i as f32 / 90.0;
            c + vec2(a.cos(), a.sin()) * 60.0
        })
        .collect();
    p.add(Shape::line(arc, Stroke::new(10.0_f32, blue)));
    p.text(c - vec2(0.0, 6.0), Align2::CENTER_CENTER, "69 %", FontId::proportional(30.0), look::text());
    p.text(c + vec2(0.0, 24.0), Align2::CENTER_CENTER, "fertig", FontId::proportional(12.5), look::muted());

    let x = r.min.x + 180.0;
    let mut job = egui::text::LayoutJob::default();
    for (s, color) in [("3 Elemente von ", look::text()), ("Bilder", link()), (" nach ", look::text()), ("Desktop", link()), (" kopieren", look::text())] {
        job.append(s, 0.0, egui::TextFormat { font_id: FontId::proportional(13.5), color, ..Default::default() });
    }
    let line = ui.painter().layout_job(job);
    let p = ui.painter();
    p.galley(pos2(x, head.max.y + 18.0), line, look::text());
    p.text(pos2(x, head.max.y + 44.0), Align2::LEFT_TOP, "1,29 GB / 1,86 GB", FontId::proportional(21.0), look::text());
    p.text(pos2(x, head.max.y + 74.0), Align2::LEFT_TOP, "Tempo: 129 MB/s  •  Restzeit: 5 Sekunden", FontId::proportional(12.5), look::muted());
    let bar = Rect::from_min_max(pos2(x, head.max.y + 100.0), pos2(r.max.x - 16.0, head.max.y + 108.0));
    p.rect_filled(bar, CornerRadius::same(4), track);
    p.rect_filled(Rect::from_min_max(bar.min, pos2(bar.min.x + bar.width() * done, bar.max.y)), CornerRadius::same(4), blue);
    p.text(pos2(x, head.max.y + 120.0), Align2::LEFT_TOP, "Urlaub 2026 – Teil 1.mov", FontId::proportional(12.5), look::muted());
    let stop = Rect::from_min_size(pos2(r.max.x - 106.0, r.max.y - 40.0), vec2(90.0, 28.0));
    ui.put(stop, egui::Button::new("Abbrechen")).clicked()
}

fn keys(ui: &mut Ui, st: &mut State) {
    let logo = st
        .logo
        .get_or_insert_with(|| {
            let img = image::load_from_memory(include_bytes!("../../assets/logo.png")).expect("logo").to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            ui.ctx().load_texture("logo", egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR)
        })
        .clone();
    ui.horizontal(|ui| {
        ui.add(egui::Image::new(&logo).fit_to_exact_size(vec2(260.0, 42.0)));
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.add_space(2.0);
            ui.label(RichText::new("Version 0.8.0").color(look::muted()));
            ui.add(egui::Label::new(RichText::new("Über Challenger").color(link())).sense(Sense::click()));
        });
    });
    ui.add_space(4.0);
    ui.separator();
    egui::Grid::new("keys").num_columns(2).spacing([20.0, 4.0]).show(ui, |ui| {
        for (k, d) in [
            ("Doppelklick / Eingabe", "Öffnen"),
            ("⌘-[ / Wahl-Pfeil links / Rückschritt", "Zurück"),
            ("⌘-] / Wahl-Pfeil rechts", "Vorwärts"),
            ("⌘-Pfeil nach oben / Wahl-Pfeil nach oben", "Übergeordneter Ordner"),
            ("F2 / Maustaste lange halten", "Umbenennen"),
            ("⌘-Z", "Umbenennen, Löschen, Kopieren oder Verschieben rückgängig"),
            ("⌘-Rückschritt / Entf", "In den Papierkorb"),
            ("Wahl-⌘-Rückschritt / Umschalt-Entf", "Endgültig löschen"),
            ("⌘-C / ⌘-X / ⌘-V", "Kopieren / Ausschneiden / Einfügen"),
            ("⌘-A", "Alles auswählen"),
            ("Umschalt-⌘-N", "Neuer Ordner"),
            ("⌘-N", "Neues Fenster"),
            ("⌘-K", "Mit Server verbinden"),
            ("⌘-W", "Fenster schließen"),
            ("⌘-F / F3", "Suchen"),
            ("⌘-R / F5", "Aktualisieren"),
            ("⌘-F1", "Menüband ein-/ausblenden"),
            ("⌘-,", "Einstellungen"),
            ("⌘-I / Wahl-Eingabe", "Eigenschaften"),
        ] {
            ui.label(RichText::new(k).strong().color(look::text()));
            ui.label(RichText::new(d).color(look::text()));
            ui.end_row();
        }
    });
    ui.add_space(6.0);
}

/// True when answered.
fn ask(ui: &mut Ui) -> bool {
    ui.add_space(4.0);
    ui.label(RichText::new("Möchten Sie „Sommerurlaub.2026.Tag.03.Wanderung.mov“ in den Papierkorb verschieben?").color(look::text()));
    ui.add_space(14.0);
    let mut done = false;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
        done |= ui.button("Nein").clicked();
        done |= ui.button("  Ja  ").clicked();
    });
    ui.add_space(2.0);
    done || ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// True when closed with its button.
fn settings(ui: &mut Ui, st: &mut State) -> bool {
    ui.horizontal(|ui| {
        for (i, name) in ["Kompression", "Systemintegration", "Sprache", "fstool"].into_iter().enumerate() {
            ui.selectable_value(&mut st.tab, i, name);
        }
    });
    ui.separator();
    ui.add_space(4.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 110.0), Layout::top_down(Align::Min), |ui| {
    ui.set_min_height(110.0);
    match st.tab {
        0 => {
            ui.label(RichText::new("Format zum Packen: ZIP").color(look::text()));
            ui.checkbox(&mut st.checks[0], "Nach dem Packen auswählen");
            ui.checkbox(&mut st.checks[1], "Versteckte macOS-Dateien weglassen (.DS_Store, __MACOSX)");
        }
        1 => {
            ui.checkbox(&mut st.checks[2], "Ordner auf dem Schreibtisch mit Challenger öffnen");
            ui.checkbox(&mut st.checks[3], "Bei der Anmeldung starten");
        }
        2 => {
            for (i, name) in ["Wie das System", "Deutsch", "English"].into_iter().enumerate() {
                ui.radio_value(&mut st.language, i, name);
            }
        }
        _ => {
            ui.label(RichText::new("Disk-Images lesen und schreiben mit fstool 0.6.1").color(look::text()));
            ui.label(RichText::new("ADF, FAT, NTFS, ext2/3/4, ISO, HFS+, APFS …").color(look::muted()));
        }
    }
    });
    ui.add_space(8.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| ui.button("Schließen").clicked()).inner
}
