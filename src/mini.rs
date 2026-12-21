//! Mini mode: a borderless strip with the current and next line.

use crate::lrc;
use crate::lyrics_view::shift;
use crate::media::NowPlaying;
use crate::theme::{self, Palette, icon, lerp_color};
use crate::worker::Lyrics;
use eframe::egui::{
    self, Align, Color32, FontId, Galley, Layout, Painter, Rect, RichText, Sense, TextureHandle, Vec2,
    ViewportCommand,
    text::{LayoutJob, TextFormat, TextWrapping},
};
use std::sync::Arc;

pub const SIZE: Vec2 = Vec2::new(520.0, 96.0);
/// Seconds for the slide-up when the current line changes.
const SLIDE: f32 = 0.35;
const COVER: f32 = 56.0;
const GAP: f32 = 4.0;

/// State for the slide-up transition (kept in egui's temp memory).
#[derive(Clone)]
struct MiniAnim {
    index: Option<usize>,
    current: String,
    /// The line that is sliding out, while a transition runs.
    prev_current: Option<String>,
    since: f64,
}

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

    // Text area: right of the cover, leaving room for the expand button.
    let inner = rect.shrink2(Vec2::new(16.0, 14.0));
    let mut text_left = inner.left();
    if let Some(tex) = cover {
        let cover_rect = Rect::from_min_size(
            egui::pos2(inner.left(), inner.center().y - COVER / 2.0),
            Vec2::splat(COVER),
        );
        cover_image(tex, COVER).paint_at(ui, cover_rect);
        text_left = cover_rect.right() + 12.0;
    }
    let area = Rect::from_x_y_ranges(text_left..=inner.right() - 30.0, inner.y_range());
    let width = area.width().max(40.0);

    // Lay out: the current line always shows in full; the preview only if there's room.
    let painter = ui.painter_at(area);
    let (current, wrapped) = fit_current(&painter, &first, width);
    let next = (!wrapped && !second.is_empty()).then(|| preview(&painter, &second, width));
    let block_h = current.size().y + next.as_ref().map_or(0.0, |g| GAP + g.size().y);
    let top = area.center().y - block_h / 2.0;
    let next_y = top + current.size().y + GAP;

    // Slide-up transition when the current line changes.
    let ctx = ui.ctx().clone();
    let time = ctx.input(|i| i.time);
    let key = egui::Id::new("mini-anim");
    let anim = ctx.data_mut(|d| {
        let mut a = d.get_temp::<MiniAnim>(key).unwrap_or(MiniAnim {
            index,
            current: first.clone(),
            prev_current: None,
            since: f64::NEG_INFINITY,
        });
        if a.index != index {
            // Only slide between two lyric lines; a track change or status just swaps.
            a.prev_current = (a.index.is_some() && index.is_some()).then(|| a.current.clone());
            a.since = if a.prev_current.is_some() { time } else { f64::NEG_INFINITY };
            a.index = index;
        }
        a.current = first.clone();
        d.insert_temp(key, a.clone());
        a
    });
    let t = ((time - anim.since) as f32 / SLIDE).clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t) * (1.0 - t); // ease out
    if t < 1.0 {
        ctx.request_repaint();
    }
    let dy = next_y - top;

    if t < 1.0 {
        if let Some(prev) = &anim.prev_current {
            // Outgoing line moves up and fades away.
            let (old, _) = fit_current(&painter, prev, width);
            let y = top - dy * e;
            painter.galley_with_override_text_color(egui::pos2(area.left(), y), old, p.ink.gamma_multiply(1.0 - e));
        }
    }
    // New current line rises from where the preview was, brightening as it goes.
    let y = top + dy * (1.0 - e);
    painter.galley_with_override_text_color(egui::pos2(area.left(), y), current, lerp_color(p.ink_soft, p.ink, e));
    if let Some(next) = next {
        let y = next_y + dy * 0.5 * (1.0 - e);
        painter.galley_with_override_text_color(egui::pos2(area.left(), y), next, p.ink_soft.gamma_multiply(e));
    }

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

/// Lay out the current line so it is never cut off: shrink it on one row,
/// then wrap onto two rows, then (rarely) three small rows.
/// Returns the galley and whether it wrapped.
fn fit_current(painter: &Painter, text: &str, width: f32) -> (Arc<Galley>, bool) {
    let bold = |size: f32| FontId::new(size, theme::bold_family());
    for size in [21.0, 20.0, 19.0, 18.0, 17.0, 16.0] {
        let g = painter.layout_no_wrap(text.to_owned(), bold(size), Color32::WHITE);
        if g.size().x <= width {
            return (g, false);
        }
    }
    for size in [17.0, 16.0, 15.0, 14.0] {
        let g = painter.layout(text.to_owned(), bold(size), Color32::WHITE, width);
        if g.rows.len() <= 2 {
            return (g, true);
        }
    }
    (painter.layout(text.to_owned(), bold(13.0), Color32::WHITE, width), true)
}

/// The next-line preview: one row, ending in "…" if it's too long.
fn preview(painter: &Painter, text: &str, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        TextFormat::simple(FontId::proportional(15.0), Color32::WHITE),
    );
    job.wrap = TextWrapping { max_width: width, max_rows: 1, break_anywhere: false, ..Default::default() };
    painter.layout_job(job)
}

/// Cover art cropped to a centred square, so wide video thumbnails aren't squashed.
pub fn cover_image(tex: &TextureHandle, side: f32) -> egui::Image<'static> {
    let [w, h] = tex.size();
    egui::Image::from_texture(tex)
        .uv(square_uv(w as f32, h as f32))
        .fit_to_exact_size(Vec2::splat(side))
        .corner_radius(8)
}

/// UV rect of the largest centred square in a `w`x`h` image.
fn square_uv(w: f32, h: f32) -> Rect {
    if w <= 0.0 || h <= 0.0 {
        return Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let (ix, iy) = if w > h { ((1.0 - h / w) / 2.0, 0.0) } else { (0.0, (1.0 - w / h) / 2.0) };
    Rect::from_min_max(egui::pos2(ix, iy), egui::pos2(1.0 - ix, 1.0 - iy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_uv_crops_the_long_side() {
        let wide = square_uv(1280.0, 720.0);
        assert!((wide.min.x - 0.21875).abs() < 1e-6 && wide.min.y == 0.0);
        assert!((wide.max.x - 0.78125).abs() < 1e-6 && wide.max.y == 1.0);
        let sq = square_uv(300.0, 300.0);
        assert_eq!((sq.min, sq.max), (egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
        let tall = square_uv(500.0, 1000.0);
        assert!(tall.min.x == 0.0 && (tall.min.y - 0.25).abs() < 1e-6);
    }
}
