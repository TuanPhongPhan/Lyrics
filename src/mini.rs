//! Mini mode: a borderless strip with the current and next line.

use crate::app::blank_cover;
use crate::karaoke::{self, Clock, Edges, Look};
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
use std::time::Duration;

pub const SIZE: Vec2 = Vec2::new(520.0, 96.0);
/// Seconds for the slide-up when the current line changes.
const SLIDE: f32 = 0.35;
const COVER: f32 = 56.0;
const GAP: f32 = 4.0;
/// The card's corner radius; the progress line stays inside it.
const CORNER: f32 = 14.0;
/// Room around the text for the glow of sung words.
const GLOW_ROOM: f32 = 8.0;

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
    ui.painter().rect_filled(rect, CORNER, fill);

    // Song progress along the bottom edge, inset past the rounded corners.
    if let Some(frac) = now.and_then(NowPlaying::progress) {
        let line = Rect::from_x_y_ranges(
            rect.left() + CORNER..=rect.right() - CORNER,
            rect.bottom() - 4.0..=rect.bottom() - 2.0,
        );
        let track = Color32::from_rgba_unmultiplied(p.ink.r(), p.ink.g(), p.ink.b(), 22);
        ui.painter().rect_filled(line, 1, track);
        if frac > 0.0 {
            let mut done = line;
            done.set_width(line.width() * frac);
            ui.painter().rect_filled(done, 1, p.accent);
        }
    }

    // Drag anywhere to move; double-click to go back to the full window.
    let bg = ui.interact(rect, ui.id().with("mini-drag"), Sense::click_and_drag());
    if bg.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if bg.double_clicked() {
        action = MiniAction::Expand;
    }

    // The same smooth clock as the full view, so words sweep evenly.
    let playing = now.is_some_and(|n| n.playing);
    let reported = now.map(|n| n.position_now()).unwrap_or_default();
    let dt = ui.input(|i| i.unstable_dt) as f64;
    let shown_at = ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<Clock>(egui::Id::new("mini-clock")).step(reported.as_secs_f64(), dt, playing)
    });
    let pos = shift(Duration::from_secs_f64(shown_at.max(0.0)), offset_ms);
    let Shown { index, top, second } = shown(lyrics, now, pos);
    let first = top.plain_text();

    // Text area: right of the cover, leaving room for the expand button.
    let inner = rect.shrink2(Vec2::new(16.0, 14.0));
    let mut text_left = inner.left();
    if now.is_some() {
        let cover_rect = Rect::from_min_size(
            egui::pos2(inner.left(), inner.center().y - COVER / 2.0),
            Vec2::splat(COVER),
        );
        match cover {
            Some(tex) => cover_image(tex, COVER).paint_at(ui, cover_rect),
            None => blank_cover(ui, cover_rect, p),
        }
        text_left = cover_rect.right() + 12.0;
    }
    let area = Rect::from_x_y_ranges(text_left..=inner.right() - 30.0, inner.y_range());
    let width = area.width().max(40.0);

    // Lay out: the current line always shows in full; the preview only if there's room.
    let painter = ui.painter_at(area);
    let (current, wrapped) = fit_current(&painter, |size| top.job(size, p), width);
    let words = match &top {
        Top::Words(line) => Some(line.clone()),
        _ => None,
    };
    let dots = matches!(top, Top::Dots(_));
    if playing && words.is_some() {
        ui.ctx().request_repaint(); // the sweep moves every frame
    }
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
            let (old, _) = fit_current(&painter, |size| plain_job(prev, size), width);
            let y = top - dy * e;
            painter.galley_with_override_text_color(egui::pos2(area.left(), y), old, p.ink.gamma_multiply(1.0 - e));
        }
    }
    // New current line rises from where the preview was, brightening as it goes.
    let y = top + dy * (1.0 - e);
    if let Some(line) = words {
        let look = Look {
            size: current.job.sections.first().map_or(21.0, |s| s.format.font_id.size),
            rest: p.ink_soft,
            ink: p.ink,
            lit: 1.0,
            pos,
            start: line.time,
            edges: Edges { y: area.y_range(), top: 0.0, bottom: 0.0 },
        };
        let painter = ui.painter_at(area.expand(GLOW_ROOM));
        karaoke::paint(&painter, &current, &line.words, egui::pos2(area.left(), y), &look);
    } else if dots {
        // Gap dots keep their own colours.
        painter.galley(egui::pos2(area.left(), y), current, p.ink);
    } else {
        painter.galley_with_override_text_color(egui::pos2(area.left(), y), current, lerp_color(p.ink_soft, p.ink, e));
    }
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

/// What the top line of the strip shows.
enum Top {
    Text(String),
    /// Current line with word timings.
    Words(lrc::Line),
    /// Instrumental break, this far through.
    Dots(f32),
}

impl Top {
    fn plain_text(&self) -> String {
        match self {
            Top::Text(t) => t.clone(),
            Top::Words(line) => line.text.clone(),
            Top::Dots(_) => "● ● ●".into(),
        }
    }

    /// Layout at `size`; dots carry their own colours.
    fn job(&self, size: f32, p: &Palette) -> LayoutJob {
        let font = FontId::new(size, theme::bold_family());
        match self {
            Top::Text(t) => plain_job(t, size),
            Top::Words(line) => {
                plain_job(&line.words.iter().map(|w| w.text.as_str()).collect::<String>(), size)
            }
            Top::Dots(progress) => {
                let mut job = LayoutJob::default();
                for k in 0..3 {
                    let fill = (progress * 3.0 - k as f32).clamp(0.0, 1.0);
                    let sep = if k == 0 { "" } else { "  " };
                    job.append(sep, 0.0, TextFormat::simple(font.clone(), Color32::TRANSPARENT));
                    job.append("●", 0.0, TextFormat::simple(font.clone(), lerp_color(p.ink_sung, p.ink, fill)));
                }
                job
            }
        }
    }
}

fn plain_job(text: &str, size: f32) -> LayoutJob {
    LayoutJob::single_section(
        text.to_owned(),
        TextFormat::simple(FontId::new(size, theme::bold_family()), Color32::WHITE),
    )
}

struct Shown {
    /// Current row, when lyrics are synced.
    index: Option<usize>,
    top: Top,
    second: String,
}

/// What to show: the current row and the next lyric line, or a status.
fn shown(lyrics: &Lyrics, now: Option<&NowPlaying>, pos: Duration) -> Shown {
    let status = |top: String, second: &str| Shown { index: None, top: Top::Text(top), second: second.into() };
    let Some(np) = now else {
        return status("Play something".into(), "Lyrics show up here.");
    };
    let track = || format!("{} by {}", np.title, np.artist);
    match lyrics {
        Lyrics::Synced(lines) => {
            let rows = lrc::rows(lines);
            let current = lrc::current_row(&rows, pos);
            // Next row that is a lyric line.
            let next_line = |from: usize| {
                rows[from..]
                    .iter()
                    .find_map(|(_, r)| match r {
                        lrc::Row::Line(i) => Some(lines[*i].text.clone()),
                        lrc::Row::Gap { .. } => None,
                    })
                    .unwrap_or_default()
            };
            match current {
                Some(r) => {
                    let top = match rows[r].1 {
                        lrc::Row::Line(i) if !lines[i].words.is_empty() => Top::Words(lines[i].clone()),
                        lrc::Row::Line(i) => Top::Text(lines[i].text.clone()),
                        lrc::Row::Gap { start, end } => Top::Dots(lrc::gap_progress(start, end, pos)),
                    };
                    Shown { index: Some(r), top, second: next_line(r + 1) }
                }
                None => Shown { index: None, top: Top::Text(np.title.clone()), second: next_line(0) },
            }
        }
        Lyrics::Plain(_) => status(np.title.clone(), "Untimed lyrics: open the full window to read them."),
        Lyrics::Loading => status(np.title.clone(), "Finding lyrics…"),
        Lyrics::Instrumental => status(np.title.clone(), "No words in this one."),
        Lyrics::NotFound => status(track(), "No lyrics found for this song."),
        Lyrics::Error(_) => status(track(), "Can't reach LRCLIB. Trying again soon."),
        Lyrics::Idle => status(track(), ""),
    }
}

/// Lay out the current line so it is never cut off: shrink it on one row,
/// then wrap onto two rows, then (rarely) three small rows.
/// Returns the galley and whether it wrapped.
fn fit_current(painter: &Painter, job: impl Fn(f32) -> LayoutJob, width: f32) -> (Arc<Galley>, bool) {
    let layout = |size: f32, wrap: f32| {
        let mut j = job(size);
        j.wrap.max_width = wrap;
        painter.layout_job(j)
    };
    for size in [21.0, 20.0, 19.0, 18.0, 17.0, 16.0] {
        let g = layout(size, f32::INFINITY);
        if g.size().x <= width {
            return (g, false);
        }
    }
    for size in [17.0, 16.0, 15.0, 14.0] {
        let g = layout(size, width);
        if g.rows.len() <= 2 {
            return (g, true);
        }
    }
    (layout(13.0, width), true)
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
