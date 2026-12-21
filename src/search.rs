//! Manual LRCLIB search: for when the automatic match is wrong or missing.

use crate::lrclib::{Client, Record};
use crate::media::NowPlaying;
use crate::worker::{self, State};
use eframe::egui::{self, Color32, Key, RichText};
use std::sync::{Arc, Mutex};

type Results = Result<Vec<Record>, String>;

pub struct SearchPanel {
    pub open: bool,
    query: String,
    focus: bool,
    client: Arc<Client>,
    /// Slot the background search writes into. Replaced on each search,
    /// so results of an older, slower search are ignored.
    pending: Option<Arc<Mutex<Option<Results>>>>,
    results: Option<Results>,
}

impl SearchPanel {
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            focus: false,
            client: Arc::new(Client::new()),
            pending: None,
            results: None,
        }
    }

    /// Open the panel, prefilled with the current track.
    pub fn toggle(&mut self, now: Option<&NowPlaying>) {
        self.open = !self.open;
        if self.open {
            if let Some(np) = now {
                self.query = format!("{} {}", np.artist, crate::lrclib::clean_title(&np.title))
                    .trim()
                    .to_string();
            }
            self.results = None;
            self.focus = true;
        }
    }

    /// Draws the panel. Returns true when the user picked a result.
    pub fn show(&mut self, ui: &mut egui::Ui, state: &State, now: Option<&NowPlaying>) -> bool {
        self.poll();
        let mut picked = false;

        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Artist and song title")
                    .desired_width(ui.available_width() - 120.0),
            );
            if std::mem::take(&mut self.focus) {
                edit.request_focus();
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button("Search").clicked() || enter) && !self.query.trim().is_empty() {
                self.start(ui.ctx().clone());
            }
            if ui.button("Close").clicked() {
                self.open = false;
            }
        });

        if self.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Searching…");
            });
        }

        match &self.results {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            Some(Ok(list)) if list.is_empty() => {
                ui.label(RichText::new("No results. Try fewer words.").color(Color32::GRAY));
            }
            Some(Ok(list)) => {
                let can_pick = now.is_some();
                let mut choice = None;
                egui::ScrollArea::vertical()
                    .id_salt("search_results")
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for r in list {
                            ui.push_id(r.id, |ui| {
                                let resp = ui
                                    .add_enabled(can_pick, egui::Button::selectable(false, row_text(r)))
                                    .on_disabled_hover_text("Play a track first");
                                if resp.clicked() {
                                    choice = Some(r.clone());
                                }
                            });
                        }
                    });
                if let (Some(r), Some(np)) = (choice, now) {
                    apply(state, np, r);
                    self.open = false;
                    picked = true;
                }
            }
        }
        picked
    }

    fn start(&mut self, ctx: egui::Context) {
        let slot = Arc::new(Mutex::new(None));
        self.pending = Some(slot.clone());
        self.results = None;
        let client = self.client.clone();
        let query = self.query.clone();
        std::thread::spawn(move || {
            let res = client.search_text(&query);
            *slot.lock().unwrap() = Some(res);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let done = self
            .pending
            .as_ref()
            .and_then(|slot| slot.lock().unwrap().take());
        if let Some(res) = done {
            self.results = Some(res);
            self.pending = None;
        }
    }
}

/// Use `r` for the current track, now and whenever it plays again this session.
fn apply(state: &State, np: &NowPlaying, r: Record) {
    let matched = Some(format!("{} — {}", r.artist_name, r.track_name));
    let found = (worker::to_lyrics(r), matched);
    let mut s = state.lock().unwrap();
    s.cache.insert(np.key(), found.clone());
    s.lyrics = found.0;
    s.matched = found.1;
}

fn row_text(r: &Record) -> String {
    let kind = if r.instrumental {
        "instrumental"
    } else if r.synced_lyrics.is_some() {
        "synced"
    } else if r.plain_lyrics.is_some() {
        "plain"
    } else {
        "no lyrics"
    };
    let secs = r.duration.round() as u64;
    let mut s = format!("{} — {}", r.artist_name, r.track_name);
    if let Some(album) = r.album_name.as_deref().filter(|a| !a.is_empty()) {
        s.push_str(&format!(" · {album}"));
    }
    s.push_str(&format!("  ({}:{:02}, {kind})", secs / 60, secs % 60));
    s
}
