//! Disk images and drives in the window: opening an image ("In Challenger
//! einbinden", or a double-click on an image macOS cannot mount), the
//! password question for encrypted ones, the choice of drives macOS did not
//! mount ("Laufwerk mit Challenger lesen …"), and these drives under "Dieser
//! Rechner" (navigation pane and drive tiles). Reading happens in
//! `crate::remote::image` / `device`; a drive is a connection (`Conn` with
//! `Source::Image`) like a server, so listing, opening and copying out go
//! through `remote_ui`. Drives are read-only; an image file with a filesystem
//! Challenger writes can be opened again to write ("Schreiben erlauben …",
//! after a backup into the cache).

use super::*;
use crate::remote::conn::{Conn, Source, State};
use crate::remote::device::{self, Partition};
use crate::remote::image::{self, Disk, ImageSpec, OpenError, Origin, Volume};
use std::sync::mpsc;

/// What a mount thread sends: the opened image, and a message to show
/// (writing was asked for but could not be allowed).
type Probed = (Result<(Disk, Vec<Volume>), OpenError>, Option<String>);

/// An image or drive being opened on a worker thread.
pub(super) struct Mounting {
    origin: Origin,
    /// Double-click: open it with its app if Challenger cannot read it.
    fallback: bool,
    /// Opened again (write access switched): the volume and folder to show.
    show: Option<(Option<usize>, String)>,
    /// To copy into this volume once it is open to write.
    put: Option<(Option<usize>, Put)>,
    rx: mpsc::Receiver<Probed>,
}

/// Dropped or pasted on an image that was only open to read: into which folder, and what.
pub(super) struct Put {
    pub dir: String,
    pub clip: Clip,
}

/// "Schreiben erlauben": the question before an image is opened to write.
pub(super) struct WriteAsk {
    id: u32,
    image: PathBuf,
    kind: String,
    backup: bool,
    /// The backup is a full copy (the image is on another volume than the
    /// cache, so no clone): its size.
    copy_size: Option<u64>,
    /// Why it is asked: this goes in afterwards.
    put: Option<Put>,
    /// Or: changes from the hex editor are saved then.
    pub saves: bool,
    shown: bool,
}

/// Password question for an encrypted image (LUKS, encrypted qcow2).
pub(super) struct ImagePassword {
    origin: Origin,
    text: String,
    wrong: bool,
    focus: bool,
    fallback: bool,
}

/// "Laufwerk mit Challenger lesen": drives macOS did not mount.
pub(super) struct DevicePicker {
    list: Option<Result<Vec<Partition>, String>>,
    rx: Option<mpsc::Receiver<std::io::Result<Vec<Partition>>>>,
    selected: Option<usize>,
}

/// An image drive as the navigation pane and "Dieser Rechner" show it.
pub(super) struct DriveRow {
    pub id: u32,
    pub title: String,
    pub ready: bool,
    pub space: Option<(u64, u64)>,
    /// "ext4", "ntfs" …
    pub kind: String,
    /// The image file or the device node.
    pub image: PathBuf,
    /// An image file (not a drive).
    pub file: bool,
    /// Opened to write.
    pub writable: bool,
    /// Can be opened to write (an image file with a filesystem Challenger writes).
    pub can_write: bool,
}

impl DriveRow {
    pub(super) fn volume(&self) -> volumes::Kind {
        if self.file {
            volumes::Kind::Image
        } else {
            volumes::Kind::External
        }
    }
}

impl ChallengerApp {
    pub(super) fn image_drives(&self) -> Vec<DriveRow> {
        self.conns
            .iter()
            .filter_map(|c| {
                let Source::Image { spec, volume } = &c.source else { return None };
                Some(DriveRow {
                    id: c.id,
                    title: c.title(),
                    ready: matches!(c.state, State::Ready { .. }),
                    space: c.space,
                    kind: volume.kind.clone(),
                    image: spec.origin.path(),
                    file: spec.origin.is_file(),
                    writable: !c.read_only(),
                    can_write: c.can_write(),
                })
            })
            .collect()
    }

    /// The open folder is on a drive that cannot be changed (an image).
    pub(super) fn read_only_here(&self) -> bool {
        self.remote_here().is_some_and(|(id, _)| self.conns.iter().any(|c| c.id == id && c.read_only()))
    }

    /// The open folder is on a disk of an Amiga (an ADF file) or a C64.
    fn old_disk_here(&self) -> Option<pointer::Kind> {
        let Source::Image { spec, volume } = &self.conn(self.remote_here()?.0)?.source else { return None };
        if crate::remote::c64::is_kind(&volume.kind) {
            return Some(pointer::Kind::C64);
        }
        (spec.origin.is_file() && image::amiga_floppy(&spec.origin.name())).then_some(pointer::Kind::Amiga)
    }

    /// Over the files of an old computer's disk its pointer stands in for the arrow. Text fields
    /// and column edges keep their own, windows and menus above the files have the arrow.
    pub(super) fn show_pointer(&mut self, ctx: &egui::Context) {
        let mouse = ctx.input(|i| i.pointer.hover_pos());
        let over = self.old_disk_here().filter(|_| mouse.is_some_and(|p| {
            self.files_rect.contains(p) && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
        }));
        let want = match (ctx.output(|o| o.cursor_icon), over) {
            (egui::CursorIcon::Default, Some(kind)) => pointer::Want::Old(kind),
            (egui::CursorIcon::Default, None) => pointer::Want::Arrow,
            (_, over) => pointer::Want::Other(over),
        };
        let pointer = &mut self.pointer;
        pointer.still = crate::mac::reduce_motion();
        pointer.filmed = self.film.is_some();
        crate::mac::with_current_window(|w| pointer.frame(ctx, w, want));
    }

    /// Opens a disk image as drive(s) in Challenger: one per readable
    /// partition, the first one in the tab. Already open: shows it.
    pub(super) fn mount_image(&mut self, path: PathBuf, password: Option<String>, fallback: bool) {
        self.mount(Origin::File(path), password, fallback);
    }

    /// Opens an image file to write, after a backup (test aid
    /// `CHALLENGER_SHOT_IMAGE_WRITE=1`).
    pub(super) fn mount_image_writable(&mut self, path: PathBuf) {
        self.mount_as(Origin::File(path), None, false, Some(true), None, None);
    }

    /// Opens a drive macOS did not mount (macOS asks for an administrator's
    /// password).
    pub(super) fn mount_device(&mut self, p: &Partition) {
        self.mount(Origin::Device { node: p.node.clone(), name: p.title() }, None, false);
    }

    fn mount(&mut self, origin: Origin, password: Option<String>, fallback: bool) {
        self.mount_as(origin, password, fallback, None, None, None);
    }

    /// `mount`; `write` = open the image file to write (`Some(backup first)`),
    /// `show` = the volume and folder to show when it is open, `put` = what to copy into which
    /// volume then (without `show` the tab stays where it is).
    fn mount_as(&mut self, origin: Origin, password: Option<String>, fallback: bool, write: Option<bool>, show: Option<(Option<usize>, String)>, put: Option<(Option<usize>, Put)>) {
        let open = self.conns.iter().find(|c| matches!(&c.source, Source::Image { spec, .. } if spec.origin == origin)).map(|c| c.id);
        if let Some(id) = open {
            if let Some(loc) = self.remote_loc(id, "/".into()) {
                self.navigate(loc);
            }
            return;
        }
        if self.mounting.iter().any(|m| m.origin == origin) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        // The password goes with the thread and ends with it: the opened
        // image stays unlocked, the password is not kept.
        let o = origin.clone();
        std::thread::Builder::new()
            .name("image-probe".into())
            .spawn(move || {
                let _ = tx.send(probe_as(&o, password.as_deref(), write));
                crate::mac::wake_ui();
            })
            .expect("thread");
        self.mounting.push(Mounting { origin, fallback, show, put, rx });
    }

    /// Results of `mount_image` (every frame).
    pub(super) fn poll_mounting(&mut self) {
        let mut done = vec![];
        let mut i = 0;
        while i < self.mounting.len() {
            match self.mounting[i].rx.try_recv() {
                Ok(r) => done.push((self.mounting.remove(i), r)),
                Err(mpsc::TryRecvError::Empty) => i += 1,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.mounting.remove(i);
                }
            }
        }
        for (m, (r, note)) in done {
            let name = m.origin.name();
            if note.is_some() {
                self.error = note;
            }
            match r {
                Ok((disk, vols)) => self.add_image_drives(m.origin, disk, vols, m.show, m.put),
                Err(OpenError::NeedPassword) => self.image_pw = Some(ImagePassword { origin: m.origin, text: String::new(), wrong: false, focus: true, fallback: m.fallback }),
                Err(OpenError::WrongPassword) => self.image_pw = Some(ImagePassword { origin: m.origin, text: String::new(), wrong: true, focus: true, fallback: m.fallback }),
                Err(OpenError::Canceled) => {}
                Err(OpenError::NoFilesystem) if m.origin.is_file() && image::amiga_floppy(&name) => {
                    self.error = Some(tf("„{}“ hat kein AmigaDOS-Dateisystem, wie viele Spieldisketten: Das Spiel liest sie mit eigenem Code, Dateien gibt es darauf nicht. Nur ein Emulator wie FS-UAE kann sie nutzen.", &[&name]));
                }
                Err(e @ (OpenError::Failed(_) | OpenError::NoFilesystem)) => {
                    if let (true, Origin::File(path)) = (m.fallback, &m.origin) {
                        self.open_files(vec![path.clone()], None);
                    } else {
                        self.error = Some(tf("\"{}\" konnte nicht in Challenger eingebunden werden: {}", &[&name, &e]));
                    }
                }
            }
        }
    }

    fn add_image_drives(&mut self, origin: Origin, disk: Disk, vols: Vec<Volume>, show: Option<(Option<usize>, String)>, mut put: Option<(Option<usize>, Put)>) {
        let at = match &show {
            Some((part, _)) => Some(vols.iter().position(|v| v.partition == *part).unwrap_or(0)),
            None => put.is_none().then_some(0),
        };
        if at.is_some() {
            self.drive_path = show.map(|(_, path)| path);
        }
        for (k, volume) in vols.into_iter().enumerate() {
            let id = self.next_conn;
            self.next_conn += 1;
            if Some(k) == at {
                self.drive_to_show = Some(id);
            }
            let spec = ImageSpec::new(origin.clone(), volume.partition, disk.clone());
            // Only if writing was allowed (else there is a message why not).
            if let Some((_, mut p)) = put.take_if(|(part, _)| *part == volume.partition && spec.writable()) {
                // Items of the drive itself: it has a new number.
                if let Some((conn, _)) = &mut p.clip.remote {
                    *conn = id;
                }
                self.put_when_open = Some((id, p));
            }
            self.conns.push(Conn::open(id, Source::Image { spec, volume }));
        }
        self.expanded.insert(PathBuf::from(remote_ui::MOUNTED));
    }

    /// Closes all drives of the image `id` belongs to ("Auswerfen").
    pub(super) fn eject_image(&mut self, id: u32) {
        let image = self.conns.iter().find(|c| c.id == id).and_then(|c| match &c.source {
            Source::Image { spec, .. } => Some(spec.origin.clone()),
            _ => None,
        });
        let ids: Vec<u32> = self.conns.iter().filter(|c| matches!(&c.source, Source::Image { spec, .. } if Some(&spec.origin) == image.as_ref())).map(|c| c.id).collect();
        for id in ids {
            self.disconnect(id);
        }
    }

    pub(super) fn image_password_dialog(&mut self, ctx: &egui::Context) {
        let mut answer: Option<Option<String>> = None;
        if let Some(ask) = self.image_pw.as_mut() {
            modal(ctx, t("Passwort erforderlich"), |ui| {
                ui.set_max_width(420.0);
                let name = ask.origin.name();
                ui.add(egui::Label::new(tf("\"{}\" ist verschlüsselt.", &[&name])).wrap());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(t("Passwort"));
                    let te = ui.add(egui::TextEdit::singleline(&mut ask.text).password(true).desired_width(260.0));
                    if ask.focus {
                        te.request_focus();
                        ask.focus = false;
                    }
                });
                if ask.wrong {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(t("Das Passwort ist falsch.")).color(Color32::from_rgb(220, 60, 50)));
                }
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        answer = Some(None);
                    }
                    let ok = ui.add_enabled(
                        !ask.text.is_empty(),
                        egui::Button::new(egui::RichText::new(t("Einbinden")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(110.0, 28.0)),
                    );
                    if ok.clicked() || (ui.input(|i| i.key_pressed(Key::Enter)) && !ask.text.is_empty()) {
                        answer = Some(Some(std::mem::take(&mut ask.text)));
                    }
                });
            });
        }
        if let Some(answer) = answer {
            if let (Some(pw), Some(ask)) = (answer, self.image_pw.take()) {
                self.mount(ask.origin, Some(pw), ask.fallback);
            } else {
                self.image_pw = None;
            }
        }
    }

    /// Image drives in the navigation pane, below the volumes macOS has mounted.
    pub(super) fn nav_image_drives(&mut self, ui: &mut Ui, cur: &Loc) {
        for d in self.image_drives() {
            let selected = matches!(cur, Loc::Remote { conn, .. } if *conn == d.id);
            let label = if d.ready { d.title.clone() } else { tf("{} (wird geöffnet …)", &[&d.title]) };
            let (_, resp) = nav_row(ui, 1, None, selected, &label, |p, r| volume_icon(p, r, d.volume()));
            if eject_button(ui, &resp, selected) {
                self.eject_image(d.id);
                return;
            }
            let resp = resp.on_hover_text(fsops::shown_path(&d.image));
            if self.takes_files(d.id) {
                self.drop_zone(ui, resp.rect, nav_icon(resp.rect, 1), DropDest::Remote(d.id, "/".into()));
            }
            if resp.clicked() {
                if let Some(loc) = self.remote_loc(d.id, "/".into()) {
                    self.pending.push(Action::Navigate(loc));
                }
            }
            self.image_drive_menu(&resp, &d);
        }
    }

    pub(super) fn image_drive_menu(&mut self, resp: &egui::Response, d: &DriveRow) {
        resp.context_menu(|ui| {
            if ui.add_enabled(d.ready, egui::Button::new(t("Öffnen"))).clicked() {
                if let Some(loc) = self.remote_loc(d.id, "/".into()) {
                    self.pending.push(Action::Navigate(loc));
                }
                ui.close();
            }
            if d.file && ui.button(t("Image im Ordner zeigen")).clicked() {
                self.pending.push(Action::Reveal(vec![d.image.clone()], true));
                ui.close();
            }
            if d.can_write {
                ui.separator();
                if d.writable {
                    if ui.button(t("Schreibschutz einschalten")).clicked() {
                        self.reopen_image(d.id, None, None);
                        ui.close();
                    }
                } else if ui.add_enabled(d.ready, egui::Button::new(t("Schreiben erlauben …"))).clicked() {
                    self.ask_write(d);
                    ui.close();
                }
            }
            if d.file {
                let dir = image::backup_dir(&d.image);
                if dir.is_dir() && ui.button(t("Sicherungskopien anzeigen")).clicked() {
                    self.pending.push(Action::Navigate(Loc::Dir(dir)));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button(t("Auswerfen")).clicked() {
                self.eject_image(d.id);
                ui.close();
            }
        });
    }

    /// "Laufwerk mit Challenger lesen …": lists the drives macOS did not mount.
    pub(super) fn open_device_picker(&mut self) {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("diskutil".into())
            .spawn(move || {
                let _ = tx.send(device::unmounted());
                crate::mac::wake_ui();
            })
            .expect("thread");
        self.device_picker = Some(DevicePicker { list: None, rx: Some(rx), selected: None });
    }

    pub(super) fn device_picker_dialog(&mut self, ctx: &egui::Context) {
        let Some(pick) = self.device_picker.as_mut() else { return };
        if let Some(r) = pick.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            pick.selected = r.as_ref().ok().filter(|l| l.len() == 1).map(|_| 0);
            pick.list = Some(r.map_err(|e| e.to_string()));
            pick.rx = None;
        }
        let mut close = false;
        let mut chosen: Option<Partition> = None;
        let mut reload = false;
        modal(ctx, t("Laufwerk mit Challenger lesen"), |ui| {
            ui.set_max_width(480.0);
            ui.add(egui::Label::new(t("Laufwerke, die macOS nicht selbst öffnet, zum Beispiel ext4 von Linux. Challenger liest sie nur; macOS fragt dafür nach dem Passwort eines Administrators.")).wrap());
            ui.add_space(10.0);
            match &pick.list {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t("Laufwerke werden gesucht …"));
                    });
                }
                Some(Err(e)) => {
                    ui.add(egui::Label::new(tf("Die Laufwerke konnten nicht gelesen werden: {}", &[e])).wrap());
                }
                Some(Ok(list)) if list.is_empty() => {
                    ui.label(egui::RichText::new(t("Kein passendes Laufwerk angeschlossen.")).color(c_muted()));
                }
                Some(Ok(list)) => {
                    for (k, p) in list.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                        let sel = pick.selected == Some(k);
                        if sel {
                            ui.painter().rect_filled(r, CornerRadius::same(4), c_sel());
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, CornerRadius::same(4), c_hover());
                        }
                        icons::drive(ui.painter(), Rect::from_center_size(pos2(r.min.x + 22.0, r.center().y), vec2(28.0, 28.0)));
                        ui.painter().text(pos2(r.min.x + 46.0, r.min.y + 14.0), Align2::LEFT_CENTER, p.title(), FontId::proportional(13.5), c_text());
                        let what = if p.content.is_empty() { p.node.clone() } else { format!("{} · {}", p.content, p.node) };
                        ui.painter().text(pos2(r.min.x + 46.0, r.min.y + 31.0), Align2::LEFT_CENTER, format!("{} · {}", fsops::size_gb(p.size), what), FontId::proportional(12.0), c_muted());
                        if resp.clicked() {
                            pick.selected = Some(k);
                        }
                        if resp.double_clicked() {
                            chosen = Some(p.clone());
                        }
                    }
                }
            }
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
                let sel = match (&pick.list, pick.selected) {
                    (Some(Ok(list)), Some(k)) => list.get(k).cloned(),
                    _ => None,
                };
                let read = ui.add_enabled(sel.is_some(), egui::Button::new(egui::RichText::new(t("Lesen")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(90.0, 28.0)));
                if read.clicked() || (ui.input(|i| i.key_pressed(Key::Enter)) && sel.is_some()) {
                    chosen = sel;
                }
                if ui.add_enabled(pick.rx.is_none(), egui::Button::new(t("Aktualisieren")).min_size(vec2(100.0, 28.0))).clicked() {
                    reload = true;
                }
            });
        });
        if reload {
            self.open_device_picker();
        } else if let Some(p) = chosen {
            self.device_picker = None;
            self.mount_device(&p);
        } else if close {
            self.device_picker = None;
        }
    }
}

/// Opens an image to read, or to write (`Some(backup first)`). Writing that
/// cannot be allowed opens it to read again and says why.
fn probe_as(origin: &Origin, password: Option<&str>, write: Option<bool>) -> Probed {
    let (Some(backup), Origin::File(path)) = (write, origin) else { return (image::probe(origin, password), None) };
    if backup {
        if let Err(e) = image::backup(path) {
            return (image::probe(origin, None), Some(tf("Die Sicherungskopie konnte nicht angelegt werden: {}", &[&e])));
        }
    }
    match image::probe_writable(path) {
        Ok(opened) => (Ok(opened), None),
        Err(e) => {
            let why = match e {
                OpenError::NeedPassword | OpenError::WrongPassword => t("Verschlüsselte Images beschreibt Challenger nicht.").to_string(),
                e => tf("\"{}\" kann nicht zum Schreiben geöffnet werden: {}", &[&origin.name(), &e]),
            };
            (image::probe(origin, None), Some(why))
        }
    }
}

impl ChallengerApp {
    /// "Schreiben erlauben …": asks first (backup, warning).
    pub(super) fn ask_write(&mut self, d: &DriveRow) {
        use std::os::unix::fs::MetadataExt;
        let size = std::fs::metadata(&d.image).map(|m| m.len()).unwrap_or(0);
        // The nearest folder of the backups that exists already.
        let base = image::backups_base();
        let cache = base.ancestors().find(|p| p.exists()).unwrap_or(&base);
        let same = match (std::fs::metadata(&d.image), std::fs::metadata(cache)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev(),
            _ => false,
        };
        let copy_size = (!same).then_some(size);
        // A full copy of more than 1 GB is not made without asking for it.
        let backup = same || size <= 1 << 30;
        self.write_ask = Some(WriteAsk { id: d.id, image: d.image.clone(), kind: d.kind.clone(), backup, copy_size, put: None, saves: false, shown: false });
    }

    /// Something is to go into a folder of a drive that is only read: asks whether to allow
    /// writing (then it goes in), or says that it cannot. True = asked.
    pub(super) fn ask_write_for(&mut self, conn: u32, dir: String, clip: Clip) -> bool {
        let Some(d) = self.image_drives().into_iter().find(|d| d.id == conn) else { return false };
        // Items of another connection do not go in anyway.
        let possible = clip.remote.as_ref().is_none_or(|(c, _)| *c == conn && clip.cut);
        if !d.can_write || !possible {
            self.error = Some(if d.can_write {
                t("Zwischen zwei Servern kann nicht direkt kopiert werden. Bitte zuerst auf den Mac kopieren.").into()
            } else {
                tf("„{}“ kann nur gelesen werden: Challenger schreibt {} nicht.", &[&d.title, &d.kind])
            });
            return false;
        }
        self.ask_write(&d);
        if let Some(ask) = &mut self.write_ask {
            ask.put = Some(Put { dir, clip });
        }
        true
    }

    /// Opens the image `id` belongs to again: to write (`Some(backup first)`)
    /// or to read (`None`), showing the same folder, and copies `put` into it then.
    fn reopen_image(&mut self, id: u32, write: Option<bool>, put: Option<Put>) {
        let Some((origin, ids)) = self.conns.iter().find(|c| c.id == id).and_then(|c| match &c.source {
            Source::Image { spec, .. } => Some(spec.origin.clone()),
            _ => None,
        }).map(|o| {
            let ids: Vec<u32> = self.conns.iter().filter(|c| matches!(&c.source, Source::Image { spec, .. } if spec.origin == o)).map(|c| c.id).collect();
            (o, ids)
        }) else { return };
        if self.transfers.iter().any(|j| ids.contains(&j.conn)) || self.hex_saving(&origin) {
            self.error = Some(t("Es werden gerade Dateien von oder zu diesem Image kopiert. Bitte warte, bis das fertig ist.").to_string());
            return;
        }
        let partition = |id: u32| self.conn(id).and_then(|c| match &c.source {
            Source::Image { volume, .. } => Some(volume.partition),
            _ => None,
        });
        // The folder open in the tab, on which volume. Dropped on the drive from another folder:
        // that one stays.
        let show = match &self.tab().loc {
            Loc::Remote { conn, path, .. } if ids.contains(conn) => partition(*conn).map(|p| (p, path.clone())),
            _ if put.is_some() => None,
            _ => partition(id).map(|p| (p, "/".to_string())),
        };
        let put = partition(id).zip(put);
        self.eject_image(id);
        self.mount_as(origin, None, false, write, show, put);
    }

    /// "Schreiben erlauben" was answered with yes.
    pub(super) fn allow_write(&mut self) {
        if let Some(ask) = self.write_ask.take() {
            self.reopen_image(ask.id, Some(ask.backup), ask.put);
        }
    }

    pub(super) fn write_dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.write_ask.as_mut() else { return };
        let keys = ask.shown;
        ask.shown = true;
        let name = ask.image.file_name().unwrap_or_default().to_string_lossy().to_string();
        let mut answer = None;
        modal(ctx, t("Schreiben erlauben"), |ui| {
            ui.set_max_width(460.0);
            if ask.put.is_some() {
                ui.add(egui::Label::new(egui::RichText::new(t("Das Image ist noch schreibgeschützt. Sobald du das Schreiben erlaubst, wird hineinkopiert.")).size(13.5)).wrap());
                ui.add_space(6.0);
            }
            if ask.saves {
                ui.add(egui::Label::new(egui::RichText::new(t("Das Image ist noch schreibgeschützt. Sobald du das Schreiben erlaubst, werden die Änderungen gespeichert.")).size(13.5)).wrap());
                ui.add_space(6.0);
            }
            let may = if crate::remote::c64::is_kind(&ask.kind) {
                tf("Challenger darf „{}“ dann verändern: Dateien hineinkopieren, umbenennen und löschen.", &[&name])
            } else {
                tf("Challenger darf „{}“ dann verändern: Dateien hineinkopieren, Ordner anlegen, umbenennen und löschen.", &[&name])
            };
            ui.add(egui::Label::new(egui::RichText::new(may).size(13.5)).wrap());
            ui.add_space(6.0);
            ui.add(egui::Label::new(egui::RichText::new(tf("Das Schreiben in {} ist neu in Challenger; ein Fehler kann das Image beschädigen.", &[&ask.kind])).color(Color32::from_rgb(230, 140, 40))).wrap());
            ui.add_space(4.0);
            ui.add(egui::Label::new(t("Das Image darf dabei in keinem anderen Programm geöffnet sein, etwa in einem Emulator.")).wrap());
            ui.add_space(8.0);
            ui.checkbox(&mut ask.backup, t("Vorher eine Sicherungskopie anlegen"));
            let note = match ask.copy_size {
                None => t("Sie liegt im Cache und kostet auf diesem Laufwerk fast keinen Platz; es bleiben die letzten 5.").to_string(),
                Some(n) => tf("Sie liegt im Cache und belegt dort {}; es bleiben die letzten 5.", &[&fsops::size_human(n)]),
            };
            ui.add(egui::Label::new(egui::RichText::new(note).color(c_muted()).size(12.0)).wrap());
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() || (keys && ui.input(|i| i.key_pressed(Key::Escape))) {
                    answer = Some(false);
                }
                let go = ui.add(egui::Button::new(egui::RichText::new(t("Schreiben erlauben")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(140.0, 28.0)));
                if go.clicked() || (keys && ui.input(|i| i.key_pressed(Key::Enter))) {
                    answer = Some(true);
                }
            });
        });
        match answer {
            Some(true) => self.allow_write(),
            Some(false) => self.write_ask = None,
            None => {}
        }
    }
}
