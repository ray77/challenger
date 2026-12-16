//! The window the experiments play in: Challenger with made-up files, its three side panes and all
//! its views, laid out with the same sizes as in `src/app.rs`.

use crate::fsops::Kind;
use crate::motion::{self, Pane, Side};
use crate::switch::{self, Items};
use crate::{icons, look};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Context, CornerRadius, FontId, Id, Margin, Mesh, Painter, Rangef, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    ExtraLarge,
    Large,
    Medium,
    Small,
    List,
    Details,
    Tiles,
    Content,
}

impl View {
    /// In the order of the ribbon.
    pub const ALL: [View; 8] = [View::ExtraLarge, View::Large, View::Medium, View::Small, View::List, View::Details, View::Tiles, View::Content];

    pub fn name(self) -> &'static str {
        match self {
            View::ExtraLarge => "Extra große Symbole",
            View::Large => "Große Symbole",
            View::Medium => "Mittelgroße Symbole",
            View::Small => "Kleine Symbole",
            View::List => "Liste",
            View::Details => "Details",
            View::Tiles => "Kacheln",
            View::Content => "Inhalt",
        }
    }
}

pub struct Window {
    pub nav: bool,
    /// Right pane: 1 preview, 2 details; `last`: what it shows while it goes away.
    pub right: Option<u64>,
    pub last: u64,
    pub view: View,
    /// How the side panes and the views move.
    pub panes: motion::Motion,
    pub views: switch::Motion,
    /// The buttons of the three panes.
    buttons: [Rect; 3],
    selected: usize,
}

/// What moved in this frame.
pub struct Moving {
    pub panes: bool,
    pub views: bool,
}

impl Window {
    pub fn new() -> Window {
        Window {
            nav: true,
            right: Some(1),
            last: 1,
            view: View::Details,
            panes: motion::Motion { effect: motion::Effect::Cascade, secs: 0.53, held: None },
            views: switch::Motion { effect: switch::Effect::Fly, secs: 0.34, held: None },
            buttons: [Rect::NOTHING; 3],
            selected: 3,
        }
    }

    /// Navigation pane 0, preview 1, details 2.
    pub fn toggle(&mut self, which: u64) {
        match which {
            0 => self.nav = !self.nav,
            n if self.right == Some(n) => self.right = None,
            n => (self.right, self.last) = (Some(n), n),
        }
    }

    pub fn all(&mut self, open: bool) {
        self.nav = open;
        self.right = open.then_some(self.last);
    }

    pub fn show(&mut self, ctx: &Context) -> Moving {
        look::apply(ctx);
        let bar = egui::Frame::new().fill(look::bar()).inner_margin(Margin::symmetric(8, 6));
        egui::TopBottomPanel::top("ribbon").frame(bar).show_separator_line(false).show(ctx, |ui| self.ribbon(ui));
        let plain = egui::Frame::new().fill(look::bg());
        egui::TopBottomPanel::top("address").frame(plain.inner_margin(8)).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let width = ui.available_width();
                look::field(ui, width * 0.72, "Dieser Rechner  ›  Bilder  ›  Sommer 2026", icons::folder);
                look::field(ui, ui.available_width(), "\"Sommer 2026\" durchsuchen", |p, r| icons::search(p, r, look::muted()));
            })
        });
        egui::TopBottomPanel::bottom("status").exact_height(28.0).frame(plain.inner_margin(Margin::symmetric(10, 6))).show_separator_line(false).show(ctx, |ui| {
            ui.label(RichText::new(format!("{} Elemente    1 Element ausgewählt  {}", FILES.len(), FILES[self.selected].3)).size(12.0).color(look::text()));
        });

        let nav = Pane {
            id: Id::new("nav"),
            side: Side::Left,
            width: 250.0,
            range: Rangef::new(150.0, 420.0),
            frame: plain.inner_margin(Margin { left: 4, right: 2, top: 0, bottom: 0 }),
            content: 0,
            button: Some(self.buttons[0]),
        };
        let mut panes = nav.show(ctx, self.nav, self.panes, navigation).moving;
        let kind = self.last;
        let right = Pane {
            id: Id::new("right"),
            side: Side::Right,
            width: 290.0,
            range: Rangef::new(200.0, 500.0),
            frame: plain.inner_margin(Margin::symmetric(14, 6)),
            content: kind,
            button: Some(self.buttons[kind as usize]),
        };
        panes |= right.show(ctx, self.right.is_some(), self.panes, |ui| if kind == 1 { preview(ui) } else { details(ui) }).moving;
        let views = egui::CentralPanel::default().frame(plain.inner_margin(Margin { left: 4, right: 0, top: 2, bottom: 0 })).show(ctx, |ui| {
            let (view, motion) = (self.view, self.views);
            switch::show(ui, Id::new("files"), 0, view as u64, motion, |ui, items| self.files(ui, items))
        });
        Moving { panes, views: views.inner }
    }

    fn ribbon(&mut self, ui: &mut Ui) {
        let mut click = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
            let r = look::ribbon_button(ui, "Navigations-\nbereich", self.nav, true, |p, r| icons::panes(p, r, 0, look::muted()));
            self.buttons[0] = r.rect;
            if r.clicked() {
                click = Some(0);
            }
            ui.vertical(|ui| {
                for (n, name) in [(1, "Vorschaufenster"), (2, "Detailbereich")] {
                    let r = look::ribbon_button(ui, name, self.right == Some(n), false, |p, r| icons::panes(p, r, 1, look::muted()));
                    self.buttons[n as usize] = r.rect;
                    if r.clicked() {
                        click = Some(n);
                    }
                }
            });
            ui.add_space(8.0);
            let (area, _) = ui.allocate_exact_size(vec2(3.0 * 172.0 + 8.0, 86.0), Sense::hover());
            ui.painter().rect_stroke(area, CornerRadius::ZERO, Stroke::new(1.0_f32, look::border()), StrokeKind::Inside);
            for (k, view) in View::ALL.into_iter().enumerate() {
                let r = Rect::from_min_size(area.min + vec2(4.0 + (k / 3) as f32 * 172.0, 3.0 + (k % 3) as f32 * 27.0), vec2(170.0, 26.0));
                let resp = ui.interact(r, Id::new(("view", k)), Sense::click());
                if self.view == view {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, look::sel());
                    ui.painter().rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, look::sel_border()), StrokeKind::Inside);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, look::hover());
                }
                view_icon(ui.painter(), Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(15.0, 15.0)), view);
                ui.painter().text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, view.name(), FontId::proportional(13.0), look::text());
                if resp.clicked() {
                    self.view = view;
                }
            }
        });
        if let Some(n) = click {
            self.toggle(n);
        }
    }
}

// ------------------------------------------------------------------ the views

const ROW: f32 = 26.0;
/// Columns of the details view: left edge, title.
const COLUMNS: [(f32, &str); 4] = [(14.0, "Name"), (310.0, "Änderungsdatum"), (450.0, "Typ"), (590.0, "Größe")];

impl Window {
    fn files(&mut self, ui: &mut Ui, items: &mut Items) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let full = ui.available_rect_before_wrap();
        let w = full.width();
        // Files per row, one after the other.
        let flow = |cell: f32| ((w - 16.0) / cell).floor().max(1.0) as usize;
        match self.view {
            View::Details => {
                let (head, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
                for (x, name) in COLUMNS {
                    ui.painter().text(pos2(head.min.x + x, head.center().y), Align2::LEFT_CENTER, name, FontId::proportional(12.5), look::muted());
                    let line = head.min.x + x - 8.0;
                    if x > 20.0 {
                        ui.painter().vline(line, Rangef::new(head.min.y + 6.0, head.max.y - 6.0), Stroke::new(1.0_f32, look::border()));
                    }
                }
                self.lay_out(ui, items, 0.0, |_, k| Rect::from_min_size(pos2(4.0, k as f32 * ROW + 1.0), vec2(w - 8.0, ROW - 2.0)));
            }
            View::List => {
                let rows = ((full.height() - 10.0) / ROW).floor().max(1.0) as usize;
                self.lay_out(ui, items, 0.0, |_, k| Rect::from_min_size(pos2(8.0 + (k / rows) as f32 * 260.0, 6.0 + (k % rows) as f32 * ROW), vec2(252.0, ROW)).shrink(1.0));
            }
            View::Small => {
                let n = flow(220.0);
                self.lay_out(ui, items, 20.0, |_, k| Rect::from_min_size(pos2(8.0 + (k % n) as f32 * 220.0, 6.0 + (k / n) as f32 * ROW), vec2(214.0, ROW)).shrink(1.0));
            }
            View::ExtraLarge | View::Large | View::Medium => {
                let icon = match self.view {
                    View::ExtraLarge => 128.0,
                    View::Large => 96.0,
                    _ => 64.0,
                };
                let cell = vec2(icon + 40.0, icon + 52.0);
                let n = flow(cell.x + 4.0);
                self.lay_out(ui, items, 20.0, |_, k| Rect::from_min_size(pos2(8.0 + (k % n) as f32 * (cell.x + 4.0), 8.0 + (k / n) as f32 * (cell.y + 4.0)), cell));
            }
            View::Tiles => {
                let n = flow(306.0);
                self.lay_out(ui, items, 20.0, |_, k| Rect::from_min_size(pos2(10.0 + (k % n) as f32 * 306.0, 8.0 + (k / n) as f32 * 74.0), vec2(300.0, 70.0)));
            }
            View::Content => self.lay_out(ui, items, 0.0, |_, k| Rect::from_min_size(pos2(4.0, k as f32 * 52.0 + 1.0), vec2(w - 8.0, 50.0))),
        }
    }

    /// Draws the files in a scroll area, each in the place `place` gives it.
    fn lay_out(&mut self, ui: &mut Ui, items: &mut Items, below: f32, place: impl Fn(&Window, usize) -> Rect) {
        let sideways = self.view == View::List;
        let size = (0..FILES.len()).fold(egui::Vec2::ZERO, |s, k| s.max(place(self, k).max.to_vec2())) + vec2(0.0, below);
        let room = ui.available_size();
        egui::ScrollArea::new([sideways, !sideways]).id_salt(self.view as u64).auto_shrink(false).show(ui, |ui| {
            let size = if sideways { vec2(size.x.max(room.x), room.y - 4.0) } else { vec2(room.x, size.y.max(room.y - 4.0)) };
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let seen = ui.clip_rect();
            for k in 0..FILES.len() {
                let r = place(self, k).translate(area.min.to_vec2());
                let icon = self.icon_place(r);
                if seen.intersects(r) {
                    items.start(ui);
                    self.file(ui, k, r, icon);
                    items.done(ui, k as u64, FILES[k].0, r, icon);
                } else {
                    items.unseen(k as u64, r, icon);
                }
            }
        });
    }

    fn icon_place(&self, r: Rect) -> Rect {
        let (center, size) = match self.view {
            View::Details => (pos2(r.min.x + 24.0, r.center().y), 17.0),
            View::List | View::Small => (pos2(r.min.x + 14.0, r.center().y), 17.0),
            View::ExtraLarge => (pos2(r.center().x, r.min.y + 72.0), 128.0),
            View::Large => (pos2(r.center().x, r.min.y + 56.0), 96.0),
            View::Medium => (pos2(r.center().x, r.min.y + 40.0), 64.0),
            View::Tiles => (pos2(r.min.x + 32.0, r.center().y), 48.0),
            View::Content => (pos2(r.min.x + 28.0, r.center().y), 40.0),
        };
        Rect::from_center_size(center, vec2(size, size))
    }

    fn file(&mut self, ui: &mut Ui, k: usize, r: Rect, icon: Rect) {
        let (name, kind, date, size) = FILES[k];
        let resp = ui.interact(r, Id::new(("file", k)), Sense::click());
        if resp.clicked() {
            self.selected = k;
        }
        if self.selected == k || resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(4), if self.selected == k { look::sel() } else { look::hover() });
        }
        let p = ui.painter();
        if icon.width() >= 96.0 && kind == Kind::Image {
            // A thumbnail.
            let t = Rect::from_center_size(icon.center(), vec2(icon.width(), icon.width() * 0.68));
            picture(&p.with_clip_rect(t.intersect(p.clip_rect())), t, k);
        } else {
            icons::for_kind(p, icon, kind);
        }
        let (text, muted) = (look::text(), look::muted());
        let small = FontId::proportional(12.0);
        let p = &p.with_clip_rect(r.shrink(1.0).intersect(p.clip_rect()));
        match self.view {
            View::Details => {
                // The columns start at the edge of the view, the row 4 points further in.
                let left = r.min.x - 4.0;
                p.text(pos2(left + COLUMNS[0].0 + 30.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), text);
                for ((x, _), cell) in COLUMNS[1..].iter().zip([date, type_name(kind), size]) {
                    p.text(pos2(left + x, r.center().y), Align2::LEFT_CENTER, cell, FontId::proportional(12.5), muted);
                }
            }
            View::List | View::Small => {
                p.text(pos2(r.min.x + 29.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), text);
            }
            View::ExtraLarge | View::Large | View::Medium => {
                let mut job = egui::text::LayoutJob::simple(name.into(), FontId::proportional(12.5), text, r.width() - 6.0);
                job.halign = Align::Center;
                job.wrap.max_rows = 2;
                job.wrap.break_anywhere = true;
                let g = p.layout_job(job);
                p.galley(pos2(r.center().x, r.min.y + icon.width() + 14.0), g, text);
            }
            View::Tiles | View::Content => {
                let x = icon.max.x + 12.0;
                let lines: &[&str] = if self.view == View::Tiles && !size.is_empty() { &[type_name(kind), size] } else { &[type_name(kind)] };
                let mut y = r.center().y - 8.5 * lines.len() as f32;
                p.text(pos2(x, y), Align2::LEFT_CENTER, name, FontId::proportional(13.5), text);
                for line in lines {
                    y += 17.0;
                    p.text(pos2(x, y), Align2::LEFT_CENTER, line, small.clone(), muted);
                }
                if self.view == View::Content {
                    let x = r.max.x - 190.0;
                    p.text(pos2(x, r.center().y - 8.5), Align2::LEFT_CENTER, format!("Änderungsdatum: {date}"), small.clone(), muted);
                    if !size.is_empty() {
                        p.text(pos2(x, r.center().y + 8.5), Align2::LEFT_CENTER, format!("Größe: {size}"), small, muted);
                    }
                    ui.painter().hline(r.x_range().shrink(4.0), r.max.y + 1.0, Stroke::new(1.0_f32, look::border()));
                }
            }
        }
    }
}

fn type_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "Dateiordner",
        Kind::Image => "JPEG-Bild",
        Kind::Audio => "MP3-Audio",
        Kind::Video => "QuickTime-Film",
        Kind::Archive => "ZIP-Archiv",
        Kind::Text => "Textdokument",
        Kind::Pdf => "PDF-Dokument",
        Kind::Doc => "Word-Dokument",
        _ => "Datei",
    }
}

/// As `layout_icon` in `src/app.rs`.
fn view_icon(p: &Painter, r: Rect, view: View) {
    let blue = Color32::from_rgb(70, 140, 210);
    let line = Stroke::new(1.0_f32, look::muted());
    match view {
        View::ExtraLarge | View::Large | View::Medium => {
            p.rect_stroke(r.shrink(1.0), CornerRadius::ZERO, line, StrokeKind::Inside);
            p.rect_filled(r.shrink(4.0), CornerRadius::ZERO, blue);
        }
        View::Small | View::Tiles => {
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                p.rect_filled(Rect::from_min_size(r.min + vec2(x, y) * r.size() / 2.0 + vec2(1.0, 1.0), r.size() / 2.0 - vec2(2.0, 2.0)), CornerRadius::ZERO, blue);
            }
        }
        _ => {
            for i in 0..4 {
                let y = r.min.y + 2.0 + i as f32 * (r.height() - 4.0) / 3.0;
                p.rect_filled(Rect::from_center_size(pos2(r.min.x + 3.0, y), vec2(3.0, 3.0)), CornerRadius::ZERO, blue);
                p.line_segment([pos2(r.min.x + 7.0, y), pos2(r.max.x, y)], line);
            }
        }
    }
}

// ------------------------------------------------------------------ what it shows

const FILES: [(&str, Kind, &str, &str); 37] = [
    ("Originale", Kind::Folder, "12.08.2026 18:04", ""),
    ("Bearbeitet", Kind::Folder, "14.08.2026 09:31", ""),
    ("Videos", Kind::Folder, "14.08.2026 11:02", ""),
    ("Abendlicht am See.jpg", Kind::Image, "11.08.2026 20:47", "4,21 MB"),
    ("Bergpanorama.jpg", Kind::Image, "10.08.2026 12:15", "8,02 MB"),
    ("Bootssteg.jpg", Kind::Image, "11.08.2026 08:03", "3,76 MB"),
    ("Dünen.jpg", Kind::Image, "13.08.2026 07:22", "3,98 MB"),
    ("Einkaufsliste.txt", Kind::Text, "09.08.2026 17:20", "1 KB"),
    ("Ferienwohnung.pdf", Kind::Pdf, "02.06.2026 10:11", "412 KB"),
    ("Fischmarkt.jpg", Kind::Image, "13.08.2026 09:12", "4,40 MB"),
    ("Frühstück.jpg", Kind::Image, "12.08.2026 08:40", "2,95 MB"),
    ("Gipfelkreuz.jpg", Kind::Image, "10.08.2026 14:52", "5,13 MB"),
    ("Hafenfest.mov", Kind::Video, "13.08.2026 21:30", "318 MB"),
    ("Hängebrücke.jpg", Kind::Image, "10.08.2026 15:33", "5,61 MB"),
    ("Karte.pdf", Kind::Pdf, "08.08.2026 19:05", "2,20 MB"),
    ("Kirchturm.jpg", Kind::Image, "12.08.2026 13:06", "3,12 MB"),
    ("Leuchtturm.jpg", Kind::Image, "11.08.2026 19:28", "4,75 MB"),
    ("Mitfahrer.txt", Kind::Text, "05.08.2026 11:52", "2 KB"),
    ("Möwen.mov", Kind::Video, "11.08.2026 09:14", "96,4 MB"),
    ("Musik für die Fahrt.zip", Kind::Archive, "07.08.2026 22:41", "184 MB"),
    ("Nebel am Morgen.jpg", Kind::Image, "14.08.2026 06:31", "2,84 MB"),
    ("Packliste.docx", Kind::Doc, "01.08.2026 13:37", "28 KB"),
    ("Picknick.jpg", Kind::Image, "12.08.2026 12:40", "4,09 MB"),
    ("Quittungen.zip", Kind::Archive, "21.08.2026 18:00", "12,6 MB"),
    ("Regenbogen.jpg", Kind::Image, "12.08.2026 16:22", "3,33 MB"),
    ("Reisebericht.docx", Kind::Doc, "20.08.2026 20:18", "61 KB"),
    ("Schafherde.jpg", Kind::Image, "10.08.2026 16:10", "5,27 MB"),
    ("Seerosen.jpg", Kind::Image, "11.08.2026 10:44", "3,51 MB"),
    ("Segelboot.jpg", Kind::Image, "11.08.2026 11:49", "4,87 MB"),
    ("Sonnenaufgang.jpg", Kind::Image, "13.08.2026 05:58", "4,02 MB"),
    ("Strandmusik.mp3", Kind::Audio, "07.08.2026 22:10", "7,9 MB"),
    ("Teich.jpg", Kind::Image, "14.08.2026 10:02", "4,66 MB"),
    ("Waldweg.jpg", Kind::Image, "14.08.2026 10:26", "6,44 MB"),
    ("Wasserfall.mov", Kind::Video, "14.08.2026 10:58", "142 MB"),
    ("Wolkenbruch.mov", Kind::Video, "12.08.2026 16:05", "77,3 MB"),
    ("Zeltplatz.jpg", Kind::Image, "09.08.2026 20:55", "3,70 MB"),
    ("Zugticket.pdf", Kind::Pdf, "30.07.2026 08:12", "96 KB"),
];

fn navigation(ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        type Icon = fn(&egui::Painter, Rect);
        let groups: [(&str, Icon, &[(&str, Icon)]); 4] = [
            (
                "Schnellzugriff",
                |p, r| icons::star_filled(p, r, icons::ACCENT),
                &[("Schreibtisch", icons::folder), ("Downloads", icons::folder), ("Dokumente", icons::folder), ("Bilder", icons::folder), ("Programme", icons::folder)],
            ),
            ("Dieser Rechner", icons::pc, &[("Macintosh HD (/)", icons::drive), ("Backup", icons::drive), ("video", icons::drive), ("Workbench.adf", icons::disk_image)]),
            ("Server", icons::server, &[("Webserver", icons::server), ("Testserver", icons::server)]),
            ("home", icons::folder, &[("Musik", icons::folder), ("Projekte", icons::folder), ("Rezepte", icons::folder)]),
        ];
        for (name, icon, inside) in groups {
            let r = look::row(ui, 20.0, 28.0, false, name, icon);
            icons::chevron(ui.painter(), pos2(r.min.x + 12.0, r.center().y), 8.0, icons::Dir::Down, look::muted());
            for (name, icon) in inside {
                look::row(ui, 36.0, 28.0, *name == "Bilder", name, icon);
            }
            ui.add_space(10.0);
        }
        look::row(ui, 20.0, 28.0, false, "Papierkorb", |p, r| icons::trash(p, r, look::muted()));
    });
}

/// An evening at a lake, painted; `hour` gives each picture its own sky.
fn picture(p: &Painter, r: Rect, hour: usize) {
    let sky = [((40, 52, 110), (255, 150, 84)), ((88, 160, 226), (214, 236, 250)), ((26, 30, 66), (150, 98, 160)), ((70, 130, 150), (250, 214, 160))][hour % 4];
    let at = |x: f32, y: f32| pos2(r.min.x + x * r.width(), r.min.y + y * r.height());
    let bands = |from: f32, to: f32, a: Color32, b: Color32| {
        let mut m = Mesh::default();
        for (y, c) in [(from, a), (to, b)] {
            m.colored_vertex(at(0.0, y), c);
            m.colored_vertex(at(1.0, y), c);
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(1, 2, 3);
        p.add(Shape::mesh(m));
    };
    let rgb = Color32::from_rgb;
    bands(0.0, 0.58, rgb(sky.0 .0, sky.0 .1, sky.0 .2), rgb(sky.1 .0, sky.1 .1, sky.1 .2));
    p.circle_filled(at(0.64, 0.50), r.width() * 0.07, rgb(255, 226, 150));
    let hills = |points: &[(f32, f32)], c: Color32| {
        for w in points.windows(2) {
            p.add(Shape::convex_polygon(vec![at(w[0].0, w[0].1), at(w[1].0, w[1].1), at(w[1].0, 0.6), at(w[0].0, 0.6)], c, Stroke::NONE));
        }
    };
    hills(&[(0.0, 0.40), (0.16, 0.26), (0.3, 0.42), (0.44, 0.31), (0.6, 0.48), (0.8, 0.36), (1.0, 0.5)], rgb(84, 62, 110));
    hills(&[(0.0, 0.52), (0.2, 0.45), (0.45, 0.55), (0.75, 0.50), (1.0, 0.56)], rgb(46, 40, 80));
    bands(0.58, 1.0, rgb(226, 128, 92), rgb(28, 34, 78));
    for i in 0..9 {
        let (y, w) = (0.62 + i as f32 * 0.04, 0.10 - i as f32 * 0.008);
        p.line_segment([at(0.64 - w, y), at(0.64 + w, y)], Stroke::new(2.0_f32, rgb(255, 214, 150).gamma_multiply(0.8 - i as f32 * 0.07)));
    }
    p.add(Shape::convex_polygon(vec![at(0.24, 0.74), at(0.40, 0.74), at(0.37, 0.80), at(0.27, 0.80)], rgb(20, 20, 40), Stroke::NONE));
    p.add(Shape::convex_polygon(vec![at(0.32, 0.48), at(0.32, 0.72), at(0.25, 0.72)], rgb(250, 236, 224), Stroke::NONE));
    p.add(Shape::convex_polygon(vec![at(0.33, 0.52), at(0.39, 0.72), at(0.33, 0.72)], rgb(232, 208, 200), Stroke::NONE));
}

fn preview(ui: &mut Ui) {
    ui.add_space(8.0);
    let width = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(width, width * 0.68), Sense::hover());
    picture(&ui.painter().with_clip_rect(r.intersect(ui.clip_rect())), r, 0);
    ui.add_space(10.0);
    ui.label(RichText::new("Abendlicht am See.jpg").size(15.0).color(look::text()));
    ui.label(RichText::new("JPEG-Bild · 4032 × 2688").size(12.5).color(look::muted()));
}

fn details(ui: &mut Ui) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
        icons::file(ui.painter(), r, Kind::Image);
        ui.vertical(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("Abendlicht am See.jpg").size(15.0).color(look::text()));
            ui.label(RichText::new("JPEG-Bild").size(12.5).color(look::muted()));
        });
    });
    ui.add_space(8.0);
    let rows = [
        ("Größe", "4,21 MB"),
        ("Abmessungen", "4032 × 2688"),
        ("Farbprofil", "Display P3"),
        ("Geändert", "11.08.2026 20:47"),
        ("Erstellt", "11.08.2026 20:47"),
        ("Aufgenommen", "11.08.2026 20:46"),
        ("Kamera", "EOS R6"),
        ("Objektiv", "RF 24–70 mm"),
        ("Blende", "f/8"),
        ("Belichtung", "1/125 s"),
        ("ISO", "200"),
        ("Brennweite", "35 mm"),
    ];
    for (i, (name, value)) in rows.into_iter().enumerate() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
        if i % 2 == 0 {
            ui.painter().rect_filled(r, CornerRadius::same(4), look::hover().gamma_multiply(0.5));
        }
        ui.painter().text(pos2(r.min.x + 6.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), look::muted());
        ui.painter().text(pos2(r.min.x + 110.0, r.center().y), Align2::LEFT_CENTER, value, FontId::proportional(13.0), look::text());
    }
}
