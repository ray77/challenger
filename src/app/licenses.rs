//! The licenses of everything built into Challenger (`assets/licenses/third-party.txt`, written
//! by `scripts/licenses.py`): the fstool part of the About window and the window with all of them.

use super::*;

const FILE: &str = include_str!("../../assets/licenses/third-party.txt");

pub(super) struct Component {
    name: &'static str,
    version: &'static str,
    license: &'static str,
    link: &'static str,
    texts: Vec<&'static str>,
}

fn parse(file: &'static str) -> Vec<Component> {
    let mut parts = file.split('\u{c}');
    let head = parts.next().unwrap_or_default();
    let texts: HashMap<&str, &str> = parts.filter_map(|p| p.split_once('\n')).map(|(n, text)| (n, text.trim_end())).collect();
    head.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (name, version, license, link, ids) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
            Some(Component { name, version, license, link, texts: ids.split(',').filter_map(|n| texts.get(n).copied()).collect() })
        })
        .collect()
}

fn components() -> &'static [Component] {
    static ALL: std::sync::OnceLock<Vec<Component>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| parse(FILE))
}

pub(super) fn version_of(name: &str) -> &'static str {
    components().iter().find(|c| c.name == name).map(|c| c.version).unwrap_or_default()
}

fn open_link(ui: &mut Ui, url: &str) {
    if ui.link(url.trim_start_matches("https://")).clicked() {
        let _ = open::that_detached(url);
    }
}

impl ChallengerApp {
    /// Part of the About window: what reads disk images, with maker and link, and the way to all licenses.
    pub(super) fn about_libraries(&mut self, ui: &mut Ui) {
        for (library, shown, what) in [("fstool", "fstool", "Disk-Images mit {}"), ("sector64", "Sector64", "Commodore-Images mit {}")] {
            let Some((n, c)) = components().iter().enumerate().find(|(_, c)| c.name == library) else { continue };
            ui.push_id(library, |ui| {
                ui.label(tf(what, &[&format!("{shown} {}", c.version)]));
                let owner = c.texts.iter().flat_map(|t| t.lines()).find(|l| l.starts_with("Copyright")).unwrap_or_default();
                ui.label(egui::RichText::new(owner).color(c_muted()));
                open_link(ui, c.link);
                if ui.link(t("MIT-Lizenz anzeigen")).clicked() {
                    self.licenses = Some(n);
                }
            });
            ui.add_space(8.0);
        }
        if ui.link(t("Lizenzen aller eingebauten Bibliotheken")).clicked() {
            self.licenses = Some(0);
        }
    }

    /// All built-in libraries on the left, the license of the chosen one on the right.
    pub(super) fn licenses_window(&mut self, ctx: &egui::Context) {
        let Some(mut sel) = self.licenses else { return };
        let all = components();
        let screen = ctx.content_rect();
        let size = vec2((screen.width() - 40.0).min(800.0), (screen.height() - 90.0).min(520.0));
        let mut open = true;
        let shown = window(ctx, t("Lizenzen"))
            .id(egui::Id::new("licenses"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.horizontal_top(|ui| {
                    let row = 24.0;
                    let list_w = 250.0;
                    ui.allocate_ui_with_layout(vec2(list_w, size.y), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut list = egui::ScrollArea::vertical().id_salt("license_list").auto_shrink(false);
                        // Opened for one library (fstool): show its row.
                        if !ui.data(|d| d.get_temp(egui::Id::new("license_scrolled")).unwrap_or(false)) {
                            ui.data_mut(|d| d.insert_temp(egui::Id::new("license_scrolled"), true));
                            list = list.vertical_scroll_offset((sel as f32 * row - size.y / 2.0).max(0.0));
                        }
                        list.show_rows(ui, row, all.len(), |ui, rows| {
                            for n in rows {
                                let c = &all[n];
                                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, row), Sense::click());
                                if n == sel {
                                    ui.painter().rect_filled(r, CornerRadius::ZERO, c_sel());
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(r, CornerRadius::ZERO, c_hover());
                                }
                                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                                let name = p.text(pos2(r.min.x + 6.0, r.center().y), Align2::LEFT_CENTER, c.name, FontId::proportional(13.0), c_text());
                                p.text(pos2(name.max.x + 6.0, r.center().y), Align2::LEFT_CENTER, c.version, FontId::proportional(11.5), c_muted());
                                if resp.clicked() {
                                    sel = n;
                                }
                            }
                        });
                    });
                    ui.separator();
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), size.y), Layout::top_down(Align::Min), |ui| {
                        let Some(c) = all.get(sel) else { return };
                        ui.label(egui::RichText::new(format!("{} {}", c.name, c.version)).strong().size(15.0));
                        ui.label(egui::RichText::new(c.license).color(c_muted()));
                        open_link(ui, c.link);
                        ui.separator();
                        egui::ScrollArea::vertical().id_salt(("license_text", sel)).auto_shrink(false).show(ui, |ui| {
                            ui.set_max_width(ui.available_width() - 14.0);
                            for (i, text) in c.texts.iter().enumerate() {
                                if i > 0 {
                                    ui.separator();
                                }
                                ui.add(egui::Label::new(egui::RichText::new(*text).size(11.5)).wrap());
                            }
                        });
                    });
                });
            });
        opens(ctx, &shown, None);
        self.licenses = Some(sel);
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.licenses = None;
            ctx.data_mut(|d| d.remove::<bool>(egui::Id::new("license_scrolled")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_component_has_a_text() {
        let all = components();
        for name in ["fstool", "sector64", "egui", "OpenSSL", "UnRAR", "libssh2", "Zstandard", "Ubuntu (font)", "Rust standard library"] {
            assert!(all.iter().any(|c| c.name == name), "{name}");
        }
        for c in all {
            assert!(c.link.starts_with("http"), "{}", c.name);
            assert!(!c.texts.is_empty() && c.texts.iter().all(|t| t.len() > 100), "{}", c.name);
        }
    }

    /// Fails after dependencies changed: run `python3 scripts/licenses.py`.
    #[test]
    fn versions_are_those_in_cargo_lock() {
        let lock = include_str!("../../Cargo.lock");
        for c in components().iter().filter(|c| !c.version.is_empty()) {
            assert!(lock.contains(&format!("name = \"{}\"\nversion = \"{}\"\n", c.name, c.version)), "{} {}", c.name, c.version);
        }
    }
}
