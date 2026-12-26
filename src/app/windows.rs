//! All of Challenger's windows in one program: one Dock icon, whose menu lists the windows and
//! whose badge counts them (`mac.rs`). Each window is a `ChallengerApp` of its own; eframe's first
//! window (number 0) is only hidden when closed, the others are egui viewports that come and go.

use super::*;
use eframe::egui::{ViewportBuilder, ViewportCommand, ViewportId};
use std::sync::{Arc, Mutex};

pub struct Windows {
    main: ChallengerApp,
    more: Vec<Window>,
    /// Number of the next window.
    next: u32,
    /// The progress window was opened (`progress_ui::panel`).
    panel: bool,
    /// Test aid: the next step of CHALLENGER_WINDOWS_DO.
    test_step: usize,
}

/// Window `win` among egui's viewports.
pub(super) fn viewport_of(win: u32) -> ViewportId {
    if win == 0 { ViewportId::ROOT } else { ViewportId::from_hash_of(("window", win)) }
}

struct Window {
    id: u32,
    viewport: ViewportId,
    app: Arc<Mutex<ChallengerApp>>,
    builder: ViewportBuilder,
}

impl Windows {
    pub fn new(main: ChallengerApp) -> Windows {
        Windows { main, more: vec![], next: 1, panel: false, test_step: 0 }
    }

    /// No window is being opened: each has its NSWindow (see `mac::enter_window`).
    fn all_known(&self) -> bool {
        self.more.iter().all(|w| crate::mac::window_known(w.id)) && (!self.panel || crate::mac::panel_known())
    }

    /// Opens the next window asked for (`mac::request_window`), one at a time: `mac::enter_window`
    /// tells them apart that way.
    fn open_next(&mut self, ctx: &egui::Context) {
        if !self.all_known() {
            ctx.request_repaint();
            return;
        }
        let Some(folder) = crate::mac::take_window_request() else { return };
        ctx.request_repaint();
        let open = crate::mac::open_windows();
        // The first window was closed: it is the new one, with a fresh tab.
        if !open.iter().any(|w| w.id == 0) {
            self.main.start_again(folder);
            crate::mac::bring_forward(0);
            return;
        }
        let id = self.next;
        self.next += 1;
        // As large as the window used last, a little below and to the right of it.
        let front = crate::mac::front_window();
        let from = self.more.iter().find(|w| w.id == front).map_or(ViewportId::ROOT, |w| w.viewport);
        let (inner, outer) = ctx.input(|i| i.raw.viewports.get(&from).map(|v| (v.inner_rect, v.outer_rect)).unwrap_or_default());
        let mut builder = ViewportBuilder::default()
            .with_title("Challenger")
            .with_inner_size(inner.map_or(vec2(1180.0, 740.0), |r| r.size()))
            .with_min_inner_size([640.0, 400.0]);
        if let Some(r) = outer {
            builder = builder.with_position(r.min + vec2(26.0, 26.0));
        }
        // Test aid: CHALLENGER_SHOT_WINDOW=n takes the screenshot of window n.
        let shot = self.main.shot_for_window.take_if(|(n, _)| *n == id).map(|(_, p)| p);
        let app = ChallengerApp::new(id, folder, shot);
        let viewport = viewport_of(id);
        self.more.push(Window { id, viewport, app: Arc::new(Mutex::new(app)), builder });
    }
}

impl Windows {
    /// Test aid: CHALLENGER_WINDOWS_DO="new;close:1;pick:0;copy:2:/from:/to;quit" does one step a
    /// second (Dock menu "Neues Fenster", close button of window 1, Dock menu item of window 0,
    /// copying in window 2) and prints the open windows before each.
    fn test_steps(&mut self, ctx: &egui::Context) {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let Ok(steps) = std::env::var("CHALLENGER_WINDOWS_DO") else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let due = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f32() as usize;
        if due <= self.test_step {
            return;
        }
        let open: Vec<String> = crate::mac::open_windows().iter().map(|w| format!("{} {}", w.id, w.title)).collect();
        eprintln!("WINDOWS open {open:?}, alive {}, front {}, badge {:?}", self.more.len() + 1, crate::mac::front_window(), crate::mac::badge());
        eprintln!("PROGRESS {}, closed {:?}", crate::mac::panel_state(), progress_ui::closed_progress());
        if let Some(step) = steps.split(';').nth(self.test_step) {
            eprintln!("STEP {step}");
            let f: Vec<&str> = step.split(':').collect();
            let id = f.get(1).and_then(|n| n.parse().ok()).unwrap_or(0);
            match f[0] {
                "new" => crate::mac::dock_action("newWindow", 0),
                "pick" => crate::mac::dock_action("pickWindow", id),
                "close" => crate::mac::press_close(id),
                "copy" if id == 0 => self.main.start_job(vec![f[2].into()], f[3].into(), JobKind::Copy),
                "copy" => {
                    if let Some(w) = self.more.iter().find(|w| w.id == id) {
                        w.app.lock().unwrap().start_job(vec![f[2].into()], f[3].into(), JobKind::Copy);
                        ctx.request_repaint_of(w.viewport);
                    }
                }
                // The item is packed next to itself.
                "pack" => {
                    let src = PathBuf::from(f[2]);
                    let (dir, name) = (src.parent().unwrap().to_path_buf(), fsops::shown_name(&src));
                    self.main.start_compress(dir, vec![src], name, crate::compress::Format::Zip, false);
                }
                // "term:1:ls" types into window 1's terminal (opens it first), "termend:1" answers
                // its question with "Schließen".
                "term" | "termend" => {
                    let mut act = |app: &mut ChallengerApp| {
                        if f[0] == "term" { eprintln!("TERMINAL {}", app.terminal_test(f.get(2).unwrap_or(&""))) } else { app.terminal_ends(ctx) }
                    };
                    match self.more.iter().find(|w| w.id == id) {
                        Some(w) => {
                            act(&mut w.app.lock().unwrap());
                            ctx.request_repaint_of(w.viewport);
                        }
                        None => act(&mut self.main),
                    }
                }
                "unpack" => self.main.start_extract(vec![f[2].into()]),
                "fold" => progress_ui::fold(ctx),
                // Clicks into the progress window.
                "click" | "hold" => crate::mac::click_panel(f[1].parse().unwrap(), f[2].parse().unwrap(), f[0] == "click"),
                "closepanel" => crate::mac::close_panel(),
                "reopen" => progress_ui::show(ctx, true),
                "quit" => crate::mac::quit(),
                _ => {}
            }
        }
        self.test_step += 1;
    }
}

impl eframe::App for Windows {
    /// A disk image being written to is finished first (see `image::finish_writes`);
    /// copying, packing and unpacking are stopped (and what is half done removed).
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let more: Vec<_> = self.more.iter().map(|w| w.app.lock().unwrap()).collect();
        let all: Vec<&ChallengerApp> = std::iter::once(&self.main).chain(more.iter().map(|a| &**a)).collect();
        all.iter().for_each(|a| a.cancel_jobs());
        let t0 = std::time::Instant::now();
        while all.iter().any(|a| a.jobs_running()) && t0.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        crate::remote::image::finish_writes(std::time::Duration::from_secs(20));
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if raw.viewport_id == ViewportId::ROOT {
            self.main.raw_input(raw);
        } else if let Some(w) = self.more.iter().find(|w| w.viewport == raw.viewport_id) {
            w.app.lock().unwrap().raw_input(raw);
        }
    }

    /// The first window draws itself and keeps the others open; those draw on their own.
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.main.frame(ctx);
        self.test_steps(ctx);
        let before = self.more.len();
        self.more.retain(|w| {
            let gone = w.app.lock().unwrap().gone;
            if gone {
                progress_ui::post(ctx, w.id, vec![], vec![], false);
                crate::mac::with_window(w.id, pointer::forget);
                crate::mac::forget_window(w.id);
            }
            !gone
        });
        if self.more.len() < before && crate::mac::open_windows().is_empty() && !crate::mac::is_only_instance() {
            crate::mac::quit();
        }
        // Opened with the first job, then only hidden and shown.
        if progress_ui::wanted() && !self.panel {
            if self.all_known() {
                self.panel = true;
            } else {
                ctx.request_repaint();
            }
        }
        if self.panel {
            ctx.show_viewport_deferred(progress_ui::viewport(), progress_ui::builder(), |ctx, _| progress_ui::panel(ctx));
        }
        self.open_next(ctx);
        for w in &self.more {
            let app = w.app.clone();
            ctx.show_viewport_deferred(w.viewport, w.builder.clone(), move |ctx, _| app.lock().unwrap().frame(ctx));
        }
    }
}

/// What the windows have in common; the rest of the settings (view, columns, panes, size) is
/// each window's own, and new windows start with what was saved last.
#[derive(Default)]
struct Common {
    /// Raised with every change; a window takes over the values when it is behind.
    rev: u64,
    settings: HashMap<String, String>,
    pinned: Vec<PathBuf>,
    servers: Vec<crate::remote::config::Server>,
}

static COMMON: std::sync::LazyLock<Mutex<Common>> = std::sync::LazyLock::new(Default::default);
const COMMON_KEYS: [&str; 12] =
    ["hidden", "extensions", "checkboxes", "striped", "zip_format", "zip_windows", "zip_ask", "fda_asked", "desktop_folders", "dark", "terminal_font", "terminal_design"];

/// Items cut on the Mac: the clipboard's change count and the items. Pasting them in any window
/// moves them, once.
pub(super) static CUT: Mutex<Option<(isize, Vec<PathBuf>)>> = Mutex::new(None);

impl ChallengerApp {
    pub(super) fn common_settings(&self) -> HashMap<String, String> {
        let mut m: HashMap<String, String> = self
            .settings_text()
            .lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(k, _)| COMMON_KEYS.contains(k))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        m.insert("lang".into(), crate::i18n::setting().key().to_string());
        m
    }

    /// Hands settings, quick access and servers to the other windows.
    pub(super) fn share_common(&mut self) {
        let mut c = COMMON.lock().unwrap();
        c.rev += 1;
        c.settings = self.common_settings();
        c.pinned = self.pinned.clone();
        c.servers = self.servers.clone();
        self.common_rev = c.rev;
        self.common_seen = c.settings.clone();
        drop(c);
        crate::mac::wake_ui();
    }

    /// … if one of the settings changed here.
    pub(super) fn share_common_if_changed(&mut self) {
        if self.common_settings() != self.common_seen {
            self.share_common();
        }
    }

    /// Takes over what another window changed (not while the server list is being edited).
    fn take_common(&mut self) {
        let c = COMMON.lock().unwrap();
        if c.rev == self.common_rev || self.server_mgr.is_some() {
            return;
        }
        self.common_rev = c.rev;
        self.pinned = c.pinned.clone();
        self.servers = c.servers.clone();
        let settings = c.settings.clone();
        drop(c);
        if settings != self.common_seen {
            self.apply_settings(&settings);
            self.common_seen = settings;
            self.saved_settings = self.settings_text();
        }
    }

    /// Whether this is the window for menu items and folders from outside.
    pub(super) fn is_front(&self) -> bool {
        crate::mac::front_window() == self.win
    }

    /// Start of every frame.
    pub(super) fn enter(&mut self, ctx: &egui::Context) {
        crate::mac::enter_window(self.win, ctx.viewport_id());
        if ctx.input(|i| i.viewport().focused) == Some(true) {
            crate::mac::window_focused(self.win);
        }
        self.take_common();
        self.terminal_keys(ctx);
    }

    /// An egui id that belongs to this window (egui keeps panel widths and scroll positions per
    /// id for the whole program).
    pub(super) fn own_id(&self, name: &str) -> egui::Id {
        egui::Id::new((name, self.win))
    }

    /// The closed first window opened again as a new one.
    fn start_again(&mut self, folder: Option<PathBuf>) {
        self.tabs = vec![Tab::new(folder.map_or(Loc::Home, Loc::Dir))];
        self.active = 0;
        self.rename = None;
        self.reload(0);
    }

    /// Still at work (copying, packing, transfers …).
    fn busy(&self) -> bool {
        self.copy_job.is_some()
            || !self.copy_queue.is_empty()
            || self.compress_job.is_some()
            || !self.compress_queue.is_empty()
            || self.extract_job.is_some()
            || !self.extract_queue.is_empty()
            || !self.transfers.is_empty()
            || !self.remote_ops.is_empty()
    }

    /// Stops copying, packing and unpacking here.
    fn cancel_jobs(&self) {
        if let Some(j) = &self.copy_job {
            j.cancel();
        }
        if let Some(j) = &self.compress_job {
            j.cancel();
        }
        if let Some(j) = &self.extract_job {
            j.cancel();
        }
    }

    fn jobs_running(&self) -> bool {
        self.copy_job.as_ref().is_some_and(|j| !j.finished())
            || self.compress_job.as_ref().is_some_and(|j| j.snapshot().finished.is_none())
            || self.extract_job.as_ref().is_some_and(|j| j.snapshot().finished.is_none())
    }

    /// Something the user has to see or answer.
    fn asks(&self) -> bool {
        self.error.is_some() || self.confirm.is_some() || self.extract_pw.is_some() || self.admin_ask.is_some()
    }

    /// The close button, ⌘-W on the last tab and "Schließen". The last window is only hidden:
    /// Challenger keeps running like Finder, e.g. for the desktop double-click. So is the first
    /// window while others are open; another one goes away once its work is done (and comes back
    /// if that ends with a question or an error).
    pub(super) fn close_step(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_none() && ctx.input(|i| i.viewport().close_requested()) {
            if self.win != 0 && self.hex_keeps_open() || self.terminal_keeps_open() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            } else if self.win != 0 {
                self.closing = true;
                // An error or question shown now is closed with the window.
                if !self.busy() {
                    self.gone = true;
                }
                crate::mac::hide_window(self.win);
            } else if crate::mac::open_windows().iter().any(|w| w.id != 0) || crate::mac::is_only_instance() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                crate::mac::hide_window(0);
            }
        }
        if self.gone {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if !self.closing || self.gone {
            return;
        }
        if crate::mac::open_windows().iter().any(|w| w.id == self.win) {
            // Chosen in the Dock menu meanwhile.
            self.closing = false;
        } else if self.asks() {
            self.closing = false;
            crate::mac::bring_forward(self.win);
        } else if !self.busy() {
            self.gone = true;
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// Test aid: CHALLENGER_WINDOWS="/path/a|/path/b" opens these folders in more windows.
    pub(super) fn windows_test_aid(&mut self) {
        if self.win != 0 || self.frame_count != 10 {
            return;
        }
        if let Ok(v) = std::env::var("CHALLENGER_WINDOWS") {
            for p in v.split('|') {
                crate::mac::request_window(Some(PathBuf::from(p)));
            }
        }
    }
}
