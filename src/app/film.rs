//! Test aid: films a window for the README (`scripts/readme-gifs.py`). `CHALLENGER_FILM=<script>`
//! with `--screenshot dir/x.png` plays the script and writes `dir/00000.png`, … 50 pictures a
//! second by egui's clock, which runs in fixed steps meanwhile: however long a frame really takes,
//! the motion is even. The real mouse and keyboard are ignored, the pointer is painted.
//!
//! One step per line: `roll` / `cut` (pictures on / off), `wait secs`, `move x,y secs`, `click`
//! (`click command` with ⌘), `right` (the right button), `double`, `down`, `up`, `key name`, `type text`,
//! `wheel x,y` (points), `grab /path|/path` (drags these files from here), `drop`,
//! `slow n` (n times slower from here), `jobs n` (n made-up jobs in the progress window, 0 = done;
//! it stays inside the window, since a picture of the window shows no other).

use eframe::egui::{self, pos2, vec2, Color32, Event, Key, PointerButton, Pos2, Rect};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

const STEP: f64 = 0.02;

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Roll(bool),
    Wait(f64),
    Move(Pos2, f64),
    /// Pressed, with ⌘.
    Button(bool, bool),
    Right(bool),
    Key(Key),
    Type(String),
    Wheel(egui::Vec2),
    Grab(Vec<PathBuf>),
    Drop,
    Slow(f64),
    Jobs(usize),
}

fn parse(script: &str) -> Result<Vec<Step>, String> {
    let mut steps = vec![];
    for line in script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let bad = || format!("film: {line}");
        let number = |s: &str| s.trim().parse::<f64>().map_err(|_| bad());
        let command = rest == "command";
        let click = [Step::Button(true, command), Step::Wait(0.08), Step::Button(false, command)];
        match word {
            "roll" => steps.push(Step::Roll(true)),
            "cut" => steps.push(Step::Roll(false)),
            "wait" => steps.push(Step::Wait(number(rest)?)),
            "move" => {
                let (at, secs) = rest.split_once(' ').ok_or_else(bad)?;
                let (x, y) = at.split_once(',').ok_or_else(bad)?;
                steps.push(Step::Move(pos2(number(x)? as f32, number(y)? as f32), number(secs)?));
            }
            "click" => steps.extend(click),
            "double" => {
                steps.extend(click.clone());
                steps.push(Step::Wait(0.08));
                steps.extend(click);
            }
            "right" => steps.extend([Step::Right(true), Step::Wait(0.08), Step::Right(false)]),
            "down" => steps.push(Step::Button(true, false)),
            "up" => steps.push(Step::Button(false, false)),
            "key" => steps.push(Step::Key(Key::from_name(rest).ok_or_else(bad)?)),
            // As fast as somebody types.
            "type" => steps.extend(rest.chars().flat_map(|c| [Step::Type(c.into()), Step::Wait(0.09)])),
            "wheel" => {
                let (x, y) = rest.split_once(',').ok_or_else(bad)?;
                steps.push(Step::Wheel(vec2(number(x)? as f32, number(y)? as f32)));
            }
            "grab" => steps.push(Step::Grab(rest.split('|').map(PathBuf::from).collect())),
            "drop" => steps.push(Step::Drop),
            "jobs" => steps.push(Step::Jobs(number(rest)? as usize)),
            "slow" => steps.push(Step::Slow(number(rest)?.max(0.1))),
            _ => return Err(bad()),
        }
    }
    Ok(steps)
}

type Picture = (PathBuf, Arc<egui::ColorImage>);

pub struct Film {
    steps: std::collections::VecDeque<Step>,
    dir: PathBuf,
    /// egui's time, and how much of the step being played is over (both in egui's time).
    clock: f64,
    into: f64,
    slow: f64,
    rolling: bool,
    pictures: u32,
    pointer: Pos2,
    /// Its picture (`Pointer::now`).
    shape: Option<egui::TextureHandle>,
    /// Where the pointer came from in a `move`.
    from: Pos2,
    /// Files being dragged over the window.
    files: Vec<PathBuf>,
    /// The files were taken in this frame, dropped in the one before.
    pub grabbed: Option<Vec<PathBuf>>,
    pub dropped: bool,
    /// Made-up jobs, and when the first of them started.
    jobs: Option<(usize, f64)>,
    writer: Option<(mpsc::SyncSender<Picture>, std::thread::JoinHandle<()>)>,
}

impl Film {
    pub fn from_env(shot: &Path) -> Option<Film> {
        let script = std::env::var_os("CHALLENGER_FILM")?;
        let steps = std::fs::read_to_string(&script).map_err(|e| e.to_string()).and_then(|s| parse(&s));
        let steps = steps.unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1);
        });
        let dir = shot.parent().unwrap_or(Path::new(".")).to_path_buf();
        let _ = std::fs::create_dir_all(&dir);
        let (send, pictures) = mpsc::sync_channel::<Picture>(6);
        let thread = std::thread::spawn(move || {
            for (path, img) in pictures {
                let [w, h] = img.size;
                let bytes = img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                if let Err(e) = image::RgbImage::from_raw(w as u32, h as u32, bytes).expect("size").save(path) {
                    eprintln!("Bild konnte nicht gespeichert werden: {e}");
                    std::process::exit(1);
                }
            }
        });
        Some(Film {
            steps: steps.into(),
            dir,
            clock: 0.0,
            into: 0.0,
            slow: 1.0,
            rolling: false,
            pictures: 0,
            pointer: pos2(-50.0, -50.0),
            shape: None,
            from: pos2(-50.0, -50.0),
            files: vec![],
            grabbed: None,
            dropped: false,
            jobs: None,
            writer: Some((send, thread)),
        })
    }

    /// Where files are dragged (or dropped) now.
    pub fn drags_at(&self) -> Option<Pos2> {
        (!self.files.is_empty() || self.dropped).then_some(self.pointer)
    }

    /// How many jobs the progress window shows, and for how long.
    pub fn jobs(&self) -> Option<(usize, f64)> {
        self.jobs.map(|(n, since)| (n, self.clock - since))
    }

    /// The input of this frame instead of the real one; keeps the picture of the last one.
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        for e in std::mem::take(&mut raw.events) {
            if let (Event::Screenshot { image, .. }, Some((send, _))) = (&e, &self.writer) {
                let _ = send.send((self.dir.join(format!("{:05}.png", self.pictures)), image.clone()));
                self.pictures += 1;
            }
        }
        raw.hovered_files.clear();
        raw.dropped_files.clear();
        raw.modifiers = Default::default();
        raw.focused = true;
        (self.grabbed, self.dropped) = (None, false);
        let dt = STEP / self.slow;
        self.clock += dt;
        raw.time = Some(self.clock);
        self.into += dt;
        while let Some(step) = self.steps.front().cloned() {
            let secs = match step {
                Step::Wait(s) | Step::Move(_, s) => s,
                _ => 0.0,
            };
            if let Step::Move(to, _) = step {
                let t = if secs > 0.0 { (self.into / secs).clamp(0.0, 1.0) as f32 } else { 1.0 };
                self.pointer = self.from + (to - self.from) * (t * t * (3.0 - 2.0 * t));
            }
            if self.into < secs {
                break;
            }
            self.into -= secs;
            self.from = self.pointer;
            self.steps.pop_front();
            let pos = self.pointer;
            match step {
                Step::Roll(on) => self.rolling = on,
                Step::Slow(n) => self.slow = n,
                Step::Jobs(0) => self.jobs = None,
                Step::Jobs(n) => self.jobs = Some((n, self.jobs.map_or(self.clock, |j| j.1))),
                Step::Button(pressed, command) => {
                    raw.modifiers = egui::Modifiers { command, mac_cmd: command, ..Default::default() };
                    raw.events.push(Event::PointerMoved(pos));
                    raw.events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: raw.modifiers });
                }
                Step::Right(pressed) => {
                    raw.events.push(Event::PointerMoved(pos));
                    raw.events.push(Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Default::default() });
                }
                Step::Key(key) => {
                    for pressed in [true, false] {
                        raw.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
                    }
                }
                Step::Type(c) => raw.events.push(Event::Text(c)),
                Step::Wheel(delta) => raw.events.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: Default::default() }),
                Step::Grab(files) => {
                    self.grabbed = Some(files.clone());
                    self.files = files;
                }
                Step::Drop => {
                    let file = |p: PathBuf| egui::DroppedFile { path: Some(p), ..Default::default() };
                    raw.dropped_files = std::mem::take(&mut self.files).into_iter().map(file).collect();
                    self.dropped = true;
                    // The next step sees the files gone.
                    break;
                }
                Step::Wait(_) | Step::Move(..) => {}
            }
        }
        raw.hovered_files = self.files.iter().map(|p| egui::HoveredFile { path: Some(p.clone()), ..Default::default() }).collect();
        if self.files.is_empty() {
            raw.events.push(Event::PointerMoved(self.pointer));
        }
    }

    /// At the end of a frame: paints the pointer, asks for the picture; ends the program after the last.
    pub fn shoot(&mut self, ctx: &egui::Context, pointer: Option<image::RgbaImage>) {
        ctx.request_repaint();
        if let Some(picture) = pointer {
            self.paint_pointer(ctx, &picture);
        }
        if self.steps.is_empty() {
            if let Some((send, thread)) = self.writer.take() {
                drop(send);
                let _ = thread.join();
            }
            println!("FILM {} pictures", self.pictures);
            std::process::exit(0);
        }
        if self.rolling {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
    }

    /// Dot on dot, so that the old computers' pixels stay sharp.
    fn paint_pointer(&mut self, ctx: &egui::Context, picture: &image::RgbaImage) {
        let (w, h) = picture.dimensions();
        let dots = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], picture.as_raw());
        match &mut self.shape {
            Some(shape) => shape.set(dots, egui::TextureOptions::NEAREST),
            None => self.shape = Some(ctx.load_texture("film pointer", dots, egui::TextureOptions::NEAREST)),
        }
        let Some(shape) = &self.shape else { return };
        let scale = ctx.pixels_per_point();
        let tip = (self.pointer * scale).round() / scale;
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::new("film pointer"));
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ctx.layer_painter(layer).image(shape.id(), Rect::from_center_size(tip, vec2(w as f32, h as f32) / scale), whole, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_script() {
        let s = parse("# a\nroll\nmove 10,20 0.5\nclick\n\nkey Escape\ngrab /a b|/c\ndrop\nslow 3").unwrap();
        assert_eq!(s[1], Step::Move(pos2(10.0, 20.0), 0.5));
        assert_eq!(s[2..5], [Step::Button(true, false), Step::Wait(0.08), Step::Button(false, false)]);
        assert_eq!(s[6], Step::Grab(vec!["/a b".into(), "/c".into()]));
        assert_eq!(s.len(), 9);
        assert_eq!(parse("type l \nwheel -20,0").unwrap(), [Step::Type("l".into()), Step::Wait(0.09), Step::Wheel(vec2(-20.0, 0.0))]);
        for bad in ["jump", "move 3 1", "wait x", "key Nothing"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
