//! Experiment: branches of the navigation pane open and close (`src/app/unfold.rs`), in a made-up tree.
//!
//! `LAB_EFFECT=0..9`, `LAB_AT=0..1` (held there by hand), `LAB_LONG=1` (the long branch).

use crate::unfold::{self, Effect, Unfolding};
use crate::window::Window;
use crate::{desktops, icons, look, pressed, step, var, Bench, Experiment, Timing};
use eframe::egui::{self, pos2, vec2, Context, Id, Key, Painter, Rect, Sense, Ui};
use std::collections::HashSet;

type Icon = fn(&Painter, Rect);

struct Node {
    name: &'static str,
    icon: Icon,
    inside: &'static [Node],
}

const fn leaf(name: &'static str, icon: Icon) -> Node {
    Node { name, icon, inside: &[] }
}

const fn folder(name: &'static str, inside: &'static [Node]) -> Node {
    Node { name, icon: icons::folder, inside }
}

const fn empty(name: &'static str) -> Node {
    leaf(name, icons::folder)
}

const SHORT: &str = "home";
const LONG: &str = "home/Archiv";

static TREE: [Node; 4] = [
    Node {
        name: "Schnellzugriff",
        icon: |p, r| icons::star_filled(p, r, icons::ACCENT),
        inside: &[
            leaf("Desktop", desktops::chosen),
            leaf("Downloads", |p, r| desktops::badged(p, r, "Downloads")),
            leaf("Dokumente", |p, r| desktops::badged(p, r, "Dokumente")),
            leaf("Bilder", |p, r| desktops::badged(p, r, "Bilder")),
        ],
    },
    Node { name: "Dieser Rechner", icon: icons::pc, inside: &[Node { name: "Macintosh HD (/)", icon: icons::drive, inside: &[empty("Benutzer"), empty("Library"), empty("Programme"), empty("System")] }] },
    Node {
        name: "Server, Images und USB",
        icon: icons::server,
        inside: &[
            leaf("Webserver", icons::server),
            Node { name: "NAS", icon: icons::server, inside: &[empty("Filme"), empty("Musik"), empty("Sicherung")] },
            Node { name: "USB-Stick", icon: icons::usb, inside: &[empty("Fotos"), empty("Reise")] },
            leaf("Programm.dmg", icons::disk_image),
            leaf("Workbench.adf", icons::disk_image),
        ],
    },
    folder(
        SHORT,
        &[
            empty("Applications"),
            folder(
                "Archiv",
                &[
                    empty("Amsel"), empty("Biene"), empty("Dachs"), empty("Eule"), empty("Falke"), empty("Gans"), empty("Hase"), empty("Igel"), empty("Jaguar"), empty("Kranich"), empty("Luchs"),
                    empty("Marder"), empty("Nachtigall"), empty("Otter"), empty("Pirol"), empty("Qualle"), empty("Reh"), empty("Specht"), empty("Taube"), empty("Uhu"), empty("Viper"), empty("Wiesel"),
                    empty("Zander"), empty("Zebra"), empty("Ziesel"), empty("Zobel"), empty("Dorade"), empty("Elster"), empty("Forelle"), empty("Gepard"), empty("Hering"), empty("Iltis"), empty("Krebs"),
                    empty("Lachs"), empty("Meise"), empty("Natter"), empty("Puma"), empty("Robbe"), empty("Star"), empty("Tapir"),
                ],
            ),
            folder("Bilder", &[folder("Sommer 2026", &[empty("Auswahl"), empty("Strand"), empty("Wald")]), empty("Winter 2025"), empty("Wolken")]),
            empty("Dokumente"),
            empty("Downloads"),
            folder("Musik", &[empty("Alben"), empty("Aufnahmen")]),
            empty("Rezepte"),
        ],
    ),
];

/// What is open in the tree and how it moves.
pub struct Tree {
    open: HashSet<String>,
    /// Opened or closed since the last frame.
    turned: HashSet<String>,
    last: String,
    pub unfolding: Unfolding,
}

impl Tree {
    const ROW: f32 = 28.0;

    pub fn new() -> Tree {
        let open = ["Schnellzugriff", "Server, Images und USB", "home/Bilder"].map(String::from).into();
        Tree { open, turned: HashSet::new(), last: SHORT.into(), unfolding: Unfolding::new(Effect::Cascade, 0.28) }
    }

    pub fn turn(&mut self, path: &str) {
        if !self.open.remove(path) {
            self.open.insert(path.into());
        }
        self.last = path.into();
        self.turned.insert(path.into());
    }

    /// The navigation pane.
    pub fn show(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for node in &TREE {
                self.node(ui, node, node.name, 0);
                ui.add_space(10.0);
            }
            look::row(ui, 20.0, Self::ROW, false, "Papierkorb", |p, r| icons::trash(p, r, look::muted()));
        });
        // Turned by the lab while the branch is not drawn.
        self.turned.clear();
    }

    fn node(&mut self, ui: &mut Ui, node: &'static Node, path: &str, depth: usize) {
        let left = depth as f32 * 14.0;
        let r = look::row(ui, left + 20.0, Self::ROW, false, node.name, node.icon);
        if node.inside.is_empty() {
            return;
        }
        // As in Challenger the arrow turns the branch, and the name does too.
        let id = Id::new(("tree", path));
        let at = pos2(r.min.x + left + 12.0, r.center().y);
        let on = ui.interact(r, id.with("row"), Sense::click());
        if on.clicked() {
            self.turn(path);
        }
        let x = self.unfolding.step(ui.ctx(), id, self.open.contains(path), self.turned.remove(path));
        let near = on.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| Rect::from_center_size(at, vec2(26.0, 28.0)).contains(p));
        unfold::arrow(ui.painter(), at, 8.0, x, if near { look::text() } else { look::muted() });
        let rows = unfold::Rows { height: Self::ROW, fill: look::bg(), arrow: at };
        unfold::show(ui, id, self.unfolding.effect, x, rows, |ui| {
            for kid in node.inside {
                self.node(ui, kid, &format!("{path}/{}", kid.name), depth + 1);
            }
        });
    }
}

pub struct Branches {
    timing: Timing,
    bench: Bench,
    /// Held from the start: turned in the first frame.
    start: bool,
}

impl Branches {
    pub fn new(window: &mut Window, chosen: bool) -> Branches {
        let tree = &mut window.tree;
        if let Some(e) = var::<usize>("LAB_EFFECT").filter(|_| chosen) {
            tree.unfolding.effect = Effect::ALL[e.min(9)];
        }
        if chosen && var::<u32>("LAB_LONG").is_some() {
            tree.open.insert(SHORT.into());
            tree.last = LONG.into();
        }
        let held = var("LAB_AT").filter(|_| chosen);
        Branches { timing: Timing::new(tree.unfolding.secs, held), bench: Bench::default(), start: held.is_some() }
    }
}

impl Experiment for Branches {
    fn name(&self) -> &'static str {
        "Ordner ausklappen"
    }

    fn controls(&mut self, ui: &mut Ui, w: &mut Window) {
        crate::effects(ui, &mut w.tree.unfolding.effect, Effect::ALL.map(|e| (e, e.name(), e.hint())), &mut self.timing);
        self.timing.controls(ui, &format!("Ausklappen {}", w.tree.unfolding.effect.name()));
        crate::keys(
            ui,
            "Leertaste klappt den zuletzt angeklickten Ordner auf und zu, L die lange Liste (Archiv), Pfeile links/rechts Effekt. Mit der Maus wie in Challenger: links auf Pfeil oder Namen klicken",
        );
    }

    fn before(&mut self, ctx: &Context, w: &mut Window) {
        w.nav = true;
        if pressed(ctx, Key::Space) || self.timing.due(ctx) || std::mem::take(&mut self.start) {
            let last = w.tree.last.clone();
            w.tree.turn(&last);
        }
        if pressed(ctx, Key::L) {
            if w.tree.open.insert(SHORT.into()) {
                w.tree.turned.insert(SHORT.into());
            }
            w.tree.turn(LONG);
        }
        let u = &mut w.tree.unfolding;
        u.effect = step(ctx, u.effect, &Effect::ALL);
        (u.secs, u.held) = (self.timing.secs(), self.timing.held);
    }

    /// Each effect: a short branch twice, a long one twice.
    fn bench(&mut self, ctx: &Context, w: &mut Window) -> bool {
        self.bench.run(ctx, &Effect::ALL, 6, w, |w, e, n| {
            w.tree.unfolding.effect = e;
            w.tree.turn(if (2..4).contains(&n) { LONG } else { "Server, Images und USB" });
            if n == 1 || n == 4 {
                w.tree.turn(SHORT);
            }
        })
    }
}
