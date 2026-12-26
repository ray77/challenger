//! The settings window (app menu "Einstellungen …", ⌘-,) with its tabs. What
//! belongs to the view (dark mode, striped rows …) stays under Ansicht.
//! Everything applies at once; `save_settings_if_changed` writes it.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum SettingsTab {
    #[default]
    Compression,
    Integration,
    Terminal,
    Language,
    Fstool,
}

impl SettingsTab {
    const ALL: [SettingsTab; 5] = [SettingsTab::Compression, SettingsTab::Integration, SettingsTab::Terminal, SettingsTab::Language, SettingsTab::Fstool];

    fn label(self) -> &'static str {
        match self {
            SettingsTab::Compression => t("Kompression"),
            SettingsTab::Integration => t("Systemintegration"),
            SettingsTab::Terminal => t("Terminal"),
            SettingsTab::Language => t("Sprache"),
            SettingsTab::Fstool => "fstool",
        }
    }

    /// For the test aid `CHALLENGER_SHOT_SETTINGS`.
    pub(super) fn from_key(s: &str) -> Option<Self> {
        Some(match s {
            "compression" => SettingsTab::Compression,
            "integration" => SettingsTab::Integration,
            "terminal" => SettingsTab::Terminal,
            "language" => SettingsTab::Language,
            "fstool" => SettingsTab::Fstool,
            _ => return None,
        })
    }
}

const WIDTH: f32 = 580.0;

fn heading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).strong());
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(c_muted()).size(12.0)).wrap());
}

fn gap(ui: &mut Ui) {
    ui.add_space(10.0);
    ui.separator();
}

/// "✔ erteilt" / "✖ fehlt" with the button to set it up; true = clicked.
fn permission(ui: &mut Ui, granted: bool, yes: &str, no: &str) -> bool {
    ui.horizontal(|ui| {
        let (sym, col, txt) = if granted { ("✔", Color32::from_rgb(40, 170, 80), yes) } else { ("✖", Color32::from_rgb(220, 60, 50), no) };
        ui.label(egui::RichText::new(sym).color(col).size(16.0));
        ui.label(txt);
        !granted && ui.button(t("Einrichten …")).clicked()
    })
    .inner
}

/// The row of tabs, the active one underlined.
fn tab_row(ui: &mut Ui, active: &mut SettingsTab) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    ui.painter().hline(row.x_range(), row.max.y - 0.5, Stroke::new(1.0, c_border()));
    let mut x = row.min.x;
    for tab in SettingsTab::ALL {
        let on = *active == tab;
        let g = ui.painter().layout_no_wrap(tab.label().to_string(), FontId::proportional(13.5), if on { c_text() } else { c_muted() });
        let r = Rect::from_min_size(pos2(x, row.min.y), vec2(g.size().x + 28.0, row.height()));
        let resp = ui.interact(r, ui.id().with(("settings_tab", tab.label())), Sense::click());
        if resp.hovered() && !on {
            ui.painter().rect_filled(r, CornerRadius::ZERO, c_hover());
        }
        ui.painter().galley(r.center() - g.size() / 2.0, g, c_text());
        if on {
            ui.painter().rect_filled(Rect::from_min_max(pos2(r.min.x, r.max.y - 3.0), r.max), CornerRadius::ZERO, ACCENT);
        }
        if resp.clicked() {
            *active = tab;
        }
        x += r.width();
    }
}

impl ChallengerApp {
    /// Opens the settings window (`None` = at the tab shown last).
    pub(super) fn open_settings(&mut self, tab: Option<SettingsTab>) {
        self.show_settings = true;
        if let Some(tab) = tab {
            self.settings_tab = tab;
        }
        self.viewer_on = crate::mac::file_viewer_is_challenger();
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let screen = ctx.content_rect();
        let behind = shade(ctx, "settings_shade", egui::Order::Middle);
        // The same size for every tab; small windows scroll.
        let height = (screen.height() - 130.0).clamp(160.0, 480.0);
        // A window opened from here (or the update window) stays in front: a click on this one
        // must not raise it, and the keys belong to the other.
        let on_top = !self.fda_dialog
            && !self.show_about
            && self.licenses.is_none()
            && self.error.is_none()
            && self.confirm.is_none()
            && self.extract_pw.is_none()
            && !self.update.as_ref().is_some_and(|u| u.visible);
        let mut open = true;
        let shown = window(ctx, t("Einstellungen"))
            .id(egui::Id::new("settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .interactable(on_top)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                tab_row(ui, &mut self.settings_tab);
                ui.add_space(8.0);
                let tab = self.settings_tab;
                egui::ScrollArea::vertical().id_salt(("settings", tab.label())).auto_shrink(false).max_height(height).min_scrolled_height(height).show(ui, |ui| {
                    ui.set_max_width(WIDTH - 14.0);
                    match tab {
                        SettingsTab::Compression => self.settings_compression(ui),
                        SettingsTab::Integration => self.settings_integration(ui),
                        SettingsTab::Terminal => settings_terminal(ui, &mut self.terminal.skin),
                        SettingsTab::Language => settings_language(ui),
                        SettingsTab::Fstool => self.settings_fstool(ui),
                    }
                });
            });
        opens(ctx, &shown, Some(behind));
        if !open || (on_top && ctx.input(|i| i.key_pressed(Key::Escape) || (i.modifiers.command && i.key_pressed(Key::W)))) {
            self.show_settings = false;
        }
    }

    fn settings_compression(&mut self, ui: &mut Ui) {
        use crate::compress::Format;
        heading(ui, t("Format"));
        ui.radio_value(&mut self.zip_format, Format::Zip, t("ZIP – lässt sich überall ohne Zusatzprogramm öffnen"));
        ui.radio_value(&mut self.zip_format, Format::SevenZ, t("7-Zip – kleiner, unter Windows wird 7-Zip benötigt"));
        gap(ui);
        heading(ui, t("Inhalt"));
        ui.checkbox(&mut self.zip_win, t("Windows-kompatibel (ohne macOS-Systemdateien)"));
        hint(ui, t("Lässt macOS-Systemdateien weg (.DS_Store, ._-Dateien, .Spotlight-V100, .fseventsd, .Trashes, __MACOSX …), überspringt Verknüpfungen und ersetzt Zeichen, die Windows nicht erlaubt."));
        gap(ui);
        heading(ui, t("Ablauf"));
        ui.checkbox(&mut self.zip_ask, t("Vor dem Komprimieren nachfragen"));
        hint(ui, t("Ohne Nachfrage packt Challenger gleich mit diesen Einstellungen."));
    }

    /// Challenger as file viewer ("Show in Finder"), desktop, login, permissions, and a way
    /// back to Finder.
    fn settings_integration(&mut self, ui: &mut Ui) {
        let ax = crate::desktop::is_trusted();
        let mut ax_setup = false;
        heading(ui, t("„Im Finder anzeigen“"));
        let mut viewer = self.viewer_on;
        let mut restore = false;
        ui.checkbox(&mut viewer, t("Challenger anstelle des Finders verwenden"));
        hint(ui, t("Programme, die eine Datei „im Finder anzeigen“ (z. B. Downloads im Browser, „Im Finder zeigen“), öffnen dann Challenger mit der markierten Datei. Gilt für Programme, die danach gestartet werden. Einige Apple-Programme nutzen weiterhin den Finder."));
        ui.add_space(4.0);
        if ui.add_enabled(self.viewer_on, egui::Button::new(t("Finder wiederherstellen"))).clicked() {
            restore = true;
        }
        gap(ui);

        heading(ui, t("Schreibtisch"));
        let mut desktop = self.desktop_folders;
        ui.checkbox(&mut desktop, t("Doppelklick auf einen Ordner auf dem Schreibtisch öffnet Challenger"));
        hint(ui, t("Solange Challenger läuft, fängt es den Doppelklick ab und zeigt den Ordner statt des Finders. Mit gedrückter Wahltaste öffnet weiterhin der Finder. Dafür braucht Challenger die Berechtigung „Bedienungshilfen“."));
        if desktop && permission(ui, ax, t("Bedienungshilfen erteilt"), t("Bedienungshilfen fehlt")) {
            ax_setup = true;
        }
        gap(ui);

        heading(ui, t("Anmeldung"));
        let login_on = crate::mac::login_item_enabled();
        let possible = login_on || crate::update::installed_app().is_some();
        let mut login = login_on;
        ui.add_enabled(possible, egui::Checkbox::new(&mut login, t("Challenger beim Anmelden ohne Fenster starten")));
        hint(
            ui,
            if possible {
                t("Challenger läuft dann im Hintergrund wie nach dem Schließen des Fensters; ein Klick auf das Symbol im Dock öffnet es. macOS führt es in den Systemeinstellungen unter „Anmeldeobjekte“ als Hintergrundobjekt.")
            } else {
                t("Nur die installierte App (Challenger.app) kann beim Anmelden starten.")
            },
        );
        gap(ui);

        heading(ui, t("Berechtigungen"));
        if permission(ui, has_full_disk_access(), t("Festplattenvollzugriff erteilt"), t("Festplattenvollzugriff fehlt")) {
            self.fda_dialog = true;
        }
        gap(ui);

        heading(ui, t("Ordner aus Dock und Finder-Fenstern"));
        hint(ui, t("macOS erlaubt nicht, den Finder für Ordner zu ersetzen. So geht es trotzdem: Rechtsklick auf einen Ordner, dann „Öffnen mit“ und Challenger wählen, oder den Ordner auf das Challenger-Symbol im Dock ziehen."));

        if viewer != self.viewer_on {
            if !crate::mac::set_file_viewer(viewer) {
                self.error = Some(t("Die Einstellung konnte nicht geändert werden.").to_string());
            }
            self.viewer_on = crate::mac::file_viewer_is_challenger();
        }
        if restore {
            crate::mac::restore_finder();
            let _ = std::process::Command::new("/usr/bin/defaults").args(["delete", crate::mac::BUNDLE_ID, "PreviousFileViewer"]).status();
            self.viewer_on = crate::mac::file_viewer_is_challenger();
        }
        if login != login_on {
            if let Err(e) = crate::mac::set_login_item(login) {
                self.error = Some(tf("Die Einstellung konnte nicht geändert werden: {}", &[&e]));
            }
        }
        if desktop != self.desktop_folders {
            self.desktop_folders = desktop;
            // Turning it on without the permission: ask right away.
            if desktop && !ax {
                ax_setup = true;
            }
        }
        if ax_setup {
            // Registers Challenger in the list and shows the system prompt;
            // the pane opens too, in case macOS showed that prompt before.
            crate::desktop::request_permission();
            let _ = std::process::Command::new("/usr/bin/open")
                .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
                .spawn();
        }
        if self.desktop_folders && !ax {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    /// What the built-in fstool reads and writes, and the backups. Its link and license are in
    /// the About window.
    fn settings_fstool(&mut self, ui: &mut Ui) {
        use crate::remote::image;
        heading(ui, t("Disk-Images und Laufwerke"));
        ui.add(egui::Label::new(t("Mit fstool öffnet Challenger Disk-Images und Laufwerke, die macOS nicht selbst einbindet. Es ist eingebaut, installiert werden muss nichts.")).wrap());
        ui.add_space(8.0);
        prop_row(ui, t("Version:"), |ui| {
            ui.label(licenses::version_of("fstool"));
        });
        prop_row(ui, t("Lesen:"), |ui| {
            ui.add(egui::Label::new(t("ext2/3/4, btrfs, XFS, F2FS, NTFS, exFAT, FAT, HFS, HFS+, APFS, AFFS (Amiga), ISO 9660, UDF, SquashFS, EROFS, cramfs")).wrap());
        });
        prop_row(ui, t("Schreiben:"), |ui| {
            ui.add(egui::Label::new(t("AFFS (Amiga), FAT, NTFS, ext2/3/4; nur in Image-Dateien, nie auf Laufwerke")).wrap());
        });
        prop_row(ui, t("Commodore:"), |ui| {
            ui.add(egui::Label::new(tf("D64, G64, X64, D71, D81, D80, D82, D2M und T64, nur lesen (Sector64 {})", &[&licenses::version_of("sector64")])).wrap());
        });
        hint(ui, t("Images sind zuerst schreibgeschützt. „Schreiben erlauben …“ im Kontextmenü des Laufwerks ändert das."));
        gap(ui);

        heading(ui, t("Sicherungskopien"));
        hint(ui, &tf("Vor dem Schreiben sichert Challenger das Image auf Wunsch. Es bleiben die letzten {} Kopien je Image.", &[&image::BACKUPS]));
        ui.add_space(4.0);
        let base = image::backups_base();
        if ui.add_enabled(base.is_dir(), egui::Button::new(t("Sicherungskopien anzeigen"))).clicked() {
            self.show_settings = false;
            self.pending.push(Action::Navigate(Loc::Dir(base)));
        }
        gap(ui);

        if ui.link(t("Link und Lizenz: Über Challenger")).clicked() {
            self.show_about = true;
        }
    }
}

/// The designs of the terminal, each as a small picture of it.
fn settings_terminal(ui: &mut Ui, chosen: &mut term_look::Skin) {
    use term_look::Skin;
    heading(ui, t("Design"));
    ui.add_space(4.0);
    let gap = 6.0;
    let wide = (ui.available_width() - gap * (Skin::ALL.len() - 1) as f32) / Skin::ALL.len() as f32;
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::hover());
    for (i, skin) in Skin::ALL.into_iter().enumerate() {
        let card = Rect::from_min_size(all.min + vec2(i as f32 * (wide + gap), 0.0), vec2(wide, all.height()));
        let resp = ui.interact(card, ui.id().with(("terminal design", i)), Sense::click());
        if resp.clicked() {
            *chosen = skin;
        }
        let on = *chosen == skin;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, t(skin.name())));
        let colors = skin.colors(true, &term_ui::ink());
        let around = card.with_max_y(card.max.y - 24.0);
        let screen = around.shrink(4.0);
        let p = ui.painter().with_clip_rect(card.expand(1.0));
        p.rect_filled(screen, CornerRadius::same(3), colors.back);
        p.rect_stroke(screen, CornerRadius::same(3), Stroke::new(1.0_f32, if resp.hovered() { c_text() } else { c_border() }), StrokeKind::Inside);
        if on {
            // With a gap, since "Amiga" is as blue as this.
            p.rect_stroke(around, CornerRadius::same(5), Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
        }
        let font = FontId::monospace(11.0);
        let at = |row: f32| screen.min + vec2(10.0, 9.0 + row * 17.0);
        let after = |row: f32| p.text(at(row), Align2::LEFT_TOP, "> ", font.clone(), colors.prompt).max.x;
        let x = after(0.0);
        p.text(pos2(x, at(0.0).y), Align2::LEFT_TOP, "ls", font.clone(), colors.text);
        p.text(at(1.0), Align2::LEFT_TOP, "README.md", font.clone(), colors.text);
        let x = after(2.0);
        p.rect_filled(Rect::from_min_size(pos2(x, at(2.0).y), vec2(7.0, 14.0)), CornerRadius::ZERO, colors.cursor);
        p.text(pos2(card.center().x, card.max.y - 10.0), Align2::CENTER_CENTER, t(skin.name()), FontId::proportional(13.0), if on { c_text() } else { c_muted() });
    }
    ui.add_space(8.0);
    hint(ui, t("Gilt für das Terminal rechts im Fenster, in allen Fenstern. „Challenger“ ist hell oder dunkel wie das übrige Fenster."));
}

/// Language: automatic (German only if the system is German), Deutsch, English.
fn settings_language(ui: &mut Ui) {
    use crate::i18n::{set, setting, LangSetting};
    heading(ui, t("Sprache von Challenger"));
    let cur = setting();
    for (l, label) in [(LangSetting::Auto, t("Automatisch (Systemsprache)")), (LangSetting::German, "Deutsch"), (LangSetting::English, "English")] {
        if ui.radio(cur == l, label).clicked() {
            set(l);
            crate::mac::sync_menu_titles();
            ui.ctx().request_repaint();
        }
    }
}
