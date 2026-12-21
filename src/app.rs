//! The window: background, header, hover controls, settings, and mode switching.

use crate::lyrics_view::{LyricsView, ViewAction};
use crate::media::NowPlaying;
use crate::mini::{self, MiniAction};
use crate::search::SearchPanel;
use crate::theme::{self, Palette, ScriptFonts, icon, lerp_color};
use crate::tray::TrayEvent;
use crate::worker::{Command, Lyrics, State, TrackKey};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Label, Layout, Margin, Mesh, Popup, PopupCloseBehavior,
    RichText, Shape, TextureHandle, TextureOptions, Vec2, ViewportCommand, WindowLevel,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

const PALETTE_FADE: f64 = 0.6;
const CONTROLS_IDLE: f32 = 2.0;
const DEFAULT_SIZE: [f32; 2] = [440.0, 640.0];
const OFFSET_STEP: i64 = 250;

/// Saved between runs.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub always_on_top: bool,
    /// Timing fix per song ("artist\u{1f}title" → ms); positive shows lyrics earlier.
    pub offsets: HashMap<String, i64>,
    pub mini: bool,
    /// Full-window size to return to when leaving mini mode.
    pub full_size: [f32; 2],
    /// Full window's outer top-left position, to return to when leaving mini mode.
    pub full_pos: Option<[f32; 2]>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            always_on_top: false,
            offsets: HashMap::new(),
            mini: false,
            full_size: DEFAULT_SIZE,
            full_pos: None,
        }
    }
}

struct Snapshot {
    now: Option<NowPlaying>,
    lyrics: Lyrics,
    matched: Option<String>,
    media_error: Option<String>,
    cover: Option<Arc<egui::ColorImage>>,
    cover_version: u64,
    palette: Palette,
}

pub struct LyricsApp {
    state: State,
    commands: Sender<Command>,
    settings: Settings,
    /// Mode the window was last switched to (None until the first frame).
    applied_mini: Option<bool>,

    palette_from: Palette,
    palette_to: Palette,
    palette_since: f64,
    shown: Palette,
    visuals_for: Option<Palette>,

    cover_tex: Option<TextureHandle>,
    cover_version: u64,

    view: LyricsView,
    search: SearchPanel,
    fonts: ScriptFonts,
    fonts_checked: Option<(TrackKey, usize)>,
    last_track: Option<TrackKey>,
    /// Whether "Start with Windows" is on (read from the registry).
    autostart: bool,
    tray: Option<crate::tray::Tray>,
    /// False while hidden to the tray.
    visible: bool,
}

impl LyricsApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: State,
        commands: Sender<Command>,
        tray: Option<crate::tray::Tray>,
    ) -> Self {
        let settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_default();
        let dusk = Palette::dusk();
        Self {
            state,
            commands,
            settings,
            applied_mini: None,
            palette_from: dusk,
            palette_to: dusk,
            palette_since: 0.0,
            shown: dusk,
            visuals_for: None,
            cover_tex: None,
            cover_version: u64::MAX,
            view: LyricsView::default(),
            search: SearchPanel::new(),
            fonts: ScriptFonts::default(),
            fonts_checked: None,
            last_track: None,
            autostart: crate::autostart::is_enabled(),
            tray,
            visible: true,
        }
    }

    fn snapshot(&self) -> Snapshot {
        let s = self.state.lock().unwrap();
        Snapshot {
            now: s.now.clone(),
            lyrics: s.lyrics.clone(),
            matched: s.matched.clone(),
            media_error: s.media_error.clone(),
            cover: s.cover.clone(),
            cover_version: s.cover_version,
            palette: s.palette,
        }
    }

    /// Blend toward the latest palette and keep egui's widget colours in step.
    fn update_palette(&mut self, ctx: &egui::Context, target: Palette) {
        let time = ctx.input(|i| i.time);
        if target != self.palette_to {
            self.palette_from = self.shown;
            self.palette_to = target;
            self.palette_since = time;
        }
        let t = ((time - self.palette_since) / PALETTE_FADE).clamp(0.0, 1.0) as f32;
        let eased = t * t * (3.0 - 2.0 * t);
        self.shown = Palette::lerp(&self.palette_from, &self.palette_to, eased);
        if t < 1.0 {
            ctx.request_repaint();
        }
        if self.visuals_for != Some(self.shown) {
            theme::apply_visuals(ctx, &self.shown);
            self.visuals_for = Some(self.shown);
        }
    }

    fn update_cover(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if snap.cover_version != self.cover_version {
            self.cover_version = snap.cover_version;
            self.cover_tex = snap
                .cover
                .as_ref()
                .map(|img| ctx.load_texture("cover", (**img).clone(), TextureOptions::LINEAR));
        }
    }

    /// Load extra fonts when the title or lyrics use Korean, Japanese, Chinese, etc.
    fn update_fonts(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(np) = &snap.now else { return };
        let mut text = format!("{} {} {}", np.title, np.artist, np.album);
        match &snap.lyrics {
            Lyrics::Synced(lines) => lines.iter().for_each(|l| text.push_str(&l.text)),
            Lyrics::Plain(p) => text.push_str(p),
            _ => {}
        }
        let sig = (np.key(), text.len());
        if self.fonts_checked.as_ref() != Some(&sig) {
            self.fonts.ensure(ctx, &theme::detect_scripts(&text));
            self.fonts_checked = Some(sig);
        }
    }

    fn set_mini(&mut self, ctx: &egui::Context, mini: bool) {
        if self.applied_mini == Some(mini) {
            return;
        }
        self.settings.mini = mini;
        self.applied_mini = Some(mini);
        ctx.send_viewport_cmd(ViewportCommand::Decorations(!mini));
        let size = if mini { mini::SIZE } else { Vec2::from(self.settings.full_size) };
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(ViewportCommand::Resizable(!mini));
        // Picture-in-picture: mini goes to the bottom-right corner, full goes back to where it was.
        let pos = if mini {
            crate::corner::bottom_right(ctx, mini::SIZE)
        } else {
            self.settings.full_pos.map(egui::Pos2::from)
        };
        if let Some(pos) = pos {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
        }
        self.apply_level(ctx);
    }

    /// Timing fix for the current song (0 if none).
    fn offset(&self, now: Option<&NowPlaying>) -> i64 {
        now.and_then(|n| self.settings.offsets.get(&offset_key(n)).copied()).unwrap_or(0)
    }

    fn nudge_offset(&mut self, now: Option<&NowPlaying>, delta: i64) {
        let Some(n) = now else { return };
        let key = offset_key(n);
        let value = self.settings.offsets.get(&key).copied().unwrap_or(0) + delta;
        if value == 0 {
            self.settings.offsets.remove(&key);
        } else {
            self.settings.offsets.insert(key, value);
        }
    }

    /// Hide to the tray (also removes the taskbar button) or bring back.
    fn set_visible(&mut self, ctx: &egui::Context, visible: bool) {
        self.visible = visible;
        ctx.send_viewport_cmd(ViewportCommand::Visible(visible));
        if visible {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
    }

    /// Act on tray-menu clicks and global shortcuts, and keep the tray menu current.
    fn handle_tray(&mut self, ctx: &egui::Context) {
        let Some(tray) = &self.tray else { return };
        let events: Vec<TrayEvent> = std::iter::from_fn(|| tray.poll()).collect();
        for event in events {
            match event {
                TrayEvent::ToggleVisible => self.set_visible(ctx, !self.visible),
                TrayEvent::ToggleMini => {
                    if !self.visible {
                        self.set_visible(ctx, true);
                    }
                    let mini = !self.settings.mini;
                    self.set_mini(ctx, mini);
                }
                TrayEvent::ToggleOnTop => {
                    self.settings.always_on_top = !self.settings.always_on_top;
                    self.apply_level(ctx);
                }
                TrayEvent::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
        let tooltip = match &self.state.lock().unwrap().now {
            Some(n) if !n.artist.is_empty() => format!("{} by {}", n.title, n.artist),
            Some(n) => n.title.clone(),
            None => "Lyrics".to_owned(),
        };
        let (visible, mini, on_top) = (self.visible, self.settings.mini, self.settings.always_on_top);
        if let Some(tray) = &mut self.tray {
            tray.sync(visible, mini, on_top, &tooltip);
        }
    }

    fn apply_level(&self, ctx: &egui::Context) {
        let on_top = self.settings.mini || self.settings.always_on_top;
        let level = if on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }
}

impl eframe::App for LyricsApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_tray(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let snap = self.snapshot();

        if self.applied_mini.is_none() {
            let mini = self.settings.mini;
            self.set_mini(&ctx, mini);
        }

        let track = snap.now.as_ref().map(|n| n.key());
        if track != self.last_track {
            self.last_track = track;
            self.view.reset();
        }
        self.update_palette(&ctx, snap.palette);
        self.update_cover(&ctx, &snap);
        self.update_fonts(&ctx, &snap);
        let p = self.shown;

        if self.settings.mini {
            let action = mini::show(
                ui,
                &p,
                &snap.lyrics,
                snap.now.as_ref(),
                self.offset(snap.now.as_ref()),
                self.cover_tex.as_ref(),
            );
            if let MiniAction::Expand = action {
                self.set_mini(&ctx, false);
            }
        } else {
            // Track the full window's size and position so leaving mini mode
            // (or the next launch) puts it back.
            if self.applied_mini == Some(false) {
                let (inner, outer) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
                if let Some(r) = inner {
                    // Skip the frames where the window is still mini-sized.
                    if r.width() > mini::SIZE.x || r.height() > mini::SIZE.y {
                        self.settings.full_size = [r.width(), r.height()];
                        if let Some(o) = outer {
                            self.settings.full_pos = Some([o.min.x, o.min.y]);
                        }
                    }
                }
            }
            paint_gradient(ui, &p);
            self.full(ui, &snap, &p);
        }

        // Keep the highlight moving while music plays.
        if snap.now.as_ref().is_some_and(|n| n.playing) {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Fully transparent so mini mode's rounded corners show the desktop.
        [0.0; 4]
    }
}

impl LyricsApp {
    fn full(&mut self, ui: &mut egui::Ui, snap: &Snapshot, p: &Palette) {
        let ctx = ui.ctx().clone();

        // ---- header: cover, title, artist, progress ----
        egui::Panel::top("header")
            .frame(egui::Frame::NONE.inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 0 }))
            .show(ui, |ui| {
                header(ui, snap, p, self.cover_tex.as_ref());
                ui.add_space(14.0);
                progress_line(ui, snap.now.as_ref(), p);
            });

        // ---- manual search ----
        if self.search.open {
            egui::Panel::top("search")
                .frame(egui::Frame::NONE.inner_margin(Margin::symmetric(20, 10)))
                .show(ui, |ui| {
                    if self.search.show(ui, &self.state, snap.now.as_ref()) {
                        self.view.reset();
                    }
                });
        }

        // ---- lyrics ----
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if let Some(e) = &snap.media_error {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        ui.colored_label(Color32::from_rgb(0xff, 0x9e, 0x9e), e);
                    });
                }
                let action = self.view.show(
                    ui,
                    &snap.lyrics,
                    snap.now.as_ref(),
                    self.offset(snap.now.as_ref()),
                    p,
                    &self.commands,
                );
                if let ViewAction::OpenSearch = action {
                    if !self.search.open {
                        self.search.toggle(snap.now.as_ref());
                    }
                }
            });

        self.controls(&ctx, snap, p);
    }

    /// Floating control pill, bottom right. Fades in while the pointer moves over the window.
    fn controls(&mut self, ctx: &egui::Context, snap: &Snapshot, p: &Palette) {
        let settings_id = egui::Id::new("settings-popup");
        let popup_open = Popup::is_id_open(ctx, settings_id);
        let active = ctx.input(|i| i.pointer.has_pointer() && i.pointer.time_since_last_movement() < CONTROLS_IDLE);
        let target = if active || popup_open || self.search.open { 1.0 } else { 0.0 };
        let opacity = ctx.animate_value_with_time(egui::Id::new("controls-opacity"), target, 0.2);
        if target > 0.0 && !popup_open && !self.search.open {
            ctx.request_repaint_after(Duration::from_secs_f32(CONTROLS_IDLE));
        }
        if opacity <= 0.01 {
            return;
        }

        egui::Area::new(egui::Id::new("controls"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-14.0, -14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                let pill = lerp_color(p.bg_bottom, p.bg_top, 0.3);
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(pill.r(), pill.g(), pill.b(), 225))
                    .corner_radius(20)
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let has_track = snap.now.is_some();
                            let playing = snap.now.as_ref().is_some_and(|n| n.playing);

                            if icon_button(ui, icon::PREVIOUS, "Previous song", false, has_track, p).clicked() {
                                let _ = self.commands.send(Command::Previous);
                            }
                            let (pp, tip) = if playing { (icon::PAUSE, "Pause") } else { (icon::PLAY, "Play") };
                            if icon_button(ui, pp, tip, false, has_track, p).clicked() {
                                let _ = self.commands.send(Command::PlayPause);
                            }
                            if icon_button(ui, icon::NEXT, "Next song", false, has_track, p).clicked() {
                                let _ = self.commands.send(Command::Next);
                            }
                            ui.add_space(8.0);

                            if icon_button(ui, icon::SEARCH, "Search lyrics by hand", self.search.open, true, p)
                                .clicked()
                            {
                                self.search.toggle(snap.now.as_ref());
                            }
                            let on_top = self.settings.always_on_top;
                            let (pin, tip) = if on_top {
                                (icon::PINNED, "Stop keeping on top")
                            } else {
                                (icon::PIN, "Keep on top of other windows")
                            };
                            if icon_button(ui, pin, tip, on_top, true, p).clicked() {
                                self.settings.always_on_top = !on_top;
                                self.apply_level(ctx);
                            }
                            if icon_button(ui, icon::MINI, "Switch to mini mode", false, true, p).clicked() {
                                self.set_mini(ctx, true);
                            }
                            let gear = icon_button(ui, icon::SETTINGS, "Settings", popup_open, true, p);
                            Popup::menu(&gear)
                                .id(settings_id)
                                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                                .align(egui::RectAlign::TOP_END)
                                .show(|ui| self.settings_menu(ui, p, snap.now.as_ref()));
                        });
                    });
            });
    }

    fn settings_menu(&mut self, ui: &mut egui::Ui, p: &Palette, now: Option<&NowPlaying>) {
        ui.set_min_width(220.0);
        ui.add_space(4.0);
        ui.label(RichText::new("Timing for this song").color(p.ink));
        let offset = self.offset(now);
        ui.add_enabled_ui(now.is_some(), |ui| {
            ui.horizontal(|ui| {
                if ui.button("−").on_hover_text("Show lyrics later").clicked() {
                    self.nudge_offset(now, -OFFSET_STEP);
                }
                let secs = offset as f64 / 1000.0;
                let text = match offset {
                    0 => "In sync".to_string(),
                    x if x > 0 => format!("{secs:.2}s earlier"),
                    _ => format!("{:.2}s later", -secs),
                };
                ui.add_sized([110.0, 20.0], Label::new(RichText::new(text).color(p.ink_soft)));
                if ui.button("+").on_hover_text("Show lyrics earlier").clicked() {
                    self.nudge_offset(now, OFFSET_STEP);
                }
            });
            if offset != 0 && ui.small_button("Reset timing").clicked() {
                self.nudge_offset(now, -offset);
            }
        });
        ui.separator();
        if ui.checkbox(&mut self.settings.always_on_top, "Keep on top").changed() {
            self.apply_level(ui.ctx());
        }
        let mut autostart = self.autostart;
        if ui
            .checkbox(&mut autostart, "Start with Windows")
            .on_hover_text("Open Lyrics automatically when you sign in")
            .changed()
        {
            let _ = crate::autostart::set(autostart);
            self.autostart = crate::autostart::is_enabled();
        }
        if ui.button("Switch to mini mode").clicked() {
            Popup::close_id(ui.ctx(), egui::Id::new("settings-popup"));
            self.set_mini(ui.ctx(), true);
        }
    }
}

fn header(ui: &mut egui::Ui, snap: &Snapshot, p: &Palette, cover: Option<&TextureHandle>) {
    ui.horizontal(|ui| {
        let size = Vec2::splat(56.0);
        match cover {
            Some(tex) => {
                ui.add(mini::cover_image(tex, size.x));
            }
            None => {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let fill = Color32::from_rgba_unmultiplied(p.ink.r(), p.ink.g(), p.ink.b(), 18);
                ui.painter().rect_filled(rect, 8, fill);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, "♪", FontId::proportional(24.0), p.ink_sung);
            }
        }
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.add_space(4.0);
            let (title, artist) = match &snap.now {
                Some(np) => (np.title.as_str(), np.artist.as_str()),
                None => ("Nothing playing", ""),
            };
            let title_resp = ui.add(
                Label::new(RichText::new(title).font(FontId::new(20.0, theme::title_family())).color(p.ink))
                    .truncate()
                    .selectable(false),
            );
            if let Some(m) = &snap.matched {
                title_resp.on_hover_text(format!("Lyrics from LRCLIB: {m}"));
            }
            ui.horizontal(|ui| {
                ui.add(Label::new(RichText::new(artist).size(14.0).color(p.ink_soft)).truncate().selectable(false));
                if let Some(np) = &snap.now {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let total = np.duration.map(fmt).unwrap_or_else(|| "–:––".into());
                        let text = format!("{} / {total}", fmt(np.position_now()));
                        ui.label(RichText::new(text).size(12.5).color(p.ink_sung));
                    });
                }
            });
        });
    });
}

/// Thin line under the header showing how far into the song we are.
fn progress_line(ui: &mut egui::Ui, now: Option<&NowPlaying>, p: &Palette) {
    let full = ui.max_rect();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), egui::Sense::hover());
    // Span the whole window width, past the header margins.
    let rect = egui::Rect::from_x_y_ranges(full.left() - 20.0..=full.right() + 20.0, rect.y_range());
    let track = Color32::from_rgba_unmultiplied(p.ink.r(), p.ink.g(), p.ink.b(), 22);
    ui.painter().rect_filled(rect, 0, track);
    let frac = now
        .and_then(|n| n.duration.map(|d| (n.position_now().as_secs_f32() / d.as_secs_f32().max(1.0)).clamp(0.0, 1.0)))
        .unwrap_or(0.0);
    if frac > 0.0 {
        let mut done = rect;
        done.set_width(rect.width() * frac);
        ui.painter().rect_filled(done, 0, p.accent);
    }
}

fn icon_button(ui: &mut egui::Ui, glyph: &str, tip: &str, active: bool, enabled: bool, p: &Palette) -> egui::Response {
    let color = if active { p.accent } else { p.ink };
    let button = egui::Button::new(RichText::new(glyph).family(theme::icon_family()).size(15.0).color(color))
        .min_size(Vec2::splat(32.0))
        .corner_radius(16)
        .frame_when_inactive(false);
    ui.add_enabled(enabled, button).on_hover_text(tip)
}

/// Vertical gradient from `bg_top` to `bg_bottom` behind everything.
fn paint_gradient(ui: &egui::Ui, p: &Palette) {
    let rect = ui.ctx().content_rect();
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), p.bg_top);
    mesh.colored_vertex(rect.right_top(), p.bg_top);
    mesh.colored_vertex(rect.left_bottom(), p.bg_bottom);
    mesh.colored_vertex(rect.right_bottom(), p.bg_bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ui.ctx().layer_painter(egui::LayerId::background()).add(Shape::mesh(mesh));
}

/// Key for per-song settings.
fn offset_key(n: &NowPlaying) -> String {
    format!("{}\u{1f}{}", n.artist, n.title)
}

fn fmt(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}
