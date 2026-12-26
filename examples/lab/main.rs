//! Challenger's lab: a small window for trying out how something looks and moves before it goes
//! into Challenger. Builds in seconds, since nothing of Challenger itself is compiled.
//!
//! ```sh
//! cargo run --example lab
//! ```
//!
//! An experiment is a file here with an `Experiment` in it, listed in `experiments`; all play in
//! the same made-up Challenger (`window.rs`). What proves itself moves to `src/app/` and is taken
//! in here with `#[path]`, like the icons.
//!
//! For tests: `LAB_TAB=n` chooses the experiment, `LAB_SHOT=out.png` saves a picture and quits,
//! `LAB_BENCH=1` plays everything and prints how long the frames took, `LAB_LIGHT=1`; each
//! experiment reads more (see there).

mod desktops;
mod dialogs;
mod dragging;
mod look;
mod names;
mod panes;
mod pointers;
mod popups;
mod ribbon;
mod symbols;
mod terminals;
mod tree;
mod views;
mod window;

#[path = "../../src/app/drag.rs"]
#[allow(dead_code)]
mod drag;
#[path = "../../src/app/fold.rs"]
#[allow(dead_code)]
mod fold;
#[path = "../../src/app/long_name.rs"]
#[allow(dead_code)]
mod long_name;
#[path = "../../src/app/glass.rs"]
mod glass;
#[path = "../../src/app/pointer.rs"]
#[allow(dead_code)]
mod pointer;
#[path = "../../src/app/popup.rs"]
#[allow(dead_code)]
mod popup;
#[path = "../../src/app/motion.rs"]
#[allow(dead_code)]
mod motion;
#[path = "../../src/app/switch.rs"]
#[allow(dead_code)]
mod switch;
#[path = "../../src/app/unfold.rs"]
#[allow(dead_code)]
mod unfold;
#[path = "../../src/app/term.rs"]
mod term;
#[path = "../../src/app/term_look.rs"]
mod term_look;
#[path = "../../src/app/view_icon.rs"]
mod view_icon;
#[path = "../../src/icons.rs"]
#[allow(dead_code, float_literal_f32_fallback)]
mod icons;

/// What the icons need of `src/fsops.rs`.
#[allow(dead_code)]
mod fsops {
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Folder,
        Image,
        Audio,
        Video,
        Archive,
        Text,
        Code,
        Pdf,
        Doc,
        Program,
        Other,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Cloud {
        Local,
        Partial,
        Full,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Link {
        None,
        Alias,
        Symlink,
    }
}

use eframe::egui::{self, vec2, Color32, Context, Key, RichText, Ui};
use std::sync::atomic::Ordering::Relaxed;
use window::Window;

trait Experiment {
    fn name(&self) -> &'static str;
    /// Its part of the strip at the bottom.
    fn controls(&mut self, ui: &mut Ui, window: &mut Window);
    /// Before the window is drawn: keys, what plays by itself.
    fn before(&mut self, ctx: &Context, window: &mut Window);
    /// Plays everything by itself; false when done.
    fn bench(&mut self, ctx: &Context, window: &mut Window) -> bool;
}

fn experiments(window: &mut Window, chosen: usize) -> Vec<Box<dyn Experiment>> {
    // The variables are for the chosen one only.
    vec![
        Box::new(panes::Panes::new(window, chosen == 0)),
        Box::new(views::Views::new(window, chosen == 1)),
        Box::new(names::Names::new(window, chosen == 2)),
        Box::new(ribbon::Ribbon::new(window, chosen == 3)),
        Box::new(dragging::Dragging::new(window, chosen == 4)),
        Box::new(popups::Popups::new(window, chosen == 5)),
        Box::new(tree::Branches::new(window, chosen == 6)),
        Box::new(pointers::Pointers::new(window, chosen == 7)),
        Box::new(symbols::Symbols::new(window, chosen == 8)),
        Box::new(terminals::Terminals::new(window, chosen == 9)),
        Box::new(desktops::Desktops::new(window, chosen == 10)),
    ]
}

/// A variable of the environment (tests).
fn var<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name).ok()?.parse().ok()
}

/// Not while a number is typed into a field of the strip.
fn pressed(ctx: &Context, key: Key) -> bool {
    !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(key))
}

/// The effect the arrow keys lead to.
fn step<E: Copy + PartialEq>(ctx: &Context, now: E, all: &[E]) -> E {
    let by = pressed(ctx, Key::ArrowRight) as i32 - pressed(ctx, Key::ArrowLeft) as i32;
    let at = all.iter().position(|e| *e == now).unwrap_or(0) as i32;
    all[(at + by).rem_euclid(all.len() as i32) as usize]
}

/// A button for each effect (with name and hint), the hint of the chosen one below.
fn effects<E: Copy + PartialEq, const N: usize>(ui: &mut Ui, chosen: &mut E, all: [(E, &str, &str); N], timing: &mut Timing) {
    ui.horizontal(|ui| {
        for (e, name, _) in &all {
            if ui.add(egui::Button::new(RichText::new(*name).size(14.0)).selected(chosen == e)).clicked() {
                (*chosen, timing.copied) = (*e, false);
            }
        }
    });
    ui.add_space(4.0);
    if let Some((_, _, hint)) = all.iter().find(|e| e.0 == *chosen) {
        ui.label(RichText::new(*hint).color(Color32::from_gray(190)));
    }
    ui.add_space(4.0);
}

fn dark_switch(ui: &mut Ui) {
    let mut dark = look::DARK.load(Relaxed);
    if ui.checkbox(&mut dark, "Dunkel").changed() {
        look::DARK.store(dark, Relaxed);
    }
}

fn keys(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(format!("Tasten: {text}")).small().color(Color32::GRAY));
}

/// How long a motion takes, and whether it plays by itself or is held by hand.
struct Timing {
    secs: f32,
    slow: bool,
    /// Plays by itself; when it did last.
    endless: Option<f64>,
    held: Option<f32>,
    copied: bool,
    /// Copied after the time.
    pub more: String,
}

impl Timing {
    fn new(secs: f32, held: Option<f32>) -> Timing {
        Timing { secs, slow: false, endless: None, held, copied: false, more: String::new() }
    }

    fn secs(&self) -> f32 {
        self.secs * if self.slow { 6.0 } else { 1.0 }
    }

    /// Time for the next motion of `endless`?
    fn due(&mut self, ctx: &Context) -> bool {
        let secs = self.secs() as f64;
        let Some(last) = &mut self.endless else { return false };
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        let now = ctx.input(|i| i.time);
        let due = now - *last > secs + 0.6;
        if due {
            *last = now;
        }
        due
    }

    fn controls(&mut self, ui: &mut Ui, effect: &str) {
        ui.horizontal(|ui| {
            ui.label("Dauer");
            let mut ms = self.secs * 1000.0;
            if ui.add(egui::Slider::new(&mut ms, 100.0..=1200.0).step_by(10.0).suffix(" ms")).changed() {
                (self.secs, self.copied) = (ms / 1000.0, false);
            }
            ui.separator();
            ui.checkbox(&mut self.slow, "Zeitlupe");
            let mut on = self.endless.is_some();
            if ui.checkbox(&mut on, "Endlos").changed() {
                self.endless = on.then_some(0.0);
            }
            ui.separator();
            let mut held = self.held.is_some();
            if ui.checkbox(&mut held, "Von Hand").changed() {
                self.held = held.then_some(0.5);
            }
            if let Some(x) = &mut self.held {
                ui.add(egui::Slider::new(x, 0.0..=1.0).show_value(false));
            }
            ui.separator();
            dark_switch(ui);
            ui.separator();
            if ui.button(if self.copied { "Kopiert" } else { "Einstellung kopieren" }).clicked() {
                ui.ctx().copy_text(format!("Effekt {effect}, {:.0} ms{}", self.secs * 1000.0, self.more));
                self.copied = true;
            }
        });
    }
}

/// Plays each effect some times and prints the time from frame to frame.
#[derive(Default)]
struct Bench {
    effect: usize,
    step: u32,
    times: Vec<f32>,
    at: Option<std::time::Instant>,
}

impl Bench {
    fn run<E: Copy + std::fmt::Debug>(&mut self, ctx: &Context, all: &[E], steps: u32, w: &mut Window, go: impl Fn(&mut Window, E, u32)) -> bool {
        // The first one is none at all.
        let Some(e) = all.get(self.effect + 1) else { return false };
        let t = self.at.map_or(f32::MAX, |at| at.elapsed().as_secs_f32());
        if self.step > 0 && t < 0.5 {
            self.times.push(ctx.input(|i| i.unstable_dt) * 1000.0);
        }
        if t > 0.75 {
            if self.step == steps {
                self.times.sort_by(f32::total_cmp);
                let n = self.times.len();
                let mean = self.times.iter().sum::<f32>() / n as f32;
                println!("{:10} {n:4} frames, {:5.1} per s, 95 % within {:5.1} ms, longest {:5.1} ms", format!("{e:?}"), 1000.0 / mean, self.times[n * 95 / 100], self.times[n - 1]);
                *self = Bench { effect: self.effect + 1, ..Default::default() };
                return true;
            }
            go(w, *e, self.step);
            self.step += 1;
            self.at = Some(std::time::Instant::now());
        }
        true
    }
}

/// Frames of the last motion.
#[derive(Default, Clone, Copy)]
struct Frames {
    count: u32,
    /// Seconds from frame to frame, and of work in them.
    time: f32,
    work: f32,
    longest: f32,
}

struct Lab {
    window: Window,
    all: Vec<Box<dyn Experiment>>,
    chosen: usize,
    moving: bool,
    frames: Frames,
    frame: u32,
    shot: Option<String>,
    shooting: bool,
    bench: bool,
}

impl eframe::App for Lab {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.frame += 1;
        if self.moving {
            let work = frame.info().cpu_usage.unwrap_or(0.0);
            self.frames.count += 1;
            self.frames.time += ctx.input(|i| i.unstable_dt);
            self.frames.work += work;
            self.frames.longest = self.frames.longest.max(work);
        }
        egui::TopBottomPanel::bottom("lab").frame(egui::Frame::new().fill(Color32::from_rgb(30, 36, 46)).inner_margin(12)).show(ctx, |ui| {
            // Always dark, whatever the experiment looks like: this is not Challenger.
            *ui.visuals_mut() = egui::Visuals::dark();
            ui.spacing_mut().button_padding = vec2(10.0, 5.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("LABOR").strong().color(Color32::from_rgb(120, 190, 255)));
                ui.spacing_mut().button_padding.x = 6.0;
                ui.spacing_mut().item_spacing.x = 4.0;
                for (i, e) in self.all.iter().enumerate() {
                    ui.selectable_value(&mut self.chosen, i, e.name());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let f = self.frames;
                    // Not over the names of the experiments.
                    if f.count > 1 && ui.available_width() > 440.0 {
                        let n = f.count as f32;
                        let text = format!("letzte Bewegung: {:.0} Bilder/s, Rechenzeit im Schnitt {:.1} ms, höchstens {:.1} ms", n / f.time, f.work / n * 1000.0, f.longest * 1000.0);
                        ui.label(RichText::new(text).small().color(Color32::GRAY));
                    }
                });
            });
            ui.add_space(6.0);
            self.all[self.chosen].controls(ui, &mut self.window);
        });
        // Only there the files have long names.
        self.window.long = self.chosen == 2;
        self.window.disk = None;
        self.window.symbol_cards = false;
        self.window.desktop_cards = None;
        self.window.in_terminal = false;
        self.window.card_moving = false;
        self.all[self.chosen].before(ctx, &mut self.window);
        let moved = self.window.show(ctx);
        let pointer = pointers::show(ctx, &mut self.window) || self.window.card_moving;
        let moving = pointer || moved.panes || moved.views || moved.ribbon || moved.drag || moved.pops || moved.tree;
        if moving && !self.moving {
            self.frames = Frames::default();
        }
        self.moving = moving;

        if self.bench {
            ctx.request_repaint();
            if self.frame > 30 && !self.all[self.chosen].bench(ctx, &mut self.window) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if let Some(path) = &self.shot {
            ctx.request_repaint();
            // `LAB_WAIT` seconds later, for what a program in the terminal does until then.
            let wait = var("LAB_WAIT").unwrap_or(0.0);
            if self.frame >= 20 && ctx.input(|i| i.time) >= wait && !self.shooting {
                self.shooting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let image = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
            if let Some(img) = image {
                let bytes = img.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, bytes).expect("size").save(path).expect("save");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn main() -> eframe::Result {
    let shot = std::env::var("LAB_SHOT").ok();
    let bench = std::env::var_os("LAB_BENCH").is_some();
    look::DARK.store(std::env::var_os("LAB_LIGHT").is_none(), Relaxed);
    let chosen = var("LAB_TAB").unwrap_or(9usize).min(10);
    let viewport = egui::ViewportBuilder::default().with_title("Challenger – Labor").with_inner_size([1180.0, 900.0]).with_min_inner_size([900.0, 560.0]).with_active(shot.is_none() && !bench);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "Challenger Labor",
        options,
        Box::new(move |_| {
            let mut window = Window::new();
            let all = experiments(&mut window, chosen);
            Ok(Box::new(Lab { window, all, chosen, moving: false, frames: Frames::default(), frame: 0, shot, shooting: false, bench }))
        }),
    )
}
