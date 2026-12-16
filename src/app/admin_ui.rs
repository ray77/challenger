//! Items Challenger may not delete (they belong to the system or another
//! user, like an app from the App Store): the question whether to delete them
//! with an administrator's password, the job that does it (`crate::admin`;
//! macOS asks for the password itself), and putting them back (undo).

use super::*;
use crate::admin::{self, AdminError, Removal};
use std::sync::mpsc;

/// What runs with an administrator's password.
enum Task {
    Delete(Removal),
    /// Undo: (original place, item in the trash).
    PutBack(Vec<(PathBuf, PathBuf)>),
}

/// The question, and while the job runs, its result channel.
pub(super) struct AdminAsk {
    paths: Vec<PathBuf>,
    task: Task,
    /// Drawn in an earlier frame: only then do Enter / Escape count (the Enter
    /// that confirmed the delete question must not confirm this one).
    shown: bool,
    /// Ok: the items moved to the trash (for undo).
    job: Option<mpsc::Receiver<Result<Vec<(PathBuf, PathBuf)>, AdminError>>>,
}

fn name(p: &Path) -> String {
    fsops::shown_name(p)
}

fn start(f: impl FnOnce() -> Result<Vec<(PathBuf, PathBuf)>, AdminError> + Send + 'static) -> mpsc::Receiver<Result<Vec<(PathBuf, PathBuf)>, AdminError>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("admin".into())
        .spawn(move || {
            let _ = tx.send(f());
            crate::mac::wake_ui();
        })
        .expect("thread");
    rx
}

impl ChallengerApp {
    /// The volume of every one of `paths` is known to have no trash: says so.
    pub(super) fn known_no_trash(&self, paths: &[PathBuf]) -> Option<String> {
        let known = |p: &PathBuf| fsops::volume_of(p).is_some_and(|(id, _)| self.no_trash.contains(&id));
        (!self.no_trash.is_empty() && paths.iter().all(known)).then(|| no_trash_text(paths))
    }

    /// After deleting: makes the moved items undoable, shows the other errors
    /// and asks about the items whose volume has no trash (delete for good?)
    /// and those that need an administrator.
    pub(super) fn deleted(&mut self, d: Deleted, how: Removal) {
        let Deleted { errors, denied, moved, no_trash } = d;
        if !moved.is_empty() {
            self.undo.push(UndoStep::Trash(moved));
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        if !no_trash.is_empty() {
            self.no_trash.extend(no_trash.iter().filter_map(|p| fsops::volume_of(p)).map(|(id, _)| id));
            let why = no_trash_text(&no_trash);
            self.confirm = Some(Confirm { paths: no_trash, permanent: true, no_trash: Some(why), shown: false });
        }
        if !denied.is_empty() {
            self.admin_ask = Some(AdminAsk { paths: denied, task: Task::Delete(how), shown: false, job: None });
        }
    }

    /// Undo of items moved to the trash with an administrator's password:
    /// macOS asks for it again right away (like Finder's "Put Back").
    pub(super) fn put_back_as_admin(&mut self, items: Vec<(PathBuf, PathBuf)>) {
        let prompt = match items.as_slice() {
            [(o, _)] => tf("Challenger möchte „{}“ aus dem Papierkorb zurücklegen.", &[&name(o)]),
            _ => tf("Challenger möchte {} Objekte aus dem Papierkorb zurücklegen.", &[&items.len()]),
        };
        let paths = items.iter().map(|(o, _)| o.clone()).collect();
        let job_items = items.clone();
        let job = start(move || admin::put_back(&job_items, &prompt).map(|()| vec![]));
        self.admin_ask = Some(AdminAsk { paths, task: Task::PutBack(items), shown: false, job: Some(job) });
    }

    /// The question (after any error message and delete question) and the running job.
    pub(super) fn admin_dialog(&mut self, ctx: &egui::Context) {
        if self.error.is_some() || self.confirm.is_some() {
            return;
        }
        let Some(ask) = self.admin_ask.as_mut() else { return };
        if let Some(r) = ask.job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let ask = self.admin_ask.take().expect("ask");
            self.tree_cache.clear();
            let a = self.active;
            self.reload(a);
            match (r, ask.task) {
                (Ok(moved), Task::Delete(_)) => {
                    if !moved.is_empty() {
                        self.undo.push(UndoStep::Trash(moved));
                    }
                }
                (Ok(_), Task::PutBack(_)) => self.select_put_back(&ask.paths),
                // Still in the trash: Cmd+Z can try again.
                (Err(AdminError::Canceled), Task::PutBack(items)) => self.undo.push(UndoStep::Trash(items)),
                (Err(AdminError::Canceled), Task::Delete(_)) => {}
                (Err(AdminError::NotPermitted(msg)), _) => {
                    self.error = Some(tf("macOS hat das Löschen verhindert ({}). Programme darf Challenger erst löschen, wenn du es unter Systemeinstellungen › Datenschutz & Sicherheit › App-Verwaltung erlaubst; der Finder kann es sonst löschen.", &[&msg]));
                }
                (Err(AdminError::Failed(msg)), _) => self.error = Some(msg),
            }
            return;
        }
        let keys = ask.shown;
        ask.shown = true;
        let running = ask.job.is_some();
        let what = if ask.paths.len() == 1 {
            tf("„{}“ gehört dem System oder einem anderen Benutzer.", &[&name(&ask.paths[0])])
        } else {
            tf("{} Objekte gehören dem System oder einem anderen Benutzer.", &[&ask.paths.len()])
        };
        let mut answer = None;
        modal(ctx, t("Administratorrechte erforderlich"), |ui| {
            ui.set_max_width(440.0);
            ui.add(egui::Label::new(egui::RichText::new(what).size(13.5)).wrap());
            ui.add_space(6.0);
            ui.add(egui::Label::new(match ask.task {
                Task::Delete(Removal::Trash) => t("Mit dem Passwort eines Administrators in den Papierkorb legen?"),
                Task::Delete(Removal::Permanently) => t("Mit dem Passwort eines Administrators endgültig löschen?"),
                Task::PutBack(_) => t("Zum Zurücklegen braucht es das Passwort eines Administrators."),
            }).wrap());
            if matches!(ask.task, Task::Delete(Removal::Permanently)) {
                ui.label(egui::RichText::new(t("Dieser Vorgang kann nicht rückgängig gemacht werden.")).color(Color32::from_rgb(230, 90, 70)));
            }
            ui.add_space(4.0);
            ui.add(egui::Label::new(egui::RichText::new(t("macOS fragt das Passwort selbst ab; Challenger sieht es nicht.")).color(c_muted()).size(12.0)).wrap());
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if running {
                    ui.label(t("Warte auf das Passwort …"));
                    ui.spinner();
                    return;
                }
                if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() || (keys && ui.input(|i| i.key_pressed(Key::Escape))) {
                    answer = Some(false);
                }
                let go = ui.add(egui::Button::new(egui::RichText::new(t("Mit Passwort löschen …")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(150.0, 28.0)));
                if go.clicked() || (keys && ui.input(|i| i.key_pressed(Key::Enter))) {
                    answer = Some(true);
                }
            });
        });
        let Task::Delete(how) = ask.task else { return };
        match answer {
            Some(false) => self.admin_ask = None,
            Some(true) => {
                let paths = ask.paths.clone();
                let prompt = match (how, paths.len()) {
                    (Removal::Trash, 1) => tf("Challenger möchte „{}“ in den Papierkorb legen.", &[&name(&paths[0])]),
                    (Removal::Trash, n) => tf("Challenger möchte {} Objekte in den Papierkorb legen.", &[&n]),
                    (Removal::Permanently, 1) => tf("Challenger möchte „{}“ endgültig löschen.", &[&name(&paths[0])]),
                    (Removal::Permanently, n) => tf("Challenger möchte {} Objekte endgültig löschen.", &[&n]),
                };
                ask.job = Some(start(move || admin::remove(&paths, how, &prompt)));
            }
            None => {}
        }
    }
}
