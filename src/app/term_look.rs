//! How the terminal looks: its designs (`Skin`, in the settings) and its three font sizes, "A A A"
//! above it with the chosen one ticked (`LETTERS`). Chosen in the lab (`examples/lab/terminals.rs`),
//! which shares this file. Needs only egui and `term.rs`.

use super::term::Colors;
use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Skin {
    /// Black in light mode too.
    #[default]
    Black,
    /// As the rest of the window, dark or light.
    Challenger,
    Amiga,
    C64,
}

impl Skin {
    pub const ALL: [Skin; 4] = [Skin::Black, Skin::Challenger, Skin::Amiga, Skin::C64];

    /// In German.
    pub fn name(self) -> &'static str {
        match self {
            Skin::Black => "Schwarz",
            Skin::Challenger => "Challenger",
            Skin::Amiga => "Amiga",
            Skin::C64 => "C64",
        }
    }

    /// In the settings file.
    #[allow(dead_code)] // Not in the lab.
    pub fn key(self) -> &'static str {
        match self {
            Skin::Black => "black",
            Skin::Challenger => "challenger",
            Skin::Amiga => "amiga",
            Skin::C64 => "c64",
        }
    }

    #[allow(dead_code)]
    pub fn from_key(key: &str) -> Option<Skin> {
        Skin::ALL.into_iter().find(|s| s.key() == key)
    }

    /// `here`: the shell is in the open folder (green ">"); `ink`: the window's colours.
    pub fn colors(self, here: bool, ink: &Ink) -> Colors {
        let c = Color32::from_rgb;
        let black = Colors::black(here);
        let skin = |back, text, cursor, green| Colors { back, text, cursor, prompt: if here { green } else { text } };
        match self {
            Skin::Black => black,
            // The bright green is hard to see on white.
            Skin::Challenger => skin(ink.back, ink.text, ink.muted, if ink.back.r() > 128 { c(26, 127, 55) } else { black.prompt }),
            // Workbench 1.3.
            Skin::Amiga => skin(c(0, 85, 170), Color32::WHITE, c(255, 136, 0), c(120, 240, 130)),
            Skin::C64 => skin(c(53, 40, 121), c(158, 148, 236), c(158, 148, 236), c(120, 230, 130)),
        }
    }
}

/// In points; the first one is the default.
pub const SIZES: [f32; 3] = [10.5, 12.5, 15.0];

#[allow(dead_code)] // The lab shows them all.
pub const LETTERS: Look = Look::Field;

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Field,
    Line,
    Tick,
}

#[allow(dead_code)]
impl Look {
    pub const ALL: [Look; 3] = [Look::Field, Look::Line, Look::Tick];

    pub fn name(self) -> &'static str {
        match self {
            Look::Field => "Feld",
            Look::Line => "Strich",
            Look::Tick => "Haken",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Look::Field => "Drei A in einem Rahmen, die gewählte Größe ist blau hinterlegt.",
            Look::Line => "Ohne Rahmen: Unter der gewählten Größe liegt ein blauer Strich. Am ruhigsten.",
            Look::Tick => "Unter der gewählten Größe steht ein blauer Haken, unter den anderen ein leerer Punkt.",
        }
    }
}

/// Challenger's colours.
pub struct Ink {
    pub back: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    pub hover: Color32,
    pub accent: Color32,
}

/// One letter's room.
const ROOM: egui::Vec2 = vec2(22.0, 26.0);

/// The three letters with their hints; true when another size was chosen.
pub fn letters(ui: &mut Ui, chosen: &mut usize, look: Look, ink: &Ink, hints: [&str; 3]) -> bool {
    let (all, _) = ui.allocate_exact_size(vec2(3.0 * ROOM.x, ROOM.y), Sense::hover());
    let id = ui.id().with("letters");
    let before = *chosen;
    let round = CornerRadius::same(3);
    // Letters stand on one line, whatever their size.
    let ground = all.min.y + if look == Look::Field { 19.0 } else { 17.0 };
    for (i, hint) in hints.into_iter().enumerate() {
        let r = Rect::from_min_size(all.min + vec2(i as f32 * ROOM.x, 0.0), ROOM);
        let resp = ui.interact(r, id.with(i), Sense::click());
        if resp.clicked() {
            *chosen = i;
        }
        let on = *chosen == i;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, hint));
        let p = ui.painter();
        if look == Look::Field && on {
            p.rect_filled(r, round, ink.accent);
        } else if resp.hovered() {
            p.rect_filled(r, round, ink.hover);
        }
        let color = match (on, look) {
            (true, Look::Field) => Color32::WHITE,
            (true, _) => ink.text,
            _ if resp.hovered() => ink.text,
            _ => ink.muted,
        };
        let letter = p.layout_no_wrap("A".into(), FontId::proportional([11.0, 14.0, 17.5][i]), color);
        let base = letter.rows.first().and_then(|r| r.glyphs.first().map(|g| r.pos.y + g.pos.y)).unwrap_or(letter.size().y);
        p.galley(pos2(r.center().x - letter.size().x / 2.0, ground - base), letter, color);
        let below = pos2(r.center().x, all.min.y + 22.0);
        match look {
            Look::Field => {}
            Look::Line if on => {
                p.rect_filled(Rect::from_center_size(below, vec2(14.0, 2.0)), CornerRadius::ZERO, ink.accent);
            }
            Look::Line => {}
            Look::Tick if on => {
                let points = [vec2(-4.0, -0.5), vec2(-1.2, 2.3), vec2(4.2, -3.0)].map(|v| below + v);
                p.add(egui::Shape::line(points.to_vec(), Stroke::new(2.0_f32, ink.accent)));
            }
            Look::Tick => {
                p.circle_stroke(below, 1.5, Stroke::new(1.0_f32, ink.muted.gamma_multiply(0.6)));
            }
        }
        resp.on_hover_text(hint);
    }
    if look == Look::Field {
        ui.painter().rect_stroke(all, round, Stroke::new(1.0_f32, ink.border), StrokeKind::Inside);
    }
    *chosen != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skins() {
        for light in [false, true] {
            let (back, text) = if light { (Color32::WHITE, Color32::BLACK) } else { (Color32::from_gray(25), Color32::WHITE) };
            let ink = Ink { back, text, muted: Color32::from_gray(if light { 68 } else { 170 }), border: text, hover: text, accent: text };
            for s in Skin::ALL {
                assert_eq!(Skin::from_key(s.key()), Some(s));
                let (here, there) = (s.colors(true, &ink), s.colors(false, &ink));
                assert!(here.prompt != there.prompt && there.prompt == there.text, "{s:?}");
                // Readable: a contrast of 4 : 1 at least.
                let bright = |c: Color32| {
                    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| (v as f32 / 255.0).powf(2.2));
                    0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
                };
                for front in [here.text, here.prompt] {
                    let (a, b) = (bright(front), bright(here.back));
                    assert!(a.max(b) / a.min(b) >= 4.0, "{s:?}: {}", a.max(b) / a.min(b));
                }
            }
        }
        assert_eq!(Skin::from_key("?"), None);
    }

    #[test]
    fn click_chooses() {
        let ctx = egui::Context::default();
        let ink = Ink { back: Color32::BLACK, text: Color32::WHITE, muted: Color32::GRAY, border: Color32::GRAY, hover: Color32::GRAY, accent: Color32::BLUE };
        for look in Look::ALL {
            let mut chosen = 0;
            let mut changes = 0;
            let mut left = 0.0;
            // The mouse over the last letter, pressed, let go, then nothing.
            for step in 0..5 {
                let at = pos2(left + 2.5 * ROOM.x, 20.0);
                let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                let events = match step {
                    1 => vec![egui::Event::PointerMoved(at)],
                    2 => vec![button(true)],
                    3 => vec![button(false)],
                    _ => vec![],
                };
                let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        left = ui.cursor().min.x;
                        changes += letters(ui, &mut chosen, look, &ink, ["1", "2", "3"]) as u32;
                    });
                });
            }
            assert_eq!((chosen, changes), (2, 1), "{look:?}");
        }
    }
}
