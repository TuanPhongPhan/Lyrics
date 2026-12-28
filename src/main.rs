// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod backdrop;
mod better_lyrics;
mod corner;
mod kana;
mod karaoke;
mod lrc;
mod lrclib;
mod lyrics_view;
mod media;
mod mini;
mod roman;
mod scroll;
mod search;
mod theme;
mod tray;
mod unison;
mod worker;

use std::sync::{Arc, Mutex};

/// Window and taskbar icon (the .exe icon itself is embedded by build.rs).
fn app_icon() -> eframe::egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("bundled icon decodes")
        .to_rgba8();
    eframe::egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

fn main() -> eframe::Result {
    let icon = app_icon();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Lyrics")
            .with_app_id("lyrics")
            .with_icon(icon.clone())
            .with_inner_size(app::DEFAULT_SIZE)
            .with_min_inner_size([280.0, 80.0])
            // Needed for mini mode's rounded corners; can't be switched on later.
            .with_transparent(true),
        // The app places its window itself, and always opens it at the same size.
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "Lyrics",
        options,
        Box::new(|cc| {
            theme::install_fonts(&cc.egui_ctx);
            cc.egui_ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
            let state = Arc::new(Mutex::new(worker::Shared::default()));
            let commands = worker::spawn(state.clone(), cc.egui_ctx.clone());
            let tray = tray::Tray::new(&cc.egui_ctx, &icon);
            Ok(Box::new(app::LyricsApp::new(cc, state, commands, tray)))
        }),
    )
}
