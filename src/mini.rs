//! Mini mode: a borderless strip with the current and next line.

use crate::lrc;
use crate::lyrics_view::shift;
use crate::media::NowPlaying;
use crate::theme::{self, Palette, icon, lerp_color};
use crate::worker::Lyrics;
use eframe::egui::{
    self, Align, Color32, FontId, Label, Layout, RichText, Sense, TextureHandle, Vec2, ViewportCommand,
};

pub const SIZE: Vec2 = Vec2::new(520.0, 96.0);
/// Seconds for a new current line to fade up.
const FADE: f32 = 0.3;

pub enum MiniAction {
    None,
    Expand,
}

pub fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    lyrics: &Lyrics,
    now: Option<&NowPlaying>,
    offset_ms: i64,
    cover: Option<&TextureHandle>,
) -> MiniAction {
    let mut action = MiniAction::None;
    let rect = ui.max_rect();

    // Rounded, slightly see-through card filling the window.
    let fill = lerp_color(p.bg_top, p.bg_bottom, 0.35);
    let fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 235);
    ui.painter().rect_filled(rect, 14, fill);

    // Drag anywhere to move; double-click to go back to the full window.
    let bg = ui.interact(rect, ui.id().with("mini-drag"), Sense::click_and_drag());
    if bg.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if bg.double_clicked() {
        action = MiniAction::Expand;
    }

    let (index, first, second) = lines(lyrics, now, offset_ms);

    // Fade the top line up from the "next" colour whenever the current line changes.
    let ctx = ui.ctx().clone();
    let time = ctx.input(|i| i.time);
    let key = egui::Id::new("mini-line-change");
    let since = ctx.data_mut(|d| {
        let (last, at) = d.get_temp::<(Option<usize>, f64)>(key).unwrap_or((index, f64::NEG_INFINITY));
        if last != index {
            d.insert_temp(key, (index, time));
            time
        } else {
            d.insert_temp(key, (last, at));
            at
        }
    });
    let t = ((time - since) as f32 / FADE).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    let first_color = lerp_color(p.ink_next, p.ink, t * (2.0 - t));

    let inner = rect.shrink2(Vec2::new(16.0, 14.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.horizontal_centered(|ui| {
            if let Some(tex) = cover {
                ui.add(egui::Image::from_texture(tex).fit_to_exact_size(Vec2::splat(56.0)).corner_radius(8));
                ui.add_space(10.0);
            }
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 30.0);
                ui.add(
                    Label::new(RichText::new(first).font(FontId::new(21.0, theme::bold_family())).color(first_color))
                        .truncate()
                        .selectable(false),
                );
                ui.add(Label::new(RichText::new(second).size(15.0).color(p.ink_next)).truncate().selectable(false));
            });
        });
    });

    // Expand button, top right, only while the pointer is over the strip.
    if ui.rect_contains_pointer(rect) {
        let btn_rect = egui::Rect::from_min_size(rect.right_top() + Vec2::new(-34.0, 6.0), Vec2::splat(28.0));
        let resp = ui
            .scope_builder(egui::UiBuilder::new().max_rect(btn_rect).layout(Layout::top_down(Align::Center)), |ui| {
                ui.add(
                    egui::Button::new(RichText::new(icon::EXPAND).family(theme::icon_family()).size(13.0).color(p.ink))
                        .min_size(Vec2::splat(28.0))
                        .corner_radius(14),
                )
            })
            .inner
            .on_hover_text("Back to the full window");
        if resp.clicked() {
            action = MiniAction::Expand;
        }
    }
    action
}

/// Two lines of text to show (current and next lyric, or a status), plus the
/// current line's index when there is one.
fn lines(lyrics: &Lyrics, now: Option<&NowPlaying>, offset_ms: i64) -> (Option<usize>, String, String) {
    let Some(np) = now else {
        return (None, "Play something".into(), "Lyrics show up here.".into());
    };
    let track = || format!("{} by {}", np.title, np.artist);
    match lyrics {
        Lyrics::Synced(l) => {
            let i = lrc::current_index(l, shift(np.position_now(), offset_ms));
            let text = |i: usize| l.get(i).map(|x| if x.text.is_empty() { "♪".to_string() } else { x.text.clone() });
            match i {
                Some(i) => (Some(i), text(i).unwrap_or_default(), text(i + 1).unwrap_or_default()),
                None => (None, np.title.clone(), text(0).unwrap_or_default()),
            }
        }
        Lyrics::Plain(_) => (None, np.title.clone(), "Untimed lyrics: open the full window to read them.".into()),
        Lyrics::Loading => (None, np.title.clone(), "Finding lyrics…".into()),
        Lyrics::Instrumental => (None, np.title.clone(), "No words in this one.".into()),
        Lyrics::NotFound => (None, track(), "LRCLIB has no lyrics for this song.".into()),
        Lyrics::Error(_) => (None, track(), "Can't reach LRCLIB. Trying again soon.".into()),
        Lyrics::Idle => (None, track(), String::new()),
    }
}
