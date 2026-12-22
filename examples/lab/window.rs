//! The window the experiments play in: Challenger with made-up files, its three side panes and all
//! its views, laid out with the same sizes as in `src/app.rs`.

use crate::dialogs::{self, Popup};
use crate::fsops::Kind;
use crate::drag;
use crate::popup;
use crate::fold;
use crate::motion::{self, Pane, Side};
use crate::switch::{self, Items};
use crate::{desktops, icons, look, names, pointer, symbols, terminals, tree, view_icon};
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
    /// Ribbon: tab (Start, Freigeben, Ansicht), open or folded, how it moves.
    pub tab: usize,
    pub open: bool,
    pub folding: fold::Motion,
    /// Dragging files: what is dragged now, how it looks, how many files and which, the folder it
    /// would land in, folders (and all files) seen in this frame with their place and icon; the demo
    /// (seconds played) and whether the lab moves the drag.
    pub drag: drag::Drag,
    pub dragging: drag::Style,
    pub count: usize,
    pub carried: Vec<usize>,
    pub over: Option<usize>,
    pub targets: Vec<(usize, Rect, Rect)>,
    pub places: Vec<(usize, Rect, Rect)>,
    pub demo: Option<f32>,
    pub drag_by_lab: bool,
    /// Files with long names, how those end, how wide their column is, all ways side by side.
    pub long: bool,
    pub names: names::Style,
    pub name_width: f32,
    pub compare: bool,
    /// The symbols of the views in the ribbon; all looks side by side instead of the files.
    pub symbols: view_icon::Look,
    pub symbol_cards: bool,
    /// All looks of the folder "Desktop" side by side, this one chosen; the one clicked there.
    pub desktop_cards: Option<desktops::Look>,
    pub desktop_clicked: Option<desktops::Look>,
    /// The third pane on the right; whether the files are those of its folders.
    pub terminal: terminals::Side,
    pub in_terminal: bool,
    /// Windows inside the window: which are open (the last one on top), how they open, the one
    /// opened last; the buttons they open from (none: where the mouse was pressed), clicked ones.
    pub shown: Vec<Popup>,
    pub pops: popup::Pops,
    pub popping: popup::Motion,
    pub last_popup: Popup,
    /// How see-through the windows are (0 = not at all), only their background or all of them.
    pub glass: f32,
    pub glass_whole: bool,
    /// How far what lies behind is blurred then, in points.
    pub blur: f32,
    /// The navigation pane.
    pub tree: tree::Tree,
    /// The files are on a disk of this computer, whose pointer stands over them; where they are;
    /// whether the lab plays its change by itself.
    pub disk: Option<pointer::Kind>,
    pub pointer: pointer::Pointer,
    pub files: Rect,
    pub card_moving: bool,
    from: [Rect; 4],
    clicked: Vec<Popup>,
    dialogs: dialogs::State,
    /// The buttons of the four panes.
    buttons: [Rect; 4],
    selected: usize,
    /// What the narrow pane shows or showed last.
    pane_before: u64,
}

/// What moved in this frame.
pub struct Moving {
    pub panes: bool,
    pub views: bool,
    pub ribbon: bool,
    pub drag: bool,
    pub pops: bool,
    pub tree: bool,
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
            tab: 2,
            open: true,
            folding: fold::Motion { effect: fold::Effect::Cascade, secs: 0.45, held: None },
            drag: drag::Drag::default(),
            dragging: drag::DRAGGING,
            count: 3,
            carried: vec![],
            over: None,
            targets: vec![],
            places: vec![],
            demo: None,
            drag_by_lab: false,
            long: false,
            names: names::Style::new(names::End::Medium),
            name_width: 288.0,
            compare: true,
            symbols: view_icon::LAYOUT,
            symbol_cards: false,
            desktop_cards: None,
            desktop_clicked: None,
            terminal: terminals::Side::new(),
            in_terminal: false,
            shown: vec![],
            pops: popup::Pops::default(),
            popping: popup::POPPING,
            last_popup: Popup::Copy,
            glass: popup::SEE_THROUGH,
            glass_whole: false,
            blur: popup::BLUR,
            tree: tree::Tree::new(),
            disk: None,
            pointer: pointer::Pointer::new(pointer::POINTER),
            files: Rect::NOTHING,
            card_moving: false,
            from: [Rect::NOTHING; 4],
            clicked: vec![],
            dialogs: dialogs::State::default(),
            buttons: [Rect::NOTHING; 4],
            selected: 3,
            pane_before: 1,
        }
    }

    /// Navigation pane 0, preview 1, details 2, terminal 3.
    pub fn toggle(&mut self, which: u64) {
        match which {
            0 => self.nav = !self.nav,
            n if self.right == Some(n) => self.right = None,
            n => (self.right, self.last) = (Some(n), n),
        }
    }

    /// Opens it if it is not.
    pub fn toggle_to(&mut self, which: u64) {
        (self.right, self.last) = (Some(which), which);
    }

    pub fn all(&mut self, open: bool) {
        self.nav = open;
        self.right = open.then_some(self.last);
    }

    pub fn show(&mut self, ctx: &Context) -> Moving {
        look::apply(ctx);
        // Below the lab's strip.
        let area = ctx.available_rect();
        let bar = egui::Frame::new().fill(look::tab());
        let ribbon = egui::TopBottomPanel::top("ribbon").frame(bar).show_separator_line(false).show(ctx, |ui| self.ribbon(ui)).inner;
        let plain = egui::Frame::new().fill(look::bg());
        egui::TopBottomPanel::top("address").frame(plain.inner_margin(8)).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let width = ui.available_width();
                let (path, name) = match self.disk {
                    Some(pointer::Kind::Amiga) => ("Dieser Rechner  ›  Workbench.adf", "Workbench.adf"),
                    Some(pointer::Kind::C64) => ("Dieser Rechner  ›  Spiele.d64", "Spiele.d64"),
                    None => ("Dieser Rechner  ›  Bilder  ›  Sommer 2026", "Sommer 2026"),
                };
                let (mut path, mut name) = (path.to_string(), name.to_string());
                if self.in_terminal {
                    name = self.terminal.name();
                    path = format!("Dieser Rechner  ›  Bilder  ›  {name}");
                }
                look::field(ui, width * 0.72, &path, if self.disk.is_some() { icons::disk_image } else { icons::folder });
                look::field(ui, ui.available_width(), &format!("\"{name}\" durchsuchen"), |p, r| icons::search(p, r, look::muted()));
            })
        });
        egui::TopBottomPanel::bottom("status").exact_height(28.0).frame(plain.inner_margin(Margin::symmetric(10, 6))).show_separator_line(false).show(ctx, |ui| {
            self.selected = self.selected.min(self.list().len() - 1);
            ui.label(RichText::new(format!("{} Elemente    1 Element ausgewählt  {}", self.list().len(), self.list()[self.selected].3)).size(12.0).color(look::text()));
        });

        (self.targets, self.places) = (vec![], vec![]);
        // All variants need the whole width.
        let compare = self.long && self.compare || self.symbol_cards;
        let nav = Pane {
            id: Id::new("nav"),
            side: Side::Left,
            width: 250.0,
            range: Rangef::new(150.0, 420.0),
            frame: plain.inner_margin(Margin { left: 4, right: 2, top: 0, bottom: 0 }),
            content: 0,
            button: Some(self.buttons[0]),
        };
        let mut panes = nav.show(ctx, self.nav && !compare, self.panes, |ui| self.tree.show(ui)).moving;
        // The terminal is wider and has a pane of its own, so both keep their width.
        let wide = Pane {
            id: Id::new("terminal pane"),
            side: Side::Right,
            width: 470.0,
            range: Rangef::new(260.0, 900.0),
            frame: plain.inner_margin(Margin { left: 8, right: 8, top: 4, bottom: 4 }),
            content: 3,
            button: Some(self.buttons[3]),
        };
        panes |= wide.show(ctx, self.right == Some(3) && !compare, self.panes, |ui| self.terminal.show(ui)).moving;
        let kind = if self.last == 3 { self.pane_before } else { self.last };
        self.pane_before = kind;
        let right = Pane {
            id: Id::new("right"),
            side: Side::Right,
            width: 290.0,
            range: Rangef::new(200.0, 500.0),
            frame: plain.inner_margin(Margin::symmetric(14, 6)),
            content: kind,
            button: Some(self.buttons[kind as usize]),
        };
        panes |= right.show(ctx, self.right.is_some_and(|r| r != 3) && !compare, self.panes, |ui| if kind == 1 { preview(ui) } else { details(ui) }).moving;
        let views = egui::CentralPanel::default().frame(plain.inner_margin(Margin { left: 4, right: 0, top: 2, bottom: 0 })).show(ctx, |ui| {
            if self.symbol_cards {
                symbols::cards(ui, &mut self.symbols, self.view);
                return false;
            }
            if let Some(chosen) = self.desktop_cards {
                self.desktop_clicked = desktops::cards(ui, chosen);
                return false;
            }
            if compare {
                self.variants(ui);
                return false;
            }
            let (view, motion) = (self.view, self.views);
            switch::show(ui, Id::new("files"), self.long as u64 + self.disk.map_or(0, |d| 2 + d as u64), view as u64, motion, |ui, items| self.files(ui, items))
        });
        self.files = views.response.rect;
        let pops = self.popups(ctx, area);
        let drag = self.drag_frame(ctx);
        Moving { panes, views: views.inner, ribbon, drag, pops, tree: self.tree.unfolding.moving() }
    }

    /// Opens it on top, out of its button (if that is in sight).
    pub fn open_popup(&mut self, ctx: &Context, p: Popup) {
        if self.from[p as usize].is_positive() {
            self.pops.from(ctx, self.from[p as usize]);
        }
        self.shown.retain(|q| *q != p);
        self.shown.push(p);
        self.last_popup = p;
    }

    pub fn toggle_popup(&mut self, ctx: &Context, p: Popup) {
        if self.shown.contains(&p) {
            self.shown.retain(|q| *q != p);
            self.last_popup = p;
        } else {
            self.open_popup(ctx, p);
        }
    }

    /// The open windows; true while one opens or closes.
    fn popups(&mut self, ctx: &Context, area: Rect) -> bool {
        for p in std::mem::take(&mut self.clicked) {
            self.toggle_popup(ctx, p);
        }
        // "Ohne" is Challenger as it is: egui fades its windows in by itself.
        let fades = self.popping.effect == popup::Effect::Cut;
        let (glass, whole) = (self.glass.clamp(0.0, 0.9), self.glass_whole);
        self.pops.see_through = if whole { glass } else { 0.0 };
        // Not over the lab's strip.
        self.pops.room = Some(area);
        self.pops.blur = if glass > 0.0 { self.blur } else { 0.0 };
        if !whole && glass > 0.0 {
            let frame = popup::frame(ctx, glass);
            ctx.style_mut(|s| (s.visuals.window_fill, s.visuals.window_shadow) = (frame.fill, frame.shadow));
        }
        let mut closed = vec![];
        for p in self.shown.clone() {
            if let Some(s) = dialogs::show(ctx, p, area, fades, &mut self.dialogs) {
                popup::close_button(ctx, s.layer, s.rect, crate::look::text(), false);
                popup::note(ctx, s.layer, s.rect, s.shade);
                if s.closed {
                    closed.push(p);
                }
            }
        }
        self.shown.retain(|p| !closed.contains(p));
        self.pops.frame(ctx, self.popping)
    }

    /// One frame of the drag: the folder under the pointer (not one that is dragged) pulls; let go
    /// over it they land there, else (or with Escape) they fly back.
    pub fn drag_step(&mut self, dt: f32, pointer: Option<egui::Pos2>, down: bool, cancel: bool, style: drag::Style) {
        if !self.drag.dragging() {
            self.drag.step(dt, pointer, None, style);
            return;
        }
        let over = pointer.and_then(|p| self.targets.iter().filter(|t| !self.carried.contains(&t.0)).find(|t| t.1.contains(p)).copied());
        self.over = over.map(|t| t.0);
        self.drag.step(dt, pointer, over.map(|t| t.2), style);
        if cancel || !down {
            let to = match over {
                Some(t) if !cancel => drag::Land::Into(t.2),
                _ => drag::Land::Back,
            };
            self.drag.land(to, style);
            self.over = None;
        }
    }

    /// Moves what is dragged with the mouse (unless the lab plays it) and draws it.
    fn drag_frame(&mut self, ctx: &Context) -> bool {
        if !self.drag_by_lab {
            let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0);
            let (pointer, down, cancel) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.key_pressed(egui::Key::Escape)));
            self.drag_step(dt, pointer, down, cancel, self.dragging);
        }
        let list = self.list();
        let files = self.carried.iter().take(5).map(|&k| {
            let (name, kind, ..) = list[k % list.len()];
            let keep = name.rfind('.').filter(|i| *i > 0 && kind != Kind::Folder).map_or(0, |i| name.len() - i);
            (name.to_string(), keep, kind)
        });
        let card = drag::Card { files: files.collect(), count: self.carried.len() };
        self.drag.draw(ctx, &card, drag::Colors { card: look::bar(), text: look::text(), border: look::sel_border() }, self.dragging);
        let moving = self.drag.moving();
        if moving {
            ctx.request_repaint();
        }
        moving
    }

    /// A click on a tab: shows it, folds the ribbon if it is the open one.
    pub fn pick_tab(&mut self, tab: usize) {
        self.open = self.tab != tab || !self.open;
        self.tab = tab;
    }

    /// Tabs and body; true while it moves.
    fn ribbon(&mut self, ui: &mut Ui) -> bool {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let blue = Color32::from_rgb(25, 121, 202);
        let file = Rect::from_min_size(header.min, vec2(66.0, 30.0));
        ui.painter().rect_filled(file, CornerRadius::ZERO, blue);
        ui.painter().text(file.center(), Align2::CENTER_CENTER, "Datei", FontId::proportional(13.5), Color32::WHITE);
        let marked = self.open || fold::seen(ui.ctx(), Id::new("ribbon body"));
        let mut x = file.max.x;
        let mut button = file;
        for (i, name) in ["Start", "Freigeben", "Ansicht"].into_iter().enumerate() {
            let g = ui.painter().layout_no_wrap(name.into(), FontId::proportional(13.5), look::text());
            let r = Rect::from_min_size(pos2(x, header.min.y), vec2(g.size().x + 34.0, 30.0));
            let resp = ui.interact(r, Id::new(("tab", i)), Sense::click());
            let p = ui.painter();
            if marked && self.tab == i {
                p.rect_filled(r, CornerRadius::ZERO, look::bar());
                p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(1.0_f32, look::border()));
                p.line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0_f32, look::border()));
                p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0_f32, look::border()));
            } else if resp.hovered() {
                p.rect_filled(r.shrink(1.0), CornerRadius::ZERO, look::hover());
            }
            p.galley(r.center() - g.size() / 2.0, g, look::text());
            if resp.clicked() {
                self.pick_tab(i);
            }
            if self.tab == i {
                button = r;
            }
            x = r.max.x;
        }
        let help = pos2(header.max.x - 18.0, header.center().y);
        let help_button = Rect::from_center_size(help, vec2(20.0, 20.0));
        self.from = [Rect::NOTHING, help_button, Rect::NOTHING, Rect::NOTHING];
        if ui.interact(help_button, Id::new("help"), Sense::click()).clicked() {
            self.clicked.push(Popup::Keys);
        }
        ui.painter().circle_filled(help, 9.0, blue);
        ui.painter().text(help, Align2::CENTER_CENTER, "?", FontId::proportional(13.0), Color32::WHITE);
        let arrow = Rect::from_center_size(pos2(header.max.x - 46.0, header.center().y), vec2(24.0, 24.0));
        let resp = ui.interact(arrow, Id::new("fold arrow"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(arrow, CornerRadius::same(2), look::hover());
        }
        icons::chevron(ui.painter(), arrow.center(), 10.0, if self.open { icons::Dir::Up } else { icons::Dir::Down }, look::text());
        if resp.clicked() {
            self.open = !self.open;
        }

        let body = fold::Body { open: self.open, height: 118.0, fill: look::bar(), tab: self.tab, button };
        fold::show(ui, Id::new("ribbon body"), body, self.folding, |ui| {
            let full = ui.max_rect();
            ui.painter().line_segment([full.left_top(), full.right_top()], Stroke::new(1.0_f32, look::border()));
            let inside = full.shrink2(vec2(6.0, 4.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inside).layout(egui::Layout::left_to_right(Align::Min)), |ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                match self.tab {
                    0 => self.start_tab(ui),
                    1 => share_tab(ui),
                    _ => self.view_tab(ui),
                }
            });
        })
    }

    fn view_tab(&mut self, ui: &mut Ui) {
        let mut click = None;
        look::group(ui, "Bereiche", |ui| {
            let r = look::ribbon_button(ui, "Navigations-\nbereich", self.nav, true, |p, r| icons::panes(p, r, 0, look::muted()));
            self.buttons[0] = r.rect;
            if r.clicked() {
                click = Some(0);
            }
            ui.vertical(|ui| {
                for (n, name) in [(1, "Vorschaufenster"), (2, "Detailbereich"), (3, "Terminal")] {
                    let r = look::ribbon_button(ui, name, self.right == Some(n), false, |p, r| if n == 3 { icons::terminal(p, r, look::muted()) } else { icons::panes(p, r, 1, look::muted()) });
                    self.buttons[n as usize] = r.rect;
                    if r.clicked() {
                        click = Some(n);
                    }
                }
            });
        });
        look::group(ui, "Layout", |ui| {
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
                symbols::view(ui.painter(), pos2(r.min.x + 13.0, r.center().y), view, self.symbols);
                ui.painter().text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, view.name(), FontId::proportional(13.0), look::text());
                if resp.clicked() {
                    self.view = view;
                }
            }
        });
        look::group(ui, "Aktuelle Ansicht", |ui| {
            look::ribbon_button(ui, "Sortieren\nnach", false, true, |p, r| icons::sort(p, r, look::text()));
        });
        look::group(ui, "Ein-/ausblenden", |ui| {
            ui.vertical(|ui| {
                for (name, on) in [("Elementkontrollkästchen", false), ("Dateinamenerweiterungen", true), ("Ausgeblendete Elemente", false)] {
                    look::ribbon_button(ui, name, false, false, |p, r| icons::checkbox(p, r, on, look::text()));
                }
            });
        });
        look::group(ui, "", |ui| {
            look::ribbon_button(ui, "Optionen", false, true, |p, r| icons::props(p, r, look::muted()));
        });
        if let Some(n) = click {
            self.toggle(n);
        }
    }
}

/// These two do nothing but look right.
impl Window {
/// "Kopieren" and "Löschen" open the copy window and the question.
fn start_tab(&mut self, ui: &mut Ui) {
    let red = Color32::from_rgb(220, 60, 50);
    look::group(ui, "Zwischenablage", |ui| {
        look::ribbon_button(ui, "An Schnell-\nzugriff anheften", false, true, |p, r| icons::pin(p, r, Color32::from_rgb(40, 130, 220)));
        let copy = look::ribbon_button(ui, "Kopieren", false, true, |p, r| icons::copy(p, r, look::text()));
        self.from[Popup::Copy as usize] = copy.rect;
        if copy.clicked() {
            self.clicked.push(Popup::Copy);
        }
        look::ribbon_button(ui, "Einfügen", false, true, |p, r| icons::paste(p, r, Color32::from_rgb(200, 160, 90)));
        ui.vertical(|ui| {
            look::ribbon_button(ui, "Ausschneiden", false, false, |p, r| icons::cut(p, r, look::text()));
            look::ribbon_button(ui, "Pfad kopieren", false, false, |p, r| icons::rename(p, r, look::text()));
        });
    });
    look::group(ui, "Organisieren", |ui| {
        look::ribbon_button(ui, "Verschieben\nnach", false, true, icons::folder);
        look::ribbon_button(ui, "Kopieren\nnach", false, true, icons::folder);
        let delete = look::ribbon_button(ui, "Löschen", false, true, |p, r| icons::trash(p, r, red));
        self.from[Popup::Ask as usize] = delete.rect;
        if delete.clicked() {
            self.clicked.push(Popup::Ask);
        }
        look::ribbon_button(ui, "Umbenennen", false, true, |p, r| icons::rename(p, r, look::text()));
    });
    look::group(ui, "Neu", |ui| {
        look::ribbon_button(ui, "Neuer\nOrdner", false, true, icons::folder);
    });
    look::group(ui, "Öffnen", |ui| {
        look::ribbon_button(ui, "Eigen-\nschaften", false, true, |p, r| icons::props(p, r, look::muted()));
        ui.vertical(|ui| {
            look::ribbon_button(ui, "Öffnen", false, false, |p, r| icons::file(p, r, Kind::Other));
            look::ribbon_button(ui, "Im Terminal öffnen", false, false, icons::pc);
        });
    });
    look::group(ui, "Auswählen", |ui| {
        ui.vertical(|ui| {
            look::ribbon_button(ui, "Alles auswählen", false, false, |p, r| icons::view(p, r, look::text()));
            look::ribbon_button(ui, "Nichts auswählen", false, false, |p, r| icons::view(p, r, look::muted()));
            look::ribbon_button(ui, "Auswahl umkehren", false, false, |p, r| icons::sort(p, r, look::text()));
        });
    });
}
}

fn share_tab(ui: &mut Ui) {
    look::group(ui, "Senden", |ui| {
        look::ribbon_button(ui, "E-Mail", false, true, icons::mail);
        look::ribbon_button(ui, "AirDrop", false, true, icons::airdrop);
        look::ribbon_button(ui, "Komprimieren", false, true, icons::zip);
        look::ribbon_button(ui, "Pfad\nkopieren", false, true, |p, r| icons::copy(p, r, look::text()));
        look::ribbon_button(ui, "Mit App\nöffnen", false, true, |p, r| icons::file(p, r, Kind::Program));
    });
}

// ------------------------------------------------------------------ the views

const ROW: f32 = 26.0;
/// Columns of the details view: left edge, title.
const COLUMNS: [(f32, &str); 4] = [(14.0, "Name"), (310.0, "Änderungsdatum"), (450.0, "Typ"), (590.0, "Größe")];

type File = (&'static str, Kind, &'static str, &'static str);

impl Window {
    fn list(&self) -> &'static [File] {
        match self.disk {
            Some(pointer::Kind::Amiga) => &AMIGA,
            Some(pointer::Kind::C64) => &C64,
            None if self.long || self.in_terminal && self.terminal.open == 1 => &LONG,
            None => &FILES,
        }
    }

    /// Where a column of the details view starts.
    fn column(&self, i: usize) -> f32 {
        COLUMNS[i].0 + if i > 0 && self.long { self.name_width - 288.0 } else { 0.0 }
    }

    /// The same files once for each way a long name can end; a click chooses it.
    fn variants(&mut self, ui: &mut Ui) {
        for (end, card) in names::cards(ui.max_rect()) {
            let style = if end == self.names.end { self.names } else { names::Style::new(end) };
            let on = end == self.names.end;
            let resp = ui.interact(card, Id::new(("card", end as usize)), Sense::click());
            if resp.clicked() {
                self.names = names::Style::new(end);
            }
            let p = ui.painter().with_clip_rect(card.expand(2.0));
            let color = if on { look::sel_border() } else if resp.hovered() { look::muted() } else { look::border() };
            p.rect_stroke(card, CornerRadius::same(5), Stroke::new(if on { 2.0_f32 } else { 1.0 }, color), StrokeKind::Inside);
            let inner = card.shrink(6.0);
            p.text(inner.min + vec2(4.0, 10.0), Align2::LEFT_CENTER, end.name(), FontId::proportional(13.5), look::text());
            // The column ends at the line, like in the details view.
            let line = (inner.min.x + self.name_width).min(inner.max.x - 46.0);
            p.text(pos2(line + 7.0, inner.min.y + 10.0), Align2::LEFT_CENTER, "Status", FontId::proportional(12.5), look::muted());
            p.vline(line, Rangef::new(inner.min.y + 3.0, inner.min.y + 18.0), Stroke::new(1.0_f32, look::border()));
            let rows = ((inner.height() - 22.0) / ROW).floor() as usize;
            for (k, (name, kind, ..)) in LONG.iter().enumerate().take(rows) {
                let r = Rect::from_min_size(pos2(inner.min.x, inner.min.y + 22.0 + k as f32 * ROW), vec2(inner.width(), ROW));
                if k == 2 {
                    p.rect_filled(r.shrink2(vec2(0.0, 1.0)), CornerRadius::same(4), look::sel());
                } else if k % 2 == 1 {
                    p.rect_filled(r, CornerRadius::ZERO, look::stripe());
                }
                icons::for_kind(&p, Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(17.0, 17.0)), *kind);
                let left = pos2(r.min.x + 28.0, r.center().y);
                names::draw(&p, left, line - 2.0 - left.x, name, FontId::proportional(13.0), look::text(), style);
            }
        }
    }

    fn files(&mut self, ui: &mut Ui, items: &mut Items) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let full = ui.available_rect_before_wrap();
        let w = full.width();
        // Files per row, one after the other.
        let flow = |cell: f32| ((w - 16.0) / cell).floor().max(1.0) as usize;
        match self.view {
            View::Details => {
                let (head, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
                for (i, (_, name)) in COLUMNS.into_iter().enumerate() {
                    let x = self.column(i);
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
        let size = (0..self.list().len()).fold(egui::Vec2::ZERO, |s, k| s.max(place(self, k).max.to_vec2())) + vec2(0.0, below);
        let room = ui.available_size();
        egui::ScrollArea::new([sideways, !sideways]).id_salt(self.view as u64).auto_shrink(false).show(ui, |ui| {
            let size = if sideways { vec2(size.x.max(room.x), room.y - 4.0) } else { vec2(room.x, size.y.max(room.y - 4.0)) };
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let seen = ui.clip_rect();
            for k in 0..self.list().len() {
                let r = place(self, k).translate(area.min.to_vec2());
                let icon = self.icon_place(r);
                if seen.intersects(r) {
                    items.start(ui);
                    self.file(ui, k, r, icon);
                    items.done(ui, k as u64, self.list()[k].0, r, icon);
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
        let (name, kind, date, size) = self.list()[k];
        let resp = ui.interact(r, Id::new(("file", k)), Sense::click_and_drag());
        if resp.clicked() {
            self.selected = k;
        }
        self.places.push((k, r, icon));
        if kind == Kind::Folder {
            self.targets.push((k, r, icon));
        }
        if resp.drag_started() && !self.drag.dragging() && self.demo.is_none() {
            self.carried = (0..self.count).map(|i| (k + i) % self.list().len()).collect();
            let at = ui.ctx().pointer_interact_pos().unwrap_or(icon.center());
            self.drag.start(self.count, Some(icon.center()), at);
            self.selected = k;
        }
        if self.drag.dragging() && self.over == Some(k) {
            // The folder it would land in.
            ui.painter().rect_filled(r, CornerRadius::same(4), look::sel());
            ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.5_f32, look::sel_border()), StrokeKind::Inside);
        } else if self.selected == k || resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(4), if self.selected == k { look::sel() } else { look::hover() });
        } else if self.long && self.view == View::Details && k % 2 == 1 {
            ui.painter().rect_filled(r.expand2(vec2(4.0, 1.0)), CornerRadius::ZERO, look::stripe());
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
                let x = COLUMNS[0].0 + 30.0;
                // Up to the line before the next column.
                names::draw(p, pos2(left + x, r.center().y), self.column(1) - 10.0 - x, name, FontId::proportional(13.0), text, self.names);
                for (i, cell) in [date, type_name(kind), size].into_iter().enumerate() {
                    p.text(pos2(left + self.column(i + 1), r.center().y), Align2::LEFT_CENTER, cell, FontId::proportional(12.5), muted);
                }
            }
            View::List | View::Small => {
                names::draw(p, pos2(r.min.x + 29.0, r.center().y), r.width() - 31.0, name, FontId::proportional(13.0), text, self.names);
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
                let end = if self.view == View::Content { r.max.x - 200.0 } else { r.max.x - 4.0 };
                names::draw(p, pos2(x, y), end - x, name, FontId::proportional(13.5), text, self.names);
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
        if self.drag.away() && self.carried.contains(&k) {
            // Away while it is dragged.
            ui.painter().rect_filled(r, CornerRadius::same(4), look::bg().gamma_multiply(0.6));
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

// ------------------------------------------------------------------ what it shows

pub const LONG: [File; 16] = [
    ("Sommerurlaub.2026.Tag.03.Wanderung.zum.Gipfelkreuz.bei.Sonnenaufgang.4K.HDR.mov", Kind::Video, "12.08.2026 18:04", "4,18 GB"),
    ("Hafenfest.2026.Feuerwerk.komplett.ungeschnitten.1080p.Originalton.mov", Kind::Video, "13.08.2026 23:30", "2,96 GB"),
    ("Segelkurs.2026.Wenden.und.Halsen.bei.starkem.Wind.German.1080p.mkv", Kind::Video, "11.08.2026 11:49", "1,72 GB"),
    ("Kurz.mov", Kind::Video, "11.08.2026 09:14", "96,4 MB"),
    ("Die lange Nacht der Museen – Führung durch das alte Planetarium (Teil 2 von 4).mp4", Kind::Video, "20.08.2026 20:18", "3,40 GB"),
    ("Reisebericht Nordsee und Ostsee mit allen Etappen, Kosten und Adressen.docx", Kind::Doc, "20.08.2026 20:18", "61 KB"),
    ("Mietvertrag Ferienwohnung Strandweg 12 unterschrieben.pdf", Kind::Pdf, "02.06.2026 10:11", "412 KB"),
    ("Panorama vom Leuchtturm nach Süden, zusammengesetzt aus 14 Aufnahmen.jpg", Kind::Image, "11.08.2026 19:28", "38,2 MB"),
    ("Musik für die Fahrt an die Küste und wieder zurück, Sommer 2026.zip", Kind::Archive, "07.08.2026 22:41", "184 MB"),
    ("Packliste.docx", Kind::Doc, "01.08.2026 13:37", "28 KB"),
    ("Aufnahme Möwen am Hafen in der Morgendämmerung ohne Windgeräusche.mp3", Kind::Audio, "07.08.2026 05:10", "17,9 MB"),
    ("Wasserfall.in.Zeitlupe.240fps.stabilisiert.und.farbkorrigiert.2160p.mov", Kind::Video, "14.08.2026 10:58", "5,42 GB"),
    ("Zugtickets Hinfahrt und Rückfahrt mit Sitzplatzreservierung.pdf", Kind::Pdf, "30.07.2026 08:12", "96 KB"),
    ("Einkaufsliste für den Grillabend am letzten Tag mit allen Nachbarn.txt", Kind::Text, "09.08.2026 17:20", "1 KB"),
    ("Drohnenflug.ueber.die.Duenen.bei.Ebbe.Rohmaterial.D-Log.2160p60.mov", Kind::Video, "13.08.2026 07:22", "8,03 GB"),
    ("Zeltplatz.jpg", Kind::Image, "09.08.2026 20:55", "3,70 MB"),
];

const AMIGA: [File; 12] = [
    ("C", Kind::Folder, "05.04.1988 10:12", ""),
    ("Devs", Kind::Folder, "05.04.1988 10:12", ""),
    ("Fonts", Kind::Folder, "05.04.1988 10:13", ""),
    ("Libs", Kind::Folder, "05.04.1988 10:13", ""),
    ("Prefs", Kind::Folder, "05.04.1988 10:14", ""),
    ("S", Kind::Folder, "05.04.1988 10:14", ""),
    ("System", Kind::Folder, "05.04.1988 10:15", ""),
    ("Utilities", Kind::Folder, "05.04.1988 10:15", ""),
    ("Brief.txt", Kind::Text, "12.11.1989 21:40", "2 KB"),
    ("Disk.info", Kind::Other, "05.04.1988 10:16", "1 KB"),
    ("Sinusscroller", Kind::Other, "23.12.1989 02:17", "14 KB"),
    ("Titelbild.iff", Kind::Image, "17.12.1989 19:03", "31 KB"),
];

const C64: [File; 8] = [
    ("LADER.prg", Kind::Other, "", "2 KB"),
    ("MENUE.prg", Kind::Other, "", "4 KB"),
    ("RASTERBALKEN.prg", Kind::Other, "", "6 KB"),
    ("SPRITES.prg", Kind::Other, "", "3 KB"),
    ("LABYRINTH.prg", Kind::Other, "", "38 KB"),
    ("HIGHSCORES.seq", Kind::Other, "", "1 KB"),
    ("ADRESSEN.rel", Kind::Other, "", "12 KB"),
    ("MUSIK 1.prg", Kind::Other, "", "5 KB"),
];

pub const FILES: [File; 37] = [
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
