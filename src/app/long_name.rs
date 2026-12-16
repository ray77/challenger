//! Names too long for their room: instead of being cut off at the edge (in the middle of a letter)
//! they run out, more and more see-through, so stripes, selection and hover show through. With
//! `End::Extension` (`NAMES`) the extension stays whole. Needs nothing but egui: the lab
//! (`examples/lab`, "Lange Namen") shows all ways side by side.

use eframe::egui::{pos2, Color32, FontId, Galley, Painter, Pos2, Rect};
use std::sync::Arc;

/// All of them are in the lab; Challenger uses `NAMES`.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    Cut,
    Dots,
    Short,
    Medium,
    Long,
    Soft,
    Hint,
    Extension,
}

#[allow(dead_code)]
impl End {
    pub const ALL: [End; 8] = [End::Cut, End::Dots, End::Short, End::Medium, End::Long, End::Soft, End::Hint, End::Extension];

    pub fn name(self) -> &'static str {
        match self {
            End::Cut => "Wie heute",
            End::Dots => "Drei Punkte",
            End::Short => "Kurz",
            End::Medium => "Mittel",
            End::Long => "Lang",
            End::Soft => "Sanft",
            End::Hint => "Angedeutet",
            End::Extension => "Endung bleibt",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            End::Cut => "Am Strich ist Schluss, auch mitten im Buchstaben.",
            End::Dots => "Zum Vergleich: gekürzt mit „…“, wie schon in Kacheln und Inhalt.",
            End::Short => "Nur die letzten drei, vier Buchstaben laufen aus. Am meisten vom Namen bleibt lesbar.",
            End::Medium => "Gleichmäßig auslaufend, am Strich ganz weg.",
            End::Long => "Wie Mittel, aber über ein längeres Stück.",
            End::Soft => "Beginnt früh und kaum merklich, ohne sichtbaren Anfang, am Strich ganz weg.",
            End::Hint => "Wird nur schwächer und bleibt am Strich noch schwach zu sehen.",
            End::Extension => "Der Name läuft aus, die Endung steht immer ganz da (bei Ordnern läuft nur der Name aus).",
        }
    }

    /// Over how many points it runs out, to begin with.
    pub const fn length(self) -> f32 {
        match self {
            End::Cut | End::Dots => 0.0,
            End::Short => 26.0,
            End::Medium => 56.0,
            End::Long | End::Soft => 110.0,
            End::Hint => 70.0,
            End::Extension => 40.0,
        }
    }
}

/// What Challenger uses: the name runs out, the extension stays.
pub const NAMES: Style = Style { end: End::Extension, length: 36.0 };

#[derive(Clone, Copy)]
pub struct Style {
    pub end: End,
    pub length: f32,
}

impl Style {
    #[allow(dead_code)]
    pub const fn new(end: End) -> Style {
        Style { end, length: end.length() }
    }
}

/// One line of text from `left` (its middle) on, at most `width` wide. `keep`: how many bytes of
/// its end stay whole with `End::Extension` (the extension with its dot; 0 = none).
pub fn draw(p: &Painter, left: Pos2, width: f32, text: &str, keep: usize, font: FontId, color: Color32, style: Style) {
    let p = p.with_clip_rect(p.clip_rect().intersect(Rect::from_min_max(pos2(left.x - 1.0, f32::NEG_INFINITY), pos2(left.x + width, f32::INFINITY))));
    let put = |x: f32, g: Arc<Galley>| p.galley(pos2(x, left.y - g.size().y / 2.0), g, color);
    let whole = p.layout_no_wrap(text.into(), font.clone(), color);
    if whole.size().x <= width || style.end == End::Cut {
        put(left.x, whole);
        return;
    }
    match style.end {
        End::Dots => {
            let mut job = eframe::egui::text::LayoutJob::simple_singleline(text.into(), font, color);
            job.wrap = eframe::egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            put(left.x, p.layout_job(job));
        }
        End::Extension if keep > 0 && keep < text.len() && text.is_char_boundary(text.len() - keep) => {
            let (stem, ext) = text.split_at(text.len() - keep);
            let ext = p.layout_no_wrap(ext.into(), font.clone(), color);
            // A long extension in a narrow column would leave nothing of the name.
            if ext.size().x > width * 0.45 {
                return draw(&p, left, width, text, 0, font, color, style);
            }
            let room = (width - ext.size().x - 1.0).max(0.0);
            let stem = p.layout_no_wrap(stem.into(), font, color);
            let over = stem.size().x - room;
            put(left.x + room + 1.0, ext);
            put(left.x, run_out(stem, room, over, style));
        }
        _ => {
            let over = whole.size().x - width;
            put(left.x, run_out(whole, width, over, style));
        }
    }
}

/// Makes the text more and more see-through up to `end`; what is below shows, so it fits on
/// striped, selected and hovered rows.
fn run_out(mut galley: Arc<Galley>, end: f32, over: f32, style: Style) -> Arc<Galley> {
    // A name that is only a little too long hardly fades: nothing jumps while a column is resized.
    let length = style.length.min(6.0 + over * 2.0).clamp(1.0, end.max(1.0));
    for row in &mut Arc::make_mut(&mut galley).rows {
        let left = row.pos.x;
        for v in &mut Arc::make_mut(&mut row.row).visuals.mesh.vertices {
            let k = ((end - left - v.pos.x) / length).clamp(0.0, 1.0);
            let k = match style.end {
                End::Soft => k * k * (3.0 - 2.0 * k),
                End::Hint => 0.3 + 0.7 * k,
                _ => k,
            };
            v.color = v.color.gamma_multiply(k);
        }
    }
    galley
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Context, Shape};

    /// Draws `text` into `width` points; the texts drawn, from left to right, with their right edge
    /// (a name that runs out is wider than what is seen of it).
    fn drawn(text: &str, keep: usize, width: f32) -> Vec<(String, f32, f32)> {
        let ctx = Context::default();
        let mut out = vec![];
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let p = ctx.layer_painter(egui::LayerId::background());
            draw(&p, pos2(0.0, 10.0), width, text, keep, FontId::proportional(13.0), Color32::WHITE, NAMES);
            ctx.graphics(|g| {
                for s in g.get(egui::LayerId::background()).unwrap().all_entries() {
                    if let Shape::Text(t) = &s.shape {
                        out.push((t.galley.text().to_string(), t.pos.x + t.galley.size().x, t.galley.size().x));
                    }
                }
            });
        });
        out.sort_by(|a, b| (a.1 - a.2).total_cmp(&(b.1 - b.2)));
        out
    }

    #[test]
    fn extension_stays() {
        // Fits: as it is.
        assert_eq!(drawn("Kurz.mov", 4, 300.0).len(), 1);
        let name = "Segelkurs.2026.Wenden.und.Halsen.bei.starkem.Wind.German.1080p.mkv";
        let parts = drawn(name, 4, 200.0);
        assert_eq!(parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), [&name[..name.len() - 4], ".mkv"]);
        assert!(parts[1].1 <= 200.0 + 0.5, "{parts:?}");
        // Folders and hidden extensions keep nothing; an extension that would take the room neither.
        assert_eq!(drawn(name, 0, 200.0).len(), 1);
        assert_eq!(drawn("Bericht.unglaublichlangeendung", 22, 60.0).len(), 1);
        // Not inside a character.
        assert_eq!(drawn("Müll über alles.ü", 1, 40.0).len(), 1);
    }
}
