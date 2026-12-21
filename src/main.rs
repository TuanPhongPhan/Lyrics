// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod lrc;
mod lrclib;
mod media;
mod search;
mod worker;

use std::sync::{Arc, Mutex};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Lyrics")
            .with_inner_size([440.0, 640.0])
            .with_min_inner_size([280.0, 240.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Lyrics",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(eframe::egui::Visuals::dark());
            let state = Arc::new(Mutex::new(worker::Shared::default()));
            worker::spawn(state.clone(), cc.egui_ctx.clone());
            Ok(Box::new(app::LyricsApp::new(state)))
        }),
    )
}
