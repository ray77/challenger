//! The hex editor for files on disks of a C64 and an Amiga (context menu "Im HEX-Editor öffnen"):
//! offsets, bytes in hex on the left, the same bytes as text on the right. Bytes are overwritten,
//! a file never gets longer or shorter: so saving (`Backend::patch`) changes nothing on the disk
//! but these bytes. A disk that is only read asks "Schreiben erlauben" first, then it is saved
//! (`hex_poll`). Each file has a window of its own inside the Challenger window.

use super::*;
use crate::remote::{
    self,
    backend::Error,
    c64,
    conn::{self, Source, State},
    image::Origin,
};
use std::sync::mpsc;

/// Larger files are not opened (disks of these computers have none): the places of the lines are
/// exact only up to there.
const LIMIT: u64 = 8 << 20;
const ROW: usize = 16;
const LINE: f32 = 18.0;
/// Columns in characters: the offset, the bytes (a gap in the middle), the text.
const HEX_AT: f32 = 9.0;
const TEXT_AT: f32 = HEX_AT + ROW as f32 * 3.0 + 2.5;
const WIDTH: f32 = TEXT_AT + ROW as f32 + 2.5;

/// What the bytes are as text.
#[derive(Clone, Copy, PartialEq)]
enum Charset {
    Petscii,
    Ascii,
    /// Amiga: Latin-1.
    Latin1,
}

impl Charset {
    fn show(self, b: u8) -> Option<char> {
        match self {
            Charset::Petscii => c64::char_of(b),
            Charset::Ascii => (0x20..0x7F).contains(&b).then_some(b as char),
            Charset::Latin1 => ((0x20..0x7F).contains(&b) || (b > 0xA0 && b != 0xAD)).then_some(b as char),
        }
    }

    fn byte(self, c: char) -> Option<u8> {
        match self {
            Charset::Petscii => c64::byte_of(c),
            _ => u8::try_from(c as u32).ok().filter(|b| self.show(*b).is_some() || *b == b' '),
        }
    }
}

/// The bytes and what was done to them.
#[derive(Default)]
struct Bytes {
    now: Vec<u8>,
    /// As on the disk.
    saved: Vec<u8>,
    /// How many differ.
    changed: usize,
    /// Place, before, after.
    done: Vec<(usize, u8, u8)>,
    undone: Vec<(usize, u8, u8)>,
}

impl Bytes {
    fn new(bytes: Vec<u8>) -> Bytes {
        Bytes { saved: bytes.clone(), now: bytes, ..Default::default() }
    }

    fn put(&mut self, at: usize, b: u8) {
        self.changed -= (self.now[at] != self.saved[at]) as usize;
        self.now[at] = b;
        self.changed += (self.now[at] != self.saved[at]) as usize;
    }

    fn set(&mut self, at: usize, b: u8) {
        let before = self.now[at];
        if before != b {
            self.put(at, b);
            self.done.push((at, before, b));
            self.undone.clear();
        }
    }

    /// Takes the last change back; where it was.
    fn undo(&mut self) -> Option<usize> {
        let step = self.done.pop()?;
        self.put(step.0, step.1);
        self.undone.push(step);
        Some(step.0)
    }

    fn redo(&mut self) -> Option<usize> {
        let step = self.undone.pop()?;
        self.put(step.0, step.2);
        self.done.push(step);
        Some(step.0)
    }

    /// `written` is on the disk now (it may have been changed again since).
    fn written(&mut self, written: Vec<u8>) {
        self.saved = written;
        self.changed = self.now.iter().zip(&self.saved).filter(|(a, b)| a != b).count();
    }
}

type Loaded = Result<(Vec<u8>, Option<String>), Error>;

enum Content {
    Loading(mpsc::Receiver<Loaded>),
    Failed(String),
    Ready,
}

pub(super) struct HexEditor {
    n: u64,
    /// The image and its volume: the connection gets a new number when it is opened to write.
    origin: Origin,
    partition: Option<usize>,
    path: String,
    c64: bool,
    content: Content,
    bytes: Bytes,
    /// Why nothing can be changed.
    fixed: Option<String>,
    charset: Charset,
    at: usize,
    /// The second digit of the byte comes next.
    low: bool,
    /// The keyboard goes to the text column.
    in_text: bool,
    focus: bool,
    raise: bool,
    follow: bool,
    /// Lines in sight (page up and down).
    page: usize,
    saving: Option<(Vec<u8>, mpsc::Receiver<Result<(), Error>>)>,
    /// Save as soon as the image is open to write.
    save_when_open: bool,
    /// Close when it is saved.
    then_close: bool,
    /// "Änderungen speichern?"
    asks: bool,
    closed: bool,
}

impl HexEditor {
    fn name(&self) -> &str {
        remote::file_name(&self.path)
    }

    fn id(&self) -> egui::Id {
        egui::Id::new(("hex editor", self.n))
    }

    fn grid(&self) -> egui::Id {
        self.id().with("grid")
    }

    fn unsaved(&self) -> bool {
        self.bytes.changed > 0
    }

    fn close(&mut self) {
        if self.unsaved() || self.saving.is_some() {
            self.asks = true;
        } else {
            self.closed = true;
        }
    }

    fn go(&mut self, to: usize) {
        self.at = to.min(self.bytes.now.len().saturating_sub(1));
        self.low = false;
        self.follow = true;
    }

    fn typed(&mut self, text: &str) {
        if self.fixed.is_some() {
            return;
        }
        for c in text.chars() {
            let Some(&old) = self.bytes.now.get(self.at) else { return };
            if self.in_text {
                let Some(b) = self.charset.byte(c) else { continue };
                self.bytes.set(self.at, b);
                self.go(self.at + 1);
            } else if let Some(digit) = c.to_digit(16) {
                let digit = digit as u8;
                self.follow = true;
                if self.low {
                    self.bytes.set(self.at, old & 0xF0 | digit);
                    self.go(self.at + 1);
                } else {
                    self.bytes.set(self.at, digit << 4 | old & 0x0F);
                    self.low = true;
                }
            }
        }
    }

    /// Keys while the bytes have the keyboard; true = save.
    fn keys(&mut self, ui: &Ui) -> bool {
        let last = self.bytes.now.len().saturating_sub(1);
        let mut save = false;
        for e in ui.input(|i| i.events.clone()) {
            match e {
                egui::Event::Text(t) => self.typed(&t),
                egui::Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let row = self.at / ROW * ROW;
                    match key {
                        Key::Z if m.command => {
                            if let Some(at) = if m.shift { self.bytes.redo() } else { self.bytes.undo() } {
                                self.go(at);
                            }
                        }
                        Key::S if m.command => save = true,
                        Key::W if m.command => self.close(),
                        Key::Escape => self.close(),
                        Key::Tab => (self.in_text, self.low) = (!self.in_text, false),
                        Key::ArrowUp if m.command => self.go(0),
                        Key::ArrowDown if m.command => self.go(last),
                        Key::ArrowLeft if m.command => self.go(row),
                        Key::ArrowRight if m.command => self.go(row + ROW - 1),
                        // Back to the first digit of the byte.
                        Key::ArrowLeft | Key::Backspace if self.low => self.go(self.at),
                        Key::ArrowLeft | Key::Backspace => self.go(self.at.saturating_sub(1)),
                        Key::ArrowRight => self.go(self.at + 1),
                        Key::ArrowUp if self.at >= ROW => self.go(self.at - ROW),
                        Key::ArrowDown if self.at + ROW <= last => self.go(self.at + ROW),
                        Key::PageUp => self.go(self.at.saturating_sub(self.page * ROW)),
                        Key::PageDown => self.go(self.at + self.page * ROW),
                        Key::Home => self.go(if m.command { 0 } else { row }),
                        Key::End => self.go(if m.command { last } else { row + ROW - 1 }),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        save
    }

    /// Offsets, bytes and text. True = save (⌘S).
    fn show_bytes(&mut self, ui: &mut Ui) -> bool {
        let font = FontId::monospace(13.0);
        let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let hex_x = |c: usize| (HEX_AT + c as f32 * 3.0 + if c >= ROW / 2 { 1.0 } else { 0.0 }) * cw;
        let text_x = |c: usize| (TEXT_AT + c as f32) * cw;
        // The head of the columns stays.
        let (head, _) = ui.allocate_exact_size(vec2(WIDTH * cw, LINE), Sense::hover());
        let p = ui.painter();
        p.text(head.left_center(), Align2::LEFT_CENTER, "Offset", FontId::proportional(12.5), c_muted());
        for c in 0..ROW {
            p.text(pos2(head.min.x + hex_x(c), head.center().y), Align2::LEFT_CENTER, format!("{c:02X}"), font.clone(), c_muted());
        }
        p.text(pos2(head.min.x + text_x(0), head.center().y), Align2::LEFT_CENTER, t("Text"), FontId::proportional(12.5), c_muted());
        p.hline(head.x_range(), head.max.y + 1.0, Stroke::new(1.0_f32, c_border()));
        ui.add_space(3.0);

        let id = self.grid();
        let rows = self.bytes.now.len().div_ceil(ROW);
        let height = (ui.available_height() - 58.0).max(LINE * 3.0);
        self.page = ((height / LINE) as usize).saturating_sub(1).max(1);
        let mut save = false;
        egui::ScrollArea::vertical().id_salt(id).scroll_source(NO_DRAG_SCROLL).max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show_viewport(ui, |ui, view| {
            let (all, _) = ui.allocate_exact_size(vec2(WIDTH * cw, rows as f32 * LINE), Sense::hover());
            let resp = ui.interact(ui.clip_rect().intersect(Rect::from_x_y_ranges(all.x_range(), egui::Rangef::EVERYTHING)), id, Sense::click());
            let place = |at: usize| pos2(all.min.x, all.min.y + (at / ROW) as f32 * LINE);
            if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on() || resp.clicked()) {
                let row = ((m.y - all.min.y) / LINE).max(0.0) as usize;
                let x = m.x - all.min.x;
                self.in_text = x > text_x(0) - cw;
                let col = if self.in_text { ((x - text_x(0)) / cw).max(0.0) as usize } else { (0..ROW).rev().find(|c| x >= hex_x(*c) - cw * 0.5).unwrap_or(0) };
                self.go(row * ROW + col.min(ROW - 1));
                self.follow = false;
                self.focus = true;
            }
            if std::mem::take(&mut self.focus) {
                ui.memory_mut(|m| m.request_focus(id));
            }
            let active = ui.memory(|m| m.has_focus(id));
            if active {
                let keep = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
                ui.memory_mut(|m| m.set_focus_lock_filter(id, keep));
                save = self.keys(ui);
            }
            if std::mem::take(&mut self.follow) {
                let line = Rect::from_min_size(place(self.at), vec2(10.0, LINE));
                ui.scroll_to_rect(line, None);
            }
            let p = ui.painter();
            let first = (view.min.y / LINE).max(0.0) as usize;
            for row in first..rows.min((view.max.y / LINE) as usize + 1) {
                let y = place(row * ROW).y + LINE / 2.0;
                p.text(pos2(all.min.x, y), Align2::LEFT_CENTER, format!("{:06X}", row * ROW), font.clone(), c_muted());
                for (c, &b) in self.bytes.now[row * ROW..].iter().take(ROW).enumerate() {
                    let at = row * ROW + c;
                    let shown = self.charset.show(b);
                    let edited = b != self.bytes.saved[at];
                    let color = |quiet: bool| if edited { Color32::from_rgb(240, 150, 50) } else if quiet { c_muted().gamma_multiply(0.6) } else { c_text() };
                    let hex = Rect::from_min_size(pos2(all.min.x + hex_x(c), y - LINE / 2.0), vec2(cw * 2.0, LINE));
                    let text = Rect::from_min_size(pos2(all.min.x + text_x(c), y - LINE / 2.0), vec2(cw, LINE));
                    let here = at == self.at;
                    if here {
                        // Filled where the keys go, a frame in the other column.
                        let (to, other) = if self.in_text { (text, hex) } else { (hex, text) };
                        p.rect_stroke(other.expand2(vec2(1.0, 0.0)), CornerRadius::same(2), Stroke::new(1.0_f32, c_sel_border()), StrokeKind::Inside);
                        p.rect_filled(to.expand2(vec2(1.0, 0.0)), CornerRadius::same(2), if active { ACCENT } else { c_sel() });
                    }
                    let on = |column: bool| if here && active && column == self.in_text { Color32::WHITE } else { color(if column { shown.is_none() } else { b == 0 }) };
                    p.text(hex.left_center(), Align2::LEFT_CENTER, format!("{b:02X}"), font.clone(), on(false));
                    p.text(text.left_center(), Align2::LEFT_CENTER, shown.unwrap_or('·'), font.clone(), on(true));
                    if here && active && !self.in_text {
                        // The digit that is typed next.
                        let x = hex.min.x + if self.low { cw } else { 0.0 };
                        p.hline(egui::Rangef::new(x, x + cw), hex.max.y - 2.0, Stroke::new(1.5_f32, Color32::WHITE));
                    }
                }
            }
        });
        save
    }

    /// The whole window; true = save.
    fn show(&mut self, ui: &mut Ui) -> bool {
        match &self.content {
            Content::Loading(_) => {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.spinner());
                return false;
            }
            Content::Failed(e) => {
                ui.add_space(20.0);
                ui.add(egui::Label::new(e.as_str()).wrap());
                return false;
            }
            Content::Ready if self.bytes.now.is_empty() => {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.label(egui::RichText::new(t("Die Datei ist leer.")).color(c_muted())));
                return false;
            }
            Content::Ready => {}
        }
        let mut save = self.show_bytes(ui);
        ui.separator();
        let muted = |s: String| egui::RichText::new(s).size(12.5).color(c_muted());
        ui.horizontal(|ui| {
            let b = self.bytes.now[self.at];
            ui.label(muted(tf("Position {} von {}  ·  Wert {}", &[&format!("${:X} ({})", self.at, self.at), &self.bytes.now.len(), &format!("${b:02X} ({b})")])));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can = self.fixed.is_none() && self.unsaved() && self.saving.is_none();
                let label = egui::RichText::new(t("Speichern")).color(if can { Color32::WHITE } else { c_muted() });
                let button = egui::Button::new(label).min_size(vec2(96.0, 26.0));
                save |= ui.add_enabled(can, if can { button.fill(ACCENT) } else { button }).on_hover_text("⌘-S").clicked();
                if self.saving.is_some() {
                    ui.spinner();
                }
                if self.c64 {
                    for (set, name) in [(Charset::Ascii, "ASCII"), (Charset::Petscii, "PETSCII")] {
                        if ui.selectable_label(self.charset == set, name).clicked() {
                            self.charset = set;
                        }
                    }
                }
            });
        });
        ui.label(match &self.fixed {
            Some(why) => muted(tf("Nur lesen: {}", &[why])),
            None if self.bytes.changed == 1 => muted(t("1 Byte geändert").into()),
            None if self.unsaved() => muted(tf("{} Bytes geändert", &[&self.bytes.changed])),
            None => muted(t("Tippen überschreibt  ·  Tab wechselt zwischen HEX und Text  ·  ⌘-Z rückgängig").into()),
        });
        save && self.unsaved() && self.fixed.is_none() && self.saving.is_none()
    }
}

/// Runs `work` with a connection of its own to the drive.
fn with_drive<T: Send + 'static>(source: Source, work: impl FnOnce(&mut dyn remote::backend::Backend) -> Result<T, Error> + Send + 'static) -> mpsc::Receiver<Result<T, Error>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(conn::open(&source).and_then(|mut b| work(b.as_mut())));
        crate::mac::wake_ui();
    });
    rx
}

impl ChallengerApp {
    /// The open folder is on a disk whose files the hex editor opens.
    pub(super) fn hex_here(&self) -> bool {
        let source = self.remote_here().and_then(|(id, _)| self.conn(id)).map(|c| &c.source);
        matches!(source, Some(Source::Image { volume, .. }) if volume.kind == "affs" || c64::is_kind(&volume.kind))
    }

    /// "Im HEX-Editor öffnen"; a file that is open already comes to the front.
    pub(super) fn open_hex(&mut self, file: &Path) {
        let Some((id, path)) = remote::split_vpath(file) else { return };
        let Some(c) = self.conn(id) else { return };
        let source = c.source.clone();
        let Source::Image { spec, volume } = &source else { return };
        let (origin, partition, can_write) = (spec.origin.clone(), volume.partition, c.can_write());
        if let Some(e) = self.hex.iter_mut().find(|e| e.origin == origin && e.partition == partition && e.path == path) {
            (e.focus, e.raise) = (true, true);
            return;
        }
        let c64 = c64::is_kind(&volume.kind);
        let size = self.tab().entries.iter().find(|e| e.path == file).map_or(0, |e| e.size);
        let content = if size > LIMIT {
            Content::Failed(tf("Die Datei ist zu groß für den HEX-Editor ({}, höchstens {}).", &[&fsops::size_human(size), &fsops::size_human(LIMIT)]))
        } else {
            let path = path.clone();
            Content::Loading(with_drive(source, move |b| {
                let mut bytes = vec![];
                b.download(&path, &mut bytes, &mut |n| n <= LIMIT)?;
                Ok((bytes, b.fixed(&path)))
            }))
        };
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.hex.push(HexEditor {
            n: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            origin,
            partition,
            path,
            c64,
            content,
            bytes: Bytes::default(),
            fixed: (!can_write).then(|| t("Challenger kann dieses Image nicht beschreiben.").to_string()),
            charset: if c64 { Charset::Petscii } else { Charset::Latin1 },
            at: 0,
            low: false,
            in_text: false,
            focus: false,
            raise: false,
            follow: false,
            page: 1,
            saving: None,
            save_when_open: false,
            then_close: false,
            asks: false,
            closed: false,
        });
    }

    /// The keyboard belongs to a hex editor.
    pub(super) fn hex_types(&self, ctx: &egui::Context) -> bool {
        self.hex.iter().any(|e| e.asks || ctx.memory(|m| m.has_focus(e.grid())))
    }

    /// Changes are being written into this image: it must stay open.
    pub(super) fn hex_saving(&self, origin: &Origin) -> bool {
        self.hex.iter().any(|e| e.saving.is_some() && e.origin == *origin)
    }

    /// A hex editor has changes: it asks what to do with them (the window stays open).
    pub(super) fn hex_keeps_open(&mut self) -> bool {
        let open = self.hex.iter_mut().find(|e| e.unsaved() || e.saving.is_some());
        if let Some(e) = open {
            e.asks = true;
            return true;
        }
        false
    }

    /// Writes the changes of editor `i`, or asks for the permission to first.
    fn hex_save(&mut self, i: usize) {
        let e = &self.hex[i];
        let conn = self.conns.iter().find(|c| matches!(&c.source, Source::Image { spec, volume } if spec.origin == e.origin && volume.partition == e.partition));
        let Some(c) = conn else {
            self.error = Some(tf("„{}“ ist nicht mehr eingebunden. Bitte das Image wieder öffnen, dann noch einmal speichern.", &[&e.origin.name()]));
            self.hex[i].then_close = false;
            return;
        };
        let (id, source, read_only) = (c.id, c.source.clone(), c.read_only());
        if read_only {
            let Some(d) = self.image_drives().into_iter().find(|d| d.id == id) else { return };
            self.ask_write(&d);
            if let Some(ask) = &mut self.write_ask {
                ask.saves = true;
            }
            self.hex[i].save_when_open = true;
            return;
        }
        let e = &mut self.hex[i];
        let (path, old, new) = (e.path.clone(), e.bytes.saved.clone(), e.bytes.now.clone());
        let written = new.clone();
        e.saving = Some((written, with_drive(source, move |b| b.patch(&path, &old, &new))));
    }

    /// What the threads have done, and saving once the image is open to write.
    fn hex_poll(&mut self) {
        let mut save = vec![];
        for i in 0..self.hex.len() {
            let e = &mut self.hex[i];
            if let Content::Loading(rx) = &e.content {
                match rx.try_recv() {
                    Ok(Ok((bytes, fixed))) => {
                        e.bytes = Bytes::new(bytes);
                        e.fixed = e.fixed.take().or(fixed);
                        (e.content, e.focus) = (Content::Ready, true);
                    }
                    Ok(Err(Error::Cancelled)) => e.content = Content::Failed(tf("Die Datei ist zu groß für den HEX-Editor (höchstens {}).", &[&fsops::size_human(LIMIT)])),
                    Ok(Err(err)) => e.content = Content::Failed(err.to_string()),
                    Err(mpsc::TryRecvError::Disconnected) => e.content = Content::Failed(t("Das Image ist beschädigt oder wird nicht unterstützt.").into()),
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            if let Some((_, rx)) = &e.saving {
                let done = match rx.try_recv() {
                    Ok(r) => Some(r.map_err(|e| e.to_string())),
                    Err(mpsc::TryRecvError::Disconnected) => Some(Err(t("Das Image ist beschädigt oder wird nicht unterstützt.").to_string())),
                    Err(mpsc::TryRecvError::Empty) => None,
                };
                if let Some(done) = done {
                    let written = e.saving.take().map(|(w, _)| w).unwrap_or_default();
                    match done {
                        Ok(()) => {
                            e.bytes.written(written);
                            e.closed |= e.then_close && !e.unsaved();
                        }
                        Err(err) => self.error = Some(tf("„{}“ konnte nicht gespeichert werden: {}", &[&e.name(), &err])),
                    }
                    e.then_close = false;
                }
            }
            if e.save_when_open && self.write_ask.is_none() && self.mounting.is_empty() {
                let (origin, partition) = (&e.origin, e.partition);
                let conn = self.conns.iter().find(|c| matches!(&c.source, Source::Image { spec, volume } if spec.origin == *origin && volume.partition == partition));
                match conn.map(|c| (c.read_only(), &c.state)) {
                    // Being opened.
                    Some((false, State::Connecting)) => {}
                    Some((false, State::Ready { .. })) => {
                        e.save_when_open = false;
                        save.push(i);
                    }
                    // Not allowed.
                    _ => (e.save_when_open, e.then_close) = (false, false),
                }
            }
        }
        for i in save {
            self.hex_save(i);
        }
    }

    /// Test aid (`CHALLENGER_SERVER_TEST_DO`): types into the editor opened last, saves it.
    pub(super) fn hex_test(&mut self, step: &str, arg: &str) {
        let Some(i) = self.hex.len().checked_sub(1) else { return };
        match step {
            "hexgo" => self.hex[i].go(arg.parse().unwrap_or(0)),
            "hextext" => (self.hex[i].in_text, self.hex[i].low) = (true, false),
            "hextype" => self.hex[i].typed(arg),
            "hexclose" => self.hex[i].close(),
            _ => self.hex_save(i),
        }
    }

    pub(super) fn hex_busy(&self) -> bool {
        self.hex.iter().any(|e| e.saving.is_some() || matches!(e.content, Content::Loading(_)))
    }

    pub(super) fn hex_windows(&mut self, ctx: &egui::Context) {
        self.hex_poll();
        let mut save = None;
        let mut asking = None;
        for (i, e) in self.hex.iter_mut().enumerate() {
            let mut open = true;
            if std::mem::take(&mut e.raise) {
                ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, e.id()));
            }
            let cw = ctx.fonts_mut(|f| f.glyph_width(&FontId::monospace(13.0), '0'));
            let shift = (e.n % 6) as f32 * 22.0;
            let screen = ctx.content_rect();
            let title = tf("HEX-Editor – {}", &[&e.name()]);
            let shown = window(ctx, if e.unsaved() { format!("{title} •") } else { title })
                .id(e.id())
                .open(&mut open)
                .collapsible(false)
                .resizable([false, true])
                .default_pos(pos2((screen.center().x - WIDTH * cw / 2.0 + shift).max(8.0), screen.min.y + 90.0 + shift))
                .default_height((screen.height() - 220.0).clamp(240.0, 520.0))
                .min_height(200.0)
                .show(ctx, |ui| {
                    ui.set_width(WIDTH * cw);
                    e.show(ui)
                });
            opens(ctx, &shown, None);
            if shown.is_some_and(|s| s.inner == Some(true)) {
                save = Some(i);
            }
            if !open {
                e.close();
            }
            if e.asks {
                asking = Some(i);
            }
        }
        if let Some(i) = asking {
            save = self.hex_ask(ctx, i).or(save);
        }
        if let Some(i) = save {
            self.hex_save(i);
        }
        self.hex.retain(|e| !e.closed);
    }

    /// "Änderungen speichern?"; the editor to save.
    fn hex_ask(&mut self, ctx: &egui::Context, i: usize) -> Option<usize> {
        let e = &mut self.hex[i];
        // Being saved: closes by itself then.
        if e.saving.is_some() {
            (e.asks, e.then_close) = (false, true);
            return None;
        }
        let mut save = None;
        modal(ctx, t("Änderungen speichern?"), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(tf("„{}“ wurde im HEX-Editor geändert und noch nicht gespeichert.", &[&e.name()])).size(13.5)).wrap());
            ui.add_space(14.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() {
                    e.asks = false;
                }
                if ui.add(egui::Button::new(t("Nicht speichern")).min_size(vec2(120.0, 28.0))).clicked() {
                    e.closed = true;
                }
                if ui.add(egui::Button::new(egui::RichText::new(t("Speichern")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(100.0, 28.0))).clicked() {
                    (e.asks, e.then_close) = (false, true);
                    save = Some(i);
                }
            });
        });
        save
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_bytes() {
        let mut b = Bytes::new(vec![1, 2, 3]);
        b.set(1, 9);
        b.set(1, 9);
        b.set(2, 8);
        assert_eq!((b.changed, b.done.len()), (2, 2));
        assert_eq!((b.undo(), b.undo(), b.undo()), (Some(2), Some(1), None));
        assert_eq!((b.changed, &b.now[..]), (0, &[1, 2, 3][..]));
        assert_eq!(b.redo(), Some(1));
        assert_eq!((b.changed, &b.now[..]), (1, &[1, 9, 3][..]));
        // Saved while typing went on.
        let written = b.now.clone();
        b.set(0, 7);
        b.written(written);
        assert_eq!(b.changed, 1);
        b.undo();
        assert_eq!(b.changed, 0);
        // A new change ends what could be done again.
        b.undo();
        b.set(2, 5);
        assert_eq!(b.redo(), None);
    }

    /// What is typed into the text column is shown there.
    #[test]
    fn text_column() {
        for (set, text) in [(Charset::Petscii, "SYS 2061 abc_"), (Charset::Ascii, "Hallo ~1"), (Charset::Latin1, "Größe §")] {
            for c in text.chars() {
                assert_eq!(set.byte(c).and_then(|b| set.show(b)), Some(c), "{c}");
            }
        }
        assert_eq!((Charset::Ascii.byte('ü'), Charset::Petscii.byte('ü'), Charset::Latin1.byte('€')), (None, None, None));
        assert_eq!((Charset::Petscii.show(0x93), Charset::Petscii.show(b'.'), Charset::Latin1.show(0)), (None, Some('.'), None));
    }
}
