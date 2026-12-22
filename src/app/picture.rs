//! Pictures in the preview and details panes: the picture itself, and in the
//! details pane its size, colour and EXIF data. Decoding runs on a background
//! thread (`imageinfo::load`, macOS ImageIO); one picture at a time. Animated ones play (`Player`).
//! Thumbnails for the large icon views (`Thumbs`): only visible pictures,
//! decoded by a few background threads, kept in a small cache.

use super::*;
use crate::imageinfo::{self, ImageInfo, Preview};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

/// File and its change time: a changed file is read again.
type Key = (PathBuf, Option<SystemTime>);
type Loaded = (Key, Option<(Preview, ImageInfo)>);

/// Long side of the decoded picture in pixels: enough for the widest preview
/// pane on a Retina display, small enough to decode a big photo quickly.
const MAX_PX: usize = 1600;

pub(super) struct Pictures {
    shown: Option<(Key, Pic)>,
    /// Picture being decoded right now (at most one; others wait).
    busy: Option<Key>,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    player: Option<Player>,
}

/// Long side of the pictures of an animation: there are many of them.
const MOVING_PX: usize = 1200;

/// An animated picture being shown: a thread decodes a few pictures ahead and waits then.
struct Player {
    key: Key,
    frames: Receiver<(egui::ColorImage, f64)>,
    /// When the next one is to be seen, in egui's time.
    due: f64,
    /// The pass it was last seen in.
    pass: u64,
}

impl Player {
    fn new(key: Key) -> Player {
        let (tx, frames) = std::sync::mpsc::sync_channel(3);
        let path = key.0.clone();
        let _ = std::thread::Builder::new().name("animation".into()).spawn(move || {
            imageinfo::play(&path, MOVING_PX, |pv, secs| tx.send((egui::ColorImage::from_rgba_premultiplied([pv.w, pv.h], &pv.rgba), secs)).is_ok());
        });
        Player { key, frames, due: 0.0, pass: 0 }
    }

    fn step(&mut self, ctx: &egui::Context, tex: &egui::TextureHandle) {
        let now = ctx.input(|i| i.time);
        self.pass = ctx.cumulative_pass_nr();
        if now >= self.due {
            match self.frames.try_recv() {
                Ok((img, secs)) => {
                    tex.clone().set(img, picture_look());
                    // After a pause it goes on from here, it does not hurry.
                    self.due = if now - self.due > 0.2 { now } else { self.due } + secs;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => self.due = now + 0.01,
                // It cannot be played.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.due = f64::MAX,
            }
        }
        if self.due < f64::MAX {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((self.due - now).max(0.0)));
        }
    }
}

/// Mipmaps: the picture is often shown smaller than decoded.
fn picture_look() -> egui::TextureOptions {
    egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR }
}

impl Pictures {
    /// At the end of a frame: what is no longer to be seen does not play on.
    pub(super) fn rest(&mut self, ctx: &egui::Context) {
        self.player.take_if(|p| p.pass < ctx.cumulative_pass_nr());
    }
}

impl Default for Pictures {
    fn default() -> Self {
        let (tx, rx) = channel();
        Pictures { shown: None, busy: None, tx, rx, player: None }
    }
}

#[derive(Clone, Default)]
pub(super) struct Pic {
    pub tex: Option<egui::TextureHandle>,
    pub info: Option<Arc<ImageInfo>>,
    pub alpha: bool,
    /// Animated.
    moves: bool,
    /// macOS could not read it as a picture.
    pub failed: bool,
}

/// Files the panes try to show as a picture.
/// Files only in iCloud are left alone: reading them would download them.
pub(super) fn is_picture(e: &Entry) -> bool {
    !e.is_dir
        && e.kind() == Kind::Image
        && e.ext() != "svg"
        && e.cloud != fsops::Cloud::Full
        && !crate::remote::is_virtual(&e.path)
}

impl ChallengerApp {
    /// Picture state of `e`; starts decoding it in the background on first use.
    /// `None` for entries that are no pictures.
    pub(super) fn picture(&mut self, ctx: &egui::Context, e: &Entry) -> Option<Pic> {
        if !is_picture(e) {
            return None;
        }
        let pics = &mut self.pictures;
        while let Ok((key, res)) = pics.rx.try_recv() {
            if pics.busy.as_ref() == Some(&key) {
                pics.busy = None;
            }
            let Some((_, pic)) = pics.shown.as_mut().filter(|(k, _)| *k == key) else { continue };
            match res {
                Some((pv, info)) => {
                    let img = egui::ColorImage::from_rgba_premultiplied([pv.w, pv.h], &pv.rgba);
                    pic.tex = Some(ctx.load_texture("picture-preview", img, picture_look()));
                    (pic.alpha, pic.moves) = (pv.alpha, pv.moves);
                    pic.info = Some(Arc::new(info));
                }
                None => pic.failed = true,
            }
        }
        let key: Key = (e.path.clone(), e.modified);
        if pics.shown.as_ref().map(|(k, _)| k) != Some(&key) {
            pics.shown = Some((key.clone(), Pic::default()));
        }
        let pic = pics.shown.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
        if let Some(tex) = pic.tex.as_ref().filter(|_| pic.moves && !crate::mac::reduce_motion()) {
            pics.player.take_if(|p| p.key != key);
            pics.player.get_or_insert_with(|| Player::new(key.clone())).step(ctx, tex);
        }
        if pic.tex.is_none() && !pic.failed && pics.busy.is_none() {
            pics.busy = Some(key.clone());
            let (tx, ctx2, window) = (pics.tx.clone(), ctx.clone(), ctx.viewport_id());
            let started = std::thread::Builder::new().name("picture".into()).spawn(move || {
                let res = imageinfo::load(&key.0, MAX_PX);
                let _ = tx.send((key, res));
                ctx2.request_repaint_of(window);
            });
            if started.is_err() {
                pics.busy = None;
                if let Some((_, p)) = pics.shown.as_mut() {
                    p.failed = true;
                }
            }
        }
        Some(pic)
    }

    /// Preview pane: the picture fitted into the pane. False if `e` is no picture
    /// macOS can read (the caller then shows the usual "no preview").
    pub(super) fn picture_preview(&mut self, ui: &mut Ui, e: &Entry) -> bool {
        let Some(pic) = self.picture(ui.ctx(), e) else { return false };
        if pic.failed {
            return false;
        }
        let (area, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        match &pic.tex {
            Some(tex) => {
                let r = fit(tex, pic.info.as_deref(), area.shrink(6.0).size(), area.center());
                paint_picture(ui, tex, r, pic.alpha);
                if resp.double_clicked() {
                    self.pending.push(Action::Open(e.path.clone()));
                }
            }
            None => {
                let r = Rect::from_center_size(area.center() - vec2(0.0, 20.0), vec2(128.0, 128.0));
                entry_icon(ui.painter(), r, e);
                egui::Spinner::new().size(18.0).paint_at(ui, Rect::from_center_size(r.center_bottom() + vec2(0.0, 24.0), vec2(18.0, 18.0)));
            }
        }
        true
    }
}

/// Rect for the picture: as large as fits into `max`, never larger than the
/// picture's own pixel size, centred on `center`.
fn fit(tex: &egui::TextureHandle, info: Option<&ImageInfo>, max: egui::Vec2, center: egui::Pos2) -> Rect {
    let px = tex.size_vec2();
    let own = match info {
        Some(i) if i.width > 0 && i.height > 0 => vec2(i.width as f32, i.height as f32),
        _ => px,
    };
    let scale = (max.x / px.x).min(max.y / px.y).min(own.x / px.x).max(0.01);
    Rect::from_center_size(center, (px * scale).round())
}

/// Picture with a thin frame; transparent pictures on a checkerboard.
fn paint_picture(ui: &Ui, tex: &egui::TextureHandle, r: Rect, alpha: bool) {
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    if alpha {
        let (light, darker) = if dark() {
            (Color32::from_gray(58), Color32::from_gray(44))
        } else {
            (Color32::from_gray(255), Color32::from_gray(226))
        };
        p.rect_filled(r, CornerRadius::ZERO, light);
        const SQ: f32 = 8.0;
        let (cols, rows) = ((r.width() / SQ).ceil() as i32, (r.height() / SQ).ceil() as i32);
        for y in 0..rows {
            for x in ((y & 1)..cols).step_by(2) {
                let min = r.min + vec2(x as f32 * SQ, y as f32 * SQ);
                p.rect_filled(Rect::from_min_size(min, vec2(SQ, SQ)), CornerRadius::ZERO, darker);
            }
        }
    }
    p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    ui.painter().rect_stroke(r.expand(0.5), CornerRadius::ZERO, Stroke::new(1.0_f32, c_border()), StrokeKind::Middle);
}

/// Details pane: the picture in place of the big icon (false: show the icon).
pub(super) fn details_picture(ui: &mut Ui, pic: Option<&Pic>, max_h: f32) -> bool {
    let Some((tex, pic)) = pic.and_then(|p| Some((p.tex.as_ref()?, p))) else { return false };
    let max = vec2(ui.available_width() - 4.0, max_h);
    let size = fit(tex, pic.info.as_deref(), max, pos2(0.0, 0.0)).size();
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_picture(ui, tex, r, pic.alpha);
    true
}

/// Details pane: sections "Bild", "Aufnahme" and the collapsed "Alle Metadaten".
pub(super) fn details_picture_info(ui: &mut Ui, info: &ImageInfo, label_w: f32) {
    section(ui, t("Bild"), "picgrid", &info.image, label_w);
    if !info.photo.is_empty() {
        section(ui, t("Aufnahme"), "photogrid", &info.photo, label_w);
    }
    if let Some((lat, lon)) = info.gps {
        ui.add_space(2.0);
        if ui.link(t("In Karten zeigen")).clicked() {
            let _ = open::that(format!("https://maps.apple.com/?ll={lat:.6},{lon:.6}&q={lat:.6},{lon:.6}"));
        }
    }
    if !info.all.is_empty() {
        ui.add_space(8.0);
        egui::CollapsingHeader::new(egui::RichText::new(t("Alle Metadaten")).strong().color(c_text()))
            .id_salt("allmeta")
            .default_open(false)
            .show(ui, |ui| {
                egui::Grid::new("allmetagrid").num_columns(2).spacing([8.0, 3.0]).striped(true).show(ui, |ui| {
                    for (k, v) in &info.all {
                        ui.label(egui::RichText::new(k).size(11.5).color(c_muted()));
                        ui.add(egui::Label::new(egui::RichText::new(v).size(11.5)).wrap());
                        ui.end_row();
                    }
                });
            });
    }
}

fn section(ui: &mut Ui, title: &str, id: &str, rows: &[(&'static str, String)], label_w: f32) {
    if rows.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.label(egui::RichText::new(title).strong().color(c_text()));
    ui.add_space(4.0);
    egui::Grid::new(id).num_columns(2).spacing([10.0, 6.0]).min_col_width(label_w).show(ui, |ui| {
        for (k, v) in rows {
            ui.label(egui::RichText::new(t(*k)).color(c_muted()));
            ui.add(egui::Label::new(v.as_str()).wrap());
            ui.end_row();
        }
    });
}

/// Width of the widest label, so all sections line up.
pub(super) fn label_width(ui: &Ui, labels: impl Iterator<Item = &'static str>) -> f32 {
    labels
        .map(|l| ui.painter().layout_no_wrap(t(l).to_string(), egui::TextStyle::Body.resolve(ui.style()), c_muted()).size().x)
        .fold(0.0, f32::max)
}

/// Long side of an icon-view thumbnail in pixels: the picture area of an
/// extra large icon is about 66 points, cropped from the middle on Retina.
const THUMB_PX: usize = 200;
/// Thumbnails kept as textures (about 120 KB each).
const THUMB_CACHE: usize = 300;
/// Threads decoding thumbnails.
const THUMB_WORKERS: usize = 3;

struct ThumbQueue {
    todo: Mutex<VecDeque<Key>>,
    ready: Condvar,
    closed: std::sync::atomic::AtomicBool,
}

/// Thumbnails of the pictures in the large icon views.
pub(super) struct Thumbs {
    /// Decoded thumbnails (None: not readable) with the pass they were last drawn in.
    cache: HashMap<PathBuf, (Option<SystemTime>, Option<egui::TextureHandle>, u64)>,
    /// Queued or being decoded.
    pending: HashSet<PathBuf>,
    /// Asked for in the current pass (still visible).
    wanted: HashSet<PathBuf>,
    pass: u64,
    queue: Arc<ThumbQueue>,
    tx: Sender<(Key, Option<Preview>)>,
    rx: Receiver<(Key, Option<Preview>)>,
    started: bool,
}

impl Default for Thumbs {
    fn default() -> Self {
        let (tx, rx) = channel();
        Thumbs {
            cache: HashMap::new(),
            pending: HashSet::new(),
            wanted: HashSet::new(),
            pass: 0,
            queue: Arc::new(ThumbQueue { todo: Mutex::new(VecDeque::new()), ready: Condvar::new(), closed: Default::default() }),
            tx,
            rx,
            started: false,
        }
    }
}

impl Thumbs {
    /// Thumbnail of `e` if it is decoded; otherwise queues it (`e` must be visible).
    pub(super) fn get(&mut self, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureHandle> {
        if !is_picture(e) {
            return None;
        }
        self.new_pass(ctx);
        self.wanted.insert(e.path.clone());
        if let Some((mtime, tex, used)) = self.cache.get_mut(&e.path) {
            if *mtime == e.modified {
                *used = self.pass;
                return tex.clone();
            }
        }
        if self.pending.insert(e.path.clone()) {
            self.start(ctx);
            self.queue.todo.lock().unwrap().push_back((e.path.clone(), e.modified));
            self.queue.ready.notify_one();
        }
        None
    }

    /// Once per pass: take finished thumbnails, forget queued pictures that are
    /// no longer visible (scrolled away, other folder), trim the cache.
    fn new_pass(&mut self, ctx: &egui::Context) {
        let pass = ctx.cumulative_pass_nr();
        if pass == self.pass {
            return;
        }
        self.pass = pass;
        while let Ok(((path, mtime), pv)) = self.rx.try_recv() {
            self.pending.remove(&path);
            let tex = pv.map(|pv| {
                let img = egui::ColorImage::from_rgba_premultiplied([pv.w, pv.h], &pv.rgba);
                let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                ctx.load_texture(format!("thumb:{}", path.display()), img, opts)
            });
            self.cache.insert(path, (mtime, tex, pass));
        }
        let wanted = std::mem::take(&mut self.wanted);
        let pending = &mut self.pending;
        self.queue.todo.lock().unwrap().retain(|(p, _)| {
            let keep = wanted.contains(p);
            if !keep {
                pending.remove(p);
            }
            keep
        });
        if self.cache.len() > THUMB_CACHE {
            let mut by_use: Vec<(u64, PathBuf)> = self.cache.iter().map(|(p, v)| (v.2, p.clone())).collect();
            by_use.sort_unstable_by_key(|(used, _)| *used);
            for (_, p) in by_use.into_iter().take(self.cache.len() - THUMB_CACHE * 3 / 4) {
                self.cache.remove(&p);
            }
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.started {
            return;
        }
        self.started = true;
        for i in 0..THUMB_WORKERS {
            let (queue, tx, ctx, window) = (self.queue.clone(), self.tx.clone(), ctx.clone(), ctx.viewport_id());
            let _ = std::thread::Builder::new().name(format!("thumbs-{i}")).spawn(move || loop {
                let key = {
                    let mut todo = queue.todo.lock().unwrap();
                    loop {
                        if let Some(k) = todo.pop_front() {
                            break k;
                        }
                        if queue.closed.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        todo = queue.ready.wait(todo).unwrap();
                    }
                };
                let pv = imageinfo::thumbnail(&key.0, THUMB_PX);
                if tx.send((key, pv)).is_err() {
                    return;
                }
                ctx.request_repaint_of(window);
            });
        }
    }
}

impl Drop for Thumbs {
    /// The window is gone: its threads end.
    fn drop(&mut self) {
        {
            // Under the lock: no thread is between looking and waiting.
            let mut todo = self.queue.todo.lock().unwrap();
            todo.clear();
            self.queue.closed.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.queue.ready.notify_all();
    }
}

/// File icon whose picture area shows the thumbnail instead of the drawn
/// mountain; the thumbnail fills that area (cropped to its shape).
pub(super) fn paint_thumb(p: &egui::Painter, tex: &egui::TextureHandle, r: Rect) {
    let area = icons::paper(p, r);
    let px = tex.size_vec2();
    // Small pictures (icons, buttons): own size, centred – enlarged they blur.
    if px.x <= area.width() && px.y <= area.height() {
        p.image(tex.id(), Rect::from_center_size(area.center(), px), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        return;
    }
    let (aw, ah) = (area.width() / px.x, area.height() / px.y);
    // Part of the texture with the area's aspect ratio, centred.
    let uv = if aw > ah {
        let h = ah / aw;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    } else {
        let w = aw / ah;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    };
    p.image(tex.id(), area, uv, Color32::WHITE);
}
