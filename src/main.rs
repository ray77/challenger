// Challenger is a macOS app (Finder integration, AppKit, Launch Services).
#[cfg(not(target_os = "macos"))]
compile_error!("Challenger runs on macOS only.");

mod admin;
mod app;
mod apps;
mod compress;
mod desktop;
mod desktop_drop;
mod extract;
mod copyjob;
mod fsops;
mod i18n;
mod imageinfo;
mod mac;
mod remote;
mod textfile;
mod icons;
mod update;
mod volumes;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    // Developer tool: upload a release for the built-in update (see update.rs).
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).is_some_and(|a| a == "--publish-update") {
        if let Err(e) = update::publish(&argv[2..]) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // Mac menu bar and "About" use the process name: show "Challenger", not "challenger".
    {
        use objc2_foundation::{NSProcessInfo, NSString};
        // SAFETY: called once on the main thread before any UI exists.
        unsafe { NSProcessInfo::processInfo().setProcessName(&NSString::from_str("Challenger")) };
        // Receive folders that Finder / the Desktop opens with Challenger.
        mac::early_install();
    }
    let args: Vec<String> = std::env::args().collect();
    let mut screenshot: Option<PathBuf> = None;
    let mut start: Option<PathBuf> = None;
    // Login item (see mac::set_login_item): start without a window, in the background.
    let hidden = args.iter().any(|a| a == "--hidden");
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--screenshot" && i + 1 < args.len() {
            screenshot = Some(PathBuf::from(&args[i + 1]));
            i += 2;
            continue;
        }
        if !args[i].starts_with("--") {
            start = Some(PathBuf::from(&args[i]));
        }
        i += 1;
    }

    // Restore the last window size (not for screenshots, which use a fixed size).
    let saved_size = if screenshot.is_none() {
        app::load_settings()
            .get("window")
            .and_then(|v| v.split_once('x').map(|(w, h)| (w.parse::<f32>(), h.parse::<f32>())))
            .and_then(|(w, h)| Some([w.ok()?.max(640.0), h.ok()?.max(400.0)]))
    } else {
        // Test aid: CHALLENGER_SHOT_SIZE=WxH for a screenshot in another window size.
        std::env::var("CHALLENGER_SHOT_SIZE").ok().and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?])
        })
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Challenger")
        .with_inner_size(saved_size.unwrap_or([1180.0, 740.0]))
        .with_min_inner_size([640.0, 400.0])
        .with_icon(std::sync::Arc::new(app_icon()));

    let mut options = eframe::NativeOptions::default();
    if screenshot.is_some() || hidden {
        viewport = viewport.with_active(false);
        {
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    options.viewport = viewport;

    eframe::run_native(
        "Challenger",
        options,
        Box::new(move |cc| {
            app::ChallengerApp::setup(&cc.egui_ctx);
            let mut first = app::ChallengerApp::new(0, start, screenshot);
            first.start_hidden = hidden;
            Ok(Box::new(app::Windows::new(first)))
        }),
    )
}

/// The program's own icon (assets/icon.png), used for the window and the Dock / task bar.
fn app_icon() -> egui::IconData {
    let bytes = include_bytes!("../assets/icon.png");
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let img = img.to_rgba8();
            let (width, height) = img.dimensions();
            egui::IconData { rgba: img.into_raw(), width, height }
        }
        Err(_) => egui::IconData::default(),
    }
}

/// macOS: Challenger's icon for the Dock and the "About Challenger" panel.
pub fn set_mac_app_icon() {
    mac::install();
}
