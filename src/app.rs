//! egui window that renders the lyrics.

use crate::lrc;
use crate::search::SearchPanel;
use crate::worker::{Lyrics, State};
use eframe::egui::{self, Align, Color32, RichText};
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(0x1d, 0xd1, 0x9a);
const DIM: Color32 = Color32::from_gray(120);
const MANUAL_SCROLL_HOLD: Duration = Duration::from_secs(4);

pub struct LyricsApp {
    state: State,
    always_on_top: bool,
    /// User adjustment in ms; positive shows lyrics earlier.
    offset_ms: i64,
    last_line: Option<usize>,
    last_track: Option<(String, String)>,
    manual_scroll_at: Option<Instant>,
    search: SearchPanel,
}

impl LyricsApp {
    pub fn new(state: State) -> Self {
        Self {
            state,
            always_on_top: false,
            offset_ms: 0,
            last_line: None,
            last_track: None,
            manual_scroll_at: None,
            search: SearchPanel::new(),
        }
    }
}

impl eframe::App for LyricsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (now, lyrics, matched, media_error) = {
            let s = self.state.lock().unwrap();
            (s.now.clone(), s.lyrics.clone(), s.matched.clone(), s.media_error.clone())
        };

        let track = now.as_ref().map(|n| n.key());
        if track != self.last_track {
            self.last_track = track;
            self.last_line = None;
            self.manual_scroll_at = None;
        }

        // ---- header ----
        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(6.0);
            match &now {
                Some(np) => {
                    ui.label(RichText::new(&np.title).size(18.0).strong());
                    let mut sub = np.artist.clone();
                    if !np.album.is_empty() {
                        sub.push_str(" · ");
                        sub.push_str(&np.album);
                    }
                    ui.label(RichText::new(sub).color(DIM));
                    ui.horizontal(|ui| {
                        let pos = np.position_now();
                        let status = if np.playing { "▶" } else { "⏸" };
                        let total = np.duration.map(fmt).unwrap_or_else(|| "--:--".into());
                        ui.label(RichText::new(format!("{status} {} / {total}", fmt(pos))).color(DIM));
                        if let Some(m) = &matched {
                            ui.label(RichText::new(format!("· lrclib: {m}")).small().color(DIM));
                        }
                    });
                }
                None => {
                    ui.label(RichText::new("Nothing playing").size(18.0).strong());
                    ui.label(RichText::new("Start a song in Spotify, a browser, or any media app.").color(DIM));
                }
            }
            if let Some(e) = &media_error {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            ui.add_space(6.0);
        });

        // ---- manual search ----
        if self.search.open {
            egui::Panel::top("search").show(ui, |ui| {
                ui.add_space(4.0);
                if self.search.show(ui, &self.state, now.as_ref()) {
                    // New lyrics for the same track: re-centre on the current line.
                    self.last_line = None;
                    self.manual_scroll_at = None;
                }
                ui.add_space(4.0);
            });
        }

        // ---- footer controls ----
        egui::Panel::bottom("controls").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut self.always_on_top, "Always on top").changed() {
                    let level = if self.always_on_top {
                        egui::WindowLevel::AlwaysOnTop
                    } else {
                        egui::WindowLevel::Normal
                    };
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                }
                ui.separator();
                ui.label("Offset");
                if ui.small_button("−").on_hover_text("Lyrics later").clicked() {
                    self.offset_ms -= 250;
                }
                ui.label(format!("{:+.2}s", self.offset_ms as f64 / 1000.0));
                if ui.small_button("+").on_hover_text("Lyrics earlier").clicked() {
                    self.offset_ms += 250;
                }
                if self.offset_ms != 0 && ui.small_button("reset").clicked() {
                    self.offset_ms = 0;
                }
                ui.separator();
                if ui
                    .selectable_label(self.search.open, "Search…")
                    .on_hover_text("Wrong or missing lyrics? Search LRCLIB yourself")
                    .clicked()
                {
                    self.search.toggle(now.as_ref());
                }
            });
        });

        // ---- lyrics ----
        egui::CentralPanel::default().show(ui, |ui| match &lyrics {
            Lyrics::Idle => {}
            Lyrics::Loading => centered(ui, "Looking up lyrics…"),
            Lyrics::NotFound => centered(ui, "No lyrics found on LRCLIB for this track.\nTry Search… below."),
            Lyrics::Instrumental => centered(ui, "♪ Instrumental ♪"),
            Lyrics::Error(e) => centered(ui, &format!("Couldn't load lyrics:\n{e}\n\nRetrying shortly…")),
            Lyrics::Plain(text) => {
                ui.label(RichText::new("(unsynced lyrics)").small().color(DIM));
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.label(RichText::new(text).size(16.0));
                });
            }
            Lyrics::Synced(lines) => {
                let pos = now.as_ref().map(|n| n.position_now()).unwrap_or_default();
                let pos = shift(pos, self.offset_ms);
                let current = lrc::current_index(lines, pos);
                self.synced_view(ui, lines, current);
            }
        });

        // Keep the highlight moving while music plays.
        if now.as_ref().is_some_and(|n| n.playing) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }
}

impl LyricsApp {
    fn synced_view(&mut self, ui: &mut egui::Ui, lines: &[lrc::Line], current: Option<usize>) {
        // Pause auto-follow briefly when the user scrolls by hand.
        let scrolled = ui.input(|i| i.smooth_scroll_delta.y != 0.0);
        if scrolled && ui.rect_contains_pointer(ui.max_rect()) {
            self.manual_scroll_at = Some(Instant::now());
        }
        let follow = self.manual_scroll_at.is_none_or(|t| t.elapsed() > MANUAL_SCROLL_HOLD);
        let line_changed = current != self.last_line;

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height().min(200.0) * 0.5);
                for (i, line) in lines.iter().enumerate() {
                    let text = if line.text.is_empty() { "♪" } else { line.text.as_str() };
                    let is_current = Some(i) == current;
                    let rich = if is_current {
                        RichText::new(text).size(22.0).strong().color(ACCENT)
                    } else if current.is_some_and(|c| i < c) {
                        RichText::new(text).size(17.0).color(DIM)
                    } else {
                        RichText::new(text).size(17.0)
                    };
                    let resp = ui.add(egui::Label::new(rich).wrap());
                    ui.add_space(6.0);
                    if is_current && follow && (line_changed || self.manual_scroll_at.take().is_some()) {
                        resp.scroll_to_me(Some(Align::Center));
                    }
                }
                ui.add_space(200.0);
            });
        });
        self.last_line = current;
    }
}

fn centered(ui: &mut egui::Ui, text: &str) {
    ui.centered_and_justified(|ui| {
        ui.label(RichText::new(text).size(16.0).color(DIM));
    });
}

fn shift(pos: Duration, offset_ms: i64) -> Duration {
    if offset_ms >= 0 {
        pos + Duration::from_millis(offset_ms as u64)
    } else {
        pos.saturating_sub(Duration::from_millis((-offset_ms) as u64))
    }
}

fn fmt(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}
