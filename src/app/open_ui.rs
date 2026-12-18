//! Opening the marked files together, "Öffnen mit" in the context menu and the default app in the
//! Eigenschaften window. The work is done by `crate::apps`.

use super::*;
use crate::apps::{self, Choices, Scope};
use std::sync::mpsc;

/// More files than this at once: asks first (some apps open a window for each).
const ASK_FROM: usize = 100;

/// Answers of macOS (they come on other threads).
enum Answer {
    /// Something did not open: the message.
    Failed(String),
    /// A default app was set for this file or all of its type (false: the person declined
    /// macOS's question).
    Default(PathBuf, Result<bool, String>),
}

/// Files to open, waiting for the answer to "so many?".
struct Ask {
    files: Vec<PathBuf>,
    app: Option<PathBuf>,
    shown: bool,
}

/// The line "Öffnen mit:" in the Eigenschaften window.
pub(super) struct AppRow {
    files: Vec<PathBuf>,
    choices: Choices,
    /// The list of apps is unfolded.
    open: bool,
    /// For all files of this type, else only for these.
    for_all: bool,
    /// Answers still to come from macOS.
    waiting: usize,
    /// The app just set and since when: macOS says "done" even if nothing changed, so it is
    /// looked up again (`CHECK_SECS`).
    check: Option<(PathBuf, std::time::Instant)>,
}

/// How long a new default app may take to be in force.
const CHECK_SECS: f32 = 3.0;

/// What was clicked in that line.
pub(super) enum Pick {
    App(PathBuf),
    Other,
}

pub(super) struct Opening {
    tx: mpsc::Sender<Answer>,
    rx: mpsc::Receiver<Answer>,
    ask: Option<Ask>,
    /// The selection a click on one of its items took away: a double-click means all of them.
    before_click: Option<(PathBuf, HashSet<PathBuf>)>,
    /// Apps shown in the open menu "Öffnen mit": for these files, last drawn then.
    menu: Option<(Vec<PathBuf>, std::time::Instant, Choices)>,
}

impl Default for Opening {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Opening { tx, rx, ask: None, before_click: None, menu: None }
    }
}

/// A file or an app: opens in a program (folders open in Challenger).
fn opens_in_app(e: &Entry) -> bool {
    let folder_alias = || e.link == fsops::Link::Alias && fsops::link_target(&e.path, e.link).is_some_and(|t| t.is_dir());
    e.is_app() || (!e.is_dir && !folder_alias())
}

/// The selection as it was, if a double-click hit one of its items.
fn selection_back(before: Option<(PathBuf, HashSet<PathBuf>)>, clicked: &Path) -> Option<HashSet<PathBuf>> {
    before.filter(|(p, _)| p == clicked).map(|(_, set)| set)
}

impl ChallengerApp {
    /// The files to open when `clicked` is opened: all marked ones if it is one of them.
    /// A folder opens alone. None: nothing was clicked (Enter, the ribbon).
    pub(super) fn marked_files(&self, clicked: Option<&Path>) -> Vec<PathBuf> {
        let tab = self.tab();
        let marked = || tab.entries.iter().filter(|e| tab.selected.contains(&e.path));
        if let Some(c) = clicked {
            let with_others = tab.selected.len() > 1 && marked().any(|e| e.path == c && opens_in_app(e));
            if !with_others {
                return vec![c.to_path_buf()];
            }
        }
        let files: Vec<PathBuf> = marked().filter(|e| opens_in_app(e)).map(|e| e.path.clone()).collect();
        if files.is_empty() {
            return marked().take(1).map(|e| e.path.clone()).collect();
        }
        files
    }

    /// A plain click on `path`, before it becomes the only selected item.
    pub(super) fn note_click(&mut self, path: &Path, double: bool) {
        let tab = &self.tabs[self.active];
        if tab.selected.len() > 1 && tab.selected.contains(path) {
            self.opening.before_click = Some((path.to_path_buf(), tab.selected.clone()));
        } else if !double {
            self.opening.before_click = None;
        }
    }

    /// Double-click: the item, or all marked ones if it was one of them (as in Finder).
    pub(super) fn double_click(&mut self, path: PathBuf) {
        if let Some(set) = selection_back(self.opening.before_click.take(), &path) {
            self.tabs[self.active].selected = set;
        }
        self.pending.push(Action::OpenAll(self.marked_files(Some(&path))));
    }

    /// Opens several items: archives are unpacked, the rest goes to its apps in one go per app.
    pub(super) fn open_all(&mut self, paths: Vec<PathBuf>) {
        if paths.len() < 2 {
            if let Some(p) = paths.into_iter().next() {
                self.open_entry(p);
            }
            return;
        }
        if paths.iter().any(|p| crate::remote::is_virtual(p)) {
            self.remote_open_all(&paths);
            return;
        }
        let (mut archives, mut files) = (vec![], vec![]);
        for p in paths {
            if apps::ext_of(&p) == "app" || crate::remote::image::opens_in_challenger(&p.file_name().unwrap_or_default().to_string_lossy()) {
                self.open_entry(p);
            } else if crate::extract::format_of(&p).is_some() {
                archives.push(p);
            } else {
                files.push(p);
            }
        }
        if !archives.is_empty() {
            self.start_extract(archives);
        }
        self.open_files(files, None);
    }

    /// Opens files with `app` or their default apps and notes them under "Zuletzt verwendet".
    pub(super) fn open_files(&mut self, files: Vec<PathBuf>, app: Option<PathBuf>) {
        if files.len() >= ASK_FROM {
            self.opening.ask = Some(Ask { files, app, shown: false });
            return;
        }
        self.open_files_now(files, app);
    }

    fn open_files_now(&mut self, files: Vec<PathBuf>, app: Option<PathBuf>) {
        for p in files.iter().rev() {
            self.recent.retain(|r| r != p);
            self.recent.insert(0, p.clone());
        }
        self.launch(files, app);
    }

    /// Hands the files over to macOS (`open_files` without noting them).
    pub(super) fn launch(&mut self, files: Vec<PathBuf>, app: Option<PathBuf>) {
        if files.is_empty() {
            return;
        }
        // Test aid: say what would open instead of starting programs.
        if std::env::var_os("CHALLENGER_OPEN_DRY").is_some() {
            println!("OPEN {files:?} with {app:?}");
            return;
        }
        let tx = self.opening.tx.clone();
        apps::open(files, app, move |text| {
            let _ = tx.send(Answer::Failed(text));
            crate::mac::wake_ui();
        });
    }

    /// "Andere App …": asks for the app.
    pub(super) fn open_with_other(&mut self, files: Vec<PathBuf>) {
        if let Some(app) = crate::mac::pick_app(t("App zum Öffnen auswählen")) {
            self.open_files(files, Some(app));
        }
    }

    /// The answers of macOS (every frame).
    pub(super) fn poll_opening(&mut self) {
        while let Ok(a) = self.opening.rx.try_recv() {
            match a {
                Answer::Failed(text) => self.error = Some(text),
                Answer::Default(file, r) => {
                    if let Err(text) = &r {
                        self.error = Some(tf("Die Standard-App konnte nicht geändert werden: {}", &[text]));
                    }
                    self.opening.menu = None;
                    if let Some(row) = &mut self.app_row {
                        row.waiting = row.waiting.saturating_sub(1);
                        if r == Ok(true) && row.for_all {
                            row.files.iter().filter(|f| apps::ext_of(f) == apps::ext_of(&file)).for_each(|f| apps::forget_own_app(f));
                        }
                        if r != Ok(true) {
                            row.check = None;
                        }
                        if row.waiting == 0 {
                            row.choices = apps::choices(&row.files);
                        }
                    }
                }
            }
        }
        self.check_new_app();
    }

    /// Is the app that was just set the default now? Else says so.
    fn check_new_app(&mut self) {
        let Some(row) = self.app_row.as_mut().filter(|r| r.waiting == 0) else { return };
        let Some((app, since)) = &row.check else { return };
        if row.choices.default.as_ref().is_some_and(|d| d.path == *app) {
            row.check = None;
            row.open = false;
        } else if since.elapsed().as_secs_f32() > CHECK_SECS {
            self.error = Some(tf("macOS hat „{}“ nicht als Standard-App übernommen.", &[&apps::app_name(app)]));
            row.check = None;
        } else {
            row.choices = apps::choices(&row.files);
            crate::mac::wake_ui();
        }
    }

    /// "So many files at once?"
    pub(super) fn open_many_dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = &mut self.opening.ask else { return };
        let keys = std::mem::replace(&mut ask.shown, true);
        let n = ask.files.len();
        let mut answer = None;
        modal(ctx, t("Viele Dateien öffnen"), |ui| {
            ui.set_max_width(420.0);
            ui.add(egui::Label::new(egui::RichText::new(tf("Möchten Sie wirklich {} Dateien auf einmal öffnen?", &[&n])).size(13.5)).wrap());
            ui.add_space(4.0);
            ui.add(egui::Label::new(egui::RichText::new(t("Manche Apps öffnen für jede Datei ein eigenes Fenster.")).color(c_muted())).wrap());
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(t("Nein")).min_size(vec2(80.0, 28.0))).clicked() || (keys && ui.input(|i| i.key_pressed(Key::Escape))) {
                    answer = Some(false);
                }
                let yes = ui.add(egui::Button::new(egui::RichText::new(t("Ja")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(80.0, 28.0)));
                if yes.clicked() || (keys && enter_pressed(ui)) {
                    answer = Some(true);
                }
            });
        });
        if let Some(yes) = answer {
            let ask = self.opening.ask.take().unwrap();
            if yes {
                self.open_files_now(ask.files, ask.app);
            }
        }
    }

    pub(super) fn asks_to_open(&self) -> bool {
        self.opening.ask.is_some()
    }

    /// Context menu: "Öffnen mit" with the apps for the marked files.
    pub(super) fn open_with_menu(&mut self, ui: &mut Ui, path: &Path) {
        let files = self.marked_files(Some(path));
        ui.menu_button(t("Öffnen mit"), |ui| {
            ui.set_min_width(230.0);
            let now = std::time::Instant::now();
            // Asked again when the menu was closed in between (an app may be new).
            let fresh = matches!(&self.opening.menu, Some((f, last, _)) if *f == files && now.duration_since(*last).as_secs() < 2);
            if !fresh {
                self.opening.menu = Some((files.clone(), now, apps::choices(&files)));
            }
            let Some((_, last, choices)) = &mut self.opening.menu else { return };
            *last = now;
            let mut with = None;
            let long = choices.apps.len() > 14;
            egui::ScrollArea::vertical().max_height(if long { 400.0 } else { f32::INFINITY }).show(ui, |ui| {
                for (i, a) in choices.apps.iter().enumerate() {
                    let default = choices.default.as_ref() == Some(a);
                    let name = if default { tf("{} (Standard)", &[&a.name]) } else { a.name.clone() };
                    if app_button(ui, a, &name, false).clicked() {
                        with = Some(a.path.clone());
                    }
                    if i == 0 && default && choices.apps.len() > 1 {
                        ui.separator();
                    }
                }
            });
            if !choices.apps.is_empty() {
                ui.separator();
            }
            if let Some(app) = with {
                self.pending.push(Action::OpenWithApp(files.clone(), Some(app)));
                ui.close();
            }
            if ui.button(t("Andere App …")).clicked() {
                self.pending.push(Action::OpenWithOther(files.clone()));
                ui.close();
            }
            if ui.button(t("Standard-App ändern …")).clicked() {
                self.pending.push(Action::ChangeApp);
                ui.close();
            }
        });
    }

    /// The line "Öffnen mit:" for these items (None: folders, apps, links, server items).
    pub(super) fn app_row_for(&self, paths: &[PathBuf]) -> Option<AppRow> {
        let entries = &self.tab().entries;
        let file = |p: &PathBuf| entries.iter().any(|e| e.path == *p && !e.is_dir && e.link != fsops::Link::Alias);
        let all_files = match paths {
            [one] => file(one),
            _ => {
                let files: HashSet<&PathBuf> = entries.iter().filter(|e| !e.is_dir && e.link != fsops::Link::Alias).map(|e| &e.path).collect();
                !paths.is_empty() && paths.iter().all(|p| files.contains(p))
            }
        };
        all_files.then(|| AppRow { files: paths.to_vec(), choices: apps::choices(paths), open: false, for_all: true, waiting: 0, check: None })
    }

    /// Sets the default app picked in the Eigenschaften window.
    pub(super) fn change_app(&mut self, pick: Pick) {
        let app = match pick {
            Pick::App(p) => p,
            Pick::Other => match crate::mac::pick_app(t("App zum Öffnen auswählen")) {
                Some(p) => p,
                None => return,
            },
        };
        let Some(row) = &mut self.app_row else { return };
        let (files, scope) = if row.for_all { (apps::one_per_kind(&row.files), Scope::Type) } else { (row.files.clone(), Scope::File) };
        row.waiting = files.len();
        row.check = Some((app.clone(), std::time::Instant::now()));
        for f in &files {
            let (tx, file) = (self.opening.tx.clone(), f.clone());
            apps::set_default(&app, f, scope, move |r| {
                let _ = tx.send(Answer::Default(file.clone(), r));
                crate::mac::wake_ui();
            });
        }
    }
}

impl AppRow {
    pub(super) fn unfold(&mut self) {
        self.open = true;
    }

    /// The app, "Ändern …" and, unfolded, the apps to choose from.
    pub(super) fn show(&mut self, ui: &mut Ui) -> Option<Pick> {
        let mut pick = None;
        ui.horizontal(|ui| {
            match &self.choices.default {
                Some(a) => {
                    let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    if let Some(tex) = app_texture(ui.ctx(), &a.path) {
                        ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    ui.label(&a.name);
                }
                None if self.choices.mixed => drop(ui.label(t("Verschiedene Apps"))),
                None => drop(ui.label(t("Keine App festgelegt"))),
            }
            if self.waiting > 0 {
                ui.add(egui::Spinner::new().size(14.0));
            }
            if ui.add_enabled(self.waiting == 0, egui::Button::new(t("Ändern …")).selected(self.open)).clicked() {
                self.open = !self.open;
            }
        });
        if !self.open {
            return None;
        }
        ui.add_enabled_ui(self.waiting == 0, |ui| {
            ui.add_space(4.0);
            ui.radio_value(&mut self.for_all, true, apps::kind_label(&self.files));
            let only = if self.files.len() == 1 { t("Nur für diese Datei").to_string() } else { tf("Nur für diese {} Dateien", &[&self.files.len()]) };
            ui.radio_value(&mut self.for_all, false, only);
            ui.add_space(4.0);
            egui::Frame::new().stroke(Stroke::new(1.0_f32, c_border())).inner_margin(Margin::same(3)).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("props_apps").max_height(190.0).min_scrolled_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                        for a in &self.choices.apps {
                            if app_button(ui, a, &a.name, self.choices.default.as_ref() == Some(a)).clicked() {
                                pick = Some(Pick::App(a.path.clone()));
                            }
                        }
                        if self.choices.apps.is_empty() {
                            ui.label(egui::RichText::new(t("macOS kennt keine App dafür.")).color(c_muted()));
                        }
                    });
                });
            });
            ui.add_space(4.0);
            if ui.button(t("Andere App …")).clicked() {
                pick = Some(Pick::Other);
            }
        });
        pick
    }
}

/// One app of a list: its icon and name.
fn app_button(ui: &mut Ui, a: &apps::App, text: &str, selected: bool) -> egui::Response {
    let size = vec2(18.0, 18.0);
    let button = match app_texture(ui.ctx(), &a.path) {
        Some(tex) => egui::Button::image_and_text((tex.id(), size), text),
        None => egui::Button::new(text),
    };
    ui.add(button.selected(selected).frame_when_inactive(selected).min_size(vec2(0.0, 24.0)).wrap_mode(egui::TextWrapMode::Truncate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_click_brings_the_selection_back() {
        let set: HashSet<PathBuf> = ["/a", "/b"].iter().map(PathBuf::from).collect();
        let before = || Some((PathBuf::from("/a"), set.clone()));
        assert_eq!(selection_back(before(), Path::new("/a")), Some(set.clone()));
        assert_eq!(selection_back(before(), Path::new("/b")), None);
        assert_eq!(selection_back(None, Path::new("/a")), None);
    }
}
