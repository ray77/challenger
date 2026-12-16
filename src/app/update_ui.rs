//! The update window: "Nach Updates suchen …" (app menu, Challenger menu,
//! About window) and the quiet check at launch, which only shows the window
//! when a newer version is there. The work runs in `crate::update`.

use super::*;
use crate::update::{self, State as UpdState, Updater};

pub(super) struct UpdateUi {
    updater: Updater,
    /// The window is shown (a quiet check opens it only for a new version).
    pub(super) visible: bool,
    /// Started at launch, not by the user: errors and "up to date" stay quiet.
    quiet: bool,
    relaunching: bool,
}

impl ChallengerApp {
    /// Asks the server for a newer version; `quiet` = the check at launch.
    pub(super) fn check_for_update(&mut self, quiet: bool) {
        if let Some(u) = &mut self.update {
            if u.updater.busy() || matches!(u.updater.state(), UpdState::Available(_)) {
                u.visible |= !quiet;
                u.quiet &= quiet;
                return;
            }
        }
        self.update = Some(UpdateUi { updater: Updater::check(), visible: !quiet, quiet, relaunching: false });
    }

    /// Launch check (once, shortly after start) and the app menu item.
    pub(super) fn poll_update(&mut self, ctx: &egui::Context) {
        if self.is_front() && crate::mac::take_update_request() {
            self.check_for_update(false);
        }
        // Quiet check at launch: only in the installed app (or with a test feed),
        // never in screenshot runs.
        if self.win == 0
            && self.frame_count == 30
            && self.screenshot.is_none()
            && (update::installed_app().is_some() || std::env::var_os("CHALLENGER_UPDATE_URL").is_some())
        {
            self.check_for_update(true);
        }
        // Test aid: CHALLENGER_SHOT_UPDATE=1 checks (visibly) at frame 5,
        // =install also starts the update once one is found.
        if let Ok(v) = std::env::var("CHALLENGER_SHOT_UPDATE") {
            if self.frame == 5 {
                self.check_for_update(false);
            }
            if v == "install" {
                if let Some(UpdState::Available(i)) = self.update.as_ref().map(|u| u.updater.state()) {
                    self.update.as_ref().unwrap().updater.install(i);
                }
            }
        }
        let Some(u) = &mut self.update else { return };
        let st = u.updater.state();
        if u.quiet && matches!(st, UpdState::Available(_)) {
            u.visible = true;
            u.quiet = false;
        }
        if matches!(st, UpdState::Checking | UpdState::Downloading { .. } | UpdState::Installing(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if let UpdState::Done(app) = &st {
            if !u.relaunching {
                u.relaunching = true;
                eprintln!("UPDATE installed {app}");
                if self.screenshot.is_none() {
                    update::relaunch(app);
                }
            }
        }
    }

    pub(super) fn update_window(&mut self, ctx: &egui::Context) {
        let Some(u) = &mut self.update else { return };
        if !u.visible {
            return;
        }
        let st = u.updater.state();
        let mut open = true;
        let mut close = false;
        let mut install: Option<update::Info> = None;
        let mut cancel = false;
        let shown = window(ctx, t("Challenger aktualisieren"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            // In front of every other window, also the settings.
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .min_width(380.0)
            .max_width(460.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                match &st {
                    UpdState::Checking => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0));
                            ui.label(t("Suche nach Updates …"));
                        });
                    }
                    UpdState::UpToDate => {
                        ui.label(tf("Challenger {} ist die neueste Version.", &[&update::current_version()]));
                        ui.add_space(8.0);
                        if ui.add(egui::Button::new("OK").min_size(vec2(90.0, 26.0))).clicked() {
                            close = true;
                        }
                    }
                    UpdState::Available(info) => {
                        ui.label(egui::RichText::new(tf("Challenger {} ist verfügbar.", &[&info.version])).strong().size(14.0));
                        ui.label(egui::RichText::new(tf("Installiert ist Version {}.", &[&update::current_version()])).color(c_muted()));
                        if !info.notes.is_empty() {
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                                ui.label(&info.notes);
                            });
                        }
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(t("Challenger lädt das Update, ersetzt die App und startet neu. Offene Server-Verbindungen werden dabei getrennt."))
                                .color(c_muted()),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(t("Jetzt aktualisieren")).min_size(vec2(130.0, 26.0))).clicked() {
                                install = Some(info.clone());
                            }
                            if ui.add(egui::Button::new(t("Später")).min_size(vec2(90.0, 26.0))).clicked() {
                                close = true;
                            }
                        });
                    }
                    UpdState::Downloading { done, total } => {
                        ui.label(t("Update wird geladen …"));
                        let f = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(f.min(1.0)).text(format!("{:.1} / {:.1} MB", *done as f64 / 1e6, *total as f64 / 1e6)));
                        ui.add_space(6.0);
                        if ui.button(t("Abbrechen")).clicked() {
                            cancel = true;
                        }
                    }
                    UpdState::Installing(what) => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0));
                            ui.label(what);
                        });
                    }
                    UpdState::Done(_) => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0));
                            ui.label(t("Update installiert – Challenger startet neu …"));
                        });
                    }
                    UpdState::Failed(e) => {
                        ui.label(egui::RichText::new(t("Das Update ist fehlgeschlagen.")).strong());
                        ui.label(e);
                        ui.add_space(8.0);
                        if ui.add(egui::Button::new("OK").min_size(vec2(90.0, 26.0))).clicked() {
                            close = true;
                        }
                    }
                }
                ui.add_space(2.0);
            });
        opens(ctx, &shown, None);
        if let Some(i) = install {
            u.updater.install(i);
        }
        if cancel || (!open && matches!(st, UpdState::Downloading { .. })) {
            u.updater.cancel();
        }
        // While installing the window stays (the app is being replaced).
        if (close || !open) && !matches!(st, UpdState::Installing(_) | UpdState::Done(_)) {
            u.visible = false;
        }
    }
}
