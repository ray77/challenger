//! The Challenger window: tabs, address bar, command bar, navigation pane,
//! file list (details / icons), details pane, status bar and dialogs.

#[allow(unused_imports)]
use crate::i18n::{t, tf};
use crate::copyjob::JobKind;
use crate::fsops::{self, Entry, Kind};
use crate::icons::{self, Dir, ACCENT};
use crate::volumes;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Margin, PointerButton, Rect, Sense,
    Stroke, StrokeKind, Ui,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

mod admin_ui;
mod drag;
mod film;
mod fold;
mod hex_ui;
mod image_ui;
mod licenses;
mod long_name;
#[allow(dead_code)] // the lab uses all of it
mod motion;
mod open_ui;
mod glass;
mod picture;
mod pointer;
mod popup;
mod progress_ui;
mod remote_ui;
mod settings_ui;
#[allow(dead_code)] // the lab uses all of it
mod switch;
mod take_out;
mod term;
mod term_files;
mod term_look;
mod term_ui;
mod unfold;
mod update_ui;
mod view_icon;
mod windows;
pub use windows::Windows;

static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}
fn pick(d: (u8, u8, u8), l: (u8, u8, u8)) -> Color32 {
    let (r, g, b) = if dark() { d } else { l };
    Color32::from_rgb(r, g, b)
}
/// Window chrome behind the ribbon tabs.
fn c_tab() -> Color32 {
    pick((25, 25, 25), (255, 255, 255))
}
/// Ribbon body, status bar.
fn c_bar() -> Color32 {
    pick((43, 43, 43), (240, 242, 245))
}
/// Content, navigation pane, address field.
fn c_bg() -> Color32 {
    pick((25, 25, 25), (255, 255, 255))
}
fn c_border() -> Color32 {
    pick((62, 62, 62), (160, 166, 174))
}
fn c_hover() -> Color32 {
    pick((50, 50, 50), (217, 236, 255))
}
fn c_sel() -> Color32 {
    pick((68, 68, 68), (187, 222, 251))
}
fn c_sel_border() -> Color32 {
    pick((110, 110, 110), (38, 120, 200))
}
fn c_text() -> Color32 {
    pick((255, 255, 255), (0, 0, 0))
}
fn c_muted() -> Color32 {
    pick((170, 170, 170), (68, 68, 68))
}
/// Links and highlighted info text (dark blue on light, light blue on dark).
fn c_link() -> Color32 {
    pick((96, 180, 245), (0, 90, 180))
}
/// Every second row in "alternating rows" mode: a little lighter (dark mode) or darker (light mode).
fn c_stripe() -> Color32 {
    pick((36, 36, 36), (242, 244, 247))
}
fn c_disabled() -> Color32 {
    pick((100, 100, 100), (140, 140, 140))
}
const ROW_H: f32 = 26.0;

#[derive(Clone, PartialEq, Debug)]
pub enum Loc {
    Home,
    ThisPc,
    Dir(PathBuf),
    /// A folder on a server or on a drive read by Challenger (image or
    /// device): connection, its display name, POSIX path.
    Remote { conn: u32, server: String, path: String, kind: RemoteKind },
}

/// What a `Loc::Remote` is on: a server, or a drive under "Dieser Rechner".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RemoteKind {
    Server,
    /// A disk image file opened in Challenger.
    Image,
    /// A drive macOS did not mount, read by Challenger.
    Device,
}

impl Loc {
    fn title(&self) -> String {
        match self {
            Loc::Home => t("Schnellzugriff").into(),
            Loc::ThisPc => t("Dieser Rechner").into(),
            Loc::Dir(p) => display_name(p),
            Loc::Remote { server, path, .. } => {
                if path == "/" || path.is_empty() {
                    server.clone()
                } else {
                    crate::mac::nfc(crate::remote::file_name(path))
                }
            }
        }
    }
    fn path(&self) -> Option<&Path> {
        match self {
            Loc::Dir(p) => Some(p),
            _ => None,
        }
    }
}

fn display_name(p: &Path) -> String {
    if p == Path::new("/") {
        return "Macintosh HD".into();
    }
    if p == Path::new(APPLICATIONS) {
        return t("Programme").into();
    }
    if let Some(t) = fsops::trash_dir() {
        if p == t {
            return crate::i18n::t("Papierkorb").into();
        }
    }
    if let Some((name, _)) = known_folders().into_iter().find(|(_, kp)| kp == p) {
        return name.to_string();
    }
    if p.file_name().is_some() { fsops::shown_name(p) } else { fsops::shown_path(p) }
}

/// The Mac's programs folder; shown as "Programme" like Finder does.
const APPLICATIONS: &str = "/Applications";

fn known_folders() -> Vec<(&'static str, PathBuf)> {
    let mut v = Vec::new();
    let add = |v: &mut Vec<(&'static str, PathBuf)>, n: &'static str, p: Option<PathBuf>| {
        if let Some(p) = p {
            if p.is_dir() && !v.iter().any(|(_, q)| q == &p) {
                v.push((n, p));
            }
        }
    };
    add(&mut v, "Desktop", dirs::desktop_dir());
    add(&mut v, "Downloads", dirs::download_dir());
    add(&mut v, t("Dokumente"), dirs::document_dir());
    add(&mut v, t("Bilder"), dirs::picture_dir());
    add(&mut v, t("Musik"), dirs::audio_dir());
    add(&mut v, "Videos", dirs::video_dir());
    v
}

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Name,
    Date,
    Type,
    Size,
    Created,
    Status,
}

impl Col {
    fn label(self) -> &'static str {
        match self {
            Col::Name => "Name",
            Col::Date => t("Änderungsdatum"),
            Col::Type => t("Typ"),
            Col::Size => t("Größe"),
            Col::Created => t("Erstelldatum"),
            Col::Status => "Status",
        }
    }
}

/// One column of the details view: which data, how wide, shown or not.
#[derive(Clone, Copy)]
struct ColState {
    col: Col,
    width: f32,
    visible: bool,
}

fn default_columns() -> Vec<ColState> {
    vec![
        ColState { col: Col::Name, width: 380.0, visible: true },
        ColState { col: Col::Status, width: 70.0, visible: true },
        ColState { col: Col::Date, width: 160.0, visible: true },
        ColState { col: Col::Type, width: 170.0, visible: true },
        ColState { col: Col::Size, width: 110.0, visible: true },
        ColState { col: Col::Created, width: 160.0, visible: false },
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum ViewMode {
    Details,
    List,
    Icons(f32),
    Tiles,
    Content,
}

#[derive(Clone, Copy, PartialEq)]
enum RibbonTab {
    Start,
    Share,
    View,
}

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Preview,
    Details,
    Terminal,
}

struct Tab {
    loc: Loc,
    back: Vec<Loc>,
    fwd: Vec<Loc>,
    entries: Vec<Entry>,
    error: Option<String>,
    selected: HashSet<PathBuf>,
    /// Fixed end of a Shift selection (position in the shown list).
    anchor: Option<usize>,
    /// Item the arrow keys move from (the moving end of a Shift selection).
    cursor: Option<usize>,
    search: String,
    search_active: bool,
    addr_edit: Option<String>,
    /// Server tab: listing requested, answer not there yet (request token).
    loading: Option<u64>,
    /// Server tab: select these after the next listing (bool: and rename).
    select_after: Option<(Vec<PathBuf>, bool)>,
}

impl Tab {
    fn new(loc: Loc) -> Self {
        Tab {
            loc,
            back: vec![],
            fwd: vec![],
            entries: vec![],
            error: None,
            selected: HashSet::new(),
            anchor: None,
            cursor: None,
            search: String::new(),
            search_active: false,
            addr_edit: None,
            loading: None,
            select_after: None,
        }
    }
}

/// Asks for the password of an encrypted archive.
struct PasswordAsk {
    archive: PathBuf,
    text: String,
    /// The last try was wrong.
    wrong: bool,
    focus: bool,
}

struct CompressDialog {
    dir: PathBuf,
    paths: Vec<PathBuf>,
    name: String,
    format: crate::compress::Format,
    win: bool,
    remember: bool,
    focus: bool,
}

#[derive(Clone)]
struct Clip {
    paths: Vec<PathBuf>,
    cut: bool,
    /// Items from a server: (connection, items) – pasting downloads them.
    remote: Option<(u32, Vec<crate::remote::transfer::RemoteItem>)>,
}

/// Where dragged files can be dropped.
#[derive(Clone, PartialEq, Debug)]
enum DropDest {
    /// A folder on the Mac (an item, a folder in the navigation pane, the open folder).
    Dir(PathBuf),
    /// "Papierkorb" in the navigation pane.
    Trash,
    /// The preview or details pane: like the open folder (this one), and what is there is shown.
    Pane(PathBuf),
    /// The terminal: gets the paths.
    Terminal,
    /// A folder of a connection: the open one, one in the list, a drive in the navigation pane (upload).
    Remote(u32, String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum DropOp {
    Move,
    Copy,
    Trash,
    Upload,
    /// Only selected, so that the pane shows it.
    Show,
    /// Its path is typed into the terminal.
    Type,
}

struct Rename {
    path: PathBuf,
    text: String,
    focus: bool,
}

struct Confirm {
    paths: Vec<PathBuf>,
    permanent: bool,
    /// Why not to the trash: the volume has none.
    no_trash: Option<String>,
    /// Drawn in an earlier frame: only then do Enter / Escape count (the Enter
    /// that confirmed the first question must not confirm deleting for good).
    shown: bool,
}

/// What became of items to delete.
#[derive(Default)]
struct Deleted {
    errors: Vec<String>,
    /// Challenger may not delete them (they belong to the system or another
    /// user, e.g. an app from the App Store: `admin_ui` offers the administrator).
    denied: Vec<PathBuf>,
    /// Moved to the trash (original place, item in the trash), for undo.
    moved: Vec<(PathBuf, PathBuf)>,
    /// Their volume has no trash (network drives).
    no_trash: Vec<PathBuf>,
}

/// Targets of "Senden an" (like Windows' "Send to").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SendTarget {
    Mail,
    #[allow(dead_code)]
    AirDrop,
    #[allow(dead_code)]
    Messages,
    Desktop,
    DesktopAlias,
    Zip,
}

/// Renaming several items at once (like Finder's "Umbenennen" for a selection).
#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchMode {
    Replace,
    Add,
    Format,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumberStyle {
    Index,
    Counter,
    Date,
}

struct BatchRename {
    paths: Vec<PathBuf>,
    mode: BatchMode,
    find: String,
    replace: String,
    add: String,
    add_before: bool,
    style: NumberStyle,
    base: String,
    start: String,
    num_before: bool,
    focus: bool,
}

impl BatchRename {
    /// New names for all items (same order as `paths`).
    fn new_names(&self) -> Vec<String> {
        let start: u64 = self.start.trim().parse().unwrap_or(1);
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        self.paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = fsops::shown_name(p);
                // Folders and files without extension: the whole name is the "name".
                let (stem, ext) = match (p.is_dir(), name.rfind('.')) {
                    (false, Some(k)) if k > 0 => (name[..k].to_string(), name[k..].to_string()),
                    _ => (name.clone(), String::new()),
                };
                match self.mode {
                    BatchMode::Replace => {
                        if self.find.is_empty() {
                            name
                        } else {
                            name.replace(&self.find, &self.replace)
                        }
                    }
                    BatchMode::Add => {
                        if self.add_before {
                            format!("{}{stem}{ext}", self.add)
                        } else {
                            format!("{stem}{}{ext}", self.add)
                        }
                    }
                    BatchMode::Format => {
                        let n = start + i as u64;
                        let num = match self.style {
                            NumberStyle::Index => n.to_string(),
                            NumberStyle::Counter => format!("{n:05}"),
                            NumberStyle::Date => format!("{today} {n}"),
                        };
                        // Empty "Eigenes Format": every item keeps its own name and
                        // just gets the number (FILE → FILE 1, BILD → BILD 2 …).
                        let base = if self.base.trim().is_empty() { stem.as_str() } else { self.base.trim() };
                        let core = if self.num_before {
                            format!("{num} {base}")
                        } else {
                            format!("{base} {num}")
                        };
                        format!("{core}{ext}")
                    }
                }
            })
            .collect()
    }
}

enum Action {
    Navigate(Loc),
    NavigateNewTab(Loc),
    /// Show these items selected in their folder ("Show in Finder"); bool = may reuse the current tab.
    Reveal(Vec<PathBuf>, bool),
    /// Opens a disk image as a drive in Challenger ("In Challenger einbinden").
    MountImage(PathBuf),
    Open(PathBuf),
    /// The marked files together (`marked_files`).
    OpenAll(Vec<PathBuf>),
    /// Open with this or the default program, even archives (which "Open" unpacks).
    OpenWithApp(Vec<PathBuf>, Option<PathBuf>),
    /// "Andere App …": asks for the app.
    OpenWithOther(Vec<PathBuf>),
    /// "Standard-App ändern …": Eigenschaften with the list of apps unfolded.
    ChangeApp,
    /// Unpack these archives, each into a folder next to it.
    Extract(Vec<PathBuf>),
    Back,
    Forward,
    Up,
    Refresh,
    NewFolder,
    NewTextFile,
    Cut,
    Copy,
    Paste,
    Rename,
    Undo,
    Delete(bool),
    SelectAll,
    SelectNone,
    InvertSelection,
    NewTab,
    CloseTab(usize),
    SwitchTab(usize),
    Properties,
    CopyPath,
    Sort(Col),
    RunSearch,
    ClearSearch,
    TogglePin(PathBuf),
    TransferTo(PathBuf, bool),
    SendTo(SendTarget),
    Zip,
    HistoryJump(i32),
    NewWindow,
    Eject(PathBuf),
}

pub struct ChallengerApp {
    /// This window's number (`windows.rs`); 0 is the first one.
    win: u32,
    /// Closed, but still at work; then gone for good.
    closing: bool,
    gone: bool,
    /// State of `windows::Common` this window knows.
    common_rev: u64,
    common_seen: HashMap<String, String>,
    /// Test aid: the screenshot is taken of the window with this number.
    shot_for_window: Option<(u32, PathBuf)>,
    tabs: Vec<Tab>,
    active: usize,
    sort: (Col, bool),
    view: ViewMode,
    show_hidden: bool,
    show_nav: bool,
    pane: Option<Pane>,
    /// What the pane on the right shows, also while it goes away.
    pane_shown: Pane,
    columns: Vec<ColState>,
    col_drag: Option<usize>,
    ribbon_tab: RibbonTab,
    ribbon_open: bool,
    show_help: bool,
    show_about: bool,
    /// The window with the licenses of the built-in libraries: the one shown.
    licenses: Option<usize>,
    update: Option<update_ui::UpdateUi>,
    pinned: Vec<PathBuf>,
    checkboxes: bool,
    zip_format: crate::compress::Format,
    zip_win: bool,
    zip_ask: bool,
    compress_dialog: Option<CompressDialog>,
    batch_rename: Option<BatchRename>,
    compress_job: Option<crate::compress::Job>,
    /// Archives to pack after that one: folder, items, name, format, for Windows.
    compress_queue: progress_ui::Queue<(PathBuf, Vec<PathBuf>, String, crate::compress::Format, bool)>,
    /// Unpacking: the running job, archives waiting for it, the password question.
    extract_job: Option<crate::extract::Job>,
    extract_queue: progress_ui::Queue<PathBuf>,
    extract_pw: Option<PasswordAsk>,
    /// Copying / moving (paste, drop) and deleting for good on the Mac: the
    /// running job and the ones waiting for it (items, target folder).
    copy_job: Option<crate::copyjob::Job>,
    copy_queue: progress_ui::Queue<(Vec<PathBuf>, PathBuf, JobKind)>,
    /// Volumes that turned out to have no trash (`fsops::volume_of`): the next
    /// delete there asks for deleting for good right away.
    no_trash: HashSet<String>,
    /// The progress window is open.
    progress_shown: bool,
    props_size: egui::Vec2,
    props_delta: Option<egui::Vec2>,
    /// Height the properties content needs (measured last frame): the window is
    /// always exactly this high – never empty space below the content.
    props_fit_h: f32,
    last_title: String,
    /// Scroll this item into view (e.g. a new folder) on the next frame.
    scroll_to: Option<PathBuf>,
    /// Scroll only as far as needed to show `scroll_to` (arrow keys) instead of centring it.
    scroll_keep: bool,
    /// … without gliding there (the view has just changed).
    scroll_at_once: bool,
    /// The view of the last frame.
    view_drawn: ViewMode,
    striped: bool,
    /// Full Disk Access was asked for once (never asked again automatically).
    fda_asked: bool,
    /// What Cmd+Z / Ctrl+Z undoes, newest last.
    undo: Vec<UndoStep>,
    /// Item whose long press already started renaming (until the button is released).
    long_press_done: Option<PathBuf>,
    long_press_target: Option<PathBuf>,
    /// This mouse press already started dragging the items (until the button is released).
    drag_this_press: bool,
    /// Items being dragged out of the window; the folder is reloaded (or they go
    /// to the Trash) when the drag ends.
    drag_paths: Vec<PathBuf>,
    /// Files dragged out of an image drive: where they come from (until the next drag).
    drag_home: Option<take_out::Home>,
    /// Test runs: the frame in which the button goes down for the next drag, and in which that started.
    shot_press: u32,
    shot_dragged: Option<u32>,
    /// Items of image drives being put into files, for a drag or the clipboard.
    taking_out: Vec<take_out::TakeOut>,
    /// The drag of our items ended with this operation (crate::mac::DRAG_*).
    drag_end: Option<usize>,
    /// Places where dragged files can be dropped (with the icon of what takes them, or
    /// `Rect::NOTHING`), collected while drawing this frame.
    drop_zones: Vec<(Rect, Rect, DropDest)>,
    /// The card that follows the pointer while files are dragged over the window, what it shows; the
    /// icon of the item the mouse button went down on, where our drag came from and what it carries
    /// (dimmed while it is away).
    drag_fx: drag::Drag,
    drag_card: Option<drag::Card>,
    press_icon: Option<Rect>,
    drag_origin: Option<egui::Pos2>,
    /// Test aid: the README's films.
    film: Option<film::Film>,
    drag_set: HashSet<PathBuf>,
    /// They were, a moment ago; how far they are dimmed (0..1).
    drag_left: HashSet<PathBuf>,
    drag_dim: f32,
    /// The folder in the navigation pane or file in the terminal the mouse was pressed on; it is
    /// only copied.
    side_press: Option<(PathBuf, bool)>,
    /// What the dragged files would land in now, and the frame that glides there (how visible).
    drop_mark: Option<Rect>,
    /// Where the pointer is while files are dragged over the window.
    dnd_at: Option<egui::Pos2>,
    drop_frame: Option<(Rect, f32)>,
    /// The windows inside this one (questions, settings …) opening and closing.
    pops: popup::Pops,
    /// Files are dragged over the window (or dropped) in this frame.
    dnd_hover: bool,
    /// The dragged paths as reported and as spelled on disk.
    dnd_paths: (Vec<PathBuf>, Vec<PathBuf>),
    /// Clipboard change count when `clip` was set: a newer one means something
    /// was copied elsewhere since (e.g. files in Finder).
    clip_change: Option<isize>,
    /// The clipboard holds files – checked at most once a second (for the Paste buttons).
    pb_files: (std::time::Instant, bool),
    /// The "Festplattenvollzugriff" helper window is open.
    fda_dialog: bool,
    /// Settings window ("Einstellungen …", `settings_ui.rs`) and its tab.
    show_settings: bool,
    settings_tab: settings_ui::SettingsTab,
    /// Challenger is the Mac's file viewer (read when the settings window opens).
    viewer_on: bool,
    /// Double-click on a folder on the desktop opens Challenger (needs Accessibility).
    desktop_folders: bool,
    show_ext: bool,
    copy_text: Option<String>,
    clip: Option<Clip>,
    rename: Option<Rename>,
    confirm: Option<Confirm>,
    error: Option<String>,
    /// The error shown in the last frame: Enter / Escape only close an error
    /// that was already on screen (else the Enter that confirmed a dialog
    /// closes the error it caused in the same frame, unseen).
    error_shown: Option<String>,
    props: Option<(Entry, Vec<PathBuf>, SizeJob)>,
    /// "Öffnen mit:" in the Eigenschaften window (files only).
    app_row: Option<open_ui::AppRow>,
    opening: open_ui::Opening,
    /// Branches of the navigation pane opening and closing.
    unfolding: unfold::Unfolding,
    /// The mouse pointer over the files of an old computer's disk, and where the files are.
    pointer: pointer::Pointer,
    files_rect: Rect,
    /// Volumes being ejected: the error, if it did not work.
    ejecting: Vec<(PathBuf, std::sync::mpsc::Receiver<Option<String>>)>,
    recent: Vec<PathBuf>,
    /// The folder noted last in the list for the Dock menu (`RECENT_DIRS`).
    noted_dir: Option<PathBuf>,
    recent_files: Vec<Entry>,
    tree_cache: HashMap<PathBuf, Vec<PathBuf>>,
    expanded: HashSet<PathBuf>,
    drives: Vec<fsops::Drive>,
    pending: Vec<Action>,
    screenshot: Option<PathBuf>,
    frame: u32,
    frame_count: u32,
    /// Started with `--hidden` (login item): no window, as after the close button.
    pub start_hidden: bool,
    /// The wordmark, by its width in pixels (`logo`).
    logo: Vec<(u32, egui::TextureHandle)>,
    nav_width: f32,
    terminal: term_ui::TermPane,
    terminal_width: f32,
    window_size: Option<(f32, f32)>,
    saved_settings: String,
    last_poll: std::time::Instant,
    dir_stamp: Option<(PathBuf, Option<std::time::SystemTime>, usize)>,
    /// Folders listed before, with the folder's change time at that moment:
    /// going back to an unchanged folder is instant (big win on a NAS).
    dir_cache: HashMap<PathBuf, (std::time::SystemTime, Vec<Entry>)>,
    /// Next reload may use dir_cache (navigation); own changes always re-read.
    prefer_cache: bool,
    shot_requested: bool,
    /// Open server connections and image drives ("Server, Images und USB" in the navigation pane).
    conns: Vec<crate::remote::conn::Conn>,
    /// Image drive to show in the tab once it is open (see `on_connected`).
    drive_to_show: Option<u32>,
    /// The folder to show on that drive (opened again to write or read).
    drive_path: Option<String>,
    /// "Schreiben erlauben" question (`image_ui`).
    write_ask: Option<image_ui::WriteAsk>,
    /// To copy into a drive as soon as it is open again, to write (`put_into`).
    put_when_open: Option<(u32, image_ui::Put)>,
    /// Files open in the hex editor (`hex_ui`).
    hex: Vec<hex_ui::HexEditor>,
    /// Images being probed / asking for a password (`image_ui`).
    mounting: Vec<image_ui::Mounting>,
    image_pw: Option<image_ui::ImagePassword>,
    /// "Laufwerk mit Challenger lesen …" (`image_ui`).
    device_picker: Option<image_ui::DevicePicker>,
    /// Deleting with an administrator's password (`admin_ui`).
    admin_ask: Option<admin_ui::AdminAsk>,
    next_conn: u32,
    /// Saved servers (server.txt; passwords in the keychain).
    servers: Vec<crate::remote::config::Server>,
    server_mgr: Option<remote_ui::ServerMgr>,
    transfers: Vec<crate::remote::transfer::Job>,
    remote_ops: Vec<remote_ui::RemoteOp>,
    /// Picture shown in the preview / details pane (decoded in the background).
    pictures: picture::Pictures,
    /// Thumbnails for the large icon views.
    thumbs: picture::Thumbs,
}

impl ChallengerApp {
    /// Once, before the first window: language, colours and fonts.
    pub fn setup(ctx: &egui::Context) {
        let saved = load_settings();
        if let Some(l) = saved.get("lang").and_then(|v| crate::i18n::LangSetting::from_key(v)) {
            crate::i18n::set(l);
        }
        if let Some(d) = saved.get("dark") {
            DARK.store(d == "1", std::sync::atomic::Ordering::Relaxed);
        }
        // Test aid: CHALLENGER_SHOT_MINI shows the progress window folded.
        let mini = saved.get("progress_mini").is_some_and(|v| v == "1") || std::env::var_os("CHALLENGER_SHOT_MINI").is_some();
        progress_ui::MINI.store(mini, std::sync::atomic::Ordering::Relaxed);
        setup_style(ctx);
        ctx.set_fonts(fonts());
        // Test aid: CHALLENGER_SHOT_ZOOM=0.5 draws a Retina window with one pixel per point,
        // like a screen without Retina.
        if let Some(z) = std::env::var("CHALLENGER_SHOT_ZOOM").ok().and_then(|v| v.parse::<f32>().ok()) {
            ctx.set_zoom_factor(z);
        }
        *RECENT_DIRS.lock().unwrap() = load_recent_dirs();
        publish_recent_dirs();
    }

    /// The window with number `win`.
    pub fn new(win: u32, start: Option<PathBuf>, screenshot: Option<PathBuf>) -> Self {
        let saved = load_settings();
        // Test aid: CHALLENGER_SHOT_WINDOW=n takes the screenshot of window n instead of the first.
        let other = std::env::var("CHALLENGER_SHOT_WINDOW").ok().and_then(|v| v.parse::<u32>().ok()).filter(|n| win == 0 && *n > 0);
        let (screenshot, shot_for_window) = match other {
            Some(n) => (None, screenshot.map(|p| (n, p))),
            None => (screenshot, None),
        };
        let loc = match start {
            Some(p) if p.as_os_str() == "Dieser Rechner" || p.as_os_str() == "Dieser PC" => Loc::ThisPc,
            Some(p) if p.is_dir() => Loc::Dir(std::fs::canonicalize(&p).unwrap_or(p)),
            _ => Loc::Home,
        };
        let mut app = ChallengerApp {
            win,
            closing: false,
            gone: false,
            common_rev: 0,
            common_seen: HashMap::new(),
            shot_for_window,
            tabs: vec![Tab::new(loc)],
            active: 0,
            sort: (Col::Name, true),
            view: ViewMode::Details,
            show_hidden: false,
            show_nav: true,
            pane: None,
            pane_shown: Pane::Preview,
            columns: default_columns(),
            col_drag: None,
            ribbon_tab: RibbonTab::View,
            ribbon_open: true,
            show_help: false,
            show_about: false,
            licenses: None,
            update: None,
            pinned: load_pins(),
            checkboxes: false,
            zip_format: crate::compress::Format::Zip,
            zip_win: true,
            zip_ask: true,
            compress_dialog: None,
            batch_rename: None,
            fda_asked: false,
            undo: Vec::new(),
            long_press_done: None,
            long_press_target: None,
            drag_this_press: false,
            drag_paths: vec![],
            drag_home: None,
            shot_press: 40,
            shot_dragged: None,
            taking_out: vec![],
            drag_end: None,
            drop_zones: vec![],
            drag_fx: drag::Drag::default(),
            drag_card: None,
            press_icon: None,
            drag_origin: None,
            film: screenshot.as_deref().filter(|_| win == 0).and_then(film::Film::from_env),
            drag_set: HashSet::new(),
            drag_left: HashSet::new(),
            drag_dim: 0.0,
            side_press: None,
            drop_mark: None,
            dnd_at: None,
            drop_frame: None,
            pops: popup::Pops::default(),
            dnd_hover: false,
            dnd_paths: (vec![], vec![]),
            clip_change: None,
            pb_files: (std::time::Instant::now() - std::time::Duration::from_secs(10), false),
            fda_dialog: false,
            show_settings: false,
            settings_tab: Default::default(),
            viewer_on: false,
            desktop_folders: false,
            compress_job: None,
            extract_job: None,
            extract_queue: Default::default(),
            copy_job: None,
            copy_queue: Default::default(),
            compress_queue: Default::default(),
            no_trash: Default::default(),
            progress_shown: false,
            extract_pw: None,
            props_size: vec2(520.0, 520.0),
            props_delta: None,
            props_fit_h: 0.0,
            last_title: String::new(),
            scroll_to: None,
            scroll_keep: false,
            scroll_at_once: false,
            view_drawn: ViewMode::Details,
            striped: false,
            show_ext: true,
            copy_text: None,
            clip: None,
            rename: None,
            confirm: None,
            error: None,
            error_shown: None,
            props: None,
            app_row: None,
            opening: Default::default(),
            ejecting: vec![],
            unfolding: unfold::Unfolding::new(unfold::Effect::Cascade, 0.28),
            pointer: pointer::Pointer::new(pointer::POINTER),
            files_rect: Rect::NOTHING,
            recent: vec![],
            noted_dir: None,
            recent_files: vec![],
            tree_cache: HashMap::new(),
            expanded: HashSet::new(),
            drives: fsops::drives(),
            pending: vec![],
            screenshot,
            frame: 0,
            frame_count: 0,
            start_hidden: false,
            logo: Vec::new(),
            nav_width: 250.0,
            terminal: Default::default(),
            terminal_width: 470.0,
            window_size: None,
            saved_settings: String::new(),
            last_poll: std::time::Instant::now(),
            dir_stamp: None,
            dir_cache: HashMap::new(),
            prefer_cache: false,
            shot_requested: false,
            conns: vec![],
            drive_to_show: None,
            drive_path: None,
            write_ask: None,
            hex: vec![],
            put_when_open: None,
            mounting: vec![],
            image_pw: None,
            device_picker: None,
            admin_ask: None,
            next_conn: 1,
            servers: crate::remote::config::load(&remote_ui::servers_file()),
            server_mgr: None,
            transfers: vec![],
            remote_ops: vec![],
            pictures: Default::default(),
            thumbs: Default::default(),
        };
        app.expanded.insert(PathBuf::from("::quick"));
        app.expanded.insert(PathBuf::from(remote_ui::MOUNTED));
        app.apply_settings(&saved);
        app.saved_settings = app.settings_text();
        app.common_seen = app.common_settings();
        app.load_recent_files();
        app.reload(0);
        app
    }

    /// Remembers the folder the active tab shows (for the Dock menu).
    fn note_recent_dir(&mut self) {
        let Loc::Dir(p) = &self.tab().loc else { return };
        if self.noted_dir.as_ref() == Some(p) {
            return;
        }
        let p = p.clone();
        self.noted_dir = Some(p.clone());
        {
            let mut list = RECENT_DIRS.lock().unwrap();
            list.retain(|x| x != &p);
            list.insert(0, p);
            list.truncate(10);
            if self.screenshot.is_none() {
                save_recent_dirs(&list);
            }
        }
        publish_recent_dirs();
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn load_recent_files(&mut self) {
        let mut files: Vec<Entry> = Vec::new();
        for (_, dir) in known_folders() {
            if let Ok(list) = fsops::read_dir(&dir) {
                files.extend(list.into_iter().filter(|e| !e.is_dir && !e.hidden));
            }
        }
        files.sort_by(|a, b| b.modified.cmp(&a.modified));
        files.truncate(25);
        self.recent_files = files;
    }

    fn reload(&mut self, idx: usize) {
        let show_hidden = self.show_hidden;
        let sort = self.sort;
        let prefer_cache = std::mem::take(&mut self.prefer_cache);
        let tab = &mut self.tabs[idx];
        tab.error = None;
        tab.search_active = false;
        if matches!(tab.loc, Loc::Remote { .. }) {
            self.reload_remote(idx);
            return;
        }
        tab.loading = None;
        let cache = &mut self.dir_cache;
        match &tab.loc {
            Loc::Dir(p) => match list_dir_cached(cache, p, prefer_cache) {
                Ok(list) => {
                    tab.entries = list.into_iter().filter(|e| show_hidden || !e.hidden).collect();
                }
                Err(e) => {
                    tab.entries.clear();
                    tab.error = Some(tf("Auf \"{}\" kann nicht zugegriffen werden.\n{}", &[&p.display(), &e]));
                }
            },
            _ => tab.entries.clear(),
        }
        sort_entries(&mut tab.entries, sort);
        let existing: HashSet<PathBuf> = tab.entries.iter().map(|e| e.path.clone()).collect();
        tab.selected.retain(|p| existing.contains(p));
        self.tree_cache.clear();
    }

    fn navigate(&mut self, loc: Loc) {
        if let Loc::Dir(p) = &loc {
            if !p.is_dir() {
                self.error = Some(tf("\"{}\" wurde nicht gefunden.", &[&p.display()]));
                return;
            }
        }
        let tab = self.tab_mut();
        if tab.loc != loc {
            let old = std::mem::replace(&mut tab.loc, loc);
            tab.back.push(old);
            tab.fwd.clear();
        }
        tab.selected.clear();
        tab.anchor = None;
        tab.cursor = None;
        tab.search.clear();
        tab.addr_edit = None;
        self.prefer_cache = true;
        self.rename = None;
        let a = self.active;
        self.reload(a);
    }

    /// Opens the folder of `items` and selects them (like "Show in Finder").
    /// A tab that already shows the folder is reused; otherwise the current
    /// tab (`here`) or a new tab.
    fn reveal(&mut self, items: Vec<PathBuf>, here: bool) {
        let Some(first) = items.first() else { return };
        let Some(dir) = first.parent().map(|p| p.to_path_buf()) else {
            self.navigate(Loc::Dir(first.clone()));
            return;
        };
        let loc = Loc::Dir(dir);
        if let Some(i) = self.tabs.iter().position(|t| t.loc == loc) {
            self.active = i;
            self.reload(i);
        } else if here {
            self.navigate(loc);
        } else {
            self.handle(Action::NavigateNewTab(loc));
        }
        if !self.show_hidden && items.iter().any(|p| p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(false)) {
            self.show_hidden = true;
            let a = self.active;
            self.reload(a);
        }
        let tab = self.tab_mut();
        tab.selected = items.iter().filter(|p| p.parent() == first.parent()).cloned().collect();
        tab.search.clear();
        tab.anchor = None;
        tab.cursor = None;
        self.scroll_to = Some(first.clone());
        let tab = self.tab();
        let shown = tab.entries.iter().filter(|e| tab.selected.contains(&e.path)).count();
        crate::mac::ae_log(&format!("reveal in {:?}, tab {}, {} of {} selected and listed", tab.loc, self.active, shown, items.len()), &items);
    }

    /// Files copied elsewhere since Challenger's own "Kopieren" (e.g. in Finder)
    /// become the clipboard for "Einfügen".
    fn clip_from_pasteboard(&mut self) {
        let now = crate::mac::pasteboard_change_count();
        if self.clip_change == Some(now) {
            return;
        }
        let files = crate::mac::pasteboard_files();
        if !files.is_empty() {
            // Cut in another window of Challenger?
            let cut = windows::CUT.lock().unwrap().as_ref().filter(|(n, _)| *n == now).map(|(_, p)| p.clone());
            self.clip = Some(Clip { cut: cut.is_some(), paths: cut.unwrap_or(files), remote: None });
            self.clip_change = Some(now);
        }
    }

    /// Something to paste: Challenger's clipboard or files copied in another program.
    fn can_paste(&mut self) -> bool {
        if self.clip.is_some() {
            return true;
        }
        if self.pb_files.0.elapsed() > std::time::Duration::from_secs(1) {
            self.pb_files = (std::time::Instant::now(), crate::mac::pasteboard_has_files());
        }
        self.pb_files.1
    }

    /// "Einfügen" into the open folder (on the Mac or a server).
    fn paste_here(&mut self) {
        if let Some((conn, dir)) = self.remote_here() {
            self.remote_paste(conn, dir);
            return;
        }
        let Some(dir) = self.tab().loc.path().map(|p| p.to_path_buf()) else { return };
        if self.paste_from_remote(&dir) {
            return;
        }
        let Some(clip) = self.clip.take() else { return };
        self.start_job(clip.paths.clone(), dir, if clip.cut { JobKind::Move } else { JobKind::Copy });
        if !clip.cut {
            self.clip = Some(clip);
        }
    }

    /// Copies / moves / deletes in the background (one job at a time, the
    /// others wait); `copy_dialogs` shows it and reloads when it is done.
    fn start_job(&mut self, srcs: Vec<PathBuf>, dir: PathBuf, kind: JobKind) {
        if srcs.is_empty() {
            return;
        }
        if self.copy_job.is_some() {
            self.copy_queue.push_back((srcs, dir, kind));
        } else {
            self.copy_job = Some(crate::copyjob::start(srcs, dir, kind));
        }
    }

    // ------------------------------------------------------------ drag & drop

    /// `rect` takes dropped files (only collected while files are dragged over the window); `icon`:
    /// the icon of what takes them (the dragged card is pulled to it and lands there).
    fn drop_zone(&mut self, ui: &Ui, rect: Rect, icon: Rect, dest: DropDest) {
        if !self.dnd_hover {
            return;
        }
        let r = rect.intersect(ui.clip_rect());
        if r.is_positive() {
            self.drop_zones.push((r, icon, dest));
        }
    }

    /// What dropping `srcs` on `dest` does, like Finder: move on the same volume,
    /// copy to another one; ⌥ copies, ⌘ moves. None = not possible here.
    fn drop_op(&self, srcs: &[PathBuf], dest: &DropDest) -> Option<DropOp> {
        if srcs.is_empty() || srcs.iter().any(|s| crate::remote::is_virtual(s)) {
            return None;
        }
        let only = crate::mac::only_copied(srcs);
        let out = only || srcs.iter().any(|s| take_out::taken_out(s));
        match dest {
            DropDest::Terminal => Some(DropOp::Type),
            DropDest::Pane(d) if srcs.iter().all(|s| s.parent() == Some(d.as_path())) => Some(DropOp::Show),
            DropDest::Pane(d) => self.drop_op(srcs, &DropDest::Dir(d.clone())),
            // Not into itself, one of its own subfolders or (by a slip) next to itself.
            DropDest::Dir(d) if only && srcs.iter().any(|s| d.starts_with(s) || s.parent() == Some(d.as_path())) => None,
            DropDest::Remote(conn, dir) => match self.home_of(srcs) {
                // On the same drive: moved, but not to where it is or into itself.
                Some(home) if home.conn == *conn => {
                    let inside = |i: &str| dir.strip_prefix(i).is_some_and(|r| r.is_empty() || r.starts_with('/'));
                    (home.dir != *dir && !home.items.iter().any(|i| inside(&i.path))).then_some(DropOp::Move)
                }
                _ => Some(DropOp::Upload),
            },
            DropDest::Trash if out => None,
            DropDest::Dir(_) if out => Some(DropOp::Copy),
            DropDest::Trash => {
                let trash = fsops::trash_dir();
                (!srcs.iter().any(|s| trash.as_ref().is_some_and(|t| s.starts_with(t)))).then_some(DropOp::Trash)
            }
            DropDest::Dir(d) => {
                // Not into itself or one of its own subfolders.
                if srcs.iter().any(|s| d.starts_with(s)) {
                    return None;
                }
                let (option, command) = crate::mac::modifier_keys();
                let same = srcs.iter().take(20).all(|s| same_volume(s, d));
                let copy = option || (!same && !command);
                if !copy && srcs.iter().all(|s| s.parent() == Some(d.as_path())) {
                    return None;
                }
                Some(if copy { DropOp::Copy } else { DropOp::Move })
            }
        }
    }

    /// Starts dragging the selected items once the mouse moved with the button
    /// held on one of them. Wins over "hold to rename": renaming that already
    /// started by holding is dropped again.
    fn maybe_start_drag(&mut self, ctx: &egui::Context) {
        if self.drag_this_press || crate::mac::drag_active() {
            return;
        }
        let nav = self.side_press.clone();
        let Some(path) = nav.as_ref().map(|n| n.0.clone()).or_else(|| self.long_press_target.clone()) else { return };
        let (down, moved) = ctx.input(|i| {
            let moved = match (i.pointer.press_origin(), i.pointer.latest_pos()) {
                (Some(a), Some(b)) => a.distance(b),
                _ => 0.0,
            };
            (i.pointer.primary_down(), moved)
        });
        if let Some((path, copies)) = nav {
            if down && moved > 6.0 {
                self.drag_this_press = true;
                self.drag_files(vec![path], copies);
            }
            return;
        }
        let from_image = crate::remote::is_virtual(&path);
        if !down || moved <= 6.0 || if from_image { !self.drags_out() } else { self.tab().loc.path().is_none() } {
            return;
        }
        self.drag_this_press = true;
        if self.rename.as_ref().is_some_and(|r| r.path == path) {
            self.rename = None;
        }
        let tab = self.tab_mut();
        if !tab.selected.contains(&path) {
            tab.selected.clear();
            tab.selected.insert(path.clone());
        }
        // The item under the pointer first: its name is on the card.
        let mut paths = self.selected_paths();
        if let Some(i) = paths.iter().position(|p| *p == path) {
            let first = paths.remove(i);
            paths.insert(0, first);
        }
        crate::desktop_drop::note(|| format!("pulled at {path:?}"));
        if from_image {
            self.take_out(paths, take_out::Why::Drag);
        } else {
            self.drag_files(paths, false);
        }
    }

    /// Starts the drag of files and folders of the Mac; `copies`: they are never moved.
    fn drag_files(&mut self, paths: Vec<PathBuf>, copies: bool) {
        if self.start_drag(&paths, copies) {
            self.drag_origin = self.press_icon.map(|r| r.center());
            self.drag_set = paths.iter().cloned().collect();
            self.drag_paths = paths;
        }
    }

    /// The folder of this row of the navigation pane can be dragged like one in the list. A
    /// shortcut (`pin`) stands for a folder elsewhere: that is only copied, like folders macOS needs
    /// where they are.
    fn nav_drag(&mut self, ui: &Ui, row: &egui::Response, depth: usize, path: &Path, pin: bool) {
        if self.side_press.is_none() && row.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
            self.side_press = Some((path.to_path_buf(), pin || fsops::stays(path)));
            self.press_icon = Some(nav_icon(row.rect, depth));
        }
        self.dim_dragged(ui, row.rect, path);
    }

    /// Dimmed while it is dragged.
    fn dim_dragged(&self, ui: &Ui, rect: Rect, path: &Path) {
        if self.drag_dim > 0.0 && (self.drag_set.contains(path) || self.drag_left.contains(path)) {
            ui.painter().rect_filled(rect, CornerRadius::same(3), c_bg().gamma_multiply(0.55 * self.drag_dim));
        }
    }

    /// The drag is over (or called off): the files get their light back.
    fn undim_dragged(&mut self) {
        if !self.drag_set.is_empty() {
            self.drag_left = std::mem::take(&mut self.drag_set);
        }
    }

    /// The frame around what the files would land in glides from one folder to the next, comes and
    /// goes softly, and so do the dimmed files.
    fn drag_marks(&mut self, ctx: &egui::Context) {
        let calm = crate::mac::reduce_motion();
        let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0);
        let near = |rate: f32| if calm { 1.0 } else { 1.0 - (-dt * rate).exp() };
        let dim = if self.drag_set.is_empty() { 0.0 } else { 1.0 };
        let old = self.drag_dim;
        self.drag_dim += (dim - self.drag_dim) * near(14.0);
        if (self.drag_dim - dim).abs() < 0.01 {
            self.drag_dim = dim;
            if dim == 0.0 {
                self.drag_left.clear();
            }
        }
        let mut moving = self.drag_dim != old;
        let mark = self.drop_mark.take();
        if let Some((rect, light)) = &mut self.drop_frame {
            // (Hardly to be seen yet: no need to come from the last one.)
            if let Some(to) = mark {
                *rect = if *light < 0.1 { to } else { rect.lerp_towards(&to, near(20.0)) };
            }
            *light += (if mark.is_some() { 1.0 } else { 0.0 } - *light) * near(16.0);
            let (r, k) = (*rect, *light);
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_target")));
            p.rect_filled(r, CornerRadius::same(5), ACCENT.gamma_multiply(0.16 * k));
            p.rect_stroke(r, CornerRadius::same(5), Stroke::new(2.0_f32, ACCENT.gamma_multiply(k)), StrokeKind::Inside);
            moving |= mark.is_none() || k < 0.99 || mark.is_some_and(|m| (m.min - r.min).length() + (m.max - r.max).length() > 0.5);
            if mark.is_none() && k < 0.02 {
                self.drop_frame = None;
            }
        } else if let Some(to) = mark {
            self.drop_frame = Some((to, 0.0));
            moving = true;
        }
        if moving {
            ctx.request_repaint();
        }
    }

    /// Files dragged over the window (from here, Finder or another program):
    /// highlights the folder under the pointer, tells the drag what a drop would
    /// do, and moves / copies / uploads on drop.
    fn handle_drop(&mut self, ctx: &egui::Context, central: Rect) -> Option<Over> {
        self.dnd_at = None;
        let (hovered, dropped) = ctx.input(|i| {
            let paths = |v: &[egui::HoveredFile]| v.iter().filter_map(|f| f.path.clone()).collect::<Vec<_>>();
            (paths(&i.raw.hovered_files), i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect::<Vec<_>>())
        });
        if hovered.is_empty() && dropped.is_empty() {
            return None;
        }
        // Our drag was called off with the right mouse button: nothing takes it.
        if crate::mac::drag_active() && crate::mac::drag_cancelled() {
            crate::mac::set_drop_operation(crate::mac::DRAG_NONE);
            return None;
        }
        // Names as stored on disk (drags hand them out decomposed); once per drag.
        let raw = if dropped.is_empty() { &hovered } else { &dropped };
        if self.dnd_paths.0 != *raw {
            self.dnd_paths = (raw.clone(), raw.iter().map(|p| crate::mac::disk_path(p)).collect());
        }
        let fixed = self.dnd_paths.1.clone();
        let (hovered, dropped) = if dropped.is_empty() { (fixed, vec![]) } else { (vec![], fixed) };
        // Below the items: the open folder itself.
        match &self.tab().loc {
            Loc::Dir(d) => self.drop_zones.push((central, Rect::NOTHING, DropDest::Dir(d.clone()))),
            Loc::Remote { conn, path, .. } if self.takes_files(*conn) => self.drop_zones.push((central, Rect::NOTHING, DropDest::Remote(*conn, path.clone()))),
            _ => {}
        }
        let filmed = self.film.as_ref().and_then(|f| f.drags_at());
        let pos = filmed.or_else(|| self.shot_drop().map(|(p, _)| p)).or_else(|| self.shot_drag().map(|[_, to]| to)).or_else(|| crate::mac::mouse_in_view().map(|(x, y)| pos2(x, y)));
        self.dnd_at = pos;
        let zone = pos.and_then(|p| {
            self.drop_zones
                .iter()
                .filter(|(r, _, _)| r.contains(p))
                .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
                .cloned()
        });
        let srcs = if dropped.is_empty() { &hovered } else { &dropped };
        let op = zone.as_ref().and_then(|(_, _, d)| self.drop_op(srcs, d));
        crate::mac::set_drop_operation(match op {
            Some(DropOp::Move) | Some(DropOp::Trash) => crate::mac::DRAG_MOVE,
            Some(DropOp::Copy | DropOp::Upload | DropOp::Type) => crate::mac::DRAG_COPY,
            Some(DropOp::Show) => crate::mac::DRAG_GENERIC,
            None => crate::mac::DRAG_NONE,
        });
        // The icon the card is pulled to and lands in.
        let icon = zone.as_ref().filter(|_| op.is_some()).map(|z| z.1).filter(|r| r.is_positive());
        let at = pos.unwrap_or_default();
        if !dropped.is_empty() {
            let land = match op {
                Some(_) => icon.map_or(drag::Land::Here, drag::Land::Into),
                None => drag::Land::Back,
            };
            if let (Some((_, _, dest)), Some(op)) = (zone, op) {
                // The progress window or a question opens from there.
                self.pops.from(ctx, icon.unwrap_or(Rect::from_center_size(at, vec2(16.0, 16.0))));
                self.perform_drop(dropped, dest, op);
            }
            return Some(Over::Drop { at, land });
        }
        if let (Some((r, _, dest)), Some(_)) = (&zone, op) {
            if *r == central && matches!(dest, DropDest::Remote(..)) {
                self.paint_upload_hint(ctx, central);
            } else {
                self.drop_mark = Some(if *r == central { r.shrink(4.0) } else { *r });
            }
        }
        if zone.is_none() && pos.is_some_and(|p| central.contains(p)) {
            self.paint_read_only_hint(ctx, central);
        }
        // Keep following the pointer (AppKit only reports drag movements now and then).
        ctx.request_repaint_after(std::time::Duration::from_millis(40));
        Some(Over::Hover { paths: hovered, at, target: icon })
    }

    /// The card that follows the pointer while files are dragged over the window, ours or from
    /// another program (macOS's own picture is hidden here, `mac::hide_drag_images`), pulled to the
    /// folder it would land in and flying into it. Outside the window macOS draws the drag.
    fn drag_effect(&mut self, ctx: &egui::Context, over: Option<Over>) {
        let style = drag::DRAGGING;
        if crate::mac::reduce_motion() {
            self.drag_fx = drag::Drag::default();
            return;
        }
        let dt = ctx.input(|i| i.stable_dt).min(1.0 / 30.0);
        // Called off with the right mouse button: back where they came from, no longer away.
        if crate::mac::drag_active() && crate::mac::drag_cancelled() && self.drag_fx.dragging() {
            self.drag_fx.land(drag::Land::Back, style);
            self.undim_dragged();
        }
        match over {
            Some(Over::Hover { paths, at, target }) => {
                if !self.drag_fx.dragging() {
                    self.drag_card = Some(self.drag_card_for(&paths));
                    let origin = if self.drag_set.is_empty() { None } else { self.drag_origin };
                    self.drag_fx.start(paths.len(), origin, at);
                }
                self.drag_fx.step(dt, Some(at), target, style);
            }
            Some(Over::Drop { at, land }) => {
                self.drag_fx.step(dt, Some(at), None, style);
                self.drag_fx.land(land, style);
            }
            None => {
                if self.drag_fx.dragging() {
                    // Let go here where nothing takes them (or called off): back; else the pointer
                    // left the window and macOS draws them now.
                    let at = crate::mac::mouse_in_view().map(|(x, y)| pos2(x, y));
                    if at.is_some_and(|p| ctx.content_rect().contains(p)) && !crate::mac::mouse_down() {
                        self.drag_fx.land(drag::Land::Back, style);
                    } else {
                        self.drag_fx.vanish();
                    }
                }
                self.drag_fx.step(dt, None, None, style);
            }
        }
        if let (true, Some(card)) = (self.drag_fx.moving(), &self.drag_card) {
            self.drag_fx.draw(ctx, card, drag::Colors { card: c_bar(), text: c_text(), border: c_sel_border() }, style);
            ctx.request_repaint();
        }
    }

    /// What the card shows of these files: the first few, how many.
    fn drag_card_for(&self, paths: &[PathBuf]) -> drag::Card {
        let files = paths.iter().take(5).map(|p| {
            let is_dir = p.is_dir();
            let name = fsops::shown_name(p);
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            let dot = name.rfind('.').filter(|i| *i > 0 && !is_dir);
            let (name, keep) = match dot {
                Some(i) if !self.show_ext => (name[..i].to_string(), 0),
                Some(i) if name.len() - i <= 12 => (name.clone(), name.len() - i),
                _ => (name, 0),
            };
            (name, keep, fsops::kind_of(is_dir, &ext))
        });
        drag::Card { files: files.collect(), count: paths.len() }
    }

    /// Test aid CHALLENGER_SHOT_DROP="x,y;/path/a|/path/b": the files are dragged
    /// over x,y from frame 40 and dropped there at frame 100.
    fn shot_drop(&self) -> Option<(egui::Pos2, Vec<PathBuf>)> {
        self.screenshot.as_ref()?;
        let spec = std::env::var("CHALLENGER_SHOT_DROP").ok()?;
        let (at, files) = spec.split_once(';')?;
        let v: Vec<f32> = at.split(',').filter_map(|p| p.trim().parse().ok()).collect();
        (v.len() == 2).then(|| (pos2(v[0], v[1]), files.split('|').map(PathBuf::from).collect()))
    }

    /// Test aid CHALLENGER_SHOT_DRAG="x,y;x2,y2": drags the item at x,y (from frame 40) and, once
    /// the drag has started, drops it on x2,y2 in this window; then again, until the picture is taken.
    fn shot_drag(&self) -> Option<[egui::Pos2; 2]> {
        self.screenshot.as_ref()?;
        let spec = std::env::var("CHALLENGER_SHOT_DRAG").ok()?;
        let v: Vec<f32> = spec.split([',', ';']).filter_map(|p| p.trim().parse().ok()).collect();
        (v.len() == 4).then(|| [pos2(v[0], v[1]), pos2(v[2], v[3])])
    }

    /// Starts the drag of `files` out of the window. Test runs only note it: the real one follows
    /// the user's mouse, and would drop the files wherever that is.
    fn start_drag(&mut self, files: &[PathBuf], copies: bool) -> bool {
        crate::mac::note_dragged(files, copies);
        if self.screenshot.is_some() {
            eprintln!("DRAG copies={copies}: {files:?}");
            self.shot_dragged = Some(self.frame);
            return true;
        }
        crate::mac::start_drag(files, copies)
    }

    fn perform_drop(&mut self, srcs: Vec<PathBuf>, dest: DropDest, op: DropOp) {
        if self.screenshot.is_some() {
            eprintln!("DROP {op:?} -> {dest:?}: {srcs:?}");
        }
        match (dest, op) {
            (DropDest::Remote(conn, dir), DropOp::Move) => {
                let Some(items) = self.home_of(&srcs).map(|h| h.items.clone()) else { return };
                self.put_into(conn, dir, Clip { paths: vec![], cut: true, remote: Some((conn, items)) });
            }
            (DropDest::Remote(conn, dir), _) => {
                self.put_into(conn, dir, Clip { paths: srcs, cut: false, remote: None });
            }
            (_, DropOp::Trash) => {
                let d = trash_paths(&srcs);
                self.tree_cache.clear();
                let a = self.active;
                self.reload(a);
                self.deleted(d, crate::admin::Removal::Trash);
            }
            (DropDest::Terminal, _) => self.terminal_takes(&srcs),
            (DropDest::Pane(_), DropOp::Show) => {
                self.scroll_to = srcs.first().cloned();
                self.tab_mut().selected = srcs.into_iter().collect();
            }
            (DropDest::Dir(d) | DropDest::Pane(d), op) => self.start_job(srcs, d, if op == DropOp::Move { JobKind::Move } else { JobKind::Copy }),
            _ => {}
        }
    }

    /// The drag of our items is over: things may have moved (Finder, Trash) – reload.
    fn finish_drag(&mut self) {
        let Some(op) = self.drag_end.take() else { return };
        self.undim_dragged();
        let paths = std::mem::take(&mut self.drag_paths);
        let out = crate::mac::only_copied(&paths) || paths.iter().any(|p| take_out::taken_out(p));
        // Dropped on the desktop: Challenger's own copy, not Finder's.
        if let Some((desktop, cut)) = crate::desktop_drop::take() {
            self.start_job(paths, desktop, if cut && !out { JobKind::Move } else { JobKind::Copy });
            return;
        }
        if op == crate::mac::DRAG_NONE || out {
            return;
        }
        // Dropped on the Trash in the Dock: moved there unless the Dock already did.
        if op == crate::mac::DRAG_DELETE {
            let left: Vec<PathBuf> = paths.into_iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).collect();
            let d = trash_paths(&left);
            self.deleted(d, crate::admin::Removal::Trash);
        }
        self.tree_cache.clear();
        let a = self.active;
        self.reload(a);
    }

    fn visible(&self) -> Vec<usize> {
        let tab = self.tab();
        let q = crate::mac::nfc(&tab.search).to_lowercase();
        tab.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| tab.search_active || q.is_empty() || e.name.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        let tab = self.tab();
        tab.entries.iter().filter(|e| tab.selected.contains(&e.path)).map(|e| e.path.clone()).collect()
    }

    fn open_entry(&mut self, path: PathBuf) {
        if self.remote_open(&path) {
            return;
        }
        // Apps start on double-click / "Öffnen" (the folder tree on the left and
        // "Paketinhalt anzeigen" still browse into them).
        if path.is_dir() && path.extension().map(|e| e.eq_ignore_ascii_case("app")).unwrap_or(false) {
            if let Err(e) = std::process::Command::new("/usr/bin/open").arg(&path).spawn() {
                self.error = Some(tf("\"{}\" konnte nicht geöffnet werden: {}", &[&path.display(), &e]));
            }
            return;
        }
        // Alias to a folder: open the folder here (not in Finder).
        if !path.is_dir() && fsops::is_alias_file(&path) {
            if let Some(target) = fsops::link_target(&path, fsops::Link::Alias) {
                if target.is_dir() {
                    self.navigate(Loc::Dir(target));
                    return;
                }
            }
        }
        if path.is_dir() {
            self.navigate(Loc::Dir(path));
        } else if crate::extract::format_of(&path).is_some() {
            // ZIP, 7z, RAR: unpacked right here into a folder of the same name.
            self.start_extract(vec![path]);
        } else if crate::remote::image::opens_in_challenger(&path.file_name().unwrap_or_default().to_string_lossy()) {
            // Disk images macOS cannot mount (ext4, qcow2 …): a drive in
            // Challenger; one Challenger cannot read opens with its app.
            self.mount_image(path, None, true);
        } else {
            self.open_files(vec![path], None);
        }
    }

    /// Queues archives for unpacking (one after the other).
    fn start_extract(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            let running = self.extract_job.as_ref().is_some_and(|j| j.archive == p);
            if !running && !self.extract_queue.iter().any(|(_, q)| *q == p) {
                self.extract_queue.push_back(p);
            }
        }
        self.next_extract();
    }

    fn next_extract(&mut self) {
        if self.extract_job.is_some() || self.extract_pw.is_some() {
            return;
        }
        while let Some(p) = self.extract_queue.pop_front() {
            if self.run_extract(p, None) {
                return;
            }
        }
    }

    /// Starts unpacking one archive; false if it couldn't start (the error is shown).
    fn run_extract(&mut self, archive: PathBuf, password: Option<String>) -> bool {
        match crate::extract::start(archive.clone(), password) {
            Ok(job) => {
                self.extract_job = Some(job);
                true
            }
            Err(e) => {
                let name = archive.file_name().unwrap_or_default().to_string_lossy().to_string();
                self.error = Some(tf("\"{}\" konnte nicht entpackt werden: {}", &[&name, &e]));
                false
            }
        }
    }

    fn handle(&mut self, act: Action) {
        // Image drives are read-only at first (shortcuts and menus land here too; `put_into`
        // asks whether to allow writing when something is pasted).
        if matches!(act, Action::NewFolder | Action::NewTextFile | Action::Rename | Action::Delete(_) | Action::Cut) && self.read_only_here() {
            return;
        }
        match act {
            Action::Navigate(l) => self.navigate(l),
            Action::NavigateNewTab(l) => {
                self.tabs.push(Tab::new(l));
                self.active = self.tabs.len() - 1;
                let a = self.active;
                self.reload(a);
            }
            Action::Open(p) => self.open_entry(p),
            Action::OpenAll(v) => self.open_all(v),
            Action::OpenWithApp(v, app) => self.open_files(v, app),
            Action::OpenWithOther(v) => self.open_with_other(v),
            Action::ChangeApp => {
                self.handle(Action::Properties);
                if let Some(row) = &mut self.app_row {
                    row.unfold();
                }
            }
            Action::Extract(v) => self.start_extract(v),
            Action::Reveal(items, here) => self.reveal(items, here),
            Action::MountImage(p) => self.mount_image(p, None, false),
            Action::Back => {
                let tab = self.tab_mut();
                if let Some(l) = tab.back.pop() {
                    let cur = std::mem::replace(&mut tab.loc, l);
                    tab.fwd.push(cur);
                    tab.selected.clear();
                    tab.search.clear();
                    let a = self.active;
                    self.prefer_cache = true;
                    self.reload(a);
                }
            }
            Action::Forward => {
                let tab = self.tab_mut();
                if let Some(l) = tab.fwd.pop() {
                    let cur = std::mem::replace(&mut tab.loc, l);
                    tab.back.push(cur);
                    tab.selected.clear();
                    tab.search.clear();
                    let a = self.active;
                    self.prefer_cache = true;
                    self.reload(a);
                }
            }
            Action::Up => {
                let up = match &self.tab().loc {
                    Loc::Dir(p) => match p.parent() {
                        Some(par) => Some(Loc::Dir(par.to_path_buf())),
                        None => Some(Loc::ThisPc),
                    },
                    Loc::ThisPc => Some(Loc::Home),
                    Loc::Home => None,
                    Loc::Remote { conn, server, path, kind } => {
                        crate::remote::parent(path).map(|p| Loc::Remote { conn: *conn, server: server.clone(), path: p, kind: *kind })
                    }
                };
                if let Some(l) = up {
                    self.navigate(l);
                }
            }
            Action::Refresh => {
                let a = self.active;
                self.drives = fsops::drives();
                self.load_recent_files();
                if self.tab().search_active {
                    self.handle(Action::RunSearch);
                } else {
                    self.reload(a);
                }
            }
            Action::NewFolder | Action::NewTextFile => {
                if let Some((conn, dir)) = self.remote_here() {
                    if matches!(act, Action::NewFolder) {
                        self.remote_new_folder(conn, &dir);
                    }
                    return;
                }
                let Some(dir) = self.tab().loc.path().map(|p| p.to_path_buf()) else { return };
                let res = if matches!(act, Action::NewFolder) {
                    let p = fsops::unique_new(&dir, t("Neuer Ordner"), "");
                    std::fs::create_dir(&p).map(|_| p)
                } else {
                    let p = fsops::unique_new(&dir, t("Neues Textdokument"), ".txt");
                    std::fs::write(&p, b"").map(|_| p)
                };
                match res {
                    Ok(p) => {
                        let a = self.active;
                        self.reload(a);
                        let tab = self.tab_mut();
                        tab.selected.clear();
                        tab.selected.insert(p.clone());
                        let text = p.file_name().unwrap().to_string_lossy().to_string();
                        self.scroll_to = Some(p.clone());
                        self.rename = Some(Rename { path: p, text, focus: true });
                    }
                    Err(e) => self.error = Some(tf("Element konnte nicht erstellt werden: {}", &[&e])),
                }
            }
            Action::Cut | Action::Copy => {
                if let Some(c) = self.make_clip(matches!(act, Action::Cut)) {
                    // Files on the Mac also go on the system clipboard: Finder (and
                    // the Desktop) can paste them. Server items stay inside Challenger, those of
                    // an image drive follow as files (`take_outs`).
                    self.clip_change = Some(if c.remote.is_none() {
                        crate::mac::pasteboard_write_files(&c.paths)
                    } else {
                        crate::mac::pasteboard_change_count()
                    });
                    self.pb_files.0 -= std::time::Duration::from_secs(10);
                    *windows::CUT.lock().unwrap() = self.clip_change.filter(|_| c.cut && c.remote.is_none()).map(|n| (n, c.paths.clone()));
                    let out = (c.remote.is_some() && !c.cut).then(|| c.paths.clone());
                    self.clip = Some(c);
                    if let (Some(paths), Some(n)) = (out, self.clip_change) {
                        self.take_out(paths, take_out::Why::Copy(n));
                    }
                }
            }
            Action::Paste => {
                self.clip_from_pasteboard();
                let on_mac = self.remote_here().is_none() && self.tab().loc.path().is_some();
                let cut = self.clip.as_ref().is_some_and(|c| c.cut && c.remote.is_none());
                if on_mac && cut && windows::CUT.lock().unwrap().take().is_none() {
                    // Cut here, but pasted in another window already.
                    self.clip = None;
                    return;
                }
                self.paste_here();
            }
            Action::Undo => self.undo_last(),
            Action::Rename => {
                let mut paths = self.selected_paths();
                if self.remote_here().is_some() {
                    // Servers: one item at a time.
                    paths.truncate(1);
                }
                if paths.len() > 1 {
                    // Numbering follows the order shown in the list.
                    let order: HashMap<PathBuf, usize> = self.visible().iter().enumerate().map(|(k, &i)| (self.tab().entries[i].path.clone(), k)).collect();
                    paths.sort_by_key(|p| order.get(p).copied().unwrap_or(usize::MAX));
                    self.batch_rename = Some(BatchRename {
                        paths,
                        mode: BatchMode::Add,
                        find: String::new(),
                        replace: String::new(),
                        add: String::new(),
                        add_before: false,
                        style: NumberStyle::Index,
                        base: String::new(),
                        start: "1".into(),
                        num_before: false,
                        focus: true,
                    });
                } else if let Some(p) = paths.into_iter().next() {
                    if let Some(msg) = protected_message(&p) {
                        self.error = Some(msg);
                        return;
                    }
                    let text = fsops::shown_name(&p);
                    self.rename = Some(Rename { path: p, text, focus: true });
                }
            }
            Action::Delete(permanent) => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    let in_trash = fsops::trash_dir().map(|t| self.tab().loc.path() == Some(t.as_path())).unwrap_or(false);
                    // Servers have no trash.
                    let remote = self.remote_here().is_some();
                    let permanent = permanent || in_trash || remote;
                    let no_trash = if permanent { None } else { self.known_no_trash(&paths) };
                    self.confirm = Some(Confirm { paths, permanent: permanent || no_trash.is_some(), no_trash, shown: false });
                }
            }
            Action::SelectAll => {
                let vis = self.visible();
                let tab = &mut self.tabs[self.active];
                tab.selected = vis.iter().map(|&i| tab.entries[i].path.clone()).collect();
            }
            Action::SelectNone => self.tab_mut().selected.clear(),
            Action::InvertSelection => {
                let vis = self.visible();
                let tab = &mut self.tabs[self.active];
                let new: HashSet<PathBuf> =
                    vis.iter().map(|&i| tab.entries[i].path.clone()).filter(|p| !tab.selected.contains(p)).collect();
                tab.selected = new;
            }
            Action::NewTab => {
                let l = self.tab().loc.clone();
                self.handle(Action::NavigateNewTab(l));
            }
            Action::CloseTab(i) => {
                if self.tabs.len() > 1 {
                    self.tabs.remove(i);
                    if self.active >= self.tabs.len() || self.active > i {
                        self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
                    }
                }
            }
            Action::SwitchTab(i) => {
                if i < self.tabs.len() {
                    self.active = i;
                    self.rename = None;
                }
            }
            Action::Properties => {
                if self.remote_here().is_some() {
                    return;
                }
                let mut paths = self.selected_paths();
                if paths.is_empty() {
                    if let Some(p) = self.tab().loc.path() {
                        paths.push(p.to_path_buf());
                    }
                }
                if let Some(first) = paths.first().cloned() {
                    if let Some((_, _, old)) = self.props.take() {
                        old.cancel();
                    }
                    let e = fsops::entry_from(first);
                    let job = SizeJob::start(paths.clone());
                    self.props_delta = None;
                    self.app_row = self.app_row_for(&paths);
                    self.props = Some((e, paths, job));
                }
            }
            Action::CopyPath => {
                if let Some((conn, dir)) = self.remote_here() {
                    let mut urls: Vec<String> = self
                        .selected_paths()
                        .iter()
                        .filter_map(|p| crate::remote::split_vpath(p))
                        .map(|(c, p)| self.remote_url(c, &p))
                        .collect();
                    if urls.is_empty() {
                        urls.push(self.remote_url(conn, &dir));
                    }
                    self.copy_text = Some(urls.join("\n"));
                    return;
                }
                let mut paths = self.selected_paths();
                if paths.is_empty() {
                    if let Some(p) = self.tab().loc.path() {
                        paths.push(p.to_path_buf());
                    }
                }
                if !paths.is_empty() {
                    self.copy_text = Some(paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                }
            }
            Action::TogglePin(p) => {
                if crate::remote::is_virtual(&p) {
                    return;
                }
                if let Some(i) = self.pinned.iter().position(|q| q == &p) {
                    self.pinned.remove(i);
                } else {
                    self.pinned.push(p);
                }
                save_pins(&self.pinned);
                self.share_common();
            }
            Action::TransferTo(dir, cut) => {
                let Some(clip) = self.make_clip(cut) else { return };
                let prev = self.clip.take();
                let cur = self.tab().loc.clone();
                self.clip = Some(clip);
                // Paste into the target folder without navigating there.
                self.tab_mut().loc = Loc::Dir(dir);
                self.paste_here();
                self.tab_mut().loc = cur;
                let a = self.active;
                self.reload(a);
                self.clip = prev;
            }
            Action::SendTo(to) => {
                let paths = self.selected_paths();
                if paths.is_empty() || self.remote_here().is_some() {
                    return;
                }
                match to {
                    SendTarget::Zip => self.pending.push(Action::Zip),
                    SendTarget::Desktop => {
                        if let Some(d) = dirs::desktop_dir() {
                            self.pending.push(Action::TransferTo(d, false));
                        }
                    }
                    SendTarget::DesktopAlias => {
                        let Some(desk) = dirs::desktop_dir() else { return };
                        let mut failed = vec![];
                        for p in &paths {
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let alias = fsops::unique_new(&desk, &tf("{} Alias", &[&name]), "");
                            if !make_alias(p, &alias) {
                                failed.push(name);
                            }
                        }
                        if !failed.is_empty() {
                            self.error = Some(tf("Alias konnte nicht erstellt werden: {}", &[&failed.join(", ")]));
                        }
                    }
                    SendTarget::Mail | SendTarget::AirDrop | SendTarget::Messages => {
                        let ok = send_files(to, &paths);
                        if !ok {
                            self.error = Some(match to {
                                SendTarget::AirDrop => t("AirDrop ist nicht verfügbar. Bitte AirDrop und Bluetooth/WLAN einschalten.").into(),
                                SendTarget::Messages => t("Nachrichten ist nicht verfügbar.").into(),
                                _ => t("Es ist kein E-Mail-Programm eingerichtet.").into(),
                            });
                        }
                    }
                }
            }
            Action::Zip => {
                let Some(dir) = self.tab().loc.path().map(|p| p.to_path_buf()) else { return };
                let paths = self.selected_paths();
                if paths.is_empty() {
                    return;
                }
                let base = if paths.len() == 1 {
                    let p = &paths[0];
                    if p.is_dir() {
                        p.file_name().map(|s| crate::mac::nfc(&s.to_string_lossy())).unwrap_or(t("Archiv").into())
                    } else {
                        p.file_stem().map(|s| crate::mac::nfc(&s.to_string_lossy())).unwrap_or(t("Archiv").into())
                    }
                } else {
                    t("Archiv").into()
                };
                if self.zip_ask {
                    self.compress_dialog = Some(CompressDialog {
                        dir,
                        paths,
                        name: base,
                        format: self.zip_format,
                        win: self.zip_win,
                        remember: false,
                        focus: true,
                    });
                } else {
                    self.start_compress(dir, paths, base, self.zip_format, self.zip_win);
                }
            }
            Action::HistoryJump(step) => {
                let n = step.unsigned_abs();
                for _ in 0..n {
                    self.handle(if step < 0 { Action::Back } else { Action::Forward });
                }
            }
            Action::NewWindow => new_window(self.tab().loc.path()),
            Action::Eject(p) => self.eject(p),
            Action::Sort(c) => {
                if self.sort.0 == c {
                    self.sort.1 = !self.sort.1;
                } else {
                    self.sort = (c, true);
                }
                let sort = self.sort;
                for t in &mut self.tabs {
                    sort_entries(&mut t.entries, sort);
                }
            }
            Action::RunSearch => {
                // Server folders: the search box only filters the open folder.
                if self.remote_here().is_some() {
                    return;
                }
                let show_hidden = self.show_hidden;
                let sort = self.sort;
                let tab = self.tab_mut();
                let q = tab.search.trim().to_string();
                if q.is_empty() {
                    return;
                }
                let root = match &tab.loc {
                    Loc::Dir(p) => p.clone(),
                    _ => dirs::home_dir().unwrap_or(PathBuf::from("/")),
                };
                if tab.loc != Loc::Dir(root.clone()) {
                    let old = std::mem::replace(&mut tab.loc, Loc::Dir(root.clone()));
                    tab.back.push(old);
                }
                tab.entries = fsops::search(&root, &q, show_hidden, 3000);
                sort_entries(&mut tab.entries, sort);
                tab.search_active = true;
                tab.selected.clear();
            }
            Action::ClearSearch => {
                self.tab_mut().search.clear();
                let a = self.active;
                self.reload(a);
            }
        }
    }

    fn start_compress(&mut self, dir: PathBuf, paths: Vec<PathBuf>, name: String, format: crate::compress::Format, win: bool) {
        if self.compress_job.is_some() {
            self.compress_queue.push_back((dir, paths, name, format, win));
            return;
        }
        let target = fsops::unique_new(&dir, name.trim(), format.ext());
        self.compress_job = Some(crate::compress::start(paths, target, format, win));
    }

    /// Holding the mouse button on an item for about a second (without moving)
    /// starts renaming it – long enough that normal clicks never trigger it.
    fn long_press_rename(&mut self, vis: &[usize], k: usize, resp: &egui::Response, ui: &Ui) {
        const HOLD: f64 = 1.0;
        let path = self.tabs[self.active].entries[vis[k]].path.clone();
        if !ui.input(|i| i.pointer.primary_down()) {
            return;
        }
        // Remember which item the press started on: after a while egui treats a
        // held button as a possible drag and stops reporting "down on" for it.
        if resp.is_pointer_button_down_on() && self.long_press_target.is_none() {
            self.long_press_target = Some(path.clone());
        }
        if self.long_press_target.as_ref() != Some(&path) {
            return;
        }
        if self.long_press_done.as_ref() == Some(&path) || self.rename.is_some() {
            return;
        }
        let (held, moved) = ui.input(|i| {
            let held = i.pointer.press_start_time().map(|t| i.time - t).unwrap_or(0.0);
            let moved = match (i.pointer.press_origin(), i.pointer.latest_pos()) {
                (Some(a), Some(b)) => a.distance(b),
                _ => 0.0,
            };
            (held, moved)
        });
        if moved > 6.0 || i_modifiers_any(ui) {
            return;
        }
        if held >= HOLD {
            self.long_press_done = Some(path.clone());
            if self.tab().loc.path().is_none() && self.remote_here().is_none() {
                return;
            }
            let tab = self.tab_mut();
            tab.selected.clear();
            tab.selected.insert(path.clone());
            tab.anchor = Some(k);
            tab.cursor = Some(k);
            self.pending.push(Action::Rename);
            // Show the edit field right away, while the button is still held.
            ui.ctx().request_repaint();
        } else {
            // Visible feedback while holding: after a short moment the item fills
            // up from the left with the accent colour until renaming starts.
            const DELAY: f64 = 0.25;
            if held > DELAY {
                let f = (((held - DELAY) / (HOLD - DELAY)) as f32).clamp(0.0, 1.0);
                let r = resp.rect;
                let accent = Color32::from_rgb(40, 140, 235);
                let fill = egui::Rect::from_min_max(r.min, egui::pos2(r.min.x + r.width() * f, r.max.y));
                let p = ui.painter();
                p.rect_filled(fill, 3.0, accent.gamma_multiply(0.35));
                let bar = egui::Rect::from_min_max(egui::pos2(r.min.x, r.max.y - 3.0), egui::pos2(r.min.x + r.width() * f, r.max.y));
                p.rect_filled(bar, 1.5, accent);
            }
            ui.ctx().request_repaint();
        }
    }

    fn commit_rename(&mut self) {
        let Some(r) = self.rename.take() else { return };
        let new_name = r.text.trim();
        // The field shows the composed name: unchanged text means no rename.
        let old_name = fsops::shown_name(&r.path);
        if new_name.is_empty() || new_name == old_name {
            return;
        }
        if new_name.contains('/') {
            self.error = Some(t("Ein Dateiname darf kein \"/\" enthalten.").into());
            return;
        }
        if self.remote_rename(&r.path, new_name) {
            return;
        }
        let target = r.path.with_file_name(new_name);
        if target.exists() {
            self.error = Some(tf("In diesem Ordner gibt es bereits ein Element namens \"{}\".", &[&new_name]));
            return;
        }
        match std::fs::rename(&r.path, &target) {
            Ok(()) => {
                // Some volumes store another spelling than the one given.
                let target = crate::mac::disk_path(&target);
                self.undo.push(UndoStep::Rename(vec![(r.path.clone(), target.clone())]));
                let a = self.active;
                self.reload(a);
                let tab = self.tab_mut();
                tab.selected.clear();
                tab.selected.insert(target);
            }
            Err(e) => self.error = Some(rename_error(&r.path, &e)),
        }
    }

    // ---------------------------------------------------------------- input

    fn keyboard(&mut self, ctx: &egui::Context) {
        let typing = ctx.wants_keyboard_input();
        let image_asks = self.write_ask.is_some() || self.image_pw.is_some() || self.device_picker.is_some();
        let dialog = self.confirm.is_some() || self.error.is_some() || self.props.is_some() || self.admin_ask.is_some() || image_asks || self.extract_pw.is_some() || self.show_settings || self.asks_to_open() || self.hex_types(ctx);
        let mut acts = vec![];
        let mut toggle_ribbon = false;
        let mut close = false;
        let mut connect = false;
        ctx.input(|i| {
            let m = i.modifiers;
            if i.pointer.button_pressed(PointerButton::Extra1) {
                acts.push(Action::Back);
            }
            if i.pointer.button_pressed(PointerButton::Extra2) {
                acts.push(Action::Forward);
            }
            if dialog {
                return;
            }
            if m.alt && i.key_pressed(Key::ArrowLeft) || (m.command && i.key_pressed(Key::OpenBracket)) {
                acts.push(Action::Back);
            }
            if m.alt && i.key_pressed(Key::ArrowRight) || (m.command && i.key_pressed(Key::CloseBracket)) {
                acts.push(Action::Forward);
            }
            if (m.alt || m.command) && i.key_pressed(Key::ArrowUp) {
                acts.push(Action::Up);
            }
            if i.key_pressed(Key::F5) || (m.command && i.key_pressed(Key::R)) {
                acts.push(Action::Refresh);
            }
            if m.command && !m.shift && i.key_pressed(Key::N) {
                acts.push(Action::NewWindow);
            }
            if m.command && i.key_pressed(Key::F1) {
                toggle_ribbon = true;
            }
            if m.command && i.key_pressed(Key::W) {
                close = true;
            }
            if m.command && m.shift && i.key_pressed(Key::N) {
                acts.push(Action::NewFolder);
            }
            if m.command && i.key_pressed(Key::K) {
                connect = true;
            }
            if typing {
                return;
            }
            // Mac keyboards: the big "delete" key is Backspace. Plain = back,
            // Shift / Cmd / Cmd+Option = delete (Shift or Option = permanently).
            if i.key_pressed(Key::Backspace) && !m.shift && !m.command && !m.alt {
                acts.push(Action::Back);
            }
            if i.key_pressed(Key::F2) {
                acts.push(Action::Rename);
            }
            let del_key = i.key_pressed(Key::Delete)
                || (i.key_pressed(Key::Backspace) && (m.command || m.shift))
                || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Delete | Key::Backspace, pressed: true, modifiers, .. } if modifiers.shift));
            if del_key {
                acts.push(Action::Delete(m.shift || m.alt));
            }
            if (m.alt && i.key_pressed(Key::Enter)) || (m.command && i.key_pressed(Key::I)) {
                acts.push(Action::Properties);
            } else if i.key_pressed(Key::Enter) {
                acts.push(Action::OpenAll(self.marked_files(None)));
            }
            // Held down it does not undo one step after the other.
            let z = i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Z, pressed: true, repeat: false, .. }));
            if (m.command || m.ctrl) && !m.shift && z {
                acts.push(Action::Undo);
            }
            if m.command && i.key_pressed(Key::A) {
                acts.push(Action::SelectAll);
            }
            if i.key_pressed(Key::Escape) {
                acts.push(Action::SelectNone);
            }
            let mut copy = false;
            let mut cut = false;
            let mut paste = false;
            for e in &i.events {
                match e {
                    egui::Event::Copy => copy = true,
                    egui::Event::Cut => cut = true,
                    egui::Event::Paste(_) => paste = true,
                    egui::Event::Key { key, pressed: true, modifiers, .. } if modifiers.command => match key {
                        Key::C => copy = true,
                        Key::X => cut = true,
                        Key::V => paste = true,
                        _ => {}
                    },
                    _ => {}
                }
            }
            if copy {
                acts.push(Action::Copy);
            }
            if cut {
                acts.push(Action::Cut);
            }
            if paste {
                acts.push(Action::Paste);
            }
        });
        if toggle_ribbon {
            self.ribbon_open = !self.ribbon_open;
        }
        if connect {
            self.open_server_manager();
        }
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // Arrow keys move the selection; with Shift they extend it from the anchor
        // (the item clicked or reached last without Shift).
        if !typing && !dialog {
            let (down, up, home, end, shift) = ctx.input(|i| {
                let m = i.modifiers;
                (
                    i.key_pressed(Key::ArrowDown) && !m.command && !m.alt,
                    i.key_pressed(Key::ArrowUp) && !m.command && !m.alt,
                    i.key_pressed(Key::Home),
                    i.key_pressed(Key::End),
                    m.shift,
                )
            });
            if down || up || home || end {
                let vis = self.visible();
                if !vis.is_empty() {
                    let n = vis.len();
                    let tab = &mut self.tabs[self.active];
                    // No cursor yet (e.g. items selected by "Show in Finder"): start at the first selected one.
                    let cur = tab.cursor.or(tab.anchor).map(|c| c.min(n - 1)).or_else(|| vis.iter().position(|&i| tab.selected.contains(&tab.entries[i].path)));
                    let next = match cur {
                        _ if home => 0,
                        _ if end => n - 1,
                        None => 0,
                        Some(c) if down => (c + 1).min(n - 1),
                        Some(c) => c.saturating_sub(1),
                    };
                    if shift {
                        let a = tab.anchor.map(|a| a.min(n - 1)).or(cur).unwrap_or(next);
                        let (lo, hi) = if a <= next { (a, next) } else { (next, a) };
                        let sel: HashSet<PathBuf> = vis[lo..=hi].iter().map(|&i| tab.entries[i].path.clone()).collect();
                        tab.selected = sel;
                        tab.anchor = Some(a);
                    } else {
                        tab.selected.clear();
                        tab.selected.insert(tab.entries[vis[next]].path.clone());
                        tab.anchor = Some(next);
                    }
                    tab.cursor = Some(next);
                    self.scroll_to = Some(tab.entries[vis[next]].path.clone());
                    self.scroll_keep = true;
                }
            }
        }
        for a in acts {
            self.handle(a);
        }
    }

    // ---------------------------------------------------------------- panels

    fn ribbon(&mut self, ui: &mut Ui) {
        // Tab headers
        let (hdr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        ui.painter().rect_filled(hdr, CornerRadius::ZERO, c_tab());
        let mut x = hdr.min.x;
        // "Datei" (blue backstage tab)
        let datei = Rect::from_min_size(pos2(x, hdr.min.y), vec2(66.0, 30.0));
        let dresp = ui.interact(datei, ui.id().with("datei"), Sense::click());
        let blue = if dresp.hovered() { Color32::from_rgb(41, 140, 220) } else { Color32::from_rgb(25, 121, 202) };
        ui.painter().rect_filled(datei, CornerRadius::ZERO, blue);
        ui.painter().text(datei.center(), Align2::CENTER_CENTER, t("Datei"), FontId::proportional(13.5), Color32::WHITE);
        egui::Popup::menu(&dresp).show(|ui| {
            // Fixed width: changing an option or the language never resizes this menu.
            ui.set_width(280.0);
            if ui.button(t("Neues Fenster öffnen")).clicked() {
                new_window(self.tab().loc.path());
            }
            if ui.add_enabled(self.tab().loc.path().is_some(), egui::Button::new(t("Im Terminal öffnen"))).clicked() {
                if let Some(p) = self.tab().loc.path() {
                    open_terminal(p);
                }
            }
            if ui.add(egui::Button::new(t("Mit Server verbinden …")).shortcut_text("⌘-K")).clicked() {
                self.open_server_manager();
            }
            ui.separator();
            let mut d = dark();
            if ui.checkbox(&mut d, t("Dunkler Modus")).changed() {
                DARK.store(d, std::sync::atomic::Ordering::Relaxed);
                setup_style(ui.ctx());
            }
            if ui.add(egui::Button::new(t("Einstellungen …")).shortcut_text("⌘-,")).clicked() {
                self.open_settings(None);
            }
            ui.separator();
            let undo_label = match self.undo.last() {
                Some(UndoStep::Trash(_)) => t("Löschen rückgängig"),
                Some(UndoStep::Copy(_)) => t("Kopieren rückgängig"),
                Some(UndoStep::Move(_)) => t("Verschieben rückgängig"),
                Some(UndoStep::Rename(_)) => t("Umbenennen rückgängig"),
                None => t("Rückgängig"),
            };
            if ui.add_enabled(!self.undo.is_empty() && self.copy_job.is_none(), egui::Button::new(undo_label).shortcut_text("⌘-Z")).clicked() {
                self.pending.push(Action::Undo);
            }
            if ui.button(t("Festplattenvollzugriff …")).clicked() {
                self.fda_dialog = true;
            }
            if ui.button(t("Über Challenger")).clicked() {
                self.show_about = true;
            }
            if ui.button(t("Nach Updates suchen …")).clicked() {
                self.check_for_update(false);
            }
            ui.separator();
            if ui.button(t("Schließen")).clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if ui.button(t("Challenger beenden")).clicked() {
                crate::mac::quit();
            }
        });
        x += 66.0;
        // The tab stays marked until its body has folded.
        let body_id = ui.id().with("ribbon body");
        let marked = self.ribbon_open || fold::seen(ui.ctx(), body_id);
        let mut tab_at = [Rect::NOTHING; 3];
        for (t, label) in [(RibbonTab::Start, t("Start")), (RibbonTab::Share, t("Freigeben")), (RibbonTab::View, t("Ansicht"))] {
            let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.5), c_text());
            let r = Rect::from_min_size(pos2(x, hdr.min.y), vec2(g.size().x + 34.0, 30.0));
            let resp = ui.interact(r, ui.id().with(("rtab", label)), Sense::click());
            tab_at[t as usize] = r;
            let active = marked && self.ribbon_tab == t;
            if active {
                ui.painter().rect_filled(r, CornerRadius::ZERO, c_bar());
                ui.painter().line_segment([r.left_top(), r.left_bottom()], Stroke::new(1.0, c_border()));
                ui.painter().line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0, c_border()));
                ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, c_border()));
            } else if resp.hovered() {
                ui.painter().rect_filled(r.shrink(1.0), CornerRadius::ZERO, c_hover());
            }
            ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.center().y - g.size().y / 2.0), g, c_text());
            if resp.clicked() {
                if self.ribbon_tab == t {
                    self.ribbon_open = !self.ribbon_open;
                } else {
                    self.ribbon_tab = t;
                    self.ribbon_open = true;
                }
            }
            if resp.double_clicked() {
                self.ribbon_open = !self.ribbon_open;
            }
            x += r.width();
        }
        // Collapse arrow + help on the right.
        let help = Rect::from_center_size(pos2(hdr.max.x - 18.0, hdr.center().y), vec2(20.0, 20.0));
        ui.painter().circle_filled(help.center(), 9.0, Color32::from_rgb(25, 121, 202));
        ui.painter().text(help.center(), Align2::CENTER_CENTER, "?", FontId::proportional(13.0), Color32::WHITE);
        let hres = ui.interact(help, ui.id().with("help"), Sense::click()).on_hover_text("Hilfe");
        if hres.clicked() {
            self.show_help = true;
        }
        let col = Rect::from_center_size(pos2(hdr.max.x - 46.0, hdr.center().y), vec2(24.0, 24.0));
        let cres = ui.interact(col, ui.id().with("ribcollapse"), Sense::click());
        if cres.hovered() {
            ui.painter().rect_filled(col, CornerRadius::same(2), c_hover());
        }
        icons::chevron(ui.painter(), col.center(), 10.0, if self.ribbon_open { Dir::Up } else { Dir::Down }, c_text());
        if cres.on_hover_text(if self.ribbon_open { t("Menüband minimieren (⌘-F1)") } else { t("Menüband erweitern (⌘-F1)") }).clicked() {
            self.ribbon_open = !self.ribbon_open;
        }
        // Ribbon body: slides out from below the tabs (none with macOS's "Reduce motion").
        // Test aid: CHALLENGER_SHOT_RIBBON_AT=0..1 holds it there.
        let effect = if crate::mac::reduce_motion() { fold::Effect::Cut } else { fold::Effect::Slide };
        let motion = fold::Motion { effect, secs: 0.18, held: std::env::var("CHALLENGER_SHOT_RIBBON_AT").ok().and_then(|v| v.parse().ok()) };
        let tab = self.ribbon_tab as usize;
        let body = fold::Body { open: self.ribbon_open, height: 118.0, fill: c_bar(), tab, button: tab_at[tab] };
        fold::show(ui, body_id, body, motion, |ui| {
            let body = ui.max_rect();
            ui.painter().line_segment([body.left_top(), body.right_top()], Stroke::new(1.0, c_border()));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(6.0, 4.0))).layout(Layout::left_to_right(Align::Min)));
            child.set_clip_rect(body);
            child.spacing_mut().item_spacing = vec2(2.0, 0.0);
            match self.ribbon_tab {
                RibbonTab::Start => self.ribbon_start(&mut child),
                RibbonTab::Share => self.ribbon_share(&mut child),
                RibbonTab::View => self.ribbon_view(&mut child),
            }
        });
    }

    fn ribbon_start(&mut self, ui: &mut Ui) {
        // `local`: a folder on the Mac; `in_dir`: also a server folder.
        let local = self.tab().loc.path().is_some();
        let remote = self.remote_here().is_some();
        let in_dir = local || remote;
        // Image drives are read-only.
        let writable = local || (remote && !self.read_only_here());
        let has_sel = !self.tab().selected.is_empty();
        let can_paste = self.can_put_here() && self.can_paste();
        let pin_target = self.selected_paths().into_iter().find(|p| p.is_dir()).or_else(|| self.tab().loc.path().map(|p| p.to_path_buf()));
        ribbon_group(ui, t("Zwischenablage"), |ui| {
            let pinned = pin_target.as_ref().map(|p| self.pinned.contains(p)).unwrap_or(false);
            let label = if pinned { t("Vom Schnell-\nzugriff lösen") } else { t("An Schnell-\nzugriff anheften") };
            // Fixed width = the longer of both labels: pinning/unpinning never shifts the ribbon.
            let fixed = big_btn_width(ui, t("Vom Schnell-\nzugriff lösen")).max(big_btn_width(ui, t("An Schnell-\nzugriff anheften")));
            if big_btn_w(ui, label, fixed, pin_target.is_some(), false, |p, r| icons::pin(p, r, Color32::from_rgb(40, 130, 220))).clicked() {
                if let Some(t) = pin_target.clone() {
                    self.pending.push(Action::TogglePin(t));
                }
            }
            if big_btn(ui, t("Kopieren"), has_sel, false, |p, r| icons::copy(p, r, c_text())).clicked() {
                self.pending.push(Action::Copy);
            }
            if big_btn(ui, t("Einfügen"), can_paste, false, |p, r| icons::paste(p, r, Color32::from_rgb(200, 160, 90))).clicked() {
                self.pending.push(Action::Paste);
            }
            ui.vertical(|ui| {
                if small_btn(ui, t("Ausschneiden"), has_sel && writable, |p, r| icons::cut(p, r, c_text())).clicked() {
                    self.pending.push(Action::Cut);
                }
                if small_btn(ui, t("Pfad kopieren"), in_dir, |p, r| icons::rename(p, r, c_text())).clicked() {
                    self.pending.push(Action::CopyPath);
                }
            });
        });
        ribbon_group(ui, t("Organisieren"), |ui| {
            for (label, cut) in [(t("Verschieben\nnach"), true), (t("Kopieren\nnach"), false)] {
                let resp = big_btn(ui, label, has_sel && (writable || !cut), true, |p, r| {
                    // Move: the same item ends up elsewhere (A → A);
                    // copy: a second item appears (A → B).
                    icons::folder(p, r);
                    let blue = Color32::from_rgb(20, 95, 190);
                    let y = r.center().y + r.height() * 0.12;
                    let fs = r.height() * 0.34;
                    let font = FontId::proportional(fs);
                    let w = r.width();
                    p.text(pos2(r.min.x + w * 0.22, y), Align2::CENTER_CENTER, "A", font.clone(), blue);
                    p.text(pos2(r.min.x + w * 0.80, y), Align2::CENTER_CENTER, if cut { "A" } else { "B" }, font, blue);
                    icons::arrow(p, Rect::from_center_size(pos2(r.min.x + w * 0.51, y), vec2(w * 0.34, r.height() * 0.34)), Dir::Right, blue);
                });
                egui::Popup::menu(&resp).show(|ui| {
                    ui.set_min_width(200.0);
                    let mut targets: Vec<(String, PathBuf)> = self.pinned.iter().map(|p| (display_name(p), p.clone())).collect();
                    if let Some(h) = dirs::home_dir() {
                        targets.push((display_name(&h), h));
                    }
                    for (n, p) in targets {
                        if menu_item(ui, &n, "", |pa, r| folder_icon(pa, r, &p)) {
                            self.pending.push(Action::TransferTo(p, cut));
                        }
                    }
                });
            }
            let del = big_btn(ui, t("Löschen"), has_sel && writable, true, |p, r| icons::trash(p, r, Color32::from_rgb(220, 60, 50)));
            egui::Popup::menu(&del).show(|ui| {
                ui.set_min_width(220.0);
                if !remote && menu_item(ui, t("In den Papierkorb verschieben"), t("⌘-Rückschritt"), |p, r| icons::trash(p, r, c_text())) {
                    self.pending.push(Action::Delete(false));
                }
                if menu_item(ui, t("Endgültig löschen"), t("Wahl-⌘-Rückschritt"), |p, r| icons::trash(p, r, Color32::from_rgb(220, 60, 50))) {
                    self.pending.push(Action::Delete(true));
                }
            });
            if big_btn(ui, t("Umbenennen"), has_sel && writable, false, |p, r| icons::rename(p, r, c_text())).clicked() {
                self.pending.push(Action::Rename);
            }
        });
        ribbon_group(ui, t("Neu"), |ui| {
            if big_btn(ui, t("Neuer\nOrdner"), writable, false, |p, r| {
                icons::folder(p, r);
                // Green "+" badge: something new is created.
                let c = pos2(r.max.x - r.width() * 0.14, r.max.y - r.height() * 0.18);
                let rad = r.width() * 0.2;
                p.circle_filled(c, rad + 1.5, c_bar());
                p.circle_filled(c, rad, Color32::from_rgb(30, 150, 60));
                let arm = rad * 0.55;
                let st = Stroke::new((rad * 0.28).max(1.6), Color32::WHITE);
                p.line_segment([pos2(c.x - arm, c.y), pos2(c.x + arm, c.y)], st);
                p.line_segment([pos2(c.x, c.y - arm), pos2(c.x, c.y + arm)], st);
            }).clicked() {
                self.pending.push(Action::NewFolder);
            }
        });
        ribbon_group(ui, t("Öffnen"), |ui| {
            if big_btn(ui, t("Eigen-\nschaften"), !remote && (in_dir || has_sel), false, |p, r| icons::props(p, r, c_muted())).clicked() {
                self.pending.push(Action::Properties);
            }
            ui.vertical(|ui| {
                if small_btn(ui, t("Öffnen"), has_sel, |p, r| icons::file(p, r, Kind::Other)).clicked() {
                    self.pending.push(Action::OpenAll(self.marked_files(None)));
                }
                if small_btn(ui, t("Im Terminal öffnen"), local, |p, r| icons::pc(p, r)).clicked() {
                    if let Some(p) = self.tab().loc.path() {
                        open_terminal(p);
                    }
                }
            });
        });
        ribbon_group(ui, t("Auswählen"), |ui| {
            ui.vertical(|ui| {
                if small_btn(ui, t("Alles auswählen"), in_dir, |p, r| icons::view(p, r, c_text())).clicked() {
                    self.pending.push(Action::SelectAll);
                }
                if small_btn(ui, t("Nichts auswählen"), in_dir, |p, r| icons::view(p, r, c_muted())).clicked() {
                    self.pending.push(Action::SelectNone);
                }
                if small_btn(ui, t("Auswahl umkehren"), in_dir, |p, r| icons::sort(p, r, c_text())).clicked() {
                    self.pending.push(Action::InvertSelection);
                }
            });
        });
    }

    fn ribbon_share(&mut self, ui: &mut Ui) {
        let has_sel = !self.tab().selected.is_empty();
        let in_dir = self.tab().loc.path().is_some();
        ribbon_group(ui, t("Senden"), |ui| {
            if big_btn(ui, t("E-Mail"), has_sel && in_dir, false, |p, r| icons::mail(p, r)).clicked() {
                self.pending.push(Action::SendTo(SendTarget::Mail));
            }
            if big_btn(ui, t("AirDrop"), has_sel && in_dir, false, |p, r| icons::airdrop(p, r)).clicked() {
                self.pending.push(Action::SendTo(SendTarget::AirDrop));
            }
            if big_btn(ui, t("Komprimieren"), has_sel && in_dir, false, |p, r| icons::zip(p, r)).clicked() {
                self.pending.push(Action::Zip);
            }
            if big_btn(ui, t("Pfad\nkopieren"), in_dir || self.remote_here().is_some(), false, |p, r| icons::copy(p, r, c_text())).clicked() {
                self.pending.push(Action::CopyPath);
            }
            if big_btn(ui, t("Mit App\nöffnen"), has_sel && in_dir, false, |p, r| icons::file(p, r, Kind::Program)).clicked() {
                let files = self.selected_paths().into_iter().filter(|p| !p.is_dir()).collect();
                self.pending.push(Action::OpenWithApp(files, None));
            }
        });
    }

    fn ribbon_view(&mut self, ui: &mut Ui) {
        ribbon_group(ui, t("Bereiche"), |ui| {
            let nav = big_btn(ui, t("Navigations-\nbereich"), true, false, |p, r| icons::panes(p, r, 0, c_muted()));
            if nav.clicked() {
                self.show_nav = !self.show_nav;
            }
            ui.vertical(|ui| {
                if small_toggle(ui, t("Vorschaufenster"), self.pane == Some(Pane::Preview), |p, r| icons::panes(p, r, 1, c_muted())) {
                    self.pane = if self.pane == Some(Pane::Preview) { None } else { Some(Pane::Preview) };
                }
                if small_toggle(ui, t("Detailbereich"), self.pane == Some(Pane::Details), |p, r| icons::panes(p, r, 1, c_muted())) {
                    self.pane = if self.pane == Some(Pane::Details) { None } else { Some(Pane::Details) };
                }
                if small_toggle(ui, t("Terminal"), self.pane == Some(Pane::Terminal), |p, r| icons::terminal(p, r, c_muted())) {
                    self.toggle_terminal();
                }
            });
        });
        ribbon_group(ui, "Layout", |ui| {
            let modes = [
                (ViewMode::Icons(128.0), t("Extra große Symbole")),
                (ViewMode::Icons(96.0), t("Große Symbole")),
                (ViewMode::Icons(64.0), t("Mittelgroße Symbole")),
                (ViewMode::Icons(40.0), t("Kleine Symbole")),
                (ViewMode::List, t("Liste")),
                (ViewMode::Details, "Details"),
                (ViewMode::Tiles, t("Kacheln")),
                (ViewMode::Content, t("Inhalt")),
            ];
            let frame = ui.available_rect_before_wrap();
            let (area, _) = ui.allocate_exact_size(vec2(3.0 * 172.0 + 8.0, 86.0), Sense::hover());
            ui.painter().rect_stroke(area, CornerRadius::ZERO, Stroke::new(1.0, c_border()), StrokeKind::Inside);
            let _ = frame;
            for (k, (mode, label)) in modes.iter().enumerate() {
                let col = k / 3;
                let row = k % 3;
                let r = Rect::from_min_size(area.min + vec2(4.0 + col as f32 * 172.0, 3.0 + row as f32 * 27.0), vec2(170.0, 26.0));
                let resp = ui.interact(r, ui.id().with(("layout", k)), Sense::click());
                if self.view == *mode {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, c_sel());
                    ui.painter().rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0, c_sel_border()), StrokeKind::Inside);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, c_hover());
                }
                layout_icon(ui.painter(), Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(16.0, 16.0)), *mode);
                ui.painter().text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, *label, FontId::proportional(13.0), c_text());
                if resp.clicked() {
                    self.view = *mode;
                }
            }
        });
        ribbon_group(ui, t("Aktuelle Ansicht"), |ui| {
            let in_dir = self.tab().loc.path().is_some();
            let resp = big_btn(ui, t("Sortieren\nnach"), in_dir, true, |p, r| icons::sort(p, r, c_text()));
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(190.0);
                for (c, label) in [(Col::Name, "Name"), (Col::Date, t("Änderungsdatum")), (Col::Type, t("Typ")), (Col::Size, t("Größe")), (Col::Created, t("Erstelldatum")), (Col::Status, "Status")] {
                    if ui.radio(self.sort.0 == c, label).clicked() && self.sort.0 != c {
                        self.pending.push(Action::Sort(c));
                    }
                }
                ui.separator();
                if ui.radio(self.sort.1, t("Aufsteigend")).clicked() && !self.sort.1 {
                    self.pending.push(Action::Sort(self.sort.0));
                }
                if ui.radio(!self.sort.1, t("Absteigend")).clicked() && self.sort.1 {
                    self.pending.push(Action::Sort(self.sort.0));
                }
            });
        });
        ribbon_group(ui, t("Ein-/ausblenden"), |ui| {
            ui.vertical(|ui| {
                ui.add_space(4.0);
                check_row(ui, t("Elementkontrollkästchen"), &mut self.checkboxes);
                check_row(ui, t("Dateinamenerweiterungen"), &mut self.show_ext);
                if check_row(ui, t("Ausgeblendete Elemente"), &mut self.show_hidden) {
                    self.pending.push(Action::Refresh);
                }
            });
        });
        ribbon_group(ui, "", |ui| {
            let resp = big_btn(ui, t("Optionen"), true, true, |p, r| icons::props(p, r, c_muted()));
            egui::Popup::menu(&resp).show(|ui| {
                // Only what belongs to the view; the rest is in the settings window.
                ui.set_width(280.0);
                let mut d = dark();
                if ui.checkbox(&mut d, t("Dunkler Modus")).changed() {
                    DARK.store(d, std::sync::atomic::Ordering::Relaxed);
                    setup_style(ui.ctx());
                }
                ui.checkbox(&mut self.striped, t("Zeilen abwechselnd hinterlegen"));
            });
        });
    }

    fn address_bar(&mut self, ui: &mut Ui) {
        let can_back = !self.tab().back.is_empty();
        let can_fwd = !self.tab().fwd.is_empty();
        let can_up = self.tab().loc != Loc::Home;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_btn(ui, 30.0, can_back, t("Zurück (⌘-[)"), |p, r, c| icons::arrow(p, r, Dir::Left, c)).clicked() {
                self.pending.push(Action::Back);
            }
            if icon_btn(ui, 30.0, can_fwd, t("Vorwärts (⌘-])"), |p, r, c| icons::arrow(p, r, Dir::Right, c)).clicked() {
                self.pending.push(Action::Forward);
            }
            let has_hist = can_back || can_fwd;
            let recent = icon_btn(ui, 18.0, has_hist, t("Zuletzt besuchte Orte"), |p, r, c| icons::chevron(p, r.center(), 8.0, Dir::Down, c));
            if has_hist {
                egui::Popup::menu(&recent).show(|ui| {
                    ui.set_min_width(220.0);
                    let tab = self.tab();
                    let mut items: Vec<(i32, Loc)> = tab.fwd.iter().enumerate().map(|(i, l)| ((tab.fwd.len() - i) as i32, l.clone())).collect();
                    items.push((0, tab.loc.clone()));
                    items.extend(tab.back.iter().rev().enumerate().map(|(i, l)| (-(i as i32) - 1, l.clone())));
                    for (step, l) in items.into_iter().take(12) {
                        let label = if step == 0 { format!("✔ {}", l.title()) } else { format!("   {}", l.title()) };
                        if ui.button(label).clicked() && step != 0 {
                            self.pending.push(Action::HistoryJump(step));
                        }
                    }
                });
            }
            if icon_btn(ui, 30.0, can_up, t("Nach oben (⌘-Pfeil nach oben)"), |p, r, c| icons::arrow(p, r, Dir::Up, c)).clicked() {
                self.pending.push(Action::Up);
            }
            ui.add_space(6.0);
            let search_w = (ui.available_width() * 0.2).clamp(170.0, 260.0);
            let addr_w = ui.available_width() - search_w - 10.0;
            let (rect, resp) = ui.allocate_exact_size(vec2(addr_w, 28.0), Sense::click());
            ui.painter().rect_filled(rect, CornerRadius::ZERO, c_bg());
            ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, c_border()), StrokeKind::Inside);
            // Right side buttons inside the box: history drop-down and refresh.
            let refresh_r = Rect::from_min_max(pos2(rect.max.x - 28.0, rect.min.y + 1.0), rect.max - vec2(1.0, 1.0));
            let drop_r = refresh_r.translate(vec2(-26.0, 0.0));
            let rres = ui.interact(refresh_r, ui.id().with("refresh"), Sense::click());
            if rres.hovered() {
                ui.painter().rect_filled(refresh_r, CornerRadius::ZERO, c_hover());
            }
            icons::refresh(ui.painter(), refresh_r.shrink(7.0), c_text());
            if rres.on_hover_text("Aktualisieren (F5)").clicked() {
                self.pending.push(Action::Refresh);
            }
            let dres = ui.interact(drop_r, ui.id().with("addrdrop"), Sense::click());
            if dres.hovered() {
                ui.painter().rect_filled(drop_r, CornerRadius::ZERO, c_hover());
            }
            icons::chevron(ui.painter(), drop_r.center(), 8.0, Dir::Down, c_text());
            egui::Popup::menu(&dres).show(|ui| {
                ui.set_min_width(addr_w - 60.0);
                let mut locs = vec![Loc::Home, Loc::ThisPc];
                locs.extend(self.pinned.iter().map(|p| Loc::Dir(p.clone())));
                for l in locs {
                    let title = match &l {
                        Loc::Dir(p) => fsops::shown_path(p),
                        _ => l.title(),
                    };
                    if ui.button(title).clicked() {
                        self.pending.push(Action::Navigate(l));
                    }
                }
            });
            let inner = Rect::from_min_max(rect.min, pos2(drop_r.min.x, rect.max.y));
            let editing = self.tab().addr_edit.is_some();
            if editing {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner.shrink2(vec2(8.0, 5.0))));
                let mut text = self.tab().addr_edit.clone().unwrap_or_default();
                let te = child.add(
                    egui::TextEdit::singleline(&mut text)
                        .frame(false)
                        .desired_width(inner.width() - 16.0)
                        .font(FontId::proportional(13.0)),
                );
                if !te.has_focus() && !te.lost_focus() {
                    te.request_focus();
                }
                let enter = child.input(|i| i.key_pressed(Key::Enter));
                let esc = child.input(|i| i.key_pressed(Key::Escape));
                self.tab_mut().addr_edit = Some(text.clone());
                if te.lost_focus() || esc {
                    if enter && !esc && self.open_server_url(text.trim()) {
                        self.tab_mut().addr_edit = None;
                        return;
                    }
                    if enter && !esc {
                        let t = text.trim();
                        let loc = match t.to_lowercase().as_str() {
                            "schnellzugriff" | "start" | "quick access" | "" => Loc::Home,
                            "dieser pc" | "this pc" => Loc::ThisPc,
                            _ => {
                                let expanded = if let Some(rest) = t.strip_prefix('~') {
                                    dirs::home_dir().unwrap_or_default().join(rest.trim_start_matches('/'))
                                } else {
                                    PathBuf::from(t)
                                };
                                let expanded = crate::mac::disk_path(&expanded);
                                if expanded.is_file() {
                                    self.pending.push(Action::Open(expanded));
                                    self.tab_mut().addr_edit = None;
                                    return;
                                }
                                Loc::Dir(expanded)
                            }
                        };
                        self.pending.push(Action::Navigate(loc));
                    }
                    self.tab_mut().addr_edit = None;
                }
            } else {
                let segs = breadcrumb(&self.tab().loc);
                let mut child = ui.new_child(
                    egui::UiBuilder::new().max_rect(inner.shrink2(vec2(6.0, 2.0))).layout(Layout::left_to_right(Align::Center)),
                );
                child.set_clip_rect(inner.shrink(1.0));
                child.spacing_mut().item_spacing.x = 0.0;
                let (ir, _) = child.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                paint_loc_icon(child.painter(), ir.shrink(3.0), &self.tab().loc);
                let n = segs.len();
                let font = FontId::proportional(13.5);
                let widths: Vec<f32> = segs
                    .iter()
                    .map(|(t, _)| child.painter().layout_no_wrap(t.clone(), font.clone(), c_text()).size().x + 12.0 + 16.0)
                    .collect();
                let mut skip = 0;
                let mut acc: f32 = widths.iter().sum();
                while acc > inner.width() - 50.0 && skip + 1 < n {
                    acc -= widths[skip];
                    skip += 1;
                }
                for (k, (label, loc)) in segs.into_iter().enumerate().skip(skip) {
                    let (cr, _) = child.allocate_exact_size(vec2(16.0, 22.0), Sense::hover());
                    icons::chevron(child.painter(), cr.center(), 8.0, Dir::Right, c_text());
                    let galley = child.painter().layout_no_wrap(label.clone(), font.clone(), c_text());
                    let (r, sresp) = child.allocate_exact_size(vec2(galley.size().x + 10.0, 24.0), Sense::click());
                    if sresp.hovered() {
                        child.painter().rect_filled(r, CornerRadius::ZERO, c_hover());
                    }
                    child.painter().galley(pos2(r.min.x + 5.0, r.center().y - galley.size().y / 2.0), galley, c_text());
                    if sresp.clicked() && k + 1 < n {
                        self.pending.push(Action::Navigate(loc.clone()));
                    }
                }
                if resp.clicked() {
                    let text = match &self.tab().loc {
                        Loc::Dir(p) => fsops::shown_path(p),
                        Loc::Remote { conn, path, .. } => self.remote_url(*conn, path),
                        l => l.title(),
                    };
                    self.tab_mut().addr_edit = Some(text);
                }
            }

            // Search box
            ui.add_space(8.0);
            let (srect, _) = ui.allocate_exact_size(vec2(search_w, 28.0), Sense::hover());
            ui.painter().rect_filled(srect, CornerRadius::ZERO, c_bg());
            ui.painter().rect_stroke(srect, CornerRadius::ZERO, Stroke::new(1.0, c_border()), StrokeKind::Inside);
            let mut child = ui.new_child(
                egui::UiBuilder::new().max_rect(srect.shrink2(vec2(8.0, 3.0))).layout(Layout::left_to_right(Align::Center)),
            );
            let hint = tf("\"{}\" durchsuchen", &[&self.tab().loc.title()]);
            let mut q = self.tab().search.clone();
            let te = child.add(
                egui::TextEdit::singleline(&mut q)
                    .frame(false)
                    .hint_text(egui::RichText::new(hint).color(c_muted()))
                    .desired_width(srect.width() - 40.0)
                    .font(FontId::proportional(13.0)),
            );
            let (ir, ires) = child.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
            icons::search(child.painter(), ir, c_text());
            if q != self.tab().search {
                let was_search = self.tab().search_active;
                self.tab_mut().search = q.clone();
                if q.is_empty() && was_search {
                    self.pending.push(Action::ClearSearch);
                }
            }
            if (te.lost_focus() && child.input(|i| i.key_pressed(Key::Enter))) || ires.clicked() {
                self.pending.push(Action::RunSearch);
            }
            if te.has_focus() && child.input(|i| i.key_pressed(Key::Escape)) {
                self.pending.push(Action::ClearSearch);
            }
            let focus_search = ui.input(|i| (i.modifiers.command && i.key_pressed(Key::F)) || i.key_pressed(Key::F3));
            if focus_search {
                te.request_focus();
            }
        });
    }

    fn nav_pane(&mut self, ui: &mut Ui) {
        self.unfolding.effect = if crate::mac::reduce_motion() { unfold::Effect::Cut } else { unfold::Effect::Cascade };
        // Test aid: CHALLENGER_SHOT_TREE_AT=0..1 holds the branch opened or closed last there.
        self.unfolding.held = std::env::var("CHALLENGER_SHOT_TREE_AT").ok().and_then(|v| v.parse().ok());
        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(8.0);
            let cur = self.tab().loc.clone();
            let quick = self.nav_branch(ui, 0, Path::new("::quick"), cur == Loc::Home, t("Schnellzugriff"), |p, r| {
                icons::star_filled(p, r, Color32::from_rgb(30, 144, 230))
            });
            if quick.row.clicked() {
                self.pending.push(Action::Navigate(Loc::Home));
            }
            self.nav_inside(ui, quick, |this, ui| {
                for p in this.pinned.clone() {
                    let name = display_name(&p);
                    let selected = cur == Loc::Dir(p.clone());
                    let badge = name.clone();
                    let (_, resp) = nav_row(ui, 1, None, selected, &name, |pa, r| {
                        named_folder(pa, r, &p, &badge);
                    });
                    let r = resp.rect;
                    this.drop_zone(ui, r, nav_icon(r, 1), DropDest::Dir(p.clone()));
                    this.nav_drag(ui, &resp, 1, &p, true);
                    icons::pin(ui.painter(), Rect::from_center_size(pos2(r.max.x - 18.0, r.center().y), vec2(13.0, 13.0)), c_muted());
                    if resp.clicked() {
                        this.pending.push(Action::Navigate(Loc::Dir(p.clone())));
                    }
                    let pp = p.clone();
                    resp.context_menu(|ui| {
                        if ui.button(t("Öffnen")).clicked() {
                            this.pending.push(Action::Navigate(Loc::Dir(pp.clone())));
                            ui.close();
                        }
                        if ui.button(t("In neuem Fenster öffnen")).clicked() {
                            new_window(Some(&pp));
                            ui.close();
                        }
                        if ui.button(t("Vom Schnellzugriff lösen")).clicked() {
                            this.pending.push(Action::TogglePin(pp.clone()));
                            ui.close();
                        }
                    });
                }
            });
            ui.add_space(10.0);
            let pc = self.nav_branch(ui, 0, Path::new("::thispc"), cur == Loc::ThisPc, t("Dieser Rechner"), icons::pc);
            if pc.row.clicked() {
                self.pending.push(Action::Navigate(Loc::ThisPc));
            }
            pc.row.context_menu(|ui| {
                if ui.button(t("Öffnen")).clicked() {
                    self.pending.push(Action::Navigate(Loc::ThisPc));
                    ui.close();
                }
                ui.separator();
                if ui.button(t("Laufwerk mit Challenger lesen …")).clicked() {
                    self.open_device_picker();
                    ui.close();
                }
            });
            self.nav_inside(ui, pc, |this, ui| {
                for (name, p) in known_folders() {
                    let selected = cur == Loc::Dir(p.clone());
                    let (_, resp) = nav_row(ui, 1, None, selected, name, |pa, r| {
                        named_folder(pa, r, &p, name);
                    });
                    if resp.clicked() {
                        this.pending.push(Action::Navigate(Loc::Dir(p.clone())));
                    }
                    this.drop_zone(ui, resp.rect, nav_icon(resp.rect, 1), DropDest::Dir(p.clone()));
                    this.nav_drag(ui, &resp, 1, &p, true);
                    this.dir_context_menu(&resp, &p);
                }
                this.nav_volumes(ui, &cur, &[volumes::Kind::Internal]);
            });
            ui.add_space(10.0);
            self.nav_mounted(ui, &cur);
            ui.add_space(10.0);
            if let Some(home) = dirs::home_dir() {
                let name = fsops::shown_name(&home);
                self.tree_node(ui, &home, &name, 0, &cur);
            }
            ui.add_space(10.0);
            if let Some(t) = fsops::trash_dir() {
                let sel = cur == Loc::Dir(t.clone());
                let resp = nav_row(ui, 0, None, sel, crate::i18n::t("Papierkorb"), |p, r| icons::trash(p, r, c_muted())).1;
                self.drop_zone(ui, resp.rect, nav_icon(resp.rect, 0), DropDest::Trash);
                if resp.clicked() {
                    if !t.is_dir() {
                        let _ = std::fs::create_dir_all(&t);
                    }
                    self.pending.push(Action::Navigate(Loc::Dir(t)));
                }
            }
            ui.add_space(8.0);
        });
    }

    /// The row of a branch; `key` stands for it in `expanded`. What is in it: `nav_inside`.
    fn nav_branch(&mut self, ui: &mut Ui, depth: usize, key: &Path, selected: bool, label: &str, paint: impl FnOnce(&egui::Painter, Rect)) -> Branch {
        // The same folder can be in the tree twice: the place counts, only the clicked one moves.
        let id = ui.id().with(("branch", key));
        let open = self.expanded.contains(key);
        let (turned, row) = nav_row(ui, depth, Some((open, self.unfolding.at(id, open))), selected, label, paint);
        Branch { row, id, key: key.to_path_buf(), depth, turned }
    }

    /// Opens or closes a branch that was clicked and draws its rows, also while it closes.
    fn nav_inside(&mut self, ui: &mut Ui, branch: Branch, add: impl FnOnce(&mut Self, &mut Ui)) {
        if branch.turned && !self.expanded.remove(&branch.key) {
            self.expanded.insert(branch.key.clone());
        }
        let x = self.unfolding.step(ui.ctx(), branch.id, self.expanded.contains(&branch.key), branch.turned);
        let rows = unfold::Rows { height: NAV_ROW, fill: c_bg(), arrow: nav_arrow(branch.row.rect, branch.depth).center() };
        unfold::show(ui, branch.id, self.unfolding.effect, x, rows, |ui| add(self, ui));
    }

    fn tree_node(&mut self, ui: &mut Ui, path: &Path, name: &str, depth: usize, cur: &Loc) {
        self.tree_node_of(ui, path, name, depth, cur, None)
    }

    /// The mounted volumes of these kinds, with their folders.
    fn nav_volumes(&mut self, ui: &mut Ui, cur: &Loc, kinds: &[volumes::Kind]) {
        for kind in kinds {
            let drives: Vec<(String, PathBuf)> = self.drives.iter().filter(|d| d.kind == *kind).map(|d| (d.name.clone(), d.path.clone())).collect();
            for (name, p) in drives {
                self.tree_node_of(ui, &p, &name, 1, cur, Some(*kind));
            }
        }
    }

    /// `volume`: it is a mounted volume, else a folder.
    fn tree_node_of(&mut self, ui: &mut Ui, path: &Path, name: &str, depth: usize, cur: &Loc, volume: Option<volumes::Kind>) {
        let selected = *cur == Loc::Dir(path.to_path_buf());
        let branch = self.nav_branch(ui, depth, path, selected, name, |p, r| match volume {
            Some(kind) => volume_icon(p, r, kind),
            None => named_folder(p, r, path, name),
        });
        let row = &branch.row;
        // Built-in ones stay (the context menu still has it).
        if volume.is_some_and(|k| k != volumes::Kind::Internal) && eject_button(ui, row, selected) {
            self.pending.push(Action::Eject(path.to_path_buf()));
            return;
        }
        if row.clicked() {
            self.pending.push(Action::Navigate(Loc::Dir(path.to_path_buf())));
        }
        self.drop_zone(ui, row.rect, nav_icon(row.rect, depth), DropDest::Dir(path.to_path_buf()));
        // (Not a whole drive: that would be a lot to copy by a slip.)
        if volume.is_none() {
            self.nav_drag(ui, row, depth, path, false);
        }
        self.dir_context_menu(row, path);
        if depth >= 30 {
            return;
        }
        self.nav_inside(ui, branch, |this, ui| {
            let show_hidden = this.show_hidden;
            let kids = this
                .tree_cache
                .entry(path.to_path_buf())
                .or_insert_with(|| fsops::subdirs(path, show_hidden))
                .clone();
            for k in kids.iter().take(400) {
                let n = fsops::shown_name(k);
                this.tree_node(ui, k, &n, depth + 1, cur);
            }
        });
    }

    /// On a thread of its own: a server can take long to let go.
    fn eject(&mut self, path: PathBuf) {
        if self.ejecting.iter().any(|(p, _)| *p == path) {
            return;
        }
        let network = self.drives.iter().any(|d| d.path == path && d.kind == volumes::Kind::Network);
        let (tx, rx) = std::sync::mpsc::channel();
        let volume = path.clone();
        std::thread::spawn(move || {
            let how = if network { "unmount" } else { "eject" };
            let failed = match std::process::Command::new("/usr/sbin/diskutil").arg(how).arg(&volume).output() {
                Ok(o) if o.status.success() => None,
                Ok(o) => {
                    let why = if o.stderr.is_empty() { o.stdout } else { o.stderr };
                    Some(tf("\"{}\" konnte nicht ausgeworfen werden.\n{}", &[&display_name(&volume), &String::from_utf8_lossy(&why).trim()]))
                }
                Err(e) => Some(tf("Auswerfen fehlgeschlagen: {}", &[&e])),
            };
            let _ = tx.send(failed);
            crate::mac::wake_ui();
        });
        self.ejecting.push((path, rx));
    }

    fn poll_ejecting(&mut self) {
        let mut done = vec![];
        self.ejecting.retain(|(_, rx)| match rx.try_recv() {
            Ok(failed) => {
                done.push(failed);
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        });
        for failed in done {
            match failed {
                Some(_) => self.error = failed,
                // Look at the drives now.
                None => self.last_poll = std::time::Instant::now() - std::time::Duration::from_secs(5),
            }
        }
    }

    fn dir_context_menu(&mut self, resp: &egui::Response, path: &Path) {
        resp.context_menu(|ui| {
            if ui.button(t("Öffnen")).clicked() {
                self.pending.push(Action::Navigate(Loc::Dir(path.to_path_buf())));
                ui.close();
            }
            if ui.button(t("In neuem Fenster öffnen")).clicked() {
                new_window(Some(path));
                ui.close();
            }
            let pinned = self.pinned.iter().any(|p| p == path);
            if ui.button(if pinned { t("Vom Schnellzugriff lösen") } else { t("An Schnellzugriff anheften") }).clicked() {
                self.pending.push(Action::TogglePin(path.to_path_buf()));
                ui.close();
            }
            if ui.button(t("Pfad kopieren")).clicked() {
                ui.ctx().copy_text(path.display().to_string());
                ui.close();
            }
            if self.drives.iter().any(|d| d.path == path && d.path != Path::new("/")) {
                ui.separator();
                if ui.button(t("Auswerfen")).clicked() {
                    self.pending.push(Action::Eject(path.to_path_buf()));
                    ui.close();
                }
            }
        });
    }

    /// Runs every ~2 s: notices drives that were mounted / ejected and
    /// changes inside the open folder, like Windows Explorer does.
    fn poll_changes(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(std::time::Duration::from_millis(2000));
        if self.last_poll.elapsed() < std::time::Duration::from_millis(1800) {
            return;
        }
        self.last_poll = std::time::Instant::now();

        // Drives
        let new = fsops::drives();
        let key = |v: &[fsops::Drive]| v.iter().map(|d| d.path.clone()).collect::<Vec<_>>();
        let changed = key(&new) != key(&self.drives);
        let gone: Vec<PathBuf> = self.drives.iter().filter(|d| !new.iter().any(|n| n.path == d.path)).map(|d| d.path.clone()).collect();
        self.drives = new;
        if changed {
            self.tree_cache.clear();
            for t in 0..self.tabs.len() {
                let inside = match &self.tabs[t].loc {
                    Loc::Dir(p) => gone.iter().any(|g| p.starts_with(g)) || !p.exists(),
                    _ => false,
                };
                if inside {
                    let tab = &mut self.tabs[t];
                    let old = std::mem::replace(&mut tab.loc, Loc::ThisPc);
                    tab.back.push(old);
                    tab.fwd.clear();
                    tab.selected.clear();
                    self.reload(t);
                }
            }
            self.expanded.retain(|p| !gone.iter().any(|g| p.starts_with(g)));
        }

        // Open folder: reload when its contents change (mtime or entry count).
        if self.rename.is_some() || self.tab().search_active {
            return;
        }
        if let Loc::Dir(p) = self.tab().loc.clone() {
            if !p.exists() {
                // Folder was deleted or renamed elsewhere: go to the nearest existing parent.
                let mut up = p.clone();
                while !up.exists() {
                    if !up.pop() {
                        break;
                    }
                }
                let target = if up.as_os_str().is_empty() { Loc::ThisPc } else { Loc::Dir(up) };
                self.navigate(target);
                return;
            }
            let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            // Local: also count entries (catches every change). Network share:
            // only the folder's change time – a full listing every 2 s is slow.
            let count = if fsops::is_local(&p) { std::fs::read_dir(&p).map(|r| r.count()).unwrap_or(0) } else { 0 };
            let stamp = (p.clone(), mtime, count);
            if self.dir_stamp.as_ref() != Some(&stamp) {
                let first = self.dir_stamp.as_ref().map(|s| s.0 != p).unwrap_or(true);
                self.dir_stamp = Some(stamp);
                if !first {
                    let a = self.active;
                    self.reload(a);
                }
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(10.0);
            let tab = self.tab();
            let count = match tab.loc {
                Loc::Home => self.pinned.len() + self.home_recent().len(),
                Loc::ThisPc => known_folders().len() + self.drives.len() + self.image_drives().len(),
                _ => self.visible().len(),
            };
            let mut text = format!("{} {}", count, if count == 1 { t("Element") } else { t("Elemente") });
            let sel: Vec<&Entry> = tab.entries.iter().filter(|e| tab.selected.contains(&e.path)).collect();
            if !sel.is_empty() {
                text.push_str(&tf("    {} {} ausgewählt", &[&sel.len(), &if sel.len() == 1 { t("Element") } else { t("Elemente") }]));
                if sel.iter().all(|e| !e.is_dir) {
                    let total: u64 = sel.iter().map(|e| e.size).sum();
                    text.push_str(&format!("  {}", fsops::size_human(total)));
                }
            }
            if let Some((conn, _)) = self.remote_here() {
                if let Some(c) = self.conns.iter().find(|c| c.id == conn) {
                    match &c.source {
                        crate::remote::conn::Source::Image { volume, .. } if c.read_only() => text.push_str(&tf("    {}, nur lesen", &[&volume.kind])),
                        crate::remote::conn::Source::Image { volume, .. } => text.push_str(&tf("    {}, beschreibbar", &[&volume.kind])),
                        _ => text.push_str(&tf("    Verbunden über {}", &[&c.kind()])),
                    }
                }
            }
            if let Some(c) = &self.clip {
                text.push_str(&tf("    Zwischenablage: {} {} ({})", &[&c.paths.len(), &if c.paths.len() == 1 { t("Element") } else { t("Elemente") }, &if c.cut { t("ausgeschnitten") } else { t("kopiert") }]));
            }
            ui.label(egui::RichText::new(text).size(12.0).color(c_text()));
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let details = self.view == ViewMode::Details;
                if icon_toggle(ui, !details, t("Große Symbole"), |p, r, c| {
                    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                        let q = Rect::from_min_size(r.min + vec2(dx * r.width() / 2.0 + 1.0, dy * r.height() / 2.0 + 1.0), r.size() / 2.0 - vec2(2.0, 2.0));
                        p.rect_stroke(q, CornerRadius::same(1), Stroke::new(1.1, c), StrokeKind::Inside);
                    }
                }) {
                    self.view = ViewMode::Icons(96.0);
                }
                if icon_toggle(ui, details, "Details", icons::view) {
                    self.view = ViewMode::Details;
                }
                progress_ui::status(ui);
            });
        });
    }

    // ---------------------------------------------------------------- content

    fn content(&mut self, ui: &mut Ui) {
        match self.tab().loc.clone() {
            Loc::Home => self.home_view(ui),
            Loc::ThisPc => self.thispc_view(ui),
            Loc::Dir(_) | Loc::Remote { .. } => {
                if let Some(err) = self.tab().error.clone() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new(err).color(c_muted()).size(14.0));
                    });
                    return;
                }
                let vis = self.visible();
                if vis.is_empty() && self.tab().loading.is_some() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Spinner::new().size(18.0));
                        ui.label(egui::RichText::new(t("Wird geladen …")).color(c_muted()).size(13.0));
                    });
                    return;
                }
                if vis.is_empty() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        let t = if self.tab().search_active || !self.tab().search.is_empty() {
                            t("Keine Elemente entsprechen den Suchkriterien.")
                        } else {
                            t("Dieser Ordner ist leer.")
                        };
                        ui.label(egui::RichText::new(t).color(c_muted()).size(13.0));
                    });
                    let bg = ui.interact(ui.max_rect(), ui.id().with("emptybg"), Sense::click());
                    self.background_menu(&bg);
                    return;
                }
                let effect = if crate::mac::reduce_motion() { switch::Effect::Cut } else { switch::Effect::Fly };
                let motion = switch::Motion { effect, secs: 0.34, held: std::env::var("CHALLENGER_SHOT_VIEW_AT").ok().and_then(|v| v.parse().ok()) };
                let (id, folder) = (self.own_id("files"), self.folder_key());
                self.keep_in_view(ui.ctx(), id, folder, &vis);
                let view = egui::Id::new(view_key(self.view)).value();
                switch::show(ui, id, folder, view, motion, |ui, items| match self.view {
                    ViewMode::Details => self.details_view(ui, items, &vis),
                    ViewMode::List => self.list_view(ui, items, &vis),
                    ViewMode::Icons(sz) => self.icons_view(ui, items, &vis, sz),
                    ViewMode::Tiles => self.tiles_view(ui, items, &vis),
                    ViewMode::Content => self.content_view(ui, items, &vis),
                });
            }
        }
    }

    /// Tells the folders shown apart (`switch`).
    fn folder_key(&self) -> u64 {
        match &self.tab().loc {
            Loc::Remote { conn, path, .. } => egui::Id::new((self.active, conn, path)).value(),
            loc => egui::Id::new((self.active, loc.path())).value(),
        }
    }

    /// After a change of the view the same files are to be seen: scrolls to a selected one that
    /// was in sight, else to the one in the middle. Not from the top of the folder.
    fn keep_in_view(&mut self, ctx: &egui::Context, id: egui::Id, folder: u64, vis: &[usize]) {
        if self.view_drawn == self.view {
            return;
        }
        self.view_drawn = self.view;
        let seen = switch::seen(ctx, id, folder);
        let tab = self.tab();
        let in_sight = |i: &&usize| seen.contains(&file_key(&tab.entries[**i].path));
        if self.scroll_to.is_some() || vis.first().is_none_or(|i| in_sight(&i)) {
            return;
        }
        let there: Vec<&usize> = vis.iter().filter(in_sight).collect();
        let selected = there.iter().find(|i| tab.selected.contains(&tab.entries[***i].path));
        let to = selected.or(there.get(there.len() / 2)).map(|i| tab.entries[**i].path.clone());
        self.scroll_at_once = to.is_some();
        self.scroll_to = to;
    }

    /// `icon`: where the item's icon is.
    fn click_select(&mut self, vis: &[usize], k: usize, resp: &egui::Response, ui: &Ui, icon: Rect) {
        self.long_press_rename(vis, k, resp, ui);
        if resp.is_pointer_button_down_on() {
            self.press_icon = Some(icon);
        }
        if self.dnd_hover {
            let e = &self.tabs[self.active].entries[vis[k]];
            let folder = match crate::remote::split_vpath(&e.path) {
                _ if !e.is_dir => None,
                Some((conn, p)) => self.takes_files(conn).then_some(DropDest::Remote(conn, p)),
                None => (!is_package(&e.path)).then(|| DropDest::Dir(e.path.clone())),
            };
            if let Some(dest) = folder {
                self.drop_zone(ui, resp.rect, icon, dest);
            }
        }
        self.dim_dragged(ui, resp.rect, &self.tabs[self.active].entries[vis[k]].path);
        let m = ui.input(|i| i.modifiers);
        let tab = &mut self.tabs[self.active];
        let path = tab.entries[vis[k]].path.clone();
        if resp.clicked() || resp.secondary_clicked() {
            if m.shift && tab.anchor.is_some() {
                let a = tab.anchor.unwrap().min(vis.len() - 1);
                let (lo, hi) = if a <= k { (a, k) } else { (k, a) };
                if !m.command {
                    tab.selected.clear();
                }
                for &i in &vis[lo..=hi] {
                    tab.selected.insert(tab.entries[i].path.clone());
                }
                tab.cursor = Some(k);
            } else if (m.command || self.checkboxes) && resp.clicked() {
                if !tab.selected.remove(&path) {
                    tab.selected.insert(path.clone());
                }
                tab.anchor = Some(k);
                tab.cursor = Some(k);
            } else if !(resp.secondary_clicked() && tab.selected.contains(&path)) {
                if resp.clicked() {
                    self.note_click(&path, resp.double_clicked());
                }
                let tab = &mut self.tabs[self.active];
                tab.selected.clear();
                tab.selected.insert(path.clone());
                tab.anchor = Some(k);
                tab.cursor = Some(k);
            }
            if let Some(r) = &self.rename {
                if r.path != path {
                    self.commit_rename();
                }
            }
        }
        if resp.double_clicked() {
            self.double_click(path);
        }
    }

    fn item_menu(&mut self, resp: &egui::Response, path: &Path, is_dir: bool) {
        if crate::remote::is_virtual(path) {
            self.remote_item_menu(resp, path, is_dir);
            return;
        }
        let in_dir = self.tab().loc.path().is_some();
        let archive = !is_dir && crate::extract::format_of(path).is_some();
        resp.context_menu(|ui| {
            ui.set_min_width(220.0);
            if archive {
                // Archives: "Entpacken" is what a double-click does.
                if ui.button(egui::RichText::new(t("Entpacken")).strong()).clicked() {
                    let sel = self.selected_paths();
                    let list = if sel.iter().any(|p| p == path) {
                        sel.into_iter().filter(|p| crate::extract::format_of(p).is_some() && !p.is_dir()).collect()
                    } else {
                        vec![path.to_path_buf()]
                    };
                    self.pending.push(Action::Extract(list));
                    ui.close();
                }
            } else if ui.button(egui::RichText::new(t("Öffnen")).strong()).clicked() {
                self.pending.push(Action::OpenAll(self.marked_files(Some(path))));
                ui.close();
            }
            if !is_dir {
                self.open_with_menu(ui, path);
            }
            if !is_dir && crate::remote::image::is_image_name(&path.file_name().unwrap_or_default().to_string_lossy()) && ui.button(t("In Challenger einbinden")).clicked() {
                self.pending.push(Action::MountImage(path.to_path_buf()));
                ui.close();
            }
            if is_dir && path.extension().map(|e| e.eq_ignore_ascii_case("app")).unwrap_or(false) && ui.button(t("Paketinhalt anzeigen")).clicked() {
                self.pending.push(Action::Navigate(Loc::Dir(path.to_path_buf())));
                ui.close();
            }
            if is_dir && ui.button(t("In neuem Fenster öffnen")).clicked() {
                new_window(Some(path));
                ui.close();
            }
            if is_dir && ui.button(t("Im Terminal öffnen")).clicked() {
                open_terminal(path);
                ui.close();
            }
            if !is_dir && ui.button(t("Speicherort öffnen")).clicked() {
                if let Some(par) = path.parent() {
                    self.pending.push(Action::Navigate(Loc::Dir(par.to_path_buf())));
                }
                ui.close();
            }
            ui.separator();
            if ui.add_enabled(in_dir, egui::Button::new(t("Ausschneiden")).shortcut_text("⌘-X")).clicked() {
                self.pending.push(Action::Cut);
                ui.close();
            }
            if ui.add(egui::Button::new(t("Kopieren")).shortcut_text("⌘-C")).clicked() {
                self.pending.push(Action::Copy);
                ui.close();
            }
            if ui.button(t("Als Pfad kopieren")).clicked() {
                ui.ctx().copy_text(path.display().to_string());
                ui.close();
            }
            if ui.add_enabled(in_dir, egui::Button::new(t("Komprimieren …"))).clicked() {
                self.pending.push(Action::Zip);
                ui.close();
            }
            ui.separator();
            ui.add_enabled_ui(in_dir, |ui| {
                ui.menu_button(t("Neu"), |ui| {
                    ui.set_min_width(200.0);
                    if ui.button(t("Ordner")).clicked() {
                        self.pending.push(Action::NewFolder);
                        ui.close();
                    }
                    if ui.button(t("Textdokument")).clicked() {
                        self.pending.push(Action::NewTextFile);
                        ui.close();
                    }
                });
                ui.menu_button(t("Senden an"), |ui| {
                    ui.set_min_width(230.0);
                    for (to, label) in send_targets() {
                        if ui.button(label).clicked() {
                            self.pending.push(Action::SendTo(to));
                            ui.close();
                        }
                    }
                });
            });
            ui.separator();
            if ui.add_enabled(in_dir, egui::Button::new(t("Umbenennen")).shortcut_text("F2")).clicked() {
                self.pending.push(Action::Rename);
                ui.close();
            }
            if ui.add_enabled(in_dir, egui::Button::new(t("Löschen")).shortcut_text(t("⌘-Rückschritt"))).clicked() {
                let shift = ui.input(|i| i.modifiers.shift);
                self.pending.push(Action::Delete(shift));
                ui.close();
            }
            if ui.add_enabled(in_dir, egui::Button::new(t("Endgültig löschen")).shortcut_text(t("Wahl-⌘-Rückschritt"))).clicked() {
                self.pending.push(Action::Delete(true));
                ui.close();
            }
            ui.separator();
            if ui.add(egui::Button::new(t("Eigenschaften")).shortcut_text("⌘-I")).clicked() {
                self.pending.push(Action::Properties);
                ui.close();
            }
        });
    }

    fn background_menu(&mut self, resp: &egui::Response) {
        if resp.clicked() {
            self.tab_mut().selected.clear();
            self.commit_rename();
        }
        let read_only = self.read_only_here();
        let can_paste = self.can_put_here() && self.can_paste();
        let remote = self.remote_here().is_some();
        resp.context_menu(|ui| {
            ui.set_min_width(220.0);
            ui.menu_button(t("Anzeigen"), |ui| {
                for (mode, label) in [
                    (ViewMode::Icons(96.0), t("Große Symbole")),
                    (ViewMode::Icons(64.0), t("Mittelgroße Symbole")),
                    (ViewMode::Icons(40.0), t("Kleine Symbole")),
                    (ViewMode::List, t("Liste")),
                    (ViewMode::Details, "Details"),
                ] {
                    if ui.radio(self.view == mode, label).clicked() {
                        self.view = mode;
                        ui.close();
                    }
                }
            });
            ui.menu_button(t("Sortieren nach"), |ui| {
                for (c, label) in [(Col::Name, "Name"), (Col::Date, t("Änderungsdatum")), (Col::Type, t("Typ")), (Col::Size, t("Größe")), (Col::Created, t("Erstelldatum")), (Col::Status, "Status")] {
                    if ui.radio(self.sort.0 == c, label).clicked() {
                        self.pending.push(Action::Sort(c));
                        ui.close();
                    }
                }
            });
            if ui.button(t("Aktualisieren")).clicked() {
                self.pending.push(Action::Refresh);
                ui.close();
            }
            ui.separator();
            if ui.add_enabled(can_paste, egui::Button::new(t("Einfügen")).shortcut_text("⌘-V")).clicked() {
                self.pending.push(Action::Paste);
                ui.close();
            }
            ui.add_enabled_ui(!read_only, |ui| {
                ui.menu_button(t("Neu"), |ui| {
                    if ui.button(t("Ordner")).clicked() {
                        self.pending.push(Action::NewFolder);
                        ui.close();
                    }
                    if !remote && ui.button(t("Textdokument")).clicked() {
                        self.pending.push(Action::NewTextFile);
                        ui.close();
                    }
                });
            });
            if remote {
                if ui.button(if read_only { t("Pfad kopieren") } else { t("Adresse kopieren") }).clicked() {
                    self.pending.push(Action::CopyPath);
                    ui.close();
                }
                return;
            }
            ui.separator();
            if ui.button(t("Im Terminal öffnen")).clicked() {
                if let Some(p) = self.tab().loc.path() {
                    open_terminal(p);
                }
                ui.close();
            }
            if ui.button(t("Eigenschaften")).clicked() {
                self.tab_mut().selected.clear();
                self.pending.push(Action::Properties);
                ui.close();
            }
        });
    }

    fn details_view(&mut self, ui: &mut Ui, items: &mut switch::Items, vis: &[usize]) {
        let full = ui.available_rect_before_wrap();
        let w = full.width();
        let show_loc = self.tab().search_active;
        let left = 12.0;
        let cols: Vec<(usize, ColState)> = self.columns.iter().copied().enumerate().filter(|(_, c)| c.visible).collect();

        // ---------------- header: click = sort, drag = move, edge drag = resize, right click = choose columns
        let (hrect, hresp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
        let painter = ui.painter().with_clip_rect(hrect);
        let mut x = hrect.min.x + left;
        let mut cell_rects: Vec<(usize, Rect)> = vec![];
        let pointer = ui.input(|i| i.pointer.interact_pos());
        for (idx, cs) in &cols {
            let r = Rect::from_min_size(pos2(x, hrect.min.y), vec2(cs.width, hrect.height()));
            cell_rects.push((*idx, r));
            let resp = ui.interact(r, ui.id().with(("hdr", *idx)), Sense::click_and_drag());
            let dragging_this = self.col_drag == Some(*idx);
            if dragging_this {
                painter.rect_filled(r, CornerRadius::ZERO, c_sel());
            } else if resp.hovered() {
                painter.rect_filled(r, CornerRadius::ZERO, c_hover());
            }
            let right = cs.col == Col::Size;
            let tx = if right { r.max.x - 10.0 } else { r.min.x + 8.0 };
            let al = if right { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
            painter.with_clip_rect(r.shrink2(vec2(2.0, 0.0))).text(pos2(tx, r.center().y), al, cs.col.label(), FontId::proportional(12.5), c_muted());
            if self.sort.0 == cs.col {
                icons::chevron(&painter, pos2(r.center().x, r.min.y + 5.0), 7.0, if self.sort.1 { Dir::Up } else { Dir::Down }, c_muted());
            }
            painter.line_segment([pos2(r.max.x, r.min.y + 6.0), pos2(r.max.x, r.max.y - 6.0)], Stroke::new(1.0, c_border()));
            if resp.clicked() {
                self.pending.push(Action::Sort(cs.col));
            }
            if resp.drag_started() {
                self.col_drag = Some(*idx);
            }
            if resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            self.header_menu(&resp);
            // Resize handle on the right edge (added last so it wins over the cell).
            let handle = Rect::from_center_size(pos2(r.max.x, r.center().y), vec2(8.0, r.height()));
            let hres = ui.interact(handle, ui.id().with(("hdr_resize", *idx)), Sense::drag());
            if hres.hovered() || hres.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if hres.dragged() {
                let dx = hres.drag_delta().x;
                let cw = &mut self.columns[*idx].width;
                *cw = (*cw + dx).clamp(50.0, 1200.0);
            }
            x += cs.width;
        }
        if show_loc {
            let r = Rect::from_min_size(pos2(x, hrect.min.y), vec2(240.0, hrect.height()));
            painter.text(pos2(r.min.x + 8.0, r.center().y), Align2::LEFT_CENTER, t("Ordner"), FontId::proportional(12.5), c_muted());
        }
        self.header_menu(&hresp);

        // Column being dragged: show it under the pointer plus an insertion marker.
        if let Some(from) = self.col_drag {
            let released = ui.input(|i| i.pointer.any_released() || !i.pointer.any_down());
            if let Some(p) = pointer {
                // Target slot: before the first column whose middle is right of the pointer.
                let mut target = cell_rects.len();
                for (k, (_, r)) in cell_rects.iter().enumerate() {
                    if p.x < r.center().x {
                        target = k;
                        break;
                    }
                }
                let marker_x = if target < cell_rects.len() { cell_rects[target].1.min.x } else { cell_rects.last().map(|c| c.1.max.x).unwrap_or(hrect.min.x) };
                if !released {
                    if let Some(cs) = self.columns.get(from) {
                        let ghost = Rect::from_center_size(pos2(p.x, hrect.center().y), vec2(cs.width.min(220.0), hrect.height() - 4.0));
                        let fg = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.id().with("colghost")));
                        fg.rect_filled(ghost, CornerRadius::ZERO, c_sel().gamma_multiply(0.85));
                        fg.rect_stroke(ghost, CornerRadius::ZERO, Stroke::new(1.0, c_sel_border()), StrokeKind::Inside);
                        fg.text(pos2(ghost.min.x + 8.0, ghost.center().y), Align2::LEFT_CENTER, cs.col.label(), FontId::proportional(12.5), c_text());
                        fg.line_segment([pos2(marker_x, hrect.min.y), pos2(marker_x, hrect.max.y)], Stroke::new(2.0, Color32::from_rgb(38, 160, 218)));
                    }
                } else {
                    // Drop: move column `from` to the slot `target` (among visible columns).
                    let to_idx = if target < cell_rects.len() { Some(cell_rects[target].0) } else { None };
                    if to_idx != Some(from) {
                        let item = self.columns.remove(from);
                        let pos = match to_idx {
                            Some(t) => {
                                let t = if t > from { t - 1 } else { t };
                                t
                            }
                            None => {
                                // After the last visible column.
                                let last = cell_rects.last().map(|c| c.0).unwrap_or(0);
                                let last = if last > from { last - 1 } else { last };
                                last + 1
                            }
                        };
                        self.columns.insert(pos.min(self.columns.len()), item);
                    }
                    self.col_drag = None;
                }
            } else if released {
                self.col_drag = None;
            }
        }

        let cols: Vec<ColState> = self.columns.iter().copied().filter(|c| c.visible).collect();
        let cut_set: HashSet<PathBuf> =
            self.clip.as_ref().filter(|c| c.cut).map(|c| c.paths.iter().cloned().collect()).unwrap_or_default();

        let mut area = egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]);
        if let Some(off) = self.take_scroll_index(vis).and_then(|(k, align, _)| row_scroll_offset(ui, k, ROW_H, align.is_none())) {
            area = area.vertical_scroll_offset(off);
        }
        // Rows sit directly below each other: tell show_rows there is no extra
        // spacing, otherwise its row maths drifts and the last rows can't be reached.
        let old_spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        // Where the name column starts.
        let name_x = left + cols.iter().take_while(|c| c.col != Col::Name).map(|c| c.width).sum::<f32>();
        let icon_in = |row: Rect| Rect::from_center_size(pos2(row.min.x + name_x + 16.0, row.center().y), vec2(17.0, 17.0));
        let out = area.show_rows(ui, ROW_H, vis.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.note_unseen_rows(ui, items, vis, &range, vec2(w, ROW_H), icon_in);
            for k in range {
                let e = self.tab().entries[vis[k]].clone();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::click());
                items.start(ui);
                let selected = self.tab().selected.contains(&e.path);
                let row = Rect::from_min_max(pos2(rect.min.x + 4.0, rect.min.y + 1.0), pos2(rect.max.x - 4.0, rect.max.y - 1.0));
                if selected {
                    ui.painter().rect_filled(row, CornerRadius::same(4), c_sel());
                } else if resp.hovered() {
                    ui.painter().rect_filled(row, CornerRadius::same(4), c_hover());
                } else if self.striped && k % 2 == 1 {
                    ui.painter().rect_filled(rect, CornerRadius::ZERO, c_stripe());
                }
                let dim = cut_set.contains(&e.path) || e.hidden;
                let tc = if dim { c_muted() } else { c_text() };
                let sub = FontId::proportional(12.5);
                let renaming = self.rename.as_ref().map(|r| r.path == e.path).unwrap_or(false);
                let mut x = rect.min.x + left;
                for cs in &cols {
                    let cell = Rect::from_min_max(pos2(x, rect.min.y), pos2(x + cs.width, rect.max.y));
                    let clip = ui.painter().with_clip_rect(cell.shrink2(vec2(2.0, 0.0)).intersect(rect));
                    match cs.col {
                        Col::Name => {
                            if self.checkboxes && (selected || resp.hovered()) {
                                icons::checkbox(ui.painter(), Rect::from_center_size(pos2(x - 2.0, rect.center().y), vec2(14.0, 14.0)), selected, c_text());
                            }
                            let ir = Rect::from_center_size(pos2(x + 16.0, rect.center().y), vec2(17.0, 17.0));
                            entry_icon(&clip, ir, &e);
                            icons::link_badge(&clip, ir, e.link);
                            if dim {
                                clip.rect_filled(ir.expand(1.0), CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 110));
                            }
                            if renaming {
                                let er = Rect::from_min_max(pos2(x + 30.0, rect.min.y + 2.0), pos2(x + cs.width - 6.0, rect.max.y - 2.0));
                                self.rename_field(ui, er);
                            } else {
                                // Up to a little before the next column.
                                let font = FontId::proportional(13.0);
                                long_name::draw(&clip, pos2(x + 32.0, rect.center().y), cs.width - 40.0, &self.shown_name(&e), self.kept_end(&e), font, tc, long_name::NAMES);
                            }
                        }
                        Col::Date => {
                            clip.text(pos2(x + 8.0, rect.center().y), Align2::LEFT_CENTER, fsops::fmt_time(e.modified), sub.clone(), c_muted());
                        }
                        Col::Created => {
                            clip.text(pos2(x + 8.0, rect.center().y), Align2::LEFT_CENTER, fsops::fmt_time(e.created), sub.clone(), c_muted());
                        }
                        Col::Status => {
                            if e.cloud != fsops::Cloud::Local {
                                // Only the symbol; the text is in the tooltip.
                                let ir = Rect::from_center_size(pos2(x + 20.0, rect.center().y), vec2(20.0, 15.0));
                                icons::cloud(&clip, ir, Color32::from_rgb(0, 120, 212), e.cloud == fsops::Cloud::Partial);
                                let tip = Rect::from_min_max(pos2(x, rect.min.y), pos2(x + cs.width, rect.max.y));
                                if ui.rect_contains_pointer(tip) {
                                    egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), ui.id().with(("cloudtip", k)), |ui| {
                                        ui.label(egui::RichText::new(e.cloud.label()).strong());
                                        ui.label(e.cloud.tooltip());
                                    });
                                }
                            }
                        }
                        Col::Type => {
                            clip.text(pos2(x + 8.0, rect.center().y), Align2::LEFT_CENTER, e.type_name(), sub.clone(), c_muted());
                        }
                        Col::Size => {
                            if !e.is_dir {
                                clip.text(pos2(x + cs.width - 10.0, rect.center().y), Align2::RIGHT_CENTER, fsops::size_kb(e.size), sub.clone(), c_muted());
                            }
                        }
                    }
                    x += cs.width;
                }
                if show_loc {
                    let par = e.path.parent().map(fsops::shown_path).unwrap_or_default();
                    ui.painter().with_clip_rect(Rect::from_min_max(pos2(x, rect.min.y), pos2(x + 236.0, rect.max.y)).intersect(rect)).text(
                        pos2(x + 8.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        par,
                        sub,
                        c_muted(),
                    );
                }
                if !renaming {
                    self.click_select(vis, k, &resp, ui, icon_in(rect));
                    self.item_menu(&resp, &e.path, e.is_dir);
                }
                items.done(ui, file_key(&e.path), &self.shown_name(&e), rect, icon_in(rect));
            }
        });
        ui.spacing_mut().item_spacing.y = old_spacing;
        let rest = Rect::from_min_max(pos2(full.min.x, out.inner_rect.min.y + vis.len() as f32 * ROW_H - out.state.offset.y), full.max);
        if rest.height() > 2.0 {
            let bg = ui.interact(rest.intersect(out.inner_rect), ui.id().with("listbg"), Sense::click());
            self.background_menu(&bg);
        }
    }

    /// Right-click menu of the column header: sort direction and which columns are shown.
    fn header_menu(&mut self, resp: &egui::Response) {
        resp.context_menu(|ui| {
            ui.set_min_width(200.0);
            for i in 0..self.columns.len() {
                let c = self.columns[i].col;
                let mut v = self.columns[i].visible;
                let enabled = c != Col::Name;
                if ui.add_enabled(enabled, egui::Checkbox::new(&mut v, c.label())).changed() {
                    self.columns[i].visible = v;
                }
            }
            ui.separator();
            if ui.radio(self.sort.1, t("Aufsteigend")).clicked() {
                if !self.sort.1 {
                    self.pending.push(Action::Sort(self.sort.0));
                }
                ui.close();
            }
            if ui.radio(!self.sort.1, t("Absteigend")).clicked() {
                if self.sort.1 {
                    self.pending.push(Action::Sort(self.sort.0));
                }
                ui.close();
            }
            ui.separator();
            if ui.button(t("Standardspalten wiederherstellen")).clicked() {
                self.columns = default_columns();
                ui.close();
            }
        });
    }

    fn list_view(&mut self, ui: &mut Ui, items: &mut switch::Items, vis: &[usize]) {
        let full = ui.available_rect_before_wrap();
        let col_w = 260.0;
        let rows_per_col = ((full.height() - 10.0) / ROW_H).floor().max(1.0) as usize;
        let ncols = vis.len().div_ceil(rows_per_col);
        let target = self.take_scroll_index(vis);
        egui::ScrollArea::horizontal().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            let (area, bg) = ui.allocate_exact_size(vec2((ncols as f32 * col_w + 20.0).max(full.width()), full.height() - 4.0), Sense::click());
            self.background_menu(&bg);
            for k in 0..vis.len() {
                let cx = k / rows_per_col;
                let cy = k % rows_per_col;
                let rect = Rect::from_min_size(area.min + vec2(8.0 + cx as f32 * col_w, 6.0 + cy as f32 * ROW_H), vec2(col_w - 8.0, ROW_H));
                if let Some((_, align, at_once)) = target.filter(|t| t.0 == k) {
                    scroll_to_item(ui, rect, align, at_once);
                }
                self.small_item(ui, items, vis, k, rect);
            }
        });
    }

    fn small_item(&mut self, ui: &mut Ui, items: &mut switch::Items, vis: &[usize], k: usize, rect: Rect) {
        let ir = Rect::from_center_size(pos2(rect.min.x + 14.0, rect.center().y), vec2(17.0, 17.0));
        if !ui.clip_rect().intersects(rect) {
            if switch::Items::near(ui, rect) {
                items.unseen(file_key(&self.tab().entries[vis[k]].path), rect, ir);
            }
            return;
        }
        let e = self.tab().entries[vis[k]].clone();
        items.start(ui);
        let resp = ui.interact(rect, ui.id().with(("it", &e.path)), Sense::click());
        let selected = self.tab().selected.contains(&e.path);
        if selected {
            ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(4), c_sel());
        } else if resp.hovered() {
            ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(4), c_hover());
        }
        entry_icon(ui.painter(), ir, &e);
        icons::cloud_badge(ui.painter(), ir, e.cloud);
        icons::link_badge(ui.painter(), ir, e.link);
        let renaming = self.rename.as_ref().map(|r| r.path == e.path).unwrap_or(false);
        if renaming {
            self.rename_field(ui, Rect::from_min_max(pos2(rect.min.x + 28.0, rect.min.y + 2.0), rect.max - vec2(2.0, 2.0)));
        } else {
            let at = pos2(rect.min.x + 30.0, rect.center().y);
            let font = FontId::proportional(13.0);
            long_name::draw(&ui.painter().with_clip_rect(rect.shrink(2.0)), at, rect.width() - 34.0, &self.shown_name(&e), self.kept_end(&e), font, c_text(), long_name::NAMES);
            self.click_select(vis, k, &resp, ui, ir);
            self.item_menu(&resp, &e.path, e.is_dir);
        }
        items.done(ui, file_key(&e.path), &self.shown_name(&e), rect, ir);
    }

    fn icons_view(&mut self, ui: &mut Ui, items: &mut switch::Items, vis: &[usize], icon: f32) {
        if icon < 48.0 {
            // Small icons: flowing rows of compact items.
            let full = ui.available_rect_before_wrap();
            let col_w = 220.0;
            let per_row = ((full.width() - 16.0) / col_w).floor().max(1.0) as usize;
            let rows = vis.len().div_ceil(per_row);
            let target = self.take_scroll_index(vis);
            egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
                let (area, bg) = ui.allocate_exact_size(vec2(full.width(), (rows as f32 * ROW_H + 20.0).max(full.height() - 4.0)), Sense::click());
                self.background_menu(&bg);
                for k in 0..vis.len() {
                    let rect = Rect::from_min_size(
                        area.min + vec2(8.0 + (k % per_row) as f32 * col_w, 6.0 + (k / per_row) as f32 * ROW_H),
                        vec2(col_w - 6.0, ROW_H),
                    );
                    if let Some((_, align, at_once)) = target.filter(|t| t.0 == k) {
                        scroll_to_item(ui, rect, align, at_once);
                    }
                    self.small_item(ui, items, vis, k, rect);
                }
            });
            return;
        }
        let full = ui.available_rect_before_wrap();
        let cell = vec2(icon + 40.0, icon + 52.0);
        let per_row = ((full.width() - 16.0) / (cell.x + 4.0)).floor().max(1.0) as usize;
        let rows = vis.len().div_ceil(per_row);
        let target = self.take_scroll_index(vis);
        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            let (area, bg) = ui.allocate_exact_size(vec2(full.width(), (rows as f32 * (cell.y + 4.0) + 20.0).max(full.height() - 4.0)), Sense::click());
            self.background_menu(&bg);
            let clip = ui.clip_rect();
            for k in 0..vis.len() {
                let rect = Rect::from_min_size(
                    area.min + vec2(8.0 + (k % per_row) as f32 * (cell.x + 4.0), 8.0 + (k / per_row) as f32 * (cell.y + 4.0)),
                    cell,
                );
                if let Some((_, align, at_once)) = target.filter(|t| t.0 == k) {
                    scroll_to_item(ui, rect, align, at_once);
                }
                let ir = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 8.0 + icon / 2.0), vec2(icon, icon));
                if !clip.intersects(rect) {
                    if switch::Items::near(ui, rect) {
                        items.unseen(file_key(&self.tab().entries[vis[k]].path), rect, ir);
                    }
                    continue;
                }
                let e = self.tab().entries[vis[k]].clone();
                items.start(ui);
                let resp = ui.interact(rect, ui.id().with(("ic", &e.path)), Sense::click());
                let selected = self.tab().selected.contains(&e.path);
                if selected {
                    ui.painter().rect_filled(rect, CornerRadius::same(4), c_sel());
                    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, c_sel_border()), StrokeKind::Inside);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(4), c_hover());
                }
                // Large and extra large icons: pictures show a thumbnail.
                match (icon >= 96.0).then(|| self.thumbs.get(ui.ctx(), &e)).flatten() {
                    Some(tex) => picture::paint_thumb(ui.painter(), &tex, ir),
                    None => entry_icon(ui.painter(), ir, &e),
                }
                icons::cloud_badge(ui.painter(), ir, e.cloud);
                icons::link_badge(ui.painter(), ir, e.link);
                let renaming = self.rename.as_ref().map(|r| r.path == e.path).unwrap_or(false);
                let tr = Rect::from_min_max(pos2(rect.min.x + 3.0, rect.min.y + icon + 14.0), rect.max - vec2(3.0, 2.0));
                if renaming {
                    self.rename_field(ui, Rect::from_min_size(tr.min, vec2(tr.width(), 22.0)));
                } else {
                    let mut job = egui::text::LayoutJob::simple(self.shown_name(&e), FontId::proportional(12.5), c_text(), tr.width());
                    job.halign = Align::Center;
                    job.wrap.max_rows = 2;
                    job.wrap.break_anywhere = true;
                    let g = ui.painter().layout_job(job);
                    ui.painter().galley(pos2(tr.center().x, tr.min.y), g, c_text());
                    self.click_select(vis, k, &resp, ui, ir);
                    self.item_menu(&resp, &e.path, e.is_dir);
                }
                items.done(ui, file_key(&e.path), &self.shown_name(&e), rect, ir);
            }
        });
    }

    fn tiles_view(&mut self, ui: &mut Ui, items: &mut switch::Items, vis: &[usize]) {
        let full = ui.available_rect_before_wrap();
        // Tile height from the real font size: name + type + size always fit.
        let (name_h, small_h) = ui.fonts_mut(|f| (f.row_height(&FontId::proportional(13.5)), f.row_height(&FontId::proportional(12.0))));
        let cell = vec2(300.0, (name_h + 2.0 * small_h + 20.0).max(70.0).ceil());
        let per_row = ((full.width() - 16.0) / (cell.x + 6.0)).floor().max(1.0) as usize;
        let rows = vis.len().div_ceil(per_row);
        let target = self.take_scroll_index(vis);
        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            let (area, bg) = ui.allocate_exact_size(vec2(full.width(), (rows as f32 * (cell.y + 4.0) + 20.0).max(full.height() - 4.0)), Sense::click());
            self.background_menu(&bg);
            let clip = ui.clip_rect();
            for k in 0..vis.len() {
                let rect = Rect::from_min_size(
                    area.min + vec2(10.0 + (k % per_row) as f32 * (cell.x + 6.0), 8.0 + (k / per_row) as f32 * (cell.y + 4.0)),
                    cell,
                );
                if let Some((_, align, at_once)) = target.filter(|t| t.0 == k) {
                    scroll_to_item(ui, rect, align, at_once);
                }
                if !clip.intersects(rect) {
                    if switch::Items::near(ui, rect) {
                        items.unseen(file_key(&self.tab().entries[vis[k]].path), rect, rich_icon(rect, 48.0));
                    }
                    continue;
                }
                let e = self.tab().entries[vis[k]].clone();
                let lines = vec![e.type_name(), if e.is_dir { String::new() } else { fsops::size_human(e.size) }];
                items.start(ui);
                self.rich_item_cols(ui, vis, k, rect, &e, 48.0, lines, vec![]);
                items.done(ui, file_key(&e.path), &self.shown_name(&e), rect, rich_icon(rect, 48.0));
            }
        });
    }

    /// Position (in the shown list) of the item to scroll to, if one is pending.
    /// With the alignment for `scroll_to_rect`: None = only as far as needed (arrow keys).
    fn take_scroll_index(&mut self, vis: &[usize]) -> Option<(usize, Option<Align>, bool)> {
        let target = self.scroll_to.take()?;
        let keep = std::mem::take(&mut self.scroll_keep);
        let at_once = std::mem::take(&mut self.scroll_at_once);
        let entries = &self.tab().entries;
        let k = vis.iter().position(|&i| entries[i].path == target)?;
        Some((k, if keep { None } else { Some(Align::Center) }, at_once))
    }

    fn content_view(&mut self, ui: &mut Ui, items: &mut switch::Items, vis: &[usize]) {
        let w = ui.available_width();
        // Like Windows: name + type on the left, date + size on the right – two
        // lines each. Row height comes from the real font size, so nothing is
        // ever cut off (any resolution or text size).
        let (name_h, small_h) = ui.fonts_mut(|f| (f.row_height(&FontId::proportional(13.5)), f.row_height(&FontId::proportional(12.0))));
        let h = (name_h + small_h + 18.0).max(52.0).ceil();
        let mut area = egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]);
        if let Some(off) = self.take_scroll_index(vis).and_then(|(k, align, _)| row_scroll_offset(ui, k, h, align.is_none())) {
            area = area.vertical_scroll_offset(off);
        }
        // Rows sit directly below each other: tell show_rows there is no extra
        // spacing, otherwise its row maths drifts and the last rows can't be reached.
        let old_spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let out = area.show_rows(ui, h, vis.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.note_unseen_rows(ui, items, vis, &range, vec2(w, h), |row| rich_icon(row.shrink2(vec2(4.0, 1.0)), 40.0));
            for k in range {
                let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                items.start(ui);
                let e = self.tab().entries[vis[k]].clone();
                let lines = vec![tf("Typ: {}", &[&e.type_name()])];
                let right = vec![
                    tf("Änderungsdatum: {}", &[&fsops::fmt_time(e.modified)]),
                    if e.is_dir { String::new() } else { tf("Größe: {}", &[&fsops::size_human(e.size)]) },
                ];
                self.rich_item_cols(ui, vis, k, rect.shrink2(vec2(4.0, 1.0)), &e, 40.0, lines, right);
                ui.painter().line_segment([pos2(rect.min.x + 8.0, rect.max.y), pos2(rect.max.x - 8.0, rect.max.y)], Stroke::new(1.0, c_border()));
                items.done(ui, file_key(&e.path), &self.shown_name(&e), rect, rich_icon(rect.shrink2(vec2(4.0, 1.0)), 40.0));
            }
        });
        ui.spacing_mut().item_spacing.y = old_spacing;
        let rest = Rect::from_min_max(pos2(out.inner_rect.min.x, out.inner_rect.min.y + vis.len() as f32 * h - out.state.offset.y), out.inner_rect.max);
        if rest.height() > 2.0 {
            let bg = ui.interact(rest, ui.id().with("contentbg"), Sense::click());
            self.background_menu(&bg);
        }
    }

    /// Notes the rows just above and below those `show_rows` draws (`range`), before they are drawn.
    fn note_unseen_rows(&self, ui: &Ui, items: &mut switch::Items, vis: &[usize], range: &std::ops::Range<usize>, size: egui::Vec2, icon: impl Fn(Rect) -> Rect) {
        let top = ui.cursor().min;
        let near = (range.start.saturating_sub(50)..range.start).chain(range.end..(range.end + 50).min(vis.len()));
        for k in near {
            let row = Rect::from_min_size(top + vec2(0.0, (k as f32 - range.start as f32) * size.y), size);
            items.unseen(file_key(&self.tab().entries[vis[k]].path), row, icon(row));
        }
    }

    /// Icon on the left, name and extra lines of info on the right (Kacheln / Inhalt).
    #[allow(clippy::too_many_arguments)]
    fn rich_item_cols(&mut self, ui: &mut Ui, vis: &[usize], k: usize, rect: Rect, e: &Entry, icon: f32, lines: Vec<String>, right: Vec<String>) {
        let resp = ui.interact(rect, ui.id().with(("rich", &e.path)), Sense::click());
        let selected = self.tab().selected.contains(&e.path);
        if selected {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, c_sel());
            ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, c_sel_border()), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, c_hover());
        } else if self.striped && self.view == ViewMode::Content && k % 2 == 1 {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, c_stripe());
        }
        let ir = rich_icon(rect, icon);
        entry_icon(ui.painter(), ir, &e);
        icons::cloud_badge(ui.painter(), ir, e.cloud);
        icons::link_badge(ui.painter(), ir, e.link);
        let tx = ir.max.x + 12.0;
        let renaming = self.rename.as_ref().map(|r| r.path == e.path).unwrap_or(false);
        let clip = ui.painter().with_clip_rect(rect.shrink(2.0));
        let lines: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
        let right: Vec<String> = right.into_iter().filter(|l| !l.is_empty()).collect();
        let name_font = FontId::proportional(13.5);
        let small_font = FontId::proportional(12.0);
        let (name_h, small_h) = ui.fonts_mut(|f| (f.row_height(&name_font), f.row_height(&small_font)));
        let gap = 2.0;
        // Right column (date, size): as wide as its longest line, at the right edge.
        let right_w = right
            .iter()
            .map(|l| ui.painter().layout_no_wrap(l.clone(), small_font.clone(), c_muted()).size().x)
            .fold(0.0f32, f32::max);
        let right_x = if right.is_empty() { rect.max.x } else { (rect.max.x - right_w - 16.0).max(tx + 120.0) };
        let left_w = (right_x - tx - 16.0).max(40.0);
        // Left block (name + lines), vertically centred.
        let total = name_h + lines.len() as f32 * (small_h + gap);
        let mut y = rect.center().y - total / 2.0;
        if renaming {
            self.rename_field(ui, Rect::from_min_size(pos2(tx, y + name_h / 2.0 - 11.0), vec2(rect.max.x - tx - 6.0, 22.0)));
        } else {
            long_name::draw(&clip, pos2(tx, y + name_h / 2.0), left_w, &self.shown_name(e), self.kept_end(e), name_font.clone(), c_text(), long_name::NAMES);
        }
        y += name_h + gap;
        for l in &lines {
            clip.galley(pos2(tx, y), elided(ui, l.clone(), small_font.clone(), c_muted(), left_w), c_muted());
            y += small_h + gap;
        }
        if !right.is_empty() {
            let total = right.len() as f32 * small_h + (right.len() as f32 - 1.0) * gap;
            let mut y = rect.center().y - total / 2.0;
            for l in &right {
                clip.galley(pos2(right_x, y), elided(ui, l.clone(), small_font.clone(), c_muted(), rect.max.x - right_x - 4.0), c_muted());
                y += small_h + gap;
            }
        }
        if !renaming {
            self.click_select(vis, k, &resp, ui, ir);
            self.item_menu(&resp, &e.path, e.is_dir);
        }
    }

    fn rename_field(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(r) = self.rename.as_mut() else { return };
        ui.painter().rect_filled(rect, CornerRadius::ZERO, c_bg());
        ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, Color32::from_rgb(0, 120, 215)), StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(4.0, 2.0))));
        let te = egui::TextEdit::singleline(&mut r.text)
            .frame(false)
            .text_color(c_text())
            .desired_width(rect.width() - 8.0)
            .font(FontId::proportional(13.0));
        let out = te.show(&mut child);
        if r.focus {
            out.response.request_focus();
            // Select the name without its extension, like Explorer does.
            let stem_len = if r.path.is_dir() {
                r.text.chars().count()
            } else {
                Path::new(&r.text).file_stem().map(|s| s.to_string_lossy().chars().count()).unwrap_or(0)
            };
            let mut state = out.state.clone();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(stem_len),
            )));
            state.store(ui.ctx(), out.response.id);
            r.focus = false;
        }
        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        if esc {
            self.rename = None;
        } else if out.response.lost_focus() {
            self.commit_rename();
        }
    }

    fn home_view(&mut self, ui: &mut Ui) {
        let files = self.home_recent();
        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(8.0);
            let folders = self.pinned.clone();
            let key = PathBuf::from("::grp_freq");
            if group_header(ui, &tf("Häufig verwendete Ordner ({})", &[&folders.len()]), !self.expanded.contains(&key)) {
                if !self.expanded.remove(&key) {
                    self.expanded.insert(key.clone());
                }
            }
            if !self.expanded.contains(&key) {
                ui.add_space(6.0);
                let width = ui.available_width();
                let tile = vec2(330.0, 100.0);
                let per_row = ((width - 60.0) / (tile.x + 12.0)).floor().max(1.0) as usize;
                let rows = folders.len().div_ceil(per_row);
                let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * tile.y + 4.0), Sense::hover());
                let home = dirs::home_dir();
                for (k, p) in folders.iter().enumerate() {
                    let r = Rect::from_min_size(area.min + vec2(50.0 + (k % per_row) as f32 * (tile.x + 12.0), (k / per_row) as f32 * tile.y), tile - vec2(0.0, 4.0));
                    let resp = ui.interact(r, ui.id().with(("qa", k)), Sense::click());
                    let sel = self.tab().selected.contains(p);
                    if sel {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, c_sel());
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, c_hover());
                    }
                    let name = display_name(p);
                    let ir = Rect::from_center_size(pos2(r.min.x + 36.0, r.center().y), vec2(56.0, 56.0));
                    named_folder(ui.painter(), ir, p, &name);
                    let sub = match (p.parent(), &home) {
                        (Some(par), Some(h)) if par == h.as_path() => t("Dieser Rechner").to_string(),
                        (Some(par), _) => display_name(par),
                        _ => t("Dieser Rechner").to_string(),
                    };
                    let tx = r.min.x + 80.0;
                    let clip = ui.painter().with_clip_rect(r);
                    long_name::draw(&clip, pos2(tx, r.min.y + 22.0), r.max.x - tx - 6.0, &name, 0, FontId::proportional(15.0), c_text(), long_name::NAMES);
                    clip.text(pos2(tx, r.min.y + 48.0), Align2::LEFT_CENTER, sub, FontId::proportional(14.0), c_muted());
                    icons::pin(ui.painter(), Rect::from_center_size(pos2(tx + 8.0, r.min.y + 74.0), vec2(13.0, 13.0)), c_muted());
                    if resp.clicked() {
                        let tab = self.tab_mut();
                        tab.selected.clear();
                        tab.selected.insert(p.clone());
                    }
                    if resp.double_clicked() {
                        self.pending.push(Action::Navigate(Loc::Dir(p.clone())));
                    }
                    self.dir_context_menu(&resp, p);
                }
            }
            ui.add_space(10.0);
            let key2 = PathBuf::from("::grp_recent");
            if group_header(ui, &tf("Zuletzt verwendete Dateien ({})", &[&files.len()]), !self.expanded.contains(&key2)) {
                if !self.expanded.remove(&key2) {
                    self.expanded.insert(key2.clone());
                }
            }
            if self.expanded.contains(&key2) {
                return;
            }
            ui.add_space(4.0);
            if files.is_empty() {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(50.0);
                    ui.label(egui::RichText::new(t("Nach dem Öffnen einiger Dateien werden hier die neuesten angezeigt.")).color(c_muted()));
                });
            }
            let w = ui.available_width();
            let name_w = (w - 420.0).max(200.0);
            for (k, f) in files.into_iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::click());
                let row = Rect::from_min_max(pos2(rect.min.x + 44.0, rect.min.y), rect.max);
                if self.tab().selected.contains(&f.path) {
                    ui.painter().rect_filled(row, CornerRadius::ZERO, c_sel());
                } else if resp.hovered() {
                    ui.painter().rect_filled(row, CornerRadius::ZERO, c_hover());
                } else if self.striped && k % 2 == 1 {
                    ui.painter().rect_filled(row, CornerRadius::ZERO, c_stripe());
                }
                icons::for_kind(ui.painter(), Rect::from_center_size(pos2(row.min.x + 16.0, rect.center().y), vec2(17.0, 17.0)), fsops::kind_of(false, &f.ext()));
                let at = pos2(row.min.x + 32.0, rect.center().y);
                let font = FontId::proportional(13.0);
                long_name::draw(ui.painter(), at, name_w - 40.0, &self.shown_name(&f), self.kept_end(&f), font, c_text(), long_name::NAMES);
                ui.painter().with_clip_rect(rect).text(
                    pos2(row.min.x + name_w + 10.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    f.path.parent().map(fsops::shown_path).unwrap_or_default(),
                    FontId::proportional(12.5),
                    c_muted(),
                );
                if resp.clicked() {
                    let tab = self.tab_mut();
                    tab.selected.clear();
                    tab.selected.insert(f.path.clone());
                }
                if resp.double_clicked() {
                    self.pending.push(Action::Open(f.path.clone()));
                }
                let p = f.path.clone();
                resp.context_menu(|ui| {
                    if ui.button(t("Öffnen")).clicked() {
                        self.pending.push(Action::Open(p.clone()));
                        ui.close();
                    }
                    if ui.button(t("Dateispeicherort öffnen")).clicked() {
                        if let Some(par) = p.parent() {
                            self.pending.push(Action::Navigate(Loc::Dir(par.to_path_buf())));
                        }
                        ui.close();
                    }
                    if ui.button(t("Als Pfad kopieren")).clicked() {
                        ui.ctx().copy_text(p.display().to_string());
                        ui.close();
                    }
                });
            }
            ui.add_space(10.0);
        });
    }

    fn home_recent(&self) -> Vec<Entry> {
        let mut files: Vec<Entry> = self.recent.iter().filter(|p| p.exists()).map(|p| fsops::entry_from(p.clone())).collect();
        for f in &self.recent_files {
            if !files.iter().any(|x| x.path == f.path) {
                files.push(f.clone());
            }
        }
        files.truncate(20);
        files
    }

    /// How much of the end of `shown_name` stays whole when the name runs out (`long_name`): the
    /// extension, if it is shown. Folders keep nothing.
    fn kept_end(&self, e: &Entry) -> usize {
        if e.is_dir || !self.show_ext {
            return 0;
        }
        e.name.rfind('.').filter(|i| *i > 0 && e.name.len() - i <= 12).map_or(0, |i| e.name.len() - i)
    }

    fn shown_name(&self, e: &Entry) -> String {
        if self.show_ext || e.is_dir {
            return e.name.clone();
        }
        match e.name.rfind('.') {
            Some(i) if i > 0 => e.name[..i].to_string(),
            _ => e.name.clone(),
        }
    }

    fn thispc_view(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(10.0);
            section_title(ui, t("Ordner"));
            let width = ui.available_width();
            let tile = vec2(230.0, 62.0);
            let per_row = ((width - 20.0) / (tile.x + 8.0)).floor().max(1.0) as usize;
            let folders = known_folders();
            let rows = folders.len().div_ceil(per_row);
            let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (tile.y + 6.0)), Sense::hover());
            for (k, (name, p)) in folders.iter().enumerate() {
                let r = Rect::from_min_size(area.min + vec2(16.0 + (k % per_row) as f32 * (tile.x + 8.0), (k / per_row) as f32 * (tile.y + 6.0)), tile);
                let resp = ui.interact(r, ui.id().with(("pcf", k)), Sense::click());
                self.drop_zone(ui, r, Rect::from_center_size(pos2(r.min.x + 30.0, r.center().y), vec2(36.0, 36.0)), DropDest::Dir(p.clone()));
                if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(6), c_hover());
                }
                let fr = Rect::from_center_size(pos2(r.min.x + 30.0, r.center().y), vec2(36.0, 36.0));
                named_folder(ui.painter(), fr, p, name);
                ui.painter().text(pos2(r.min.x + 60.0, r.center().y), Align2::LEFT_CENTER, *name, FontId::proportional(13.5), c_text());
                if resp.double_clicked() || resp.clicked() {
                    self.pending.push(Action::Navigate(Loc::Dir(p.clone())));
                }
                self.dir_context_menu(&resp, p);
            }
            ui.add_space(14.0);
            section_title(ui, t("Geräte und Laufwerke"));
            // Drives of the Mac, then disk images opened in Challenger.
            let mut drives: Vec<(String, PathBuf, Option<(u64, u64)>, volumes::Kind, Option<image_ui::DriveRow>)> =
                self.drives.iter().map(|d| (d.name.clone(), d.path.clone(), d.space, d.kind, None)).collect();
            drives.extend(self.image_drives().into_iter().map(|d| (d.title.clone(), d.image.clone(), d.space, d.volume(), Some(d))));
            let tile = vec2(330.0, 72.0);
            let per_row = ((width - 20.0) / (tile.x + 8.0)).floor().max(1.0) as usize;
            let rows = drives.len().div_ceil(per_row);
            let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (tile.y + 6.0)), Sense::hover());
            for (k, (name, p, space, kind, image)) in drives.iter().enumerate() {
                let r = Rect::from_min_size(area.min + vec2(16.0 + (k % per_row) as f32 * (tile.x + 8.0), (k / per_row) as f32 * (tile.y + 6.0)), tile);
                let resp = ui.interact(r, ui.id().with(("drv", k)), Sense::click());
                let dest = match image {
                    None => Some(DropDest::Dir(p.clone())),
                    Some(d) => self.takes_files(d.id).then(|| DropDest::Remote(d.id, "/".into())),
                };
                if let Some(dest) = dest {
                    self.drop_zone(ui, r, Rect::from_center_size(pos2(r.min.x + 30.0, r.center().y), vec2(40.0, 40.0)), dest);
                }
                if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(6), c_hover());
                }
                let icon = Rect::from_center_size(pos2(r.min.x + 30.0, r.center().y), vec2(40.0, 40.0));
                volume_icon(ui.painter(), icon, *kind);
                ui.painter().text(pos2(r.min.x + 62.0, r.min.y + 16.0), Align2::LEFT_CENTER, name, FontId::proportional(13.5), c_text());
                let bar = Rect::from_min_size(pos2(r.min.x + 62.0, r.min.y + 30.0), vec2(r.width() - 80.0, 14.0));
                draw_usage_bar(ui.painter(), bar, *space);
                let info = match (space, image) {
                    (Some((total, free)), Some(d)) if !d.writable => tf("{} frei von {} · {}, nur lesen", &[&fsops::size_gb(*free), &fsops::size_gb(*total), &d.kind]),
                    (Some((total, free)), Some(d)) => tf("{} frei von {} · {}, beschreibbar", &[&fsops::size_gb(*free), &fsops::size_gb(*total), &d.kind]),
                    (Some((total, free)), None) => tf("{} frei von {}", &[&fsops::size_gb(*free), &fsops::size_gb(*total)]),
                    (None, Some(d)) if !d.ready => t("Wird geöffnet …").to_string(),
                    (None, _) => fsops::shown_path(p),
                };
                ui.painter().with_clip_rect(r).text(pos2(r.min.x + 62.0, r.min.y + 58.0), Align2::LEFT_CENTER, info, FontId::proportional(12.0), c_muted());
                if let Some((total, free)) = space {
                    let resp2 = resp.clone();
                    resp2.on_hover_text(tf("{}\nBelegt: {}\nFrei: {}\nGesamt: {}", &[&p.display(), &fsops::size_gb(total.saturating_sub(*free)), &fsops::size_gb(*free), &fsops::size_gb(*total)]));
                }
                match image {
                    Some(d) => {
                        if (resp.double_clicked() || resp.clicked()) && d.ready {
                            if let Some(loc) = self.remote_loc(d.id, "/".into()) {
                                self.pending.push(Action::Navigate(loc));
                            }
                        }
                        self.image_drive_menu(&resp, d);
                    }
                    None => {
                        if resp.double_clicked() || resp.clicked() {
                            self.pending.push(Action::Navigate(Loc::Dir(p.clone())));
                        }
                        self.dir_context_menu(&resp, p);
                    }
                }
            }
            // Drives macOS does not mount itself (ext4 from Linux …).
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let link = ui.add(egui::Label::new(egui::RichText::new(t("Laufwerk mit Challenger lesen …")).color(ACCENT)).sense(Sense::click()));
                if link.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if link.clicked() {
                    self.open_device_picker();
                }
                link.on_hover_text(t("Laufwerke, die macOS nicht selbst öffnet, zum Beispiel ext4 von Linux. Challenger liest sie nur; macOS fragt dafür nach dem Passwort eines Administrators."));
            });
        });
    }

    /// Navigation pane on the left, preview, details or terminal pane on the right.
    fn side_panes(&mut self, ctx: &egui::Context) {
        let effect = if crate::mac::reduce_motion() { motion::Effect::Cut } else { motion::Effect::Cascade };
        let motion = motion::Motion { effect, secs: 0.53, held: std::env::var("CHALLENGER_SHOT_PANES_AT").ok().and_then(|v| v.parse().ok()) };
        let nav = motion::Pane {
            id: self.own_id("nav"),
            side: motion::Side::Left,
            width: self.nav_width,
            range: egui::Rangef::new(150.0, 420.0),
            frame: egui::Frame::new().fill(c_bg()).inner_margin(Margin { left: 0, right: 2, top: 0, bottom: 0 }),
            content: 0,
            button: None,
        };
        if let Some(w) = nav.show(ctx, self.show_nav, motion, |ui| self.nav_pane(ui)).width {
            self.nav_width = w.round();
        }
        let remote = self.remote_here().is_some();
        // Wider than the other two, with a pane of its own; it also stays on a server's tab.
        let terminal = motion::Pane {
            id: self.own_id("terminal pane"),
            side: motion::Side::Right,
            width: self.terminal_width,
            range: term_ui::WIDTHS,
            frame: egui::Frame::new().fill(c_bg()).inner_margin(Margin { left: 8, right: 8, top: 4, bottom: 4 }),
            content: 0,
            button: None,
        };
        if let Some(w) = terminal.show(ctx, self.pane == Some(Pane::Terminal), motion, |ui| self.terminal_pane(ui)).width {
            self.terminal_width = w.round();
        }
        let open = self.pane.filter(|p| !remote && *p != Pane::Terminal);
        self.pane_shown = open.unwrap_or(self.pane_shown);
        let pane = self.pane_shown;
        let right = motion::Pane {
            id: self.own_id("details"),
            side: motion::Side::Right,
            width: 280.0,
            range: egui::Rangef::new(200.0, 500.0),
            frame: egui::Frame::new().fill(c_bg()).inner_margin(Margin::symmetric(14, 6)),
            content: pane as u64,
            button: None,
        };
        // It cannot show anything of a server, not even while it goes away.
        let motion = if remote { motion::Motion { effect: motion::Effect::Cut, held: None, ..motion } } else { motion };
        right.show(ctx, open.is_some(), motion, |ui| self.details_pane(ui, pane));
    }

    fn details_pane(&mut self, ui: &mut Ui, pane: Pane) {
        if let Some(d) = self.tab().loc.path().map(Path::to_path_buf) {
            self.drop_zone(ui, ui.max_rect(), Rect::NOTHING, DropDest::Pane(d));
        }
        if pane == Pane::Preview {
            let sel = self.selected_paths();
            let Some(p) = sel.first().cloned() else {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| ui.label(egui::RichText::new(t("Wählen Sie die Datei aus, für die eine Vorschau angezeigt werden soll.")).color(c_muted())));
                return;
            };
            let e = fsops::entry_from(p);
            if self.picture_preview(ui, &e) {
                return;
            }
            let kind = e.kind();
            if matches!(kind, Kind::Text | Kind::Code) {
                // In every frame, so no more than what is shown.
                let mut bytes = vec![];
                if std::fs::File::open(&e.path).and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, 20_000), &mut bytes)).is_ok() {
                    text_preview(ui, &crate::textfile::decode(&bytes, &e.ext()), &e.ext());
                    return;
                }
            }
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(128.0, 128.0), Sense::hover());
                entry_icon(ui.painter(), r, &e);
                ui.add_space(10.0);
                ui.label(egui::RichText::new(t("Keine Vorschau verfügbar.")).color(c_muted()));
            });
            return;
        }
        let sel = self.selected_paths();
        ui.add_space(14.0);
        let entry = if let Some(p) = sel.first() {
            Some(fsops::entry_from(p.clone()))
        } else {
            self.tab().loc.path().map(|p| fsops::entry_from(p.to_path_buf()))
        };
        let Some(e) = entry else {
            ui.label(egui::RichText::new(t("Wählen Sie eine Datei aus, um Details anzuzeigen.")).color(c_muted()));
            return;
        };
        let pic = if sel.len() <= 1 { self.picture(ui.ctx(), &e) } else { None };
        // Picture height: leave room for the details below it in small windows.
        let pic_h = (ui.available_height() * 0.38).clamp(110.0, 260.0);
        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
            // Keep text clear of the scroll bar, which floats over the content.
            ui.set_max_width(ui.available_width() - 12.0);
            ui.vertical_centered(|ui| {
                if !picture::details_picture(ui, pic.as_ref(), pic_h) {
                    let (r, _) = ui.allocate_exact_size(vec2(96.0, 96.0), Sense::hover());
                    entry_icon(ui.painter(), r, &e);
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new(if sel.len() > 1 { tf("{} Elemente ausgewählt", &[&sel.len()]) } else { e.name.clone() }).size(15.0).strong().color(c_text()));
            });
            if sel.len() > 1 {
                return;
            }
            let info = pic.as_ref().and_then(|p| p.info.clone());
            let rows = info.iter().flat_map(|i| i.image.iter().chain(i.photo.iter()).map(|r| r.0));
            let label_w = picture::label_width(ui, ["Typ", "Größe", "Geändert", "Ort"].into_iter().chain(rows));
            ui.add_space(10.0);
            ui.label(egui::RichText::new(t("Eigenschaften")).strong().color(c_text()));
            ui.add_space(4.0);
            egui::Grid::new("detgrid").num_columns(2).spacing([10.0, 6.0]).min_col_width(label_w).show(ui, |ui| {
                ui.label(egui::RichText::new(t("Typ")).color(c_muted()));
                ui.label(e.type_name());
                ui.end_row();
                if !e.is_dir {
                    ui.label(egui::RichText::new(t("Größe")).color(c_muted()));
                    ui.label(fsops::size_human(e.size));
                    ui.end_row();
                }
                ui.label(egui::RichText::new(t("Geändert")).color(c_muted()));
                ui.label(fsops::fmt_time(e.modified));
                ui.end_row();
                ui.label(egui::RichText::new(t("Ort")).color(c_muted()));
                ui.add(egui::Label::new(e.path.parent().map(fsops::shown_path).unwrap_or_default()).wrap());
                ui.end_row();
            });
            if let Some(info) = &info {
                picture::details_picture_info(ui, info, label_w);
            }
            let kind = e.kind();
            if matches!(kind, Kind::Text | Kind::Code) && e.size < 2_000_000 {
                if let Ok(bytes) = std::fs::read(&e.path) {
                    let text = crate::textfile::decode(&bytes[..bytes.len().min(4000)], &e.ext());
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(t("Vorschau")).strong().color(c_text()));
                    egui::Frame::new().fill(c_bg()).stroke(Stroke::new(1.0, c_border())).inner_margin(Margin::same(6)).show(ui, |ui| {
                        egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).max_height(300.0).show(ui, |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(11.0)).wrap());
                        });
                    });
                }
            }
        });
    }

    /// One-time help to add Challenger under Datenschutz & Sicherheit →
    /// Festplattenvollzugriff (macOS only lets the user do that, not the app).
    fn fda_window(&mut self, ctx: &egui::Context) {
        // Ask once on the first normal start, only if access is really missing.
        // Installed app, once per launch: the Dock needs Challenger's path as file
        // viewer (see mac::sync_dock_viewer), e.g. after an update to this version.
        if self.win == 0 && self.screenshot.is_none() && self.frame_count == 30 && crate::update::installed_app().is_some() {
            std::thread::spawn(|| {
                if crate::mac::sync_dock_viewer() {
                    crate::mac::restart_dock();
                }
                crate::mac::sync_login_item();
            });
        }
        if self.win == 0 && !self.fda_asked && self.screenshot.is_none() && self.frame_count == 30 {
            self.fda_asked = true;
            if !has_full_disk_access() {
                self.fda_dialog = true;
            }
        }
        if !self.fda_dialog {
            return;
        }
        let granted = has_full_disk_access();
        let mut close = false;
        modal(ctx, t("Festplattenvollzugriff"), |ui| {
            ui.set_min_width(500.0);
            if granted {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("✔").color(Color32::from_rgb(40, 170, 80)).size(18.0));
                    ui.label(egui::RichText::new(t("Challenger hat Festplattenvollzugriff.")).strong());
                });
            } else {
                ui.add(egui::Label::new(t("Damit Challenger alle Ordner zeigen kann (z. B. Mail, Safari, Time Machine, andere Benutzer) und nicht ständig nachfragt, braucht es „Festplattenvollzugriff“. Das darf nur der Benutzer selbst einschalten:")).wrap());
                ui.add_space(8.0);
                for (i, step) in [
                    t("Auf „Einstellungen öffnen“ klicken – es öffnet sich „Datenschutz & Sicherheit“, Bereich „Festplattenvollzugriff“."),
                    t("Ist Challenger in der Liste: Schalter einschalten. Sonst auf „+“ klicken und Challenger auswählen – oder Challenger aus dem Finder-Fenster in die Liste ziehen."),
                    t("Mit Passwort oder Touch ID bestätigen und Challenger neu starten."),
                ]
                .iter()
                .enumerate()
                {
                    ui.horizontal_top(|ui| {
                        ui.label(egui::RichText::new(format!("{}.", i + 1)).strong());
                        ui.add(egui::Label::new(*step).wrap());
                    });
                }
                if let Some(app) = own_app_bundle() {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(egui::RichText::new(tf("Programm: {}", &[&app.display()])).color(c_muted()).size(12.0)).wrap());
                }
            }
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if granted {
                    if ui.add(egui::Button::new("OK").min_size(vec2(90.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                        close = true;
                    }
                } else {
                    let open = ui.add(egui::Button::new(egui::RichText::new(t("Einstellungen öffnen")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(150.0, 28.0)));
                    if open.clicked() {
                        let _ = std::process::Command::new("/usr/bin/open")
                            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
                            .spawn();
                        // Show the app in Finder, ready to drag into the list.
                        if let Some(app) = own_app_bundle() {
                            let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(app).spawn();
                        }
                    }
                    if ui.add(egui::Button::new(t("Später")).min_size(vec2(90.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                }
            });
        });
        if close {
            self.fda_dialog = false;
        }
        if !granted {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    fn batch_rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = self.batch_rename.as_mut() else { return };
        let mut cancel = false;
        let mut apply = false;
        let title = tf("{} Objekte umbenennen", &[&d.paths.len()]);
        modal(ctx, &title, |ui| {
            ui.set_min_width(520.0);
            // Layout like Finder's "Objekte umbenennen".
            let pos_combo = |ui: &mut Ui, id: &str, before: &mut bool| {
                egui::ComboBox::from_id_salt(id.to_string())
                    .width(160.0)
                    .selected_text(if *before { t("Vor dem Namen") } else { t("Nach dem Namen") })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(before, false, t("Nach dem Namen"));
                        ui.selectable_value(before, true, t("Vor dem Namen"));
                    });
            };
            egui::ComboBox::from_id_salt("batch_mode")
                .width(170.0)
                .selected_text(match d.mode {
                    BatchMode::Replace => t("Text ersetzen"),
                    BatchMode::Add => t("Text hinzufügen"),
                    BatchMode::Format => t("Format"),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.mode, BatchMode::Add, t("Text hinzufügen"));
                    ui.selectable_value(&mut d.mode, BatchMode::Replace, t("Text ersetzen"));
                    ui.selectable_value(&mut d.mode, BatchMode::Format, t("Format"));
                });
            ui.add_space(10.0);
            let first_field = match d.mode {
                BatchMode::Replace => {
                    ui.horizontal(|ui| {
                        ui.label(t("Suchen:"));
                        let a = ui.add(egui::TextEdit::singleline(&mut d.find).desired_width(190.0));
                        ui.add_space(8.0);
                        ui.label(t("Ersetzen durch:"));
                        ui.add(egui::TextEdit::singleline(&mut d.replace).desired_width(190.0));
                        a
                    })
                    .inner
                }
                BatchMode::Add => {
                    ui.horizontal(|ui| {
                        let a = ui.add(egui::TextEdit::singleline(&mut d.add).desired_width(330.0));
                        pos_combo(ui, "batch_add_pos", &mut d.add_before);
                        a
                    })
                    .inner
                }
                BatchMode::Format => {
                    let r = egui::Grid::new("batch_fmt").num_columns(4).spacing([8.0, 8.0]).show(ui, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(t("Format des Namens:")));
                        egui::ComboBox::from_id_salt("batch_style")
                            .width(170.0)
                            .selected_text(match d.style {
                                NumberStyle::Index => t("Name mit Index"),
                                NumberStyle::Counter => t("Name mit Zähler"),
                                NumberStyle::Date => t("Name und Datum"),
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut d.style, NumberStyle::Index, t("Name mit Index"));
                                ui.selectable_value(&mut d.style, NumberStyle::Counter, t("Name mit Zähler"));
                                ui.selectable_value(&mut d.style, NumberStyle::Date, t("Name und Datum"));
                            });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(t("Ort:")));
                        pos_combo(ui, "batch_num_pos", &mut d.num_before);
                        ui.end_row();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(t("Eigenes Format:")));
                        let a = ui.add(egui::TextEdit::singleline(&mut d.base).desired_width(170.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(t("Beginnt mit:")));
                        ui.add(egui::TextEdit::singleline(&mut d.start).desired_width(160.0));
                        ui.end_row();
                        a
                    });
                    r.inner
                }
            };
            if d.focus {
                first_field.request_focus();
                d.focus = false;
            }
            ui.add_space(12.0);
            ui.separator();
            let names = d.new_names();
            let example = names.first().cloned().unwrap_or_default();
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                let ok = ui.add(egui::Button::new(egui::RichText::new(t("Umbenennen")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(110.0, 28.0)));
                if ok.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    apply = true;
                }
                if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(tf("Beispiel: {}", &[&example])).color(c_muted())).truncate());
                });
            });
        });
        if cancel {
            self.batch_rename = None;
            return;
        }
        if !apply {
            return;
        }
        let d = self.batch_rename.take().unwrap();
        let names = d.new_names();
        let listed: HashSet<String> = d.paths.iter().map(|p| fsops::shown_path(p)).collect();
        // Check everything first: no "/", no empty name, no duplicates, nothing overwritten.
        let mut seen = HashSet::new();
        let mut plan = vec![];
        for (p, n) in d.paths.iter().zip(&names) {
            let n = n.trim();
            if n.is_empty() || n.contains('/') {
                self.error = Some(tf("Ungültiger Name: \"{}\"", &[&n]));
                return;
            }
            let target = p.with_file_name(n);
            let shown = fsops::shown_path(&target);
            let unchanged = shown == fsops::shown_path(p);
            if !seen.insert(shown.clone()) {
                self.error = Some(tf("Der Name \"{}\" käme mehrfach vor.", &[&n]));
                return;
            }
            if !unchanged {
                if target.exists() && !listed.contains(&shown) {
                    self.error = Some(tf("In diesem Ordner gibt es bereits ein Element namens \"{}\".", &[&n]));
                    return;
                }
                plan.push((p.clone(), target));
            }
        }
        let done = self.apply_renames(&plan);
        if !done.is_empty() {
            self.undo.push(UndoStep::Rename(plan.into_iter().filter(|(_, to)| done.contains(to)).collect()));
        }
        let tab = self.tab_mut();
        // Some volumes store another spelling than the one given.
        tab.selected = done.iter().map(|p| crate::mac::disk_path(p)).collect();
    }

    /// Renames (old → new) in two steps via temporary names, so swapping names
    /// between items works. Returns the new paths that succeeded; reloads.
    fn apply_renames(&mut self, plan: &[(PathBuf, PathBuf)]) -> HashSet<PathBuf> {
        let mut temp = vec![];
        let mut errors = vec![];
        for (i, (from, to)) in plan.iter().enumerate() {
            let tmp = from.with_file_name(format!(".challenger-rename-{}-{i}", std::process::id()));
            match std::fs::rename(from, &tmp) {
                Ok(()) => temp.push((tmp, from.clone(), to.clone())),
                Err(e) => errors.push(rename_error(from, &e)),
            }
        }
        let mut done = HashSet::new();
        for (tmp, from, to) in temp {
            if to.exists() {
                let _ = std::fs::rename(&tmp, &from);
                errors.push(tf("In diesem Ordner gibt es bereits ein Element namens \"{}\".", &[&to.file_name().unwrap_or_default().to_string_lossy()]));
                continue;
            }
            match std::fs::rename(&tmp, &to) {
                Ok(()) => {
                    done.insert(to);
                }
                Err(e) => {
                    let _ = std::fs::rename(&tmp, &from);
                    errors.push(rename_error(&from, &e));
                }
            }
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        let a = self.active;
        self.reload(a);
        done
    }

    /// Cmd+Z / Ctrl+Z: undo the last rename (single or several items), move to
    /// the trash, copy (the copies go to the trash) or move. Not while a job
    /// runs: it would undo the step before the copy the user sees.
    fn undo_last(&mut self) {
        if self.copy_job.is_some() {
            return;
        }
        match self.undo.pop() {
            Some(UndoStep::Rename(step)) => {
                let back: Vec<(PathBuf, PathBuf)> = step.into_iter().map(|(old, new)| (new, old)).collect();
                let done = self.apply_renames(&back);
                let tab = self.tab_mut();
                tab.selected = done;
            }
            Some(UndoStep::Trash(items)) => self.put_back(items),
            Some(UndoStep::Copy(copies)) => {
                // Not undoable itself: Cmd+Z again undoes the step before.
                let d = Deleted { moved: vec![], ..trash_paths(&copies) };
                self.tree_cache.clear();
                let a = self.active;
                self.reload(a);
                self.deleted(d, crate::admin::Removal::Trash);
            }
            Some(UndoStep::Move(items)) => self.copy_job = Some(crate::copyjob::start_back(items)),
            None => {}
        }
    }

    /// Moves items from the trash back to where they were. Items Challenger
    /// may not move (moved there with an administrator's password) go back
    /// the same way (`admin_ui`).
    fn put_back(&mut self, items: Vec<(PathBuf, PathBuf)>) {
        let (mut errors, mut denied, mut done) = (vec![], vec![], vec![]);
        for (orig, trashed) in items {
            match fsops::put_back(&orig, &trashed) {
                Ok(()) => done.push(orig),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => denied.push((orig, trashed)),
                Err(e) => errors.push(put_back_error(&orig, &e)),
            }
        }
        self.tree_cache.clear();
        let a = self.active;
        self.reload(a);
        self.select_put_back(&done);
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        if !denied.is_empty() {
            self.put_back_as_admin(denied);
        }
    }

    /// Selects the items that came back, if they are in the open folder.
    fn select_put_back(&mut self, done: &[PathBuf]) {
        let here = self.tab().loc.path().map(Path::to_path_buf);
        let sel: HashSet<PathBuf> = done.iter().filter(|p| p.parent() == here.as_deref()).cloned().collect();
        if !sel.is_empty() {
            self.tab_mut().selected = sel;
        }
    }

    fn compress_dialogs(&mut self, ctx: &egui::Context) {
        use crate::compress::Format;
        let mut start: Option<(PathBuf, Vec<PathBuf>, String, Format, bool, bool)> = None;
        let mut cancel = false;
        if let Some(d) = self.compress_dialog.as_mut() {
            modal(ctx, t("Komprimieren"), |ui| {
                ui.set_max_width(460.0);
                let n = d.paths.len();
                ui.add(egui::Label::new(if n == 1 {
                    tf("\"{}\" komprimieren", &[&d.paths[0].file_name().unwrap_or_default().to_string_lossy()])
                } else {
                    tf("{} Elemente komprimieren", &[&n])
                }).wrap());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(t("Name:"));
                    let te = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(300.0));
                    ui.label(d.format.ext());
                    if d.focus {
                        te.request_focus();
                        d.focus = false;
                    }
                });
                ui.add_space(8.0);
                ui.label(egui::RichText::new(t("Format")).strong());
                ui.radio_value(&mut d.format, Format::Zip, t("ZIP – lässt sich überall ohne Zusatzprogramm öffnen"));
                ui.radio_value(&mut d.format, Format::SevenZ, t("7-Zip – kleiner, unter Windows wird 7-Zip benötigt"));
                ui.add_space(8.0);
                ui.checkbox(&mut d.win, t("Windows-kompatibel"));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t("Lässt macOS-Systemdateien weg (.DS_Store, ._-Dateien, .Spotlight-V100, .fseventsd, .Trashes, __MACOSX …), überspringt Verknüpfungen und ersetzt Zeichen, die Windows nicht erlaubt."))
                            .color(c_muted())
                            .size(12.0),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.checkbox(&mut d.remember, t("Diese Auswahl merken und nicht mehr fragen"));
                ui.add(egui::Label::new(egui::RichText::new(t("Änderbar unter Challenger → Einstellungen → Kompression.")).color(c_muted()).size(12.0)).wrap());
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        cancel = true;
                    }
                    let ok = ui.add_enabled(
                        !d.name.trim().is_empty(),
                        egui::Button::new(egui::RichText::new(t("Komprimieren")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(110.0, 28.0)),
                    );
                    if ok.clicked() || (ui.input(|i| i.key_pressed(Key::Enter)) && !d.name.trim().is_empty()) {
                        start = Some((d.dir.clone(), d.paths.clone(), d.name.clone(), d.format, d.win, d.remember));
                    }
                });
            });
        }
        if cancel {
            self.compress_dialog = None;
        }
        if let Some((dir, paths, name, format, win, remember)) = start {
            self.compress_dialog = None;
            // The last choice is always remembered as the new default.
            self.zip_format = format;
            self.zip_win = win;
            if remember {
                self.zip_ask = false;
            }
            self.start_compress(dir, paths, name, format, win);
        }

        // Packing is done (the progress: `progress`).
        let mut finished = None;
        if let Some(job) = &self.compress_job {
            let p = job.snapshot();
            if let Some(res) = p.finished.clone() {
                finished = Some(res);
            }
        }
        if let Some(res) = finished {
            let skipped = self.compress_job.as_ref().map(|j| j.snapshot().skipped).unwrap_or(0);
            self.compress_job = None;
            match res {
                Ok(target) => {
                    let a = self.active;
                    self.reload(a);
                    let tab = self.tab_mut();
                    tab.selected.clear();
                    tab.selected.insert(target);
                    let _ = skipped;
                }
                Err(msg) if msg.is_empty() => {} // cancelled
                Err(msg) => self.error = Some(tf("Das Archiv konnte nicht erstellt werden: {}", &[&msg])),
            }
            if let Some((dir, paths, name, format, win)) = self.compress_queue.pop_front() {
                self.start_compress(dir, paths, name, format, win);
            }
        }
    }

    fn extract_dialogs(&mut self, ctx: &egui::Context) {
        use crate::extract::Outcome;
        let mut finished = None;
        if let Some(job) = &self.extract_job {
            let p = job.snapshot();
            if let Some(o) = p.finished.clone() {
                finished = Some((o, job.archive.clone()));
            }
        }
        if let Some((outcome, archive)) = finished {
            self.extract_job = None;
            let name = archive.file_name().unwrap_or_default().to_string_lossy().to_string();
            match outcome {
                Outcome::Done(target) => {
                    // Show the new folder selected where the archive is.
                    if self.tab().loc.path() == target.parent() {
                        let a = self.active;
                        self.reload(a);
                        let tab = self.tab_mut();
                        tab.selected.clear();
                        tab.selected.insert(target.clone());
                        tab.anchor = None;
                        tab.cursor = None;
                        self.scroll_to = Some(target);
                    }
                }
                Outcome::Cancelled => {}
                Outcome::NeedPassword | Outcome::WrongPassword => {
                    let wrong = outcome == Outcome::WrongPassword;
                    self.extract_pw = Some(PasswordAsk { archive, text: String::new(), wrong, focus: true });
                }
                Outcome::Failed(msg) => self.error = Some(tf("\"{}\" konnte nicht entpackt werden: {}", &[&name, &msg])),
            }
            self.next_extract();
        }

        // Password for an encrypted archive.
        let mut answer: Option<Option<String>> = None;
        if let Some(ask) = self.extract_pw.as_mut() {
            modal(ctx, t("Passwort erforderlich"), |ui| {
                ui.set_max_width(420.0);
                let name = ask.archive.file_name().unwrap_or_default().to_string_lossy().to_string();
                ui.add(egui::Label::new(tf("\"{}\" ist mit einem Passwort geschützt.", &[&name])).wrap());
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
                        egui::Button::new(egui::RichText::new(t("Entpacken")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(110.0, 28.0)),
                    );
                    if ok.clicked() || (ui.input(|i| i.key_pressed(Key::Enter)) && !ask.text.is_empty()) {
                        answer = Some(Some(std::mem::take(&mut ask.text)));
                    }
                });
            });
        }
        if let Some(answer) = answer {
            let ask = self.extract_pw.take();
            match (answer, ask) {
                (Some(pw), Some(ask)) => {
                    if !self.run_extract(ask.archive, Some(pw)) {
                        self.next_extract();
                    }
                }
                _ => self.next_extract(),
            }
        }
    }

    /// Copying / moving / deleting on the Mac is done: start the next job, reload, select the new
    /// items, show errors.
    fn copy_dialogs(&mut self) {
        let mut finished = None;
        if let Some(job) = &self.copy_job {
            let s = job.snapshot();
            if let Some(o) = s.p.finished.clone() {
                finished = Some((o, job.dir.clone()));
            }
        }
        let Some((o, dir)) = finished else { return };
        let (kind, back) = self.copy_job.take().map(|j| (j.kind, j.back)).expect("job");
        if back {
            if !o.left.is_empty() {
                self.undo.push(UndoStep::Move(o.left));
            }
        } else if !o.done.is_empty() {
            if kind == JobKind::Move {
                self.follow(&o.done);
            }
            self.undo.push(match kind {
                JobKind::Move => UndoStep::Move(o.done),
                _ => UndoStep::Copy(o.done.into_iter().map(|(_, new)| new).collect()),
            });
        }
        if let Some((srcs, dir, kind)) = self.copy_queue.pop_front() {
            self.copy_job = Some(crate::copyjob::start(srcs, dir, kind));
        }
        self.tree_cache.clear();
        let a = self.active;
        self.reload(a);
        if self.tab().loc.path() == Some(dir.as_path()) && !o.new.is_empty() {
            self.tab_mut().selected = o.new;
        }
        // Only deleting has denied items (moved to no trash, so nothing to undo).
        self.deleted(Deleted { errors: o.errors, denied: o.denied, ..Default::default() }, crate::admin::Removal::Permanently);
    }

    /// Folders were moved (old place, new one): tabs that show one of them or are inside go along.
    fn follow(&mut self, moved: &[(PathBuf, PathBuf)]) {
        let there = |p: &Path| moved.iter().find_map(|(old, new)| p.strip_prefix(old).ok().map(|rest| if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) }));
        for t in 0..self.tabs.len() {
            if let Loc::Dir(p) = &self.tabs[t].loc {
                if let Some(new) = there(p) {
                    self.tabs[t].loc = Loc::Dir(new);
                    self.reload(t);
                }
            }
        }
        let open: Vec<(PathBuf, PathBuf)> = self.expanded.iter().filter_map(|p| Some((p.clone(), there(p)?))).collect();
        for (old, new) in open {
            self.expanded.remove(&old);
            self.expanded.insert(new);
        }
    }

    /// Hands the running and waiting jobs to the progress window (after 0.3 s: quick ones show
    /// nothing) and stops what the user cancelled there.
    fn progress(&mut self, ctx: &egui::Context) {
        use progress_ui::{Kind, Stop, Waiting, Work};
        let (mut running, mut waiting) = (vec![], vec![]);
        // The next job of a queue follows without the window going away in between.
        let due = |started: std::time::Instant| self.progress_shown || started.elapsed().as_secs_f32() > 0.3;
        if let Some(job) = &self.copy_job {
            let s = job.snapshot();
            let p = s.p;
            if p.finished.is_none() && due(job.started) {
                let (what, values) = progress_ui::copy_words(job.kind, job.count, job.from.as_deref(), &job.dir);
                running.push(Work {
                    job: Kind::Copy,
                    started: job.started,
                    title: match job.kind {
                        JobKind::Copy => t("Kopieren …"),
                        JobKind::Move => t("Verschieben …"),
                        JobKind::Delete => t("Löschen …"),
                    },
                    what,
                    values,
                    bytes: (s.done_bytes, p.total_bytes),
                    files: (s.files_done, p.files_total),
                    counting: p.counting,
                    phase: "",
                    current: p.current,
                    notes: vec![],
                    cancelling: job.cancelling(),
                });
            }
            waiting.extend(self.copy_queue.iter().map(|(id, (srcs, dir, kind))| {
                let (what, values) = progress_ui::copy_words(*kind, srcs.len(), fsops::common_folder(srcs.iter()).as_deref(), dir);
                Waiting { job: Kind::Copy, id, what, values }
            }));
        }
        if let Some(job) = &self.compress_job {
            let p = job.snapshot();
            if p.finished.is_none() && due(job.started) {
                let (what, values) = progress_ui::pack_words(job.count, job.from.as_deref(), &job.target);
                running.push(Work {
                    job: Kind::Pack,
                    started: job.started,
                    title: t("Packen …"),
                    what,
                    values,
                    bytes: (p.done_bytes, p.total_bytes),
                    files: (p.files_done, p.files_total),
                    counting: p.total_bytes == 0 && p.files_total == 0,
                    phase: p.phase,
                    current: p.current,
                    notes: if p.written > 0 { vec![tf("{} im Archiv", &[&fsops::size_human(p.written)])] } else { vec![] },
                    cancelling: job.cancelling(),
                });
            }
            waiting.extend(self.compress_queue.iter().map(|(id, (dir, paths, name, format, _))| {
                let target = dir.join(format!("{}{}", name.trim(), format.ext()));
                let (what, values) = progress_ui::pack_words(paths.len(), fsops::common_folder(paths.iter()).as_deref(), &target);
                Waiting { job: Kind::Pack, id, what, values }
            }));
        }
        if let Some(job) = &self.extract_job {
            let p = job.snapshot();
            if p.finished.is_none() && due(job.started) {
                let (what, values) = progress_ui::unpack_words(&job.archive);
                running.push(Work {
                    job: Kind::Unpack,
                    started: job.started,
                    title: t("Entpacken …"),
                    what,
                    values,
                    bytes: (p.done_bytes, p.total_bytes),
                    files: (p.files_done, p.files_total),
                    counting: p.total_bytes == 0 && p.files_total == 0,
                    phase: "",
                    current: p.current,
                    notes: vec![],
                    cancelling: job.cancelling(),
                });
            }
            waiting.extend(self.extract_queue.iter().map(|(id, archive)| {
                let (what, values) = progress_ui::unpack_words(archive);
                Waiting { job: Kind::Unpack, id, what, values }
            }));
        }
        for job in &self.transfers {
            let p = job.snapshot();
            // Opening a single small file needs no window.
            if p.finished || !due(job.started) || (job.open_after && p.total < 2_000_000) {
                continue;
            }
            let server = self.conn(job.conn).map(|c| c.title()).unwrap_or_default();
            let (what, values) = progress_ui::transfer_words(job.upload, server);
            running.push(Work {
                job: Kind::Transfer,
                started: job.started,
                title: if job.upload { t("Hochladen …") } else { t("Herunterladen …") },
                what,
                values,
                bytes: (p.done, p.total),
                files: (p.files_done as u64, p.files_total as u64),
                counting: p.total == 0 && p.files_total == 0,
                phase: "",
                current: p.current,
                notes: vec![],
                cancelling: job.cancelling(),
            });
        }
        if self.copy_job.is_some() || self.compress_job.is_some() || self.extract_job.is_some() || !self.transfers.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if let Some(kind) = std::env::var("CHALLENGER_SHOT_PROGRESS").ok().filter(|_| self.screenshot.is_some()) {
            (running, waiting) = progress_ui::sample(&kind, ctx.input(|i| i.time));
            if kind == "closed" {
                progress_ui::show(ctx, false);
            }
        }
        if let Some(film) = &self.film {
            (running, waiting) = film.jobs().map(|(n, secs)| progress_ui::film_jobs(n, secs)).unwrap_or_default();
        }
        self.progress_shown = !running.is_empty();
        // A question, the settings … must not be covered.
        let asks = ["modal_shade", "srv_shade", "settings_shade"]
            .iter()
            .any(|id| ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, egui::Id::new(*id)))));
        for stop in progress_ui::post(ctx, self.win, running, waiting, asks) {
            match stop {
                Stop::Waiting(Kind::Copy, id) => self.copy_queue.remove(id),
                Stop::Waiting(Kind::Pack, id) => self.compress_queue.remove(id),
                Stop::Waiting(Kind::Unpack, id) => self.extract_queue.remove(id),
                Stop::All => {
                    self.copy_queue.clear();
                    self.compress_queue.clear();
                    self.extract_queue.clear();
                }
                Stop::Running(..) | Stop::Waiting(Kind::Transfer, _) => {}
            }
            let stops = |k: Kind, started: std::time::Instant| stop == Stop::All || stop == Stop::Running(k, started);
            if let Some(j) = self.copy_job.as_ref().filter(|j| stops(Kind::Copy, j.started)) {
                j.cancel();
            }
            if let Some(j) = self.compress_job.as_ref().filter(|j| stops(Kind::Pack, j.started)) {
                j.cancel();
            }
            if let Some(j) = self.extract_job.as_ref().filter(|j| stops(Kind::Unpack, j.started)) {
                j.cancel();
            }
            self.transfers.iter().filter(|j| stops(Kind::Transfer, j.started)).for_each(|j| j.cancel());
        }
    }

    /// After all windows of the frame: moves those that open or close, blurs what lies behind them.
    fn windows_move(&mut self, ctx: &egui::Context) {
        let mut motion = popup::POPPING;
        if crate::mac::reduce_motion() {
            motion.effect = popup::Effect::Cut;
        }
        // Test aid: held there (0 = closed, 1 = open).
        motion.held = self.screenshot.as_ref().and_then(|_| std::env::var("CHALLENGER_SHOT_POPUP_AT").ok()?.parse().ok());
        progress_ui::opens_in(ctx, self.win, &mut self.pops);
        self.pops.blur = if crate::mac::reduce_transparency() { 0.0 } else { popup::BLUR };
        self.pops.frame(ctx, motion);
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.compress_dialogs(ctx);
        self.extract_dialogs(ctx);
        self.copy_dialogs();
        self.transfers_done();
        self.progress(ctx);
        self.image_password_dialog(ctx);
        self.device_picker_dialog(ctx);
        self.admin_dialog(ctx);
        self.open_many_dialog(ctx);
        self.hex_windows(ctx);
        self.terminal_dialog(ctx);
        self.write_dialog(ctx);
        self.batch_rename_dialog(ctx);
        self.settings_window(ctx);
        self.fda_window(ctx);
        // An error message is read first.
        if let Some(c) = self.confirm.as_mut().filter(|_| self.error.is_none()) {
            let keys = c.shown;
            c.shown = true;
            let n = c.paths.len();
            let permanent = c.permanent;
            let on_server = c.paths.iter().any(|p| crate::remote::is_virtual(p));
            let what = if n == 1 {
                format!("\"{}\"", fsops::shown_name(&c.paths[0]))
            } else {
                tf("diese {} Elemente", &[&n])
            };
            let msg = if permanent {
                tf("Möchten Sie {} wirklich endgültig löschen?", &[&what])
            } else {
                tf("Möchten Sie {} wirklich in den Papierkorb verschieben?", &[&what])
            };
            let mut close = None;
            modal(ctx, if permanent { t("Endgültig löschen") } else { t("Element löschen") }, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                    if permanent {
                        ui.painter().circle_filled(r.center(), 16.0, Color32::from_rgb(232, 160, 0));
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, "!", FontId::proportional(22.0), Color32::BLACK);
                    } else {
                        icons::trash(ui.painter(), r.shrink(4.0), c_text());
                    }
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(380.0);
                        if let Some(why) = &c.no_trash {
                            ui.add(egui::Label::new(egui::RichText::new(why).size(13.5)).wrap());
                            ui.add_space(4.0);
                        }
                        ui.add(egui::Label::new(egui::RichText::new(msg).size(13.5)).wrap());
                        if permanent {
                            ui.label(egui::RichText::new(t("Dieser Vorgang kann nicht rückgängig gemacht werden.")).color(Color32::from_rgb(230, 90, 70)));
                        }
                        if on_server {
                            ui.label(egui::RichText::new(t("Auf Servern gibt es keinen Papierkorb.")).color(c_muted()).size(12.0));
                        }
                    });
                });
                ui.add_space(12.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(t("Nein")).min_size(vec2(80.0, 28.0))).clicked() {
                        close = Some(false);
                    }
                    let yes = ui.add(egui::Button::new(egui::RichText::new(t("Ja")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(80.0, 28.0)));
                    if yes.clicked() || (keys && enter_pressed(ui)) {
                        close = Some(true);
                    }
                    if keys && ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = Some(false);
                    }
                });
            });
            if let Some(yes) = close {
                let c = self.confirm.take().unwrap();
                if yes && !self.remote_delete(&c.paths) {
                    if c.permanent {
                        let dir = c.paths[0].parent().unwrap_or(Path::new("/")).to_path_buf();
                        self.start_job(c.paths, dir, JobKind::Delete);
                    } else {
                        let d = trash_paths(&c.paths);
                        let a = self.active;
                        self.reload(a);
                        self.deleted(d, crate::admin::Removal::Trash);
                    }
                }
            }
        }
        if let Some(err) = self.error.as_deref().map(crate::mac::nfc) {
            let mut ok = false;
            let keys = self.error_shown.as_ref() == Some(&err);
            modal(ctx, "Challenger", |ui| {
                ui.label(egui::RichText::new(&err).size(13.0));
                ui.add_space(12.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new("OK").min_size(vec2(80.0, 28.0))).clicked() || (keys && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape))) {
                        ok = true;
                    }
                });
            });
            if ok {
                self.error = None;
                self.error_shown = None;
            } else {
                self.error_shown = Some(err);
            }
        } else {
            self.error_shown = None;
        }
        if let Some((e, paths, job)) = &self.props {
            let mut close = false;
            let e = e.clone();
            let multi = paths.len() > 1;
            let st = job.snapshot();
            if !st.done {
                // Keep the numbers counting up while the calculation runs.
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            let app_row = &mut self.app_row;
            let mut app_pick = None;
            let title = if multi { tf("Eigenschaften von {} Elementen", &[&paths.len()]) } else { tf("Eigenschaften von {}", &[&e.name]) };
            // Dark shade behind, like a dialog.
            let screen = ctx.content_rect();
            let behind = shade(ctx, "props_shade", egui::Order::Foreground);
            // A normal, resizable window: it keeps the size the person dragged it to
            // (also after a restart); long texts wrap inside instead of widening it.
            let size = self.props_size;
            let mut inner_size = vec2(0.0, 0.0);
            // Height follows the content (width stays as dragged); very long
            // content is capped at the screen and scrolls.
            let fit_h = if self.props_fit_h > 0.0 { self.props_fit_h } else { 380.0 };
            let fit_h = fit_h.min(screen.height() - 80.0).max(160.0);
            let mut ok_h = 0.0;
            let mut content_h = 0.0;
            let mut win_b = window(ctx, &title);
            // Every time it opens: centred in the main window (the size stays as dragged).
            if self.props_delta.is_none() {
                win_b = win_b.current_pos(screen.center());
            }
            let win = win_b
                .id(egui::Id::new("props_window"))
                .collapsible(false)
                .resizable([true, false])
                .order(egui::Order::Tooltip)
                .default_size(vec2(size.x, fit_h))
                .min_width(340.0)
                .min_height(fit_h)
                .max_height(fit_h)
                .pivot(Align2::CENTER_CENTER)
                .default_pos(screen.center())
                .constrain(true)
                .show(ctx, |ui| {
                    inner_size = ui.max_rect().size();
                    // OK button row at the bottom, the rest scrolls: exact layout, so the
                    // window never grows by itself.
                    ok_h = egui::TopBottomPanel::bottom("props_ok")
                        .frame(egui::Frame::new().inner_margin(Margin { left: 0, right: 14, top: 8, bottom: 4 }))
                        .show_separator_line(true)
                        .show_inside(ui, |ui| {
                            ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::right_to_left(Align::Center), |ui| {
                                if ui.add(egui::Button::new("OK").min_size(vec2(80.0, 28.0))).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                                    close = true;
                                }
                            });
                        })
                        .response
                        .rect
                        .height();
                    egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| {
                    content_h = egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                                if multi {
                                    icons::for_kind(ui.painter(), r, Kind::Other);
                                } else {
                                    entry_icon(ui.painter(), r, &e);
                                }
                                if !multi {
                                    icons::link_badge(ui.painter(), r, e.link);
                                }
                                let name = if multi { tf("{} Elemente", &[&paths.len()]) } else { e.name.clone() };
                                ui.add(egui::Label::new(egui::RichText::new(name).size(14.0).strong()).wrap());
                            });
                            ui.separator();
                            let bytes = |n: u64| format!("{} ({} Bytes)", fsops::size_human(n), fsops::group_thousands(n));
                            let text = |ui: &mut Ui, s: String| {
                                ui.add(egui::Label::new(s).wrap());
                            };
                            prop_row(ui, t("Dateityp:"), |ui| text(ui, if multi { t("Mehrere Typen").to_string() } else { e.type_name() }));
                            if let Some(row) = app_row {
                                prop_row(ui, t("Öffnen mit:"), |ui| app_pick = row.show(ui));
                            }
                            if !multi && e.link != fsops::Link::None {
                                let target = fsops::link_target(&e.path, e.link)
                                    .map(|p| fsops::shown_path(&p))
                                    .unwrap_or_else(|| t("Ziel nicht gefunden").to_string());
                                prop_row(ui, t("Ziel:"), |ui| text(ui, target));
                            }
                            prop_row(ui, t("Ort:"), |ui| text(ui, e.path.parent().map(fsops::shown_path).unwrap_or_default()));
                            prop_row(ui, t("Größe:"), |ui| text(ui, bytes(st.bytes)));
                            prop_row(ui, t("Größe auf Datenträger:"), |ui| text(ui, bytes(st.disk)));
                            if st.cloud_only > 0 || e.cloud != fsops::Cloud::Local {
                                prop_row(ui, t("Status:"), |ui| {
                                    ui.horizontal_top(|ui| {
                                        let (r, _) = ui.allocate_exact_size(vec2(20.0, 15.0), Sense::hover());
                                        let all = st.done && st.cloud_only == st.files && st.files > 0 || (!e.is_dir && e.cloud == fsops::Cloud::Full);
                                        icons::cloud(ui.painter(), r, Color32::from_rgb(0, 120, 212), !all);
                                        let msg = if all {
                                            t("Liegt in der Cloud (iCloud) – nur online verfügbar").to_string()
                                        } else if st.cloud_only > 0 {
                                            tf("Teilweise in der Cloud: {} von {} Dateien liegen nur in iCloud", &[&fsops::group_thousands(st.cloud_only), &fsops::group_thousands(st.files)])
                                        } else {
                                            t("Teilweise in der Cloud").to_string()
                                        };
                                        ui.add(egui::Label::new(egui::RichText::new(msg).color(c_link())).wrap());
                                    });
                                });
                            }
                            if e.is_dir || multi {
                                prop_row(ui, t("Inhalt:"), |ui| {
                                    text(ui, tf("{} Dateien, {} Ordner", &[&fsops::group_thousands(st.files), &fsops::group_thousands(st.dirs)]))
                                });
                            }
                            if !multi {
                                prop_row(ui, t("Geändert:"), |ui| text(ui, fsops::fmt_time(e.modified)));
                                if let Ok(m) = std::fs::metadata(&e.path) {
                                    prop_row(ui, t("Erstellt:"), |ui| text(ui, fsops::fmt_time(m.created().ok())));
                                    let ro = m.permissions().readonly();
                                    prop_row(ui, t("Attribute:"), |ui| text(ui, if ro { t("Schreibgeschützt") } else { t("Lesen/Schreiben") }.to_string()));
                                }
                            }
                            if st.cloud_only > 0 || st.compressed > 0 || (st.done && st.disk * 4 < st.bytes) {
                                ui.add_space(8.0);
                                let mut notes: Vec<String> = vec![];
                                if st.cloud_only > 0 {
                                    notes.push(tf("{} Dateien ({}) liegen nur in iCloud und sind nicht auf diesem Mac geladen – sie belegen hier fast keinen Platz.", &[&fsops::group_thousands(st.cloud_only), &fsops::size_human(st.cloud_bytes)]));
                                }
                                if st.compressed > 0 {
                                    notes.push(tf("{} Dateien sind vom Dateisystem komprimiert gespeichert und brauchen weniger Platz als ihre Größe.", &[&fsops::group_thousands(st.compressed)]));
                                }
                                if notes.is_empty() {
                                    notes.push(t("Die meisten Dateien belegen auf dem Datenträger weniger Platz als ihre Größe (z. B. Platzhalter, komprimierte oder geteilte Dateien).").into());
                                }
                                ui.add(egui::Label::new(egui::RichText::new(t("„Größe auf Datenträger“ ist kleiner, weil:")).strong()).wrap());
                                for n in notes {
                                    ui.add(egui::Label::new(egui::RichText::new(format!("• {n}")).color(c_muted())).wrap());
                                }
                            }
                            ui.add_space(10.0);
                            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                            glass_progress(ui, bar, if st.done { 1.0 } else { st.progress.clamp(0.0, 0.999) as f32 }, st.done);
                            ui.add_space(6.0);
                            ui.horizontal_top(|ui| {
                                if st.done {
                                    let msg = if st.unreadable > 0 {
                                        tf("Fertig. {} Elemente konnten nicht gelesen werden (keine Berechtigung).", &[&fsops::group_thousands(st.unreadable)])
                                    } else {
                                        t("Fertig.").to_string()
                                    };
                                    ui.add(egui::Label::new(egui::RichText::new(msg).color(c_muted())).wrap());
                                } else {
                                    ui.add(egui::Spinner::new().size(14.0));
                                    ui.label(egui::RichText::new(t("Größe wird berechnet …")).color(c_muted()));
                                }
                            });
                        })
                        .content_size
                        .y;
                    });
                });
            opens(ctx, &win, Some(behind));
            if win.is_some() {
                // Remember the (inner) size the window was dragged to.
                // The measured size differs from the requested one by a fixed amount
                // (margins); learn it on the first frame so the size never creeps.
                if inner_size.x > 0.0 {
                    let delta = *self.props_delta.get_or_insert(inner_size - size);
                    let want = inner_size.x - delta.x;
                    if ctx.input(|i| !i.pointer.any_down()) && (want - self.props_size.x).abs() > 1.0 {
                        self.props_size.x = want;
                    }
                }
                // Fit the height to the content (+ OK row, + window margins).
                if content_h > 0.0 {
                    let need = (content_h + ok_h + 4.0).ceil();
                    if (need - self.props_fit_h).abs() > 0.5 {
                        self.props_fit_h = need;
                        ctx.request_repaint();
                    }
                }
            }
            if close {
                if let Some((_, _, job)) = self.props.take() {
                    job.cancel();
                }
                self.app_row = None;
            } else if let Some(pick) = app_pick {
                self.change_app(pick);
            }
        }
    }

    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        ctx.request_repaint();
        self.frame += 1;
        // Test aid: CHALLENGER_SHOT_PROPS=1 opens "Eigenschaften" of the start folder.
        if self.frame == 2 && std::env::var("CHALLENGER_SHOT_LIGHT").is_ok() {
            DARK.store(false, std::sync::atomic::Ordering::Relaxed);
            setup_style(ctx);
        }
        // Test aid: select everything and open "Umbenennen" (several items).
        if std::env::var("CHALLENGER_SHOT_BATCH").is_ok() {
            if self.frame == 10 {
                self.pending.push(Action::SelectAll);
            }
            if self.frame == 12 {
                self.pending.push(Action::Rename);
            }
            if self.frame == 14 {
                if let Some(d) = self.batch_rename.as_mut() {
                    match std::env::var("CHALLENGER_SHOT_BATCH").as_deref() {
                        Ok("replace") => d.mode = BatchMode::Replace,
                        Ok("format") => d.mode = BatchMode::Format,
                        _ => {}
                    }
                }
            }
        }
        if self.frame == 5 {
            if let Ok(v) = std::env::var("CHALLENGER_SHOT_SYSINT") {
                self.open_settings(Some(settings_ui::SettingsTab::Integration));
                // CHALLENGER_SHOT_SYSINT=desktop: with the desktop option switched on.
                if v == "desktop" {
                    self.desktop_folders = true;
                }
            }
        }
        // Test aid: CHALLENGER_SHOT_SETTINGS=compression|integration|terminal|language|fstool opens the
        // settings window at that tab, =menu presses ⌘-, in the menu bar; prints the app menu too.
        if self.frame == 5 {
            if let Ok(v) = std::env::var("CHALLENGER_SHOT_SETTINGS") {
                match settings_ui::SettingsTab::from_key(&v) {
                    Some(tab) => self.open_settings(Some(tab)),
                    None => println!("SETTINGS menu: {}", crate::mac::press_settings_key()),
                }
            }
        }
        // Test aid: CHALLENGER_SHOT_OPEN=path acts like a double-click on it.
        if self.frame == 10 {
            if let Ok(p) = std::env::var("CHALLENGER_SHOT_OPEN") {
                self.pending.push(Action::Open(PathBuf::from(p)));
            }
        }
        // Test aid: CHALLENGER_SHOT_IMAGE=path opens a disk image like "In Challenger
        // einbinden" (CHALLENGER_SHOT_IMAGE_PASS = password, else it asks).
        if self.frame == 10 {
            if let Ok(p) = std::env::var("CHALLENGER_SHOT_IMAGE") {
                match std::env::var("CHALLENGER_SHOT_IMAGE_WRITE").as_deref() {
                    Ok("1") => self.mount_image_writable(PathBuf::from(p)),
                    _ => self.mount_image(PathBuf::from(p), std::env::var("CHALLENGER_SHOT_IMAGE_PASS").ok(), false),
                }
            }
        }
        // Test aid: CHALLENGER_SHOT_IMAGE_WRITE=ask shows "Schreiben erlauben" for that image at frame 120.
        if self.frame == 120 && std::env::var("CHALLENGER_SHOT_IMAGE_WRITE").as_deref() == Ok("ask") {
            if let Some(d) = self.image_drives().into_iter().next() {
                self.ask_write(&d);
            }
        }
        // Test aid: CHALLENGER_SHOT_ADMIN=path[|permanent] asks as if deleting it had been refused
        // (never click "Mit Passwort löschen …" in a test: macOS would ask for the password).
        if self.frame == 10 {
            if let Ok(v) = std::env::var("CHALLENGER_SHOT_ADMIN") {
                let (p, how) = match v.strip_suffix("|permanent") {
                    Some(p) => (p.to_string(), crate::admin::Removal::Permanently),
                    None => (v, crate::admin::Removal::Trash),
                };
                self.deleted(Deleted { denied: p.split(';').map(PathBuf::from).collect(), ..Default::default() }, how);
            }
        }
        // Test aid: CHALLENGER_SHOT_DEVICES (any value) opens "Laufwerk mit Challenger lesen".
        if self.frame == 10 && std::env::var_os("CHALLENGER_SHOT_DEVICES").is_some() {
            self.open_device_picker();
        }
        // Test aid: CHALLENGER_SHOT_REVEAL=path acts like "Show in Finder" for it.
        if self.frame == 10 {
            if let Ok(p) = std::env::var("CHALLENGER_SHOT_REVEAL") {
                crate::mac::push_revealed(PathBuf::from(p));
            }
        }
        if self.frame == 5 && std::env::var("CHALLENGER_SHOT_KEYS").is_ok() {
            self.show_help = true;
        }
        // CHALLENGER_SHOT_ABOUT=licenses: with the licenses window.
        if let Some(v) = std::env::var("CHALLENGER_SHOT_ABOUT").ok().filter(|_| self.frame == 5) {
            self.show_about = true;
            self.licenses = (v == "licenses").then_some(0);
        }
        // Test aid: the app menu item "About Challenger", chosen for real.
        if self.frame == 5 && std::env::var("CHALLENGER_SHOT_MENU_ABOUT").is_ok() {
            crate::mac::press_about_menu_item();
        }
        // Test aid: quits the way "Challenger beenden" and the update's relaunch do.
        if self.frame == 60 && std::env::var("CHALLENGER_SHOT_QUIT").is_ok() {
            crate::mac::quit();
        }
        if self.frame == 5 && std::env::var("CHALLENGER_SHOT_FDA").is_ok() {
            self.fda_dialog = true;
        }
        // Test aid: create a new folder (in the start folder) as if clicked.
        if self.frame == 20 && std::env::var("CHALLENGER_SHOT_NEWFOLDER").is_ok() {
            self.pending.push(Action::NewFolder);
        }
        if self.frame == 3 {
            match std::env::var("CHALLENGER_SHOT_VIEW").as_deref() {
                Ok("content") => self.view = ViewMode::Content,
                Ok("tiles") => self.view = ViewMode::Tiles,
                Ok("xl") => self.view = ViewMode::Icons(128.0),
                Ok("large") => self.view = ViewMode::Icons(96.0),
                Ok("medium") => self.view = ViewMode::Icons(64.0),
                _ => {}
            }
        }
        // Test aid: CHALLENGER_SHOT_PANE=details|preview|terminal opens that pane.
        if self.frame == 3 {
            match std::env::var("CHALLENGER_SHOT_PANE").as_deref() {
                Ok("details") => self.pane = Some(Pane::Details),
                Ok("preview") => self.pane = Some(Pane::Preview),
                Ok("terminal") => self.pane = Some(Pane::Terminal),
                _ => {}
            }
        }
        if self.frame == 3 && std::env::var("CHALLENGER_SHOT_SHARE").is_ok() {
            self.ribbon_tab = RibbonTab::Share;
            self.ribbon_open = true;
        }
        if self.frame == 5 && std::env::var("CHALLENGER_SHOT_PROPS").is_ok() {
            self.pending.push(Action::Properties);
        }
        if let Some(film) = &mut self.film {
            let pointer = crate::mac::with_current_window(|w| self.pointer.now(w)).flatten();
            return film.shoot(ctx, pointer);
        }
        let shot_at: u32 = std::env::var("CHALLENGER_SHOT_FRAME").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
        if self.frame >= shot_at && !self.shot_requested {
            self.shot_requested = true;
            if std::env::var_os("CHALLENGER_WINDOWS").is_some() {
                println!("DOCK menu {:?}, badge {:?}", crate::mac::dock_menu_test(None), crate::mac::badge());
            }
            if std::env::var_os("CHALLENGER_SHOT_SETTINGS").is_some() {
                println!("MENU {:?}", crate::mac::app_menu_titles());
            }
            // The progress window takes its own picture; =closed shows the status bar without it.
            if std::env::var("CHALLENGER_SHOT_PROGRESS").is_ok_and(|v| v != "closed") {
                progress_ui::take_shot(ctx, path.clone());
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        }
        if let Some(img) = screenshot_in(ctx) {
            save_screenshot(&img, &path);
        }
        if self.frame > 600 {
            eprintln!("Kein Bildschirmfoto erhalten");
            std::process::exit(1);
        }
    }
}

/// Test aid: the picture asked for with `ViewportCommand::Screenshot`.
fn screenshot_in(ctx: &egui::Context) -> Option<std::sync::Arc<egui::ColorImage>> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    })
}

/// Test aid: saves it and ends the program.
fn save_screenshot(img: &egui::ColorImage, path: &Path) -> ! {
    let [w, h] = img.size;
    let bytes = img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b(), 255]).collect();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = image::RgbaImage::from_raw(w as u32, h as u32, bytes).expect("size").save(path) {
        eprintln!("Bild konnte nicht gespeichert werden: {e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

// ---------------------------------------------------------------- folder size

#[derive(Clone, Copy, Default)]
struct SizeState {
    bytes: u64,
    disk: u64,
    files: u64,
    dirs: u64,
    unreadable: u64,
    /// Files that exist only in the cloud (iCloud "dataless" placeholders).
    cloud_only: u64,
    cloud_bytes: u64,
    /// Files stored compressed by the file system.
    compressed: u64,
    /// 0.0 … 1.0, rises steadily and is exactly 1.0 at the end.
    progress: f64,
    done: bool,
}

/// Adds up a folder's size on a background thread (every file, no limit),
/// so the Eigenschaften window can show the numbers growing like Windows.
struct SizeJob {
    state: std::sync::Arc<std::sync::Mutex<SizeState>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl SizeJob {
    fn start(paths: Vec<PathBuf>) -> Self {
        use std::sync::atomic::Ordering;
        let state = std::sync::Arc::new(std::sync::Mutex::new(SizeState::default()));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut local = SizeState::default();
            // Progress estimate: every folder owns a share of 100 %, split equally
            // among its sub-folders; a folder without sub-folders adds its share
            // when read. Rises monotonically and ends at exactly 100 %.
            let mut stack: Vec<(PathBuf, f64)> = vec![];
            let n_paths = paths.len().max(1) as f64;
            let add_file = |local: &mut SizeState, m: &std::fs::Metadata| {
                local.bytes += m.len();
                local.disk += disk_usage(m);
                local.files += 1;
                let (dataless, compressed) = file_flags(m);
                if dataless {
                    local.cloud_only += 1;
                    local.cloud_bytes += m.len();
                } else if compressed {
                    local.compressed += 1;
                }
            };
            for p in paths {
                match std::fs::symlink_metadata(&p) {
                    Ok(m) if m.is_dir() => stack.push((p, 1.0 / n_paths)),
                    Ok(m) => {
                        add_file(&mut local, &m);
                        local.progress += 1.0 / n_paths;
                    }
                    Err(_) => {
                        local.unreadable += 1;
                        local.progress += 1.0 / n_paths;
                    }
                }
            }
            let mut tick = 0u32;
            while let Some((d, share)) = stack.pop() {
                if sp.load(Ordering::Relaxed) {
                    return;
                }
                let rd = match std::fs::read_dir(&d) {
                    Ok(rd) => rd,
                    Err(_) => {
                        local.unreadable += 1;
                        local.progress += share;
                        continue;
                    }
                };
                let mut subdirs: Vec<PathBuf> = vec![];
                for item in rd.flatten() {
                    // symlink_metadata: links are counted, not followed (no loops, no double counting).
                    match item.metadata() {
                        Ok(m) if m.is_dir() => {
                            local.dirs += 1;
                            subdirs.push(item.path());
                        }
                        Ok(m) => add_file(&mut local, &m),
                        Err(_) => local.unreadable += 1,
                    }
                    tick += 1;
                    if tick % 2000 == 0 {
                        *st.lock().unwrap() = local;
                    }
                }
                if subdirs.is_empty() {
                    local.progress += share;
                } else {
                    let part = share / subdirs.len() as f64;
                    stack.extend(subdirs.into_iter().map(|p| (p, part)));
                }
            }
            local.progress = 1.0;
            local.done = true;
            *st.lock().unwrap() = local;
        });
        SizeJob { state, stop }
    }

    fn snapshot(&self) -> SizeState {
        *self.state.lock().unwrap()
    }

    fn cancel(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

use fsops::file_flags;

/// Space the file really takes on disk (allocated blocks).
fn disk_usage(m: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.blocks() * 512
}

// ---------------------------------------------------------------- settings

/// Folders shown last in any window (newest first), for the Dock menu; kept across starts.
static RECENT_DIRS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Hands the last folders to the Dock menu; equal names get their parent folder added.
fn publish_recent_dirs() {
    let dirs = RECENT_DIRS.lock().unwrap().clone();
    let names: Vec<String> = dirs.iter().map(|p| display_name(p)).collect();
    let list = dirs
        .iter()
        .zip(&names)
        .map(|(p, n)| {
            let twice = names.iter().filter(|x| *x == n).count() > 1;
            let parent = p.parent().map(display_name).filter(|_| twice);
            (p.clone(), match parent {
                Some(par) => format!("{n} – {par}"),
                None => n.clone(),
            })
        })
        .collect();
    crate::mac::set_recent_folders(list);
}

fn recent_dirs_file() -> PathBuf {
    config_dir_path().join("ordner-zuletzt.txt")
}

/// The last folders (one path per line, newest first).
fn load_recent_dirs() -> Vec<PathBuf> {
    std::fs::read_to_string(recent_dirs_file())
        .map(|t| t.lines().filter(|l| !l.trim().is_empty()).map(PathBuf::from).take(10).collect())
        .unwrap_or_default()
}

fn save_recent_dirs(list: &[PathBuf]) {
    let f = recent_dirs_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let text: String = list.iter().map(|p| format!("{}\n", p.display())).collect();
    let _ = std::fs::write(f, text);
}

fn settings_file() -> Option<PathBuf> {
    dirs::config_dir().map(|_| config_dir_path().join("einstellungen.txt"))
}

/// Reads "key=value" lines from the settings file.
pub fn load_settings() -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Some(text) = settings_file().and_then(|f| std::fs::read_to_string(f).ok()) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                m.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    m
}

fn col_key(c: Col) -> &'static str {
    match c {
        Col::Name => "name",
        Col::Date => "date",
        Col::Type => "type",
        Col::Size => "size",
        Col::Created => "created",
        Col::Status => "status",
    }
}

fn col_from(k: &str) -> Option<Col> {
    Some(match k {
        "name" => Col::Name,
        "date" => Col::Date,
        "type" => Col::Type,
        "size" => Col::Size,
        "created" => Col::Created,
        "status" => Col::Status,
        _ => return None,
    })
}

fn view_key(v: ViewMode) -> String {
    match v {
        ViewMode::Details => "details".into(),
        ViewMode::List => "list".into(),
        ViewMode::Tiles => "tiles".into(),
        ViewMode::Content => "content".into(),
        ViewMode::Icons(sz) => format!("icons:{sz}"),
    }
}

fn view_from(k: &str) -> Option<ViewMode> {
    Some(match k {
        "details" => ViewMode::Details,
        "list" => ViewMode::List,
        "tiles" => ViewMode::Tiles,
        "content" => ViewMode::Content,
        _ => ViewMode::Icons(k.strip_prefix("icons:")?.parse().ok()?),
    })
}

impl ChallengerApp {
    fn settings_text(&self) -> String {
        let b = |v: bool| if v { "1" } else { "0" };
        let cols: Vec<String> = self
            .columns
            .iter()
            .map(|c| format!("{}:{}:{}", col_key(c.col), c.width.round(), b(c.visible)))
            .collect();
        let mut out = vec![
            format!("columns={}", cols.join(",")),
            format!("sort={}:{}", col_key(self.sort.0), b(self.sort.1)),
            format!("view={}", view_key(self.view)),
            format!("hidden={}", b(self.show_hidden)),
            format!("extensions={}", b(self.show_ext)),
            format!("checkboxes={}", b(self.checkboxes)),
            format!("zip_format={}", self.zip_format.key()),
            format!("zip_windows={}", b(self.zip_win)),
            format!("zip_ask={}", b(self.zip_ask)),
            format!("props_size={}x{}", self.props_size.x.round(), self.props_size.y.round()),
            format!("striped={}", b(self.striped)),
            format!("fda_asked={}", b(self.fda_asked)),
            format!("desktop_folders={}", b(self.desktop_folders)),
            format!("nav={}", b(self.show_nav)),
            format!("progress_mini={}", b(progress_ui::MINI.load(std::sync::atomic::Ordering::Relaxed))),
            format!("nav_width={}", self.nav_width.round()),
            format!("terminal_width={}", self.terminal_width.round()),
            format!("terminal_follow={}", b(self.terminal.follow)),
            format!("terminal_font={}", self.terminal.size),
            format!("terminal_design={}", self.terminal.skin.key()),
            format!(
                "pane={}",
                match self.pane {
                    Some(Pane::Preview) => "preview",
                    Some(Pane::Details) => "details",
                    Some(Pane::Terminal) => "terminal",
                    None => "none",
                }
            ),
            format!(
                "ribbon_tab={}",
                match self.ribbon_tab {
                    RibbonTab::Start => "start",
                    RibbonTab::Share => "share",
                    RibbonTab::View => "view",
                }
            ),
            format!("ribbon_open={}", b(self.ribbon_open)),
            format!("dark={}", b(dark())),
            format!("lang={}", crate::i18n::setting().key()),
        ];
        if let Some((w, h)) = self.window_size {
            out.push(format!("window={}x{}", w.round(), h.round()));
        }
        out.join("\n") + "\n"
    }

    fn apply_settings(&mut self, m: &HashMap<String, String>) {
        let flag = |k: &str| m.get(k).map(|v| v == "1");
        if let Some(v) = m.get("columns") {
            let mut cols: Vec<ColState> = vec![];
            for part in v.split(',') {
                let f: Vec<&str> = part.split(':').collect();
                if f.len() == 3 {
                    if let (Some(col), Ok(width)) = (col_from(f[0]), f[1].parse::<f32>()) {
                        if !cols.iter().any(|c| c.col == col) {
                            let min = 50.0;
                            cols.push(ColState { col, width: width.clamp(min, 1200.0), visible: f[2] == "1" || col == Col::Name });
                        }
                    }
                }
            }
            // Columns added in newer versions go to their default place.
            for (i, d) in default_columns().into_iter().enumerate() {
                if !cols.iter().any(|c| c.col == d.col) {
                    let at = i.min(cols.len());
                    cols.insert(at, d);
                }
            }
            if cols.iter().any(|c| c.col == Col::Name) {
                self.columns = cols;
            }
        }
        if let Some((c, a)) = m.get("sort").and_then(|v| v.split_once(':')) {
            if let Some(c) = col_from(c) {
                self.sort = (c, a == "1");
            }
        }
        if let Some(v) = m.get("view").and_then(|v| view_from(v)) {
            self.view = v;
        }
        if let Some(v) = flag("hidden") {
            self.show_hidden = v;
        }
        if let Some(v) = flag("extensions") {
            self.show_ext = v;
        }
        if let Some(v) = flag("striped") {
            self.striped = v;
        }
        if let Some(v) = flag("fda_asked") {
            self.fda_asked = v;
        }
        if let Some(v) = flag("desktop_folders") {
            self.desktop_folders = v;
        }
        if let Some((w, h)) = m.get("props_size").and_then(|v| v.split_once('x')) {
            if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                self.props_size = vec2(w.clamp(340.0, 2000.0), h.clamp(280.0, 2000.0));
            }
        }
        if let Some(f) = m.get("zip_format").and_then(|v| crate::compress::Format::from_key(v)) {
            self.zip_format = f;
        }
        if let Some(v) = flag("zip_windows") {
            self.zip_win = v;
        }
        if let Some(v) = flag("zip_ask") {
            self.zip_ask = v;
        }
        if let Some(v) = flag("checkboxes") {
            self.checkboxes = v;
        }
        if let Some(v) = flag("nav") {
            self.show_nav = v;
        }
        if let Some(w) = m.get("nav_width").and_then(|v| v.parse::<f32>().ok()) {
            self.nav_width = w.clamp(150.0, 420.0);
        }
        if let Some(w) = m.get("terminal_width").and_then(|v| v.parse::<f32>().ok()) {
            self.terminal_width = term_ui::WIDTHS.clamp(w);
        }
        if let Some(v) = flag("terminal_follow") {
            self.terminal.follow = v;
        }
        if let Some(n) = m.get("terminal_font").and_then(|v| v.parse::<usize>().ok()) {
            self.terminal.size = n.min(term_look::SIZES.len() - 1);
        }
        if let Some(s) = m.get("terminal_design").and_then(|v| term_look::Skin::from_key(v)) {
            self.terminal.skin = s;
        }
        match m.get("pane").map(|s| s.as_str()) {
            Some("preview") => self.pane = Some(Pane::Preview),
            Some("details") => self.pane = Some(Pane::Details),
            Some("terminal") => self.pane = Some(Pane::Terminal),
            Some("none") => self.pane = None,
            _ => {}
        }
        match m.get("ribbon_tab").map(|s| s.as_str()) {
            Some("start") => self.ribbon_tab = RibbonTab::Start,
            Some("share") => self.ribbon_tab = RibbonTab::Share,
            Some("view") => self.ribbon_tab = RibbonTab::View,
            _ => {}
        }
        if let Some(v) = flag("ribbon_open") {
            self.ribbon_open = v;
        }
        if let Some((w, h)) = m.get("window").and_then(|v| v.split_once('x')) {
            if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                self.window_size = Some((w, h));
            }
        }
        // Re-sort with the restored order and reload with restored "hidden" setting.
        let a = self.active;
        self.reload(a);
    }

    /// Writes the settings file whenever something in the UI changed (never in screenshot mode).
    fn save_settings_if_changed(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() {
            return;
        }
        if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
            if r.width() > 100.0 {
                self.window_size = Some((r.width(), r.height()));
            }
        }
        // Don't write while a column or the side pane is still being dragged.
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        self.share_common_if_changed();
        let text = self.settings_text();
        if text != self.saved_settings {
            if let Some(f) = settings_file() {
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                if std::fs::write(&f, &text).is_ok() {
                    self.saved_settings = text;
                }
            }
        }
    }
}

pub const COPYRIGHT: &str = "(c) 2026 by Synthetic Development";

/// Folder for Challenger's settings; moves the files over from the old "explorer-rs" folder once.
pub(crate) fn config_dir_path() -> PathBuf {
    // Test aid: CHALLENGER_CONFIG_DIR=folder keeps all settings of a test run apart.
    if let Some(d) = std::env::var_os("CHALLENGER_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let new = base.join("challenger");
    // Settings from earlier names of the program are taken over once.
    let old = [base.join("voyager"), base.join("explorer-rs")].into_iter().find(|p| p.is_dir()).unwrap_or_default();
    if !new.exists() && old.is_dir() {
        let _ = std::fs::create_dir_all(&new);
        if let Ok(rd) = std::fs::read_dir(&old) {
            for e in rd.flatten() {
                let _ = std::fs::copy(e.path(), new.join(e.file_name()));
            }
        }
    }
    new
}

impl ChallengerApp {
    /// The wordmark "CHALLENGER – File Browser" (assets/logo.png, 1200 × 194), `width` points wide.
    /// It is scaled down beforehand to exactly the pixels it covers: drawn smaller by the GPU, a
    /// screen without Retina (a fifth of the size) would get only every fifth pixel of it and
    /// the letters would break up.
    fn logo(&mut self, ui: &mut Ui, width: f32) -> egui::Response {
        let ppp = ui.ctx().pixels_per_point();
        let px = (width * ppp).round().max(1.0) as u32;
        let texture = match self.logo.iter().find(|(w, _)| *w == px) {
            Some((_, t)) => t.clone(),
            None => {
                let t = ui.ctx().load_texture(format!("logo-{px}"), logo_pixels(px), egui::TextureOptions::LINEAR);
                self.logo.push((px, t.clone()));
                t
            }
        };
        let [w, h] = texture.size();
        let size = vec2(w as f32, h as f32) / ppp;
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        // On whole pixels, one pixel of the picture on one of the screen.
        let rect = Rect::from_min_size(egui::emath::GuiRounding::round_to_pixels(rect.min, ppp), size);
        ui.painter().image(texture.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        response
    }
}

/// The wordmark `px` pixels wide, scaled with premultiplied alpha (no dark edges).
fn logo_pixels(px: u32) -> egui::ColorImage {
    let mut img = image::load_from_memory(include_bytes!("../assets/logo.png")).map(|i| i.to_rgba8()).unwrap_or_default();
    for p in img.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = ((p[c] as u32 * a + 127) / 255) as u8;
        }
    }
    let (w, h) = (img.width().max(1) as u64, img.height() as u64);
    let height = ((px as u64 * h + w / 2) / w).max(1) as u32;
    let mut small = image::imageops::resize(&img, px, height, image::imageops::FilterType::CatmullRom);
    // CatmullRom overshoots a little: colour may not exceed its alpha.
    for p in small.pixels_mut() {
        for c in 0..3 {
            p[c] = p[c].min(p[3]);
        }
    }
    egui::ColorImage::from_rgba_premultiplied([px as usize, height as usize], small.as_raw())
}

impl ChallengerApp {
    /// Test aid (screenshot mode): CHALLENGER_SHOT_CLICK="x,y;x,y" clicks these
    /// points (in window points) at frames 30, 50, 70 …
    fn raw_input(&mut self, raw: &mut egui::RawInput) {
        // Test aid: the window behaves as if it was in front (cursor of the terminal).
        if self.screenshot.is_some() && std::env::var_os("CHALLENGER_SHOT_FOCUS").is_some() {
            raw.focused = true;
        }
        // A drag of our items ended: AppKit kept the mouse-up for itself, so
        // egui still thinks the button is held.
        if let Some(op) = crate::mac::take_drag_ended(self.win) {
            self.drag_end = Some(op);
            let pos = crate::mac::mouse_in_view().map(|(x, y)| pos2(x, y)).unwrap_or_default();
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: raw.modifiers });
            if !raw.screen_rect.is_some_and(|r| r.contains(pos)) {
                raw.events.push(egui::Event::PointerGone);
            }
        }
        if self.screenshot.is_none() {
            return;
        }
        if let Some(film) = &mut self.film {
            if film.dropped {
                self.drag_end = Some(crate::mac::DRAG_MOVE);
            }
            film.input(raw);
            if let Some(files) = &film.grabbed {
                self.drag_origin = film.drags_at();
                self.drag_set = files.iter().cloned().collect();
            }
            return;
        }
        // CHALLENGER_SHOT_UNDO[=frame]: press Cmd+Z at that frame (default 90).
        if std::env::var("CHALLENGER_SHOT_UNDO").is_ok_and(|v| self.frame == v.parse().unwrap_or(90)) {
            let modifiers = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
            raw.modifiers = modifiers;
            raw.events.push(egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers });
        }
        // CHALLENGER_SHOT_HOLD="x,y,frames": press at frame 30, release after `frames`.
        if let Ok(spec) = std::env::var("CHALLENGER_SHOT_HOLD") {
            let v: Vec<f32> = spec.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            if v.len() == 3 {
                let pos = pos2(v[0], v[1]);
                let up = 30 + v[2] as u32;
                if self.frame >= 28 && self.frame <= up {
                    raw.events.push(egui::Event::PointerMoved(pos));
                }
                if self.frame == 30 || self.frame == up {
                    raw.events.push(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: self.frame == 30, modifiers: Default::default() });
                }
            }
        }
        // CHALLENGER_SHOT_WHEEL="x,y,dy[,frame]": scroll by dy points over x,y at frames 60 and 90, or there.
        if let Ok(spec) = std::env::var("CHALLENGER_SHOT_WHEEL") {
            let v: Vec<f32> = spec.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            let at = if v.len() == 4 { [v[3] as u32; 2] } else { [60, 90] };
            if at.iter().any(|f| (f.saturating_sub(2)..=*f).contains(&self.frame)) {
                if let 3 | 4 = v.len() {
                    raw.events.push(egui::Event::PointerMoved(pos2(v[0], v[1])));
                    if at.contains(&self.frame) {
                        raw.events.push(egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: vec2(0.0, -v[2]),
                            modifiers: Default::default(),
                        });
                    }
                }
            }
        }
        if let Some((_, files)) = self.shot_drop() {
            if (40..100).contains(&self.frame) {
                raw.hovered_files = files.iter().map(|p| egui::HoveredFile { path: Some(p.clone()), ..Default::default() }).collect();
            } else if self.frame == 100 {
                raw.hovered_files.clear();
                raw.dropped_files = files.iter().map(|p| egui::DroppedFile { path: Some(p.clone()), ..Default::default() }).collect();
            }
        }
        if let Some([from, to]) = self.shot_drag() {
            let at = self.shot_dragged.map(|f| self.frame - f);
            let near = from + vec2(9.0, 0.0);
            match (self.frame as i64 - self.shot_press as i64, at) {
                (-2 | -1, _) => raw.events.push(egui::Event::PointerMoved(from)),
                (0, _) => raw.events.push(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }),
                // Nothing there yet (a branch still opens): once more.
                (30, None) => {
                    raw.events.push(egui::Event::PointerButton { pos: near, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
                    self.shot_press = self.frame + 15;
                }
                (1.., None) => raw.events.push(egui::Event::PointerMoved(near)),
                (_, Some(1..40)) => {
                    raw.events.push(egui::Event::PointerMoved(to));
                    raw.hovered_files = self.drag_paths.iter().map(|p| egui::HoveredFile { path: Some(p.clone()), ..Default::default() }).collect();
                }
                (_, Some(40)) => {
                    raw.hovered_files.clear();
                    raw.dropped_files = self.drag_paths.iter().map(|p| egui::DroppedFile { path: Some(p.clone()), ..Default::default() }).collect();
                    raw.events.push(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
                    self.drag_end = Some(crate::mac::DRAG_MOVE);
                }
                (_, Some(70)) => (self.shot_press, self.shot_dragged) = (self.frame + 5, None),
                _ => {}
            }
        }
        // CHALLENGER_SHOT_TYPE: text typed at frame 40.
        if self.frame == 40 {
            if let Ok(txt) = std::env::var("CHALLENGER_SHOT_TYPE") {
                raw.events.push(egui::Event::Text(txt));
            }
        }
        // CHALLENGER_SHOT_PRESS="down;shift+down;…": one key every 5 frames from frame 80
        // (down, up, home, end, enter, delete, escape; "shift+" holds Shift).
        if let Ok(spec) = std::env::var("CHALLENGER_SHOT_PRESS") {
            for (n, k) in spec.split(';').enumerate() {
                // Released two frames later (a key still down counts as held).
                let down = 80 + n as u32 * 5;
                if self.frame != down && self.frame != down + 2 {
                    continue;
                }
                let key = match k.trim().rsplit('+').next() {
                    Some("down") => Key::ArrowDown,
                    Some("up") => Key::ArrowUp,
                    Some("home") => Key::Home,
                    Some("end") => Key::End,
                    Some("enter") => Key::Enter,
                    Some("delete") => Key::Delete,
                    Some("escape") => Key::Escape,
                    _ => continue,
                };
                let modifiers = egui::Modifiers { shift: k.contains("shift+"), ..Default::default() };
                raw.modifiers = modifiers;
                raw.events.push(egui::Event::Key { key, physical_key: None, pressed: self.frame == down, repeat: false, modifiers });
            }
        }
        let Ok(spec) = std::env::var("CHALLENGER_SHOT_CLICK") else { return };
        for (n, pt) in spec.split(';').enumerate() {
            // "r" before the point: right-click.
            let (button, pt) = match pt.trim().strip_prefix('r') {
                Some(rest) => (PointerButton::Secondary, rest),
                None => (PointerButton::Primary, pt),
            };
            let Some((x, y)) = pt.split_once(',') else { continue };
            let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>()) else { continue };
            let pos = pos2(x, y);
            let f = 30 + n as u32 * 20;
            if self.frame == f - 2 {
                raw.events.push(egui::Event::PointerMoved(pos));
            }
            if self.frame == f || self.frame == f + 1 {
                raw.events.push(egui::Event::PointerMoved(pos));
                raw.events.push(egui::Event::PointerButton { pos, button, pressed: self.frame == f, modifiers: Default::default() });
            }
        }
    }

    /// Draws the window (`windows.rs` calls this for each one).
    fn frame(&mut self, ctx: &egui::Context) {
        self.enter(ctx);
        if let Ok(v) = std::env::var("CHALLENGER_WINDOW_LOG") {
            if v.split(',').any(|f| f == self.frame_count.to_string()) {
                eprintln!("WINDOW frame {} {}", self.frame_count, crate::mac::window_state());
            }
        }
        // Start without a window (login item), as if the close button had been
        // clicked; the Dock icon brings it back. eframe shows the window after
        // the first frame, so it stays transparent until it is hidden again.
        if self.start_hidden && self.screenshot.is_none() {
            match self.frame_count {
                0 => crate::mac::set_window_alpha(0.0),
                1 => {
                    // Challenger is already open (e.g. macOS reopened it at login).
                    if !crate::mac::is_only_instance() {
                        crate::mac::quit();
                    }
                    crate::mac::hide_window(0);
                    crate::mac::set_window_alpha(1.0);
                    ctx.request_repaint();
                }
                // Without a window nothing repaints: keep going so the jobs of
                // frame 30 (update check, Dock and login item sync) still run.
                2..=31 => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
                _ => self.start_hidden = false,
            }
        }
        if self.frame_count == 1 {
            if self.win == 0 {
                crate::set_mac_app_icon();
                crate::mac::set_ctx(ctx);
                crate::mac::install_drop_updates();
                crate::mac::with_current_window(pointer::install);
            } else if self.screenshot.is_none() {
                crate::mac::bring_forward(self.win);
            }
        }
        self.windows_test_aid();
        self.drop_zones.clear();
        self.dnd_hover = ctx.input(|i| !i.raw.hovered_files.is_empty() || !i.raw.dropped_files.is_empty());
        if let Some(files) = self.screenshot.as_ref().and_then(|_| crate::desktop_drop::rehearse(self.frame)) {
            self.drag_paths = files;
            self.drag_end = Some(crate::mac::DRAG_COPY);
        }
        self.finish_drag();
        self.close_step(ctx);
        // What comes from outside is for the window used last.
        let front = self.is_front();
        if self.screenshot.is_none() && front {
            // CHALLENGER_DESKTOP=1 switches it on for a test run without changing the setting.
            let want = self.desktop_folders || std::env::var_os("CHALLENGER_DESKTOP").is_some();
            crate::desktop::sync(want, || config_dir_path().join("desktop.lock"));
        }
        if front {
            // Folders opened from Finder / the Desktop: right after the start in
            // this window, later in a new tab – and bring Challenger to the front.
            let opened = crate::mac::take_opened();
            let revealed = crate::mac::take_revealed();
            // Folders open; files (sent by "Show in Finder" when Challenger is
            // the file viewer) are shown selected in their folder.
            let mut files: Vec<PathBuf> = revealed.clone();
            let mut here = self.win == 0 && self.frame_count < 120;
            for p in opened.iter() {
                if p.is_dir() && !p.extension().map(|e| e.eq_ignore_ascii_case("app")).unwrap_or(false) {
                    // Already open in a tab: show that one (Finder brings its window forward too).
                    if let Some(i) = self.tabs.iter().position(|t| t.loc == Loc::Dir(p.clone())) {
                        self.active = i;
                        self.reload(i);
                        here = false;
                    } else if here {
                        self.pending.push(Action::Navigate(Loc::Dir(p.clone())));
                        here = false;
                    } else {
                        self.pending.push(Action::NavigateNewTab(Loc::Dir(p.clone())));
                    }
                } else {
                    files.push(p.clone());
                }
            }
            // One reveal per folder.
            let mut groups: Vec<(Option<PathBuf>, Vec<PathBuf>)> = vec![];
            for f in files {
                let parent = f.parent().map(|p| p.to_path_buf());
                match groups.iter_mut().find(|(p, _)| *p == parent) {
                    Some((_, v)) => v.push(f),
                    None => groups.push((parent, vec![f])),
                }
            }
            for (_, items) in groups {
                self.pending.push(Action::Reveal(items, here));
                here = false;
            }
            let opened = [opened, revealed].concat();
            if !opened.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        self.frame_count = self.frame_count.saturating_add(1);
        self.note_recent_dir();
        self.poll_remote();
        self.poll_mounting();
        self.poll_opening();
        self.poll_ejecting();
        if front && crate::mac::take_connect_request() {
            self.open_server_manager();
        }
        if front && crate::mac::take_about_request() {
            self.show_about = true;
        }
        if front && crate::mac::take_settings_request() {
            self.open_settings(None);
        }
        self.poll_update(ctx);
        self.server_test_aid();
        // Test aid: CHALLENGER_DOCKMENU=n[@seconds] prints the Dock menu and
        // chooses item n (-1: none) after the given time (default 2 s).
        if let Ok(v) = std::env::var("CHALLENGER_DOCKMENU") {
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let (pick, secs) = v.split_once('@').unwrap_or((&v, "2"));
            let wait = std::time::Duration::from_secs_f32(secs.parse().unwrap_or(2.0));
            if !DONE.load(std::sync::atomic::Ordering::Relaxed) {
                if START.get_or_init(std::time::Instant::now).elapsed() >= wait {
                    DONE.store(true, std::sync::atomic::Ordering::Relaxed);
                    let pick = pick.parse::<isize>().ok().filter(|p| *p >= 0);
                    eprintln!("DOCKMENU {:?}", crate::mac::dock_menu_test(pick));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.long_press_done = None;
            self.long_press_target = None;
            self.side_press = None;
            self.drag_this_press = false;
            self.press_icon = None;
        }
        self.screenshot_step(ctx);
        self.poll_changes(ctx);
        self.save_settings_if_changed(ctx);
        self.keyboard(ctx);

        // Only when it changes: setting the title every frame makes macOS redraw
        // the window again and again (needless CPU load while idle).
        let mut title = format!("{} – Challenger", self.tab().loc.title());
        // Test aid: tells a test version from the installed one.
        if let Ok(label) = std::env::var("CHALLENGER_LABEL") {
            title = format!("{title} {label}");
        }
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
            let loc = &self.tab().loc;
            crate::mac::set_window_folder(self.win, loc.title(), loc.path().map(Path::to_path_buf));
        }

        if let Some(t) = self.copy_text.take() {
            ctx.copy_text(t);
        }
        egui::TopBottomPanel::top(self.own_id("ribbon"))
            .frame(egui::Frame::new().fill(c_tab()))
            .show_separator_line(false)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.ribbon(ui)
            });
        egui::TopBottomPanel::top(self.own_id("addr"))
            .frame(
                egui::Frame::new()
                    .fill(c_bg())
                    .inner_margin(Margin { left: 6, right: 8, top: 7, bottom: 7 }),
            )
            .show_separator_line(false)
            .show(ctx, |ui| self.address_bar(ui));
        egui::TopBottomPanel::bottom(self.own_id("status"))
            .exact_height(28.0)
            .frame(egui::Frame::new().fill(c_bg()))
            .show_separator_line(false)
            .show(ctx, |ui| self.status_bar(ui));
        self.side_panes(ctx);
        self.pictures.rest(ctx);
        let central = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c_bg()).inner_margin(Margin { left: 4, right: 0, top: 2, bottom: 0 }))
            .show(ctx, |ui| self.content(ui))
            .response
            .rect;
        self.files_rect = central;
        self.maybe_start_drag(ctx);
        self.take_outs(ctx);
        // The window our drag came from watches for the right mouse button (it calls the drag off).
        if crate::mac::drag_active() && !self.drag_paths.is_empty() {
            crate::mac::watch_drag();
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        let over = self.handle_drop(ctx, central);
        self.drag_effect(ctx, over);
        self.drag_marks(ctx);

        self.dialogs(ctx);
        self.server_manager(ctx);
        if self.show_help {
            let mut open = true;
            let shown = window(ctx, t("Tastenkürzel"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        self.logo(ui, 260.0);
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.add_space(2.0);
                            ui.label(egui::RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(c_muted()));
                            if ui.link(t("Über Challenger")).clicked() {
                                self.show_about = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.separator();
                    egui::Grid::new("keys").num_columns(2).spacing([20.0, 4.0]).show(ui, |ui| {
                        for (k, d) in [
                            (t("Doppelklick / Eingabe"), t("Öffnen")),
                            (t("⌘-[ / Wahl-Pfeil links / Rückschritt"), t("Zurück")),
                            (t("⌘-] / Wahl-Pfeil rechts"), t("Vorwärts")),
                            (t("⌘-Pfeil nach oben / Wahl-Pfeil nach oben"), t("Übergeordneter Ordner")),
                            (t("F2 / Maustaste lange halten"), t("Umbenennen")),
                            ("⌘-Z", t("Umbenennen, Löschen, Kopieren oder Verschieben rückgängig")),
                            (t("⌘-Rückschritt / Entf"), t("In den Papierkorb")),
                            (t("Wahl-⌘-Rückschritt / Umschalt-Entf"), t("Endgültig löschen")),
                            ("⌘-C / ⌘-X / ⌘-V", t("Kopieren / Ausschneiden / Einfügen")),
                            ("⌘-A", t("Alles auswählen")),
                            (t("Umschalt-⌘-N"), t("Neuer Ordner")),
                            ("⌘-N", t("Neues Fenster")),
                            ("⌘-K", t("Mit Server verbinden")),
                            ("⌘-W", t("Fenster schließen")),
                            ("⌘-F / F3", t("Suchen")),
                            ("⌘-R / F5", t("Aktualisieren")),
                            ("⌘-F1", t("Menüband ein-/ausblenden")),
                            ("⌘-,", t("Einstellungen")),
                            (t("⌘-I / Wahl-Eingabe"), t("Eigenschaften")),
                        ] {
                            ui.label(egui::RichText::new(k).strong());
                            ui.label(d);
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                });
            opens(ctx, &shown, None);
            self.show_help = open;
        }
        if self.show_about {
            let mut open = true;
            let mut ok = false;
            let mut check_update = false;
            let shown = window(ctx, t("Über Challenger"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .order(egui::Order::Tooltip)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .min_width(340.0)
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(10.0);
                        self.logo(ui, 320.0);
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(14.0));
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(t("Dateimanager für macOS")).color(c_muted()));
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(COPYRIGHT).color(c_muted()));
                        ui.add_space(6.0);
                        if ui.link(t("Nach Updates suchen …")).clicked() {
                            check_update = true;
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                        self.about_libraries(ui);
                        ui.add_space(10.0);
                        if ui.add(egui::Button::new("OK").min_size(vec2(90.0, 28.0))).clicked()
                            || (self.licenses.is_none() && ui.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter)))
                        {
                            ok = true;
                        }
                        ui.add_space(4.0);
                    });
                });
            opens(ctx, &shown, None);
            if !open || ok {
                self.show_about = false;
            }
            if check_update {
                self.show_about = false;
                self.check_for_update(false);
            }
        }
        self.licenses_window(ctx);
        self.update_window(ctx);
        self.windows_move(ctx);

        let acts = std::mem::take(&mut self.pending);
        for a in acts {
            self.handle(a);
        }
        self.show_pointer(ctx);
    }
}

// -------------------------------------------------------------------- helpers

/// egui's fonts, then the Mac's for what those lack (Japanese file names, for example).
fn fonts() -> egui::FontDefinitions {
    let mut defs = egui::FontDefinitions::default();
    for (name, data) in crate::mac::fallback_fonts() {
        // egui panics on a font it can't read.
        if ab_glyph::FontRef::try_from_slice(data).ok().and_then(|f| ab_glyph::Font::units_per_em(&f)).is_none() {
            continue;
        }
        defs.font_data.insert(name.to_owned(), std::sync::Arc::new(egui::FontData::from_static(data)));
        for family in defs.families.values_mut() {
            family.push(name.to_owned());
        }
    }
    defs
}

fn setup_style(ctx: &egui::Context) {
    // Challenger's own choice, not macOS's appearance: egui keeps a style for light and dark and
    // would take the one of the system, which we never set up.
    ctx.set_theme(if dark() { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.set_visuals(if dark() { egui::Visuals::dark() } else { egui::Visuals::light() });
    ctx.style_mut(|s| {
        s.spacing.button_padding = vec2(10.0, 4.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.interact_size.y = 24.0;
        // Scroll bars: clearly visible while scrolling (wheel / middle mouse),
        // wider still under the mouse.
        s.spacing.scroll = egui::style::ScrollStyle {
            floating: true,
            bar_width: 14.0,
            floating_width: 9.0,
            floating_allocated_width: 0.0,
            handle_min_length: 24.0,
            bar_inner_margin: 2.0,
            bar_outer_margin: 2.0,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.4,
            interact_background_opacity: 0.7,
            dormant_handle_opacity: 0.0,
            active_handle_opacity: 0.75,
            interact_handle_opacity: 1.0,
            ..egui::style::ScrollStyle::floating()
        };
        // Text selection like Windows: blue highlight, white text (readable in light and dark mode).
        s.visuals.selection.bg_fill = Color32::from_rgb(0, 120, 215);
        s.visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        s.visuals.text_cursor.stroke = Stroke::new(1.5, c_text());
        s.visuals.window_corner_radius = CornerRadius::same(2);
        s.visuals.window_highlight_topmost = false;
        s.visuals.menu_corner_radius = CornerRadius::ZERO;
        s.visuals.window_fill = pick((43, 43, 43), (255, 255, 255));
        s.visuals.window_stroke = Stroke::new(1.0, c_border());
        s.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c_text());
        s.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, c_text());
        s.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, c_text());
        s.visuals.extreme_bg_color = c_bg();
        s.visuals.panel_fill = c_bg();
        s.visuals.widgets.hovered.weak_bg_fill = c_hover();
        s.visuals.widgets.hovered.bg_fill = c_hover();
        s.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        s.visuals.widgets.active.weak_bg_fill = c_sel();
        s.visuals.widgets.inactive.weak_bg_fill = pick((55, 55, 55), (230, 230, 230));
        s.visuals.widgets.inactive.bg_fill = pick((55, 55, 55), (230, 230, 230));
        // Buttons and fields get a visible frame (strong in light mode).
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pick((80, 80, 80), (140, 140, 140)));
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pick((120, 120, 120), (0, 120, 215)));
        s.visuals.widgets.active.bg_stroke = Stroke::new(1.0, pick((140, 140, 140), (0, 84, 153)));
        s.visuals.widgets.active.fg_stroke = Stroke::new(1.0, c_text());
        s.visuals.weak_text_color = Some(c_muted());
        s.visuals.hyperlink_color = c_link();
        s.visuals.faint_bg_color = pick((32, 32, 32), (245, 245, 245));
        s.visuals.window_shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if dark() { 120 } else { 70 }) };
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c_border());
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
    });
}

fn sort_entries(v: &mut [Entry], (col, asc): (Col, bool)) {
    // Like Windows: ascending puts folders first, descending reverses the
    // whole order (files first, folders at the end).
    v.sort_by(|a, b| {
        let dirs_first = b.is_dir.cmp(&a.is_dir);
        if dirs_first != std::cmp::Ordering::Equal && !matches!(col, Col::Date | Col::Created) {
            return if asc { dirs_first } else { dirs_first.reverse() };
        }
        let o = match col {
            Col::Name => natural_cmp(&a.name, &b.name),
            Col::Date => a.modified.cmp(&b.modified).then_with(|| natural_cmp(&a.name, &b.name)),
            Col::Created => a.created.cmp(&b.created).then_with(|| natural_cmp(&a.name, &b.name)),
            Col::Status => (a.cloud as u8).cmp(&(b.cloud as u8)).then_with(|| natural_cmp(&a.name, &b.name)),
            Col::Type => a.type_name().to_lowercase().cmp(&b.type_name().to_lowercase()).then_with(|| natural_cmp(&a.name, &b.name)),
            Col::Size => a.size.cmp(&b.size).then_with(|| natural_cmp(&a.name, &b.name)),
        };
        if asc {
            o
        } else {
            o.reverse()
        }
    });
}

/// Case-insensitive comparison where digit runs compare numerically ("Datei 2" < "Datei 10")
/// and "ä" sorts like "a" (names that differ only there: without the mark first).
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (ka, kb) = (fsops::sort_key(a), fsops::sort_key(b));
    let mut ai = ka.chars().peekable();
    let mut bi = kb.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.to_lowercase().cmp(&b.to_lowercase()),
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(|c| c.is_ascii_digit()) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(|c| c.is_ascii_digit()) {
                    nb.push(c);
                    bi.next();
                }
                let na = na.trim_start_matches('0');
                let nb = nb.trim_start_matches('0');
                let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                ai.next();
                bi.next();
            }
        }
    }
}


fn breadcrumb(loc: &Loc) -> Vec<(String, Loc)> {
    match loc {
        Loc::Home => vec![(t("Schnellzugriff").into(), Loc::Home)],
        Loc::ThisPc => vec![(t("Dieser Rechner").into(), Loc::ThisPc)],
        Loc::Dir(p) => {
            let mut v = vec![(t("Dieser Rechner").to_string(), Loc::ThisPc)];
            let mut acc = PathBuf::new();
            for comp in p.components() {
                acc.push(comp);
                v.push((display_name(&acc), Loc::Dir(acc.clone())));
            }
            v
        }
        Loc::Remote { conn, server, path, kind } => {
            let at = |p: String| Loc::Remote { conn: *conn, server: server.clone(), path: p, kind: *kind };
            let mut v = vec![];
            if *kind != RemoteKind::Server {
                v.push((t("Dieser Rechner").to_string(), Loc::ThisPc));
            }
            v.push((server.clone(), at("/".into())));
            let mut acc = String::new();
            for part in path.split('/').filter(|s| !s.is_empty()) {
                acc.push('/');
                acc.push_str(part);
                v.push((crate::mac::nfc(part), at(acc.clone())));
            }
            v
        }
    }
}

fn paint_loc_icon(p: &egui::Painter, r: Rect, loc: &Loc) {
    match loc {
        Loc::Home => icons::star_filled(p, r, Color32::from_rgb(30, 144, 230)),
        Loc::ThisPc => icons::pc(p, r),
        // Always the server / drive symbol: long paths push the name out of the bar.
        Loc::Remote { kind: RemoteKind::Server, .. } => icons::server(p, r),
        Loc::Remote { kind: RemoteKind::Image, .. } => icons::disk_image(p, r),
        Loc::Remote { kind: RemoteKind::Device, .. } => icons::usb(p, r),
        Loc::Dir(path) => {
            if path.parent().is_none() {
                icons::drive(p, r)
            } else if fsops::trash_dir().as_deref() == Some(path.as_path()) {
                icons::trash(p, r, c_muted())
            } else {
                folder_icon(p, r, path)
            }
        }
    }
}

/// A folder on the Mac; the user's desktop is blue (only that one, not every folder of this name).
fn folder_icon(p: &egui::Painter, r: Rect, path: &Path) {
    named_folder(p, r, path, "");
}

/// The same with the picture of a folder known by its name ("Downloads").
fn named_folder(p: &egui::Painter, r: Rect, path: &Path, name: &str) {
    static DESKTOP: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    if DESKTOP.get_or_init(dirs::desktop_dir).as_deref() == Some(path) {
        icons::desktop(p, r);
    } else {
        icons::folder(p, r);
        icons::folder_badge(p, r, name);
    }
}

fn open_terminal(p: &Path) {
    let res = std::process::Command::new("open").arg("-a").arg("Terminal").arg(p).spawn();
    if let Err(e) = res {
        eprintln!("Terminal konnte nicht geöffnet werden: {e}");
    }
}

fn icon_btn(ui: &mut Ui, size: f32, enabled: bool, tip: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), sense);
    if enabled {
        hover_feedback(ui, rect, &resp);
    }
    paint(ui.painter(), rect.shrink(size * 0.28), if enabled { c_text() } else { c_disabled() });
    let resp = resp.on_hover_text(tip);
    if enabled {
        resp
    } else {
        // Never report clicks from disabled buttons.
        resp.on_hover_cursor(egui::CursorIcon::Default)
    }
}

fn cmd_btn(ui: &mut Ui, enabled: bool, label: Option<&str>, dropdown: bool, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> egui::Response {
    let text_w = label
        .map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(13.0), c_text()).size().x + 8.0)
        .unwrap_or(0.0);
    let w = 34.0 + text_w + if dropdown { 16.0 } else { 0.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), sense);
    if enabled {
        hover_feedback(ui, rect, &resp);
    }
    let color = if enabled { c_text() } else { c_disabled() };
    let ir = Rect::from_center_size(pos2(rect.min.x + 18.0, rect.center().y), vec2(17.0, 17.0));
    paint(ui.painter(), ir, color);
    if let Some(l) = label {
        ui.painter().text(pos2(rect.min.x + 34.0, rect.center().y), Align2::LEFT_CENTER, l, FontId::proportional(13.0), color);
    }
    if dropdown {
        icons::chevron(ui.painter(), pos2(rect.max.x - 11.0, rect.center().y), 7.0, Dir::Down, color);
    }
    resp
}

fn toggle_btn(ui: &mut Ui, on: bool, label: &str, tip: &str) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), c_text());
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 34.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(5), c_sel());
    } else {
        hover_feedback(ui, rect, &resp);
    }
    let ir = Rect::from_center_size(pos2(rect.min.x + 16.0, rect.center().y), vec2(15.0, 15.0));
    ui.painter().rect_stroke(ir, CornerRadius::same(2), Stroke::new(1.2, c_text()), StrokeKind::Inside);
    ui.painter().line_segment([pos2(ir.max.x - 5.0, ir.min.y), pos2(ir.max.x - 5.0, ir.max.y)], Stroke::new(1.2, c_text()));
    ui.painter().galley(pos2(rect.min.x + 30.0, rect.center().y - galley.size().y / 2.0), galley, c_text());
    resp.on_hover_text(tip).clicked()
}

fn icon_toggle(ui: &mut Ui, on: bool, tip: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(3), c_sel());
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), c_hover());
    }
    paint(ui.painter(), rect.shrink(5.0), c_text());
    resp.on_hover_text(tip).clicked()
}

fn separator_v(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(9.0, 34.0), Sense::hover());
    ui.painter().line_segment([pos2(r.center().x, r.min.y + 7.0), pos2(r.center().x, r.max.y - 7.0)], Stroke::new(1.0, c_border()));
}

fn menu_item(ui: &mut Ui, label: &str, shortcut: &str, paint: impl FnOnce(&egui::Painter, Rect)) -> bool {
    let w = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), c_hover());
    }
    paint(ui.painter(), Rect::from_center_size(pos2(rect.min.x + 16.0, rect.center().y), vec2(16.0, 16.0)));
    ui.painter().text(pos2(rect.min.x + 34.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(13.0), c_text());
    if !shortcut.is_empty() {
        ui.painter().text(pos2(rect.max.x - 8.0, rect.center().y), Align2::RIGHT_CENTER, shortcut, FontId::proportional(11.5), c_muted());
    }
    resp.clicked()
}

/// A branch of the navigation pane whose row is drawn.
struct Branch {
    row: egui::Response,
    id: egui::Id,
    key: PathBuf,
    depth: usize,
    /// It was clicked to open or close.
    turned: bool,
}

const NAV_ROW: f32 = 28.0;

/// One row of the navigation pane, `expand` = it is a branch: open?, how far its arrow has
/// turned. Returns (chevron clicked, row response).
fn nav_row(
    ui: &mut Ui,
    depth: usize,
    expand: Option<(bool, f32)>,
    selected: bool,
    label: &str,
    paint: impl FnOnce(&egui::Painter, Rect),
) -> (bool, egui::Response) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, NAV_ROW), Sense::click());
    let r = rect.shrink2(vec2(2.0, 1.0));
    if selected {
        ui.painter().rect_filled(r, CornerRadius::same(4), c_sel());
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(4), c_hover());
    }
    let x = rect.min.x + 4.0 + depth as f32 * 14.0;
    let mut chev_clicked = false;
    if let Some((open, at)) = expand {
        let chev_rect = nav_arrow(rect, depth);
        let cr = ui.interact(chev_rect, resp.id.with("chev"), Sense::click());
        let color = if cr.hovered() { c_text() } else { c_muted() };
        unfold::arrow(ui.painter(), chev_rect.center(), 8.0, at, color);
        chev_clicked = cr.clicked();
        // Clicking the name opens the branch too (and closes it when it is
        // already open and shown) – not only the small arrow.
        if resp.clicked() && (!open || selected) {
            chev_clicked = true;
        }
    }
    paint(ui.painter(), nav_icon(rect, depth));
    long_name::draw(&ui.painter().with_clip_rect(r), pos2(x + 46.0, rect.center().y), r.max.x - x - 50.0, label, 0, FontId::proportional(13.0), c_text(), long_name::NAMES);
    (chev_clicked, resp)
}

/// Files dragged over the window in this frame (`handle_drop`, for `drag_effect`): over the window,
/// with the icon of the folder they would land in, or dropped there.
enum Over {
    Hover { paths: Vec<PathBuf>, at: egui::Pos2, target: Option<Rect> },
    Drop { at: egui::Pos2, land: drag::Land },
}

/// Where the arrow of a row at this depth is clicked: a generous area, easy to hit for everyone.
fn nav_arrow(row: Rect, depth: usize) -> Rect {
    Rect::from_center_size(pos2(row.min.x + 13.0 + depth as f32 * 14.0, row.center().y), vec2(26.0, NAV_ROW))
}

/// Where `nav_row` draws the icon of a row at this depth.
fn nav_icon(row: Rect, depth: usize) -> Rect {
    let x = row.min.x + 4.0 + depth as f32 * 14.0;
    Rect::from_center_size(pos2(x + 30.0, row.center().y), vec2(16.0, 16.0))
}

/// The icon of a mounted volume.
fn volume_icon(p: &egui::Painter, r: Rect, kind: volumes::Kind) {
    match kind {
        volumes::Kind::Internal => icons::drive(p, r),
        volumes::Kind::External => icons::usb(p, r),
        volumes::Kind::Image => icons::disk_image(p, r),
        volumes::Kind::Network => icons::server(p, r),
    }
}

/// The eject symbol at the end of a row in the navigation pane; true when it was clicked (then the
/// click does not mean the row).
fn eject_button(ui: &Ui, row: &egui::Response, selected: bool) -> bool {
    let at = Rect::from_center_size(pos2(row.rect.max.x - 18.0, row.rect.center().y), vec2(18.0, 18.0));
    let on_it = ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| at.contains(p));
    if row.hovered() || selected {
        if on_it {
            ui.painter().rect_filled(at.expand(2.0), CornerRadius::same(3), c_hover());
        }
        icons::eject(ui.painter(), at.shrink(3.0), c_muted());
    }
    on_it && row.clicked()
}

fn nav_sep(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 11.0), Sense::hover());
    ui.painter().line_segment([pos2(r.min.x + 10.0, r.center().y), pos2(r.max.x - 10.0, r.center().y)], Stroke::new(1.0, c_border()));
}

fn section_title(ui: &mut Ui, t: &str) {
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        ui.label(egui::RichText::new(t).size(14.0).strong().color(c_text()));
    });
    ui.add_space(6.0);
}

/// A window inside Challenger's: see-through, what lies behind it is blurred. It opens and closes
/// with `popup::POPPING`, if it is noted with `opens` when shown.
/// A text in the preview pane. Pictures made of characters (NFO) get as small as needed to fit
/// into the pane, down to a size that can still be read; their lines touch.
fn text_preview(ui: &mut Ui, text: &str, ext: &str) {
    let mut size = 11.5;
    let mut text = egui::RichText::new(text).color(c_text());
    if crate::textfile::is_dos_art(ext) {
        let columns = text.text().lines().map(|l| l.trim_end().chars().count()).max().unwrap_or(0).max(1);
        let wide = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(100.0), '0')) / 100.0;
        size = ((ui.available_width() - 8.0) / columns as f32 / wide).clamp(7.0, size);
        text = text.line_height(Some(size * 1.16));
    }
    // Letters are read, the columns of a log or a table must stay.
    let prose = matches!(ext, "txt" | "md");
    egui::ScrollArea::new([!prose, true]).scroll_source(NO_DRAG_SCROLL).auto_shrink([false, false]).show(ui, |ui| {
        // Clear of the scroll bar, which floats over the text.
        ui.set_max_width(ui.available_width() - if prose { 12.0 } else { 0.0 });
        let label = egui::Label::new(text.monospace().size(size));
        ui.add(if prose { label.wrap() } else { label.extend() });
    });
}

fn window<'a>(ctx: &egui::Context, title: impl Into<egui::WidgetText>) -> egui::Window<'a> {
    egui::Window::new(title).frame(window_frame(ctx)).fade_in(false).fade_out(false)
}

fn window_frame(ctx: &egui::Context) -> egui::Frame {
    popup::frame(ctx, if crate::mac::reduce_transparency() { 0.0 } else { popup::SEE_THROUGH })
}

/// `shown` is what `window(…).show` gave back, `shade` lies behind it.
fn opens<R>(ctx: &egui::Context, shown: &Option<egui::InnerResponse<R>>, shade: Option<egui::LayerId>) {
    if let Some(s) = shown {
        let (layer, rect) = (s.response.layer_id, s.response.rect);
        popup::close_button(ctx, layer, rect, c_text(), crate::mac::reduce_motion());
        popup::note(ctx, layer, rect, shade);
    }
}

/// Darkens what lies behind a window and catches the clicks.
fn shade(ctx: &egui::Context, id: &str, order: egui::Order) -> egui::LayerId {
    let screen = ctx.content_rect();
    let area = egui::Area::new(egui::Id::new(id)).order(order).fixed_pos(screen.min).fade_in(false).show(ctx, |ui| {
        let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 40));
    });
    area.response.layer_id
}

fn modal(ctx: &egui::Context, title: &str, add: impl FnOnce(&mut Ui)) {
    let behind = shade(ctx, "modal_shade", egui::Order::Middle);
    let shown = window(ctx, title)
        .id(egui::Id::new(("modal", title)))
        .collapsible(false)
        .resizable(false)
        // Foreground (not Tooltip): drop-down lists and menus of the dialog
        // must open above it.
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .min_width(380.0)
        .max_width(520.0)
        .default_height(10.0)
        .show(ctx, add);
    opens(ctx, &shown, Some(behind));
}

fn pins_file() -> Option<PathBuf> {
    dirs::config_dir().map(|_| config_dir_path().join("schnellzugriff.txt"))
}

/// Quick access at first start: the known folders, "Programme" after Downloads.
fn default_pins() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = known_folders().into_iter().map(|(_, p)| p).collect();
    add_applications(&mut v);
    v
}

/// Puts /Applications after Downloads (else at the end), once.
fn add_applications(pins: &mut Vec<PathBuf>) {
    let apps = PathBuf::from(APPLICATIONS);
    if pins.contains(&apps) || !apps.is_dir() {
        return;
    }
    let at = dirs::download_dir().and_then(|d| pins.iter().position(|p| *p == d)).map_or(pins.len(), |i| i + 1);
    pins.insert(at, apps);
}

fn load_pins() -> Vec<PathBuf> {
    if let Some(f) = pins_file() {
        if let Ok(text) = std::fs::read_to_string(&f) {
            let mut v: Vec<PathBuf> = text.lines().filter(|l| !l.trim().is_empty()).map(PathBuf::from).collect();
            // Lists saved before "Programme" was a default get it once; the
            // marker keeps it away after the user unpins it.
            if !applications_marker().exists() {
                add_applications(&mut v);
                save_pins(&v);
                mark_applications();
            }
            return v;
        }
    }
    mark_applications();
    default_pins()
}

fn applications_marker() -> PathBuf {
    config_dir_path().join("schnellzugriff-programme")
}

fn mark_applications() {
    let m = applications_marker();
    if let Some(d) = m.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(m, "");
}

fn save_pins(pins: &[PathBuf]) {
    if let Some(f) = pins_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text: Vec<String> = pins.iter().map(|p| p.display().to_string()).collect();
        let _ = std::fs::write(f, text.join("\n"));
    }
}

fn new_window(path: Option<&Path>) {
    crate::mac::request_window(path.map(Path::to_path_buf));
}

/// A ribbon group: its buttons, the group title underneath and a divider.
fn ribbon_group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let top = ui.max_rect().min.y;
    let title = ui.painter().layout_no_wrap(title.to_string(), FontId::proportional(12.5), c_muted());
    // At least as wide as the title; narrower buttons (as wide as in the last frame) are centred.
    let least = (title.size().x + 8.0).max(40.0);
    let id = ui.id().with(("group", title.text()));
    let buttons: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(least);
    let pad = ((least - buttons) / 2.0).max(0.0);
    let r = ui
        .vertical(|ui| {
            let inner = ui.horizontal(|ui| {
                ui.set_min_height(88.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(pad);
                add(ui);
            });
            let w = inner.response.rect.width();
            if (w - pad - buttons).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(id, w - pad));
                ui.ctx().request_repaint();
            }
            let (tr, _) = ui.allocate_exact_size(vec2(w.max(least), 22.0), Sense::hover());
            ui.painter().galley(tr.center() - title.size() / 2.0, title, c_muted());
        })
        .response
        .rect;
    ui.add_space(4.0);
    let x = r.max.x + 2.0;
    ui.painter().line_segment([pos2(x, top + 2.0), pos2(x, top + 104.0)], Stroke::new(1.0, c_border()));
    ui.add_space(6.0);
}

fn big_btn(ui: &mut Ui, label: &str, enabled: bool, dropdown: bool, paint: impl FnOnce(&egui::Painter, Rect)) -> egui::Response {
    big_btn_w(ui, label, 0.0, enabled, dropdown, paint)
}

/// Width a big ribbon button needs for `label` (used to reserve room for the longest of
/// several labels, so changing text never moves the rest of the ribbon).
fn big_btn_width(ui: &Ui, label: &str) -> f32 {
    let mut j = egui::text::LayoutJob::simple(label.to_string(), FontId::proportional(13.0), c_text(), 200.0);
    j.halign = Align::Center;
    (ui.painter().layout_job(j).size().x + 14.0).max(52.0)
}

fn big_btn_w(ui: &mut Ui, label: &str, min_w: f32, enabled: bool, dropdown: bool, paint: impl FnOnce(&egui::Painter, Rect)) -> egui::Response {
    let color = if enabled { c_text() } else { c_disabled() };
    let job = {
        let mut j = egui::text::LayoutJob::simple(label.to_string(), FontId::proportional(13.0), color, 200.0);
        j.halign = Align::Center;
        j
    };
    let g = ui.painter().layout_job(job);
    let w = (g.size().x + 14.0).max(52.0).max(min_w);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 88.0), sense);
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, c_hover());
        ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, c_border()), StrokeKind::Inside);
    }
    let ir = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 24.0), vec2(34.0, 34.0));
    paint(ui.painter(), ir);
    if !enabled {
        ui.painter().rect_filled(ir.expand(2.0), CornerRadius::ZERO, c_bar().gamma_multiply(0.6));
    }
    let gy = rect.min.y + 46.0;
    let gh = g.size().y;
    ui.painter().galley(pos2(rect.center().x, gy), g, color);
    if dropdown {
        icons::chevron(ui.painter(), pos2(rect.center().x, gy + gh + 6.0), 6.0, Dir::Down, color);
    }
    resp
}

fn small_btn(ui: &mut Ui, label: &str, enabled: bool, paint: impl FnOnce(&egui::Painter, Rect)) -> egui::Response {
    let color = if enabled { c_text() } else { c_disabled() };
    let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), color);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 34.0, 28.0), sense);
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, c_hover());
    }
    paint(ui.painter(), Rect::from_center_size(pos2(rect.min.x + 13.0, rect.center().y), vec2(16.0, 16.0)));
    ui.painter().galley(pos2(rect.min.x + 28.0, rect.center().y - g.size().y / 2.0), g, color);
    resp
}

fn small_toggle(ui: &mut Ui, label: &str, on: bool, paint: impl FnOnce(&egui::Painter, Rect)) -> bool {
    let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), c_text());
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 34.0, 28.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, c_sel());
        ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, c_sel_border()), StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, c_hover());
    }
    paint(ui.painter(), Rect::from_center_size(pos2(rect.min.x + 13.0, rect.center().y), vec2(16.0, 16.0)));
    ui.painter().galley(pos2(rect.min.x + 28.0, rect.center().y - g.size().y / 2.0), g, c_text());
    resp.clicked()
}

fn check_row(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), c_text());
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 30.0, 27.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, c_hover());
    }
    icons::checkbox(ui.painter(), Rect::from_center_size(pos2(rect.min.x + 11.0, rect.center().y), vec2(16.0, 16.0)), *value, c_text());
    ui.painter().galley(pos2(rect.min.x + 26.0, rect.center().y - g.size().y / 2.0), g, c_text());
    if resp.clicked() {
        *value = !*value;
        true
    } else {
        false
    }
}

fn layout_icon(p: &egui::Painter, r: Rect, mode: ViewMode) {
    let k = match mode {
        ViewMode::Icons(s) if s > 96.0 => 0,
        ViewMode::Icons(s) if s > 64.0 => 1,
        ViewMode::Icons(s) if s > 40.0 => 2,
        ViewMode::Icons(_) => 3,
        ViewMode::List => 4,
        ViewMode::Details => 5,
        ViewMode::Tiles => 6,
        ViewMode::Content => 7,
    };
    view_icon::draw(p, r, k, view_icon::LAYOUT, c_muted(), Color32::from_rgb(70, 140, 210));
}

/// Collapsible section header used on the Schnellzugriff page. Returns true when clicked.
fn group_header(ui: &mut Ui, title: &str, open: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
    let color = if resp.hovered() { c_link() } else { c_text() };
    icons::chevron(ui.painter(), pos2(rect.min.x + 22.0, rect.center().y), 8.0, if open { Dir::Down } else { Dir::Right }, color);
    let g = ui.painter().layout_no_wrap(title.to_string(), FontId::proportional(14.5), color);
    let gw = g.size().x;
    ui.painter().galley(pos2(rect.min.x + 36.0, rect.center().y - g.size().y / 2.0), g, color);
    ui.painter().line_segment(
        [pos2(rect.min.x + 46.0 + gw, rect.center().y), pos2(rect.max.x - 16.0, rect.center().y)],
        Stroke::new(1.0, c_border()),
    );
    resp.clicked()
}


/// Windows-style capacity bar: used share filled blue, red once less than 10 % is free.
fn draw_usage_bar(p: &egui::Painter, bar: Rect, space: Option<(u64, u64)>) {
    let (track, border) = if dark() {
        (Color32::from_rgb(60, 60, 60), Color32::from_rgb(90, 90, 90))
    } else {
        (Color32::from_rgb(230, 230, 230), Color32::from_rgb(188, 188, 188))
    };
    p.rect_filled(bar, CornerRadius::ZERO, track);
    if let Some((total, free)) = space {
        let used = 1.0 - (free as f64 / total as f64).clamp(0.0, 1.0);
        let low = (free as f64) < total as f64 * 0.10;
        let fill = if low { Color32::from_rgb(218, 38, 38) } else { Color32::from_rgb(38, 160, 218) };
        let w = (bar.width() * used as f32).max(if used > 0.0 { 2.0 } else { 0.0 });
        p.rect_filled(Rect::from_min_size(bar.min, vec2(w, bar.height())), CornerRadius::ZERO, fill);
    }
    p.rect_stroke(bar, CornerRadius::ZERO, Stroke::new(1.0, border), StrokeKind::Inside);
}


/// One line in the Eigenschaften window: label in a fixed column on the left,
/// value on the right wrapping at word boundaries within the window's width.
fn prop_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let full = ui.available_width();
    let lw = (full * 0.38).clamp(110.0, 190.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(lw, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(lw);
            ui.add(egui::Label::new(label).wrap());
        });
        let rest = ui.available_width();
        ui.allocate_ui_with_layout(vec2(rest, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(rest);
            add(ui);
        });
    });
    ui.add_space(5.0);
}


/// Modern glassy progress bar with a mirror-like gloss, a moving shine while
/// running, and the percentage in the middle.
fn glass_progress(ui: &Ui, rect: Rect, frac: f32, done: bool) {
    use egui::epaint::{Mesh, Vertex, WHITE_UV};
    let p = ui.painter();
    let grad = |rr: Rect, top: Color32, bot: Color32| {
        let mut m = Mesh::default();
        for (pos, c) in [(rr.left_top(), top), (rr.right_top(), top), (rr.right_bottom(), bot), (rr.left_bottom(), bot)] {
            m.vertices.push(Vertex { pos, uv: WHITE_UV, color: c });
        }
        m.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        p.add(m);
    };
    // Track: square, recessed glass (darker at the top).
    grad(rect, pick((24, 24, 24), (205, 210, 218)), pick((48, 48, 48), (240, 242, 246)));
    p.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, pick((70, 70, 70), (160, 166, 176))), StrokeKind::Inside);

    let fill_w = (rect.width() - 2.0) * frac;
    if fill_w > 0.5 {
        let fill = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(fill_w, rect.height() - 2.0));
        let (top, mid, bot) = if done {
            // Brighter, like Windows' green bar – black text stays readable on it.
            (Color32::from_rgb(170, 240, 180), Color32::from_rgb(70, 200, 100), Color32::from_rgb(40, 165, 75))
        } else {
            (Color32::from_rgb(175, 225, 255), Color32::from_rgb(70, 165, 245), Color32::from_rgb(40, 125, 220))
        };
        let upper = Rect::from_min_max(fill.min, pos2(fill.max.x, fill.center().y));
        let lower = Rect::from_min_max(pos2(fill.min.x, fill.center().y), fill.max);
        grad(upper, top, mid);
        grad(lower, mid, bot);
        // Mirror gloss on the upper half and a thin bright edge on top.
        let gloss = Rect::from_min_max(pos2(fill.min.x, fill.min.y + 1.0), pos2(fill.max.x, fill.center().y - 1.0));
        p.rect_filled(gloss, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(255, 255, 255, 60));
        p.line_segment([fill.left_top(), fill.right_top()], Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 120)));
        // Moving shine while running.
        if !done {
            let t = ui.input(|i| i.time) as f32;
            let sw = 70.0_f32.min(fill.width());
            let x = fill.min.x + (t * 0.6).fract() * (fill.width() + sw) - sw;
            let shine = Rect::from_min_max(pos2(x.max(fill.min.x), fill.min.y), pos2((x + sw).min(fill.max.x), fill.max.y));
            if shine.width() > 1.0 {
                let mut m = Mesh::default();
                let c0 = Color32::from_rgba_unmultiplied(255, 255, 255, 0);
                let c1 = Color32::from_rgba_unmultiplied(255, 255, 255, 90);
                let mx = shine.center().x;
                for (pos, color) in [
                    (pos2(shine.min.x, shine.min.y), c0),
                    (pos2(mx, shine.min.y), c1),
                    (pos2(shine.max.x, shine.min.y), c0),
                    (pos2(shine.max.x, shine.max.y), c0),
                    (pos2(mx, shine.max.y), c1),
                    (pos2(shine.min.x, shine.max.y), c0),
                ] {
                    m.vertices.push(Vertex { pos, uv: WHITE_UV, color });
                }
                m.indices.extend_from_slice(&[0, 1, 4, 0, 4, 5, 1, 2, 3, 1, 3, 4]);
                p.with_clip_rect(fill).add(m);
            }
            ui.ctx().request_repaint();
        }
    }
    // Percentage with a soft shadow for readability on glass and fill.
    let txt = format!("{} %", (frac * 100.0).floor() as u32);
    let font = FontId::proportional(13.0);
    // On the coloured fill: black text with a light glow (both themes). On the
    // empty track: the normal text colour of the theme.
    let on_fill = frac > 0.5;
    let (tc, shadow) = if on_fill {
        (Color32::BLACK, Color32::from_white_alpha(110))
    } else if dark() {
        (c_text(), Color32::from_black_alpha(120))
    } else {
        (Color32::BLACK, Color32::from_white_alpha(140))
    };
    p.text(rect.center() + vec2(0.0, 1.0), Align2::CENTER_CENTER, &txt, font.clone(), shadow);
    p.text(rect.center(), Align2::CENTER_CENTER, txt, font, tc);
}

/// Entries of "Senden an", in the order shown.
fn send_targets() -> Vec<(SendTarget, String)> {
    let mut v = vec![(SendTarget::Mail, t("E-Mail-Empfänger").to_string())];
    {
        v.push((SendTarget::AirDrop, t("AirDrop").to_string()));
        v.push((SendTarget::Messages, t("Nachrichten").to_string()));
    }
    v.push((SendTarget::DesktopAlias, t("Desktop (Alias erstellen)").to_string()));
    v.push((SendTarget::Desktop, t("Desktop (Kopie)").to_string()));
    v.push((SendTarget::Zip, t("ZIP-komprimierter Ordner").to_string()));
    v
}

/// Mail / AirDrop / Messages via macOS (default mail program / sharing services).
fn send_files(to: SendTarget, paths: &[PathBuf]) -> bool {
    {
        use crate::mac::ShareVia;
        let via = match to {
            SendTarget::AirDrop => ShareVia::AirDrop,
            SendTarget::Messages => ShareVia::Messages,
            _ => ShareVia::Mail,
        };
        crate::mac::share(via, paths)
    }
}

/// Desktop alias: a real Finder alias on macOS, a symbolic link elsewhere.
fn make_alias(target: &Path, alias: &Path) -> bool {
    {
        crate::mac::make_alias(target, alias)
    }
}

/// Icon of a list entry: apps show their real icon (macOS), everything else
/// the drawn icon of its kind.
/// Tells the files shown apart (`switch`).
fn file_key(p: &Path) -> u64 {
    egui::Id::new(p).value()
}

/// Place of the icon in an item of the tiles and content views.
fn rich_icon(rect: Rect, icon: f32) -> Rect {
    Rect::from_center_size(pos2(rect.min.x + 8.0 + icon / 2.0, rect.center().y), vec2(icon, icon))
}

fn entry_icon(p: &egui::Painter, r: Rect, e: &Entry) {
    if e.is_app() {
        if let Some(tex) = app_texture(p.ctx(), &e.path) {
            let side = r.width().min(r.height());
            let sq = Rect::from_center_size(r.center(), vec2(side, side));
            p.image(tex.id(), sq, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            icons::app(p, r);
        }
        return;
    }
    match e.kind() {
        Kind::Folder => folder_icon(p, r, &e.path),
        kind => icons::for_kind(p, r, kind),
    }
}

thread_local! {
    static APP_ICONS: std::cell::RefCell<(HashMap<PathBuf, Option<egui::TextureHandle>>, u64, u32)> =
        std::cell::RefCell::new((HashMap::new(), 0, 0));
}

/// Real app icons, loaded lazily (a few per frame so big folders stay smooth) and cached.
fn app_texture(ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
    {
        APP_ICONS.with(|c| {
            let mut c = c.borrow_mut();
            if let Some(t) = c.0.get(path) {
                return t.clone();
            }
            let pass = ctx.cumulative_pass_nr();
            if c.1 != pass {
                c.1 = pass;
                c.2 = 0;
            }
            if c.2 >= 6 {
                ctx.request_repaint();
                return None;
            }
            c.2 += 1;
            const PX: usize = 128;
            let tex = crate::mac::file_icon_rgba(path, PX).map(|rgba| {
                let img = egui::ColorImage::from_rgba_premultiplied([PX, PX], &rgba);
                ctx.load_texture(format!("appicon:{}", path.display()), img, egui::TextureOptions::LINEAR)
            });
            c.0.insert(path.to_path_buf(), tex.clone());
            tex
        })
    }
}

/// Hover and press feedback for toolbar buttons, visible in dark and light mode
/// (like Windows: light-grey tint on hover, stronger while pressed).
fn hover_feedback(ui: &Ui, rect: Rect, resp: &egui::Response) {
    let dark = dark();
    let fill = if resp.is_pointer_button_down_on() {
        if dark { Color32::from_white_alpha(46) } else { Color32::from_black_alpha(40) }
    } else if resp.hovered() {
        if dark { Color32::from_white_alpha(24) } else { Color32::from_black_alpha(18) }
    } else {
        return;
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
}

/// One line of text, shortened with "…" if it is wider than `max_w`.
fn elided(ui: &Ui, text: String, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping { max_width: max_w.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Lists a folder, reusing the last listing when the folder hasn't changed
/// since (its change time is the same – one quick check, even over the network).
fn list_dir_cached(
    cache: &mut HashMap<PathBuf, (std::time::SystemTime, Vec<Entry>)>,
    p: &Path,
    prefer_cache: bool,
) -> std::io::Result<Vec<Entry>> {
    let mtime = std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if prefer_cache {
        if let (Some(m), Some((cm, list))) = (mtime, cache.get(p)) {
            if *cm == m {
                return Ok(list.clone());
            }
        }
    }
    let list = fsops::read_dir(p)?;
    match mtime {
        // Not when the folder changed in the last 2 s: a change within the same
        // clock tick could otherwise go unnoticed.
        Some(m) if m.elapsed().map(|d| d.as_secs() >= 2).unwrap_or(false) => {
            if cache.len() > 200 {
                cache.clear();
            }
            cache.insert(p.to_path_buf(), (m, list.clone()));
        }
        _ => {
            cache.remove(p);
        }
    }
    Ok(list)
}

/// Folders macOS protects (Finder can't rename them either).
fn protected_message(p: &Path) -> Option<String> {
    let home = dirs::home_dir()?;
    let special = ["Desktop", "Documents", "Downloads", "Pictures", "Movies", "Music", "Library", "Public", "Applications"];
    let is_special = p.parent() == Some(home.as_path())
        && p.file_name().map(|n| special.iter().any(|s| n == *s)).unwrap_or(false);
    if is_special || p == home.as_path() {
        Some(tf(
            "\"{}\" ist ein Systemordner von macOS und kann nicht umbenannt werden – auch nicht im Finder.",
            &[&display_name(p)],
        ))
    } else {
        None
    }
}

fn rename_error(p: &Path, e: &std::io::Error) -> String {
    if let Some(m) = protected_message(p) {
        return m;
    }
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        tf("Keine Berechtigung, \"{}\" umzubenennen. Der Ordner oder die Datei ist geschützt oder gehört einem anderen Benutzer.", &[&name])
    } else {
        tf("\"{}\" konnte nicht umbenannt werden: {}", &[&name, &e])
    }
}

#[cfg(test)]
mod font_tests {
    use super::*;

    #[test]
    fn names_in_other_scripts_have_glyphs() {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts());
        let _ = ctx.run(Default::default(), |_| {});
        for id in [FontId::proportional(13.0), FontId::monospace(13.0)] {
            for s in ["Müll", "Tiếng Việt", "日本語のファイル", "简体中文 繁體 㐂", "한국어", "ไทย", "עברית", "x\u{302}", "Привет", "→ ⌘ ₽ ẞ"] {
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&id, s)), "{s}");
            }
        }
    }
}

#[cfg(test)]
mod logo_tests {
    use super::*;

    /// The wordmark scaled for a screen without Retina: right size, valid premultiplied
    /// colours, and the thin "FILE BROWSER" line still there (it broke up when the GPU scaled it).
    #[test]
    fn logo_for_every_screen() {
        for (px, height) in [(260, 42), (320, 52), (640, 103), (1200, 194)] {
            let img = logo_pixels(px);
            assert_eq!(img.size, [px as usize, height]);
            assert!(img.pixels.iter().all(|c| c.r() <= c.a() && c.g() <= c.a() && c.b() <= c.a()));
            // Lower quarter: "FILE BROWSER", in every column of letters some ink.
            let row_ink = |y: usize| (0..px as usize).filter(|&x| img.pixels[y * px as usize + x].a() > 40).count();
            let lower = (height * 3 / 4..height).map(row_ink).max().unwrap();
            assert!(lower > px as usize / 10, "{px}: {lower}");
        }
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn umlauts_sort_next_to_their_letter() {
        let mut v = vec!["Zebra", "Übung", "Ordner", "Äpfel", "Datei 10", "Datei 2", "apfel", "Uhr", "Müll 2", "Mull 10"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["apfel", "Äpfel", "Datei 2", "Datei 10", "Müll 2", "Mull 10", "Ordner", "Übung", "Uhr", "Zebra"]);
    }

    #[test]
    fn batch_names() {
        let dir = std::env::temp_dir().join(format!("ch-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<PathBuf> = ["Scan 1.jpeg", "Scan 2.jpeg"].iter().map(|n| { let p = dir.join(n); std::fs::write(&p, "x").unwrap(); p }).collect();
        let mut b = BatchRename { paths, mode: BatchMode::Add, find: "Scan".into(), replace: "Foto".into(), add: ".scummvm".into(), add_before: false, style: NumberStyle::Counter, base: "Urlaub".into(), start: "7".into(), num_before: false, focus: false };
        assert_eq!(b.new_names(), vec!["Scan 1.scummvm.jpeg", "Scan 2.scummvm.jpeg"]);
        b.mode = BatchMode::Replace;
        assert_eq!(b.new_names(), vec!["Foto 1.jpeg", "Foto 2.jpeg"]);
        b.mode = BatchMode::Format;
        assert_eq!(b.new_names(), vec!["Urlaub 00007.jpeg", "Urlaub 00008.jpeg"]);
        b.base.clear();
        assert_eq!(b.new_names(), vec!["Scan 1 00007.jpeg", "Scan 2 00008.jpeg"]);
        // Stored decomposed, typed composed.
        b.paths = vec![dir.join("Mu\u{308}ll.txt")];
        b.mode = BatchMode::Replace;
        b.find = "\u{fc}".into();
        b.replace = "ue".into();
        assert_eq!(b.new_names(), vec!["Muell.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Full Disk Access: only then can these system-protected folders be listed
/// (without it macOS answers "Operation not permitted" – and never asks).
fn has_full_disk_access() -> bool {
    let mut probes = vec![PathBuf::from("/Library/Application Support/com.apple.TCC")];
    if let Some(home) = dirs::home_dir() {
        probes.push(home.join("Library/Safari"));
        probes.push(home.join("Library/Mail"));
    }
    let mut denied = false;
    for p in probes {
        match std::fs::read_dir(&p) {
            Ok(_) => return true,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => denied = true,
            Err(_) => {}
        }
    }
    !denied
}

/// Challenger.app (the running bundle, or the built / installed one).
fn own_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if let Some(app) = exe.ancestors().find(|p| p.extension().map(|e| e == "app").unwrap_or(false)) {
        return Some(app.to_path_buf());
    }
    let mut cands = vec![PathBuf::from("/Applications/Challenger.app")];
    if let Some(root) = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
        cands.insert(0, root.join("dist/Challenger.app"));
    }
    cands.into_iter().find(|p| p.is_dir())
}

#[cfg(test)]
mod fda_tests {
    #[test]
    fn fda_probe_runs() {
        println!("fda: {}", super::has_full_disk_access());
        println!("app: {:?}", super::own_app_bundle());
    }
}

/// Scrolls in the views that know the place only while drawing; `at_once`: without gliding there.
fn scroll_to_item(ui: &Ui, rect: Rect, align: Option<Align>, at_once: bool) {
    let how = if at_once { egui::style::ScrollAnimation::none() } else { ui.style().scroll_animation };
    ui.scroll_to_rect_animation(rect, align, how);
}

/// Scroll offset that shows row `k` (rows `h` high, from the top of the list): centred, or with
/// `keep` (arrow keys) moved only as far as needed – None when the row is already in view.
fn row_scroll_offset(ui: &Ui, k: usize, h: f32, keep: bool) -> Option<f32> {
    let view = ui.available_height();
    let top = k as f32 * h;
    if !keep {
        return Some((top - view / 2.0).max(0.0));
    }
    // The id egui gives a ScrollArea without its own id_salt.
    let id = ui.make_persistent_id(egui::Id::new("scroll_area"));
    let cur = egui::scroll_area::State::load(ui.ctx(), id).map(|s| s.offset.y).unwrap_or(0.0);
    if top < cur {
        Some(top)
    } else if top + h > cur + view {
        Some(top + h - view)
    } else {
        None
    }
}

/// Scroll areas scroll with the wheel / trackpad and the scroll bar, never by
/// dragging the content (a drag on an item moves the item, like in Finder).
const NO_DRAG_SCROLL: egui::containers::scroll_area::ScrollSource =
    egui::containers::scroll_area::ScrollSource { scroll_bar: true, drag: false, mouse_wheel: true };

/// Folders Finder shows as one file (apps, libraries …): not a drop target.
fn is_package(path: &Path) -> bool {
    const PACKAGES: [&str; 9] = ["app", "bundle", "framework", "plugin", "kext", "photoslibrary", "rtfd", "xcodeproj", "pkg"];
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| PACKAGES.contains(&e.as_str()))
}

/// Both paths are on the same volume (a move there is only a rename).
fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev(),
        _ => false,
    }
}

/// Moves `paths` to the trash.
fn trash_paths(paths: &[PathBuf]) -> Deleted {
    let mut d = Deleted::default();
    for p in paths {
        match fsops::move_to_trash(p) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => d.denied.push(p.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => d.no_trash.push(p.clone()),
            Err(e) => d.errors.push(delete_error(p, &e)),
            Ok(t) => d.moved.push((p.clone(), t)),
        }
    }
    d
}

/// Why `paths` cannot go to the trash (their volumes have none).
fn no_trash_text(paths: &[PathBuf]) -> String {
    let names: HashSet<String> = paths.iter().filter_map(|p| fsops::volume_of(p)).map(|(_, name)| name).collect();
    match names.iter().next() {
        Some(name) if names.len() == 1 => tf("Auf „{}“ gibt es keinen Papierkorb.", &[name]),
        _ => t("Auf diesen Laufwerken gibt es keinen Papierkorb.").to_string(),
    }
}

/// Enter pressed anew (not held down since an earlier question).
fn enter_pressed(ui: &Ui) -> bool {
    ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, .. })))
}

/// The error line for an item undo could not put back.
fn put_back_error(orig: &Path, e: &std::io::Error) -> String {
    let name = orig.file_name().unwrap_or_default().to_string_lossy();
    match e.kind() {
        std::io::ErrorKind::AlreadyExists => tf("„{}“ gibt es am alten Ort wieder; es bleibt im Papierkorb.", &[&name]),
        std::io::ErrorKind::NotFound => tf("„{}“ ist nicht mehr im Papierkorb.", &[&name]),
        _ => format!("{name}: {e}"),
    }
}

/// What Cmd+Z undoes.
enum UndoStep {
    /// (old, new) names.
    Rename(Vec<(PathBuf, PathBuf)>),
    /// (original place, item in the trash).
    Trash(Vec<(PathBuf, PathBuf)>),
    /// The copies (undone: moved to the trash).
    Copy(Vec<PathBuf>),
    /// (original place, where it is now).
    Move(Vec<(PathBuf, PathBuf)>),
}

/// The error line for an item that could not be deleted.
fn delete_error(p: &Path, e: &std::io::Error) -> String {
    format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy())
}

fn i_modifiers_any(ui: &Ui) -> bool {
    ui.input(|i| i.modifiers.shift || i.modifiers.command || i.modifiers.alt || i.modifiers.ctrl)
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    /// macOS switching between light and dark (e.g. "Auto") must not change Challenger's look:
    /// egui keeps a style for each and takes the one the system reports.
    #[test]
    fn system_theme_does_not_win() {
        for system in [egui::Theme::Light, egui::Theme::Dark] {
            let ctx = egui::Context::default();
            setup_style(&ctx);
            let _ = ctx.run(egui::RawInput { system_theme: Some(system), ..Default::default() }, |_| {});
            assert_eq!(ctx.style().visuals.dark_mode, dark(), "{system:?}");
            assert_eq!(ctx.style().spacing.interact_size.y, 24.0, "{system:?}");
        }
    }
}
