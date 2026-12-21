//! Full-mode lyrics: the scrolling synced list, plain lyrics, and the empty states.

use crate::lrc;
use crate::media::NowPlaying;
use crate::theme::{self, Palette, lerp_color};
use crate::worker::{Command, Lyrics};
use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Label, Margin, RichText, Sense,
    scroll_area::ScrollBarVisibility,
    style::ScrollAnimation,
    text::{LayoutJob, TextFormat},
};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const MANUAL_SCROLL_HOLD: Duration = Duration::from_secs(4);
const SIDE: i8 = 22;
/// Every synced line uses one size; only its brightness changes.
const LINE_SIZE: f32 = 22.0;
/// Space between lyric lines; clearly bigger than the spacing inside a wrapped line.
const LINE_GAP: f32 = 26.0;
/// Row height for wrapped lines, as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.3;
/// Seconds for a line to fade up to full brightness (or back down).
const FADE: f32 = 0.3;
const TOP_PAD: f32 = 16.0;
/// Seconds for a word to brighten once it's sung.
const WORD_FADE: f32 = 0.15;
const DOT_RADIUS: f32 = 4.5;
const DOT_SPACING: f32 = 18.0;
/// How far below centre the reading position target extends, as a share of the view height.
const READING_SHIFT: f32 = 0.3;

#[derive(Default)]
pub struct LyricsView {
    /// Row that was current last frame.
    last_line: Option<usize>,
    manual_scroll_at: Option<Instant>,
    /// Scroll to the current line on the next frame.
    recenter: bool,
}

/// What the user asked for from inside the view.
pub enum ViewAction {
    None,
    OpenSearch,
}

impl LyricsView {
    /// Forget scroll state, e.g. on a track change or new lyrics.
    pub fn reset(&mut self) {
        *self = Self { recenter: true, ..Default::default() };
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        lyrics: &Lyrics,
        now: Option<&NowPlaying>,
        offset_ms: i64,
        p: &Palette,
        commands: &Sender<Command>,
    ) -> ViewAction {
        let mut action = ViewAction::None;
        match lyrics {
            Lyrics::Idle => message(
                ui,
                p,
                "Play something",
                "Lyrics show up here for whatever's playing in Spotify, your browser or any media app.",
            ),
            Lyrics::Loading => {
                let title = now.map(|n| n.title.as_str()).unwrap_or("this song");
                message(ui, p, &format!("Finding lyrics for {title}…"), "");
            }
            Lyrics::Instrumental => message(ui, p, "No words in this one.", "Enjoy the music."),
            Lyrics::NotFound => {
                message(ui, p, "LRCLIB has no lyrics for this song.", "Search for it by hand to pick the right match.");
                padded(ui, |ui| {
                    if ui.button(RichText::new("Search by hand").size(15.0)).clicked() {
                        action = ViewAction::OpenSearch;
                    }
                });
            }
            Lyrics::Error(e) => {
                message(ui, p, "Can't reach LRCLIB.", "Trying again in 15 seconds.");
                padded(ui, |ui| {
                    ui.label(RichText::new(e).size(12.0).color(p.ink_sung));
                });
            }
            Lyrics::Plain(text) => {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        padded(ui, |ui| {
                            ui.add_space(14.0);
                            ui.label(
                                RichText::new("These lyrics aren't timed, so they won't scroll along.")
                                    .size(13.0)
                                    .color(p.ink_sung),
                            );
                            ui.add_space(10.0);
                            ui.add(Label::new(RichText::new(text).size(17.0).line_height(Some(17.0 * 1.45)).color(p.ink)).wrap());
                            ui.add_space(40.0);
                        });
                    });
            }
            Lyrics::Synced(lines) => {
                let pos = shift(now.map(|n| n.position_now()).unwrap_or_default(), offset_ms);
                let playing = now.is_some_and(|n| n.playing);
                let can_seek = now.is_some_and(|n| n.can_seek);
                self.synced(ui, lines, pos, playing, can_seek, offset_ms, p, commands);
            }
        }
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn synced(
        &mut self,
        ui: &mut egui::Ui,
        lines: &[lrc::Line],
        pos: Duration,
        playing: bool,
        can_seek: bool,
        offset_ms: i64,
        p: &Palette,
        commands: &Sender<Command>,
    ) {
        let rows = lrc::rows(lines);
        let current = lrc::current_row(&rows, pos);

        // Pause auto-follow for a moment when the user scrolls by hand.
        let scrolled = ui.input(|i| i.smooth_scroll_delta.y != 0.0);
        if scrolled && ui.rect_contains_pointer(ui.max_rect()) {
            self.manual_scroll_at = Some(Instant::now());
        }
        if let Some(t) = self.manual_scroll_at {
            if t.elapsed() > MANUAL_SCROLL_HOLD {
                self.manual_scroll_at = None;
                self.recenter = true;
            } else {
                ui.ctx().request_repaint_after(MANUAL_SCROLL_HOLD - t.elapsed());
            }
        }
        if current != self.last_line {
            self.recenter = true;
            self.last_line = current;
        }
        let follow = self.manual_scroll_at.is_none();

        let view_h = ui.available_height();
        // Room below the last line so it can still reach the reading position.
        let bottom_pad = (view_h * 0.6).max(40.0);
        let width = ui.available_width() - 2.0 * SIDE as f32;
        let area = ui.max_rect();
        let out = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                padded(ui, |ui| {
                    ui.set_max_width(width);
                    // Small top gap: early lines stay at the top instead of being centred.
                    ui.add_space(TOP_PAD);
                    for (r, (_, row)) in rows.iter().enumerate() {
                        let is_current = Some(r) == current;
                        // The current row fades up; the previous one fades back down.
                        let lit = ui.ctx().animate_value_with_time(
                            ui.id().with(("lit", r)),
                            if is_current { 1.0 } else { 0.0 },
                            FADE,
                        );
                        let rest = if current.is_some_and(|c| r < c) { p.ink_sung } else { p.ink_next };

                        let resp = match *row {
                            lrc::Row::Line(i) => {
                                let line = &lines[i];
                                // Hover state from last frame, so the tint is known before drawing.
                                let id = ui.id().with(("line", r));
                                let hovered = can_seek && ui.ctx().read_response(id).is_some_and(|r| r.hovered());
                                let base = lerp_color(rest, p.ink, lit);
                                let color = if hovered { lerp_color(base, p.ink, 0.6) } else { base };

                                let label = if is_current && !line.words.is_empty() {
                                    Label::new(word_job(&line.words, pos, rest, p))
                                } else {
                                    Label::new(lyric_text(&line.text).color(color))
                                };
                                let rect = ui.add(label.wrap().selectable(false)).rect;
                                let sense = if can_seek { Sense::click() } else { Sense::hover() };
                                let mut resp = ui.interact(rect, id, sense);
                                if can_seek {
                                    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                    if resp.clicked() {
                                        let target = shift_back(line.time, offset_ms);
                                        let _ = commands.send(Command::Seek(target));
                                        self.manual_scroll_at = None;
                                        self.recenter = true;
                                    }
                                }
                                resp
                            }
                            lrc::Row::Gap { start, end } => {
                                let progress = if is_current { lrc::gap_progress(start, end, pos) } else { 0.0 };
                                let left = end.saturating_sub(pos).as_secs_f32();
                                if is_current && playing {
                                    ui.ctx().request_repaint(); // breathing animation
                                }
                                gap_dots(ui, width, progress, lit, left, p)
                            }
                        };
                        ui.add_space(LINE_GAP);

                        if is_current && follow && self.recenter {
                            self.recenter = false;
                            // Centre a rect that extends below the row, so the row
                            // itself rests about a third of the way down.
                            let mut target = resp.rect;
                            target.max.y += view_h * READING_SHIFT;
                            ui.scroll_to_rect_animation(
                                target,
                                Some(Align::Center),
                                ScrollAnimation::new(900.0, egui::Rangef::new(0.35, 0.45)),
                            );
                        }
                    }
                    ui.add_space(bottom_pad);
                });
            });
        // No top fade at the very top, so the first line isn't dimmed.
        fade_edges(ui, area, p, out.state.offset.y > 1.0);
    }
}

/// A lyric line in the list's font.
fn lyric_text(text: &str) -> RichText {
    RichText::new(text)
        .font(FontId::new(LINE_SIZE, theme::bold_family()))
        .line_height(Some(LINE_SIZE * LINE_HEIGHT))
}

/// The current line with word timings: each word brightens as it's sung.
fn word_job(words: &[lrc::Word], pos: Duration, rest: Color32, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    for w in words {
        let sung = (pos.saturating_sub(w.start).as_secs_f32() / WORD_FADE).clamp(0.0, 1.0);
        let sung = if pos < w.start { 0.0 } else { sung };
        let format = TextFormat {
            font_id: FontId::new(LINE_SIZE, theme::bold_family()),
            line_height: Some(LINE_SIZE * LINE_HEIGHT),
            color: lerp_color(rest, p.ink, sung),
            ..Default::default()
        };
        job.append(&w.text, 0.0, format);
    }
    job
}

/// Three dots for an instrumental break. While current they fill up one by one
/// with the break's progress and gently breathe; they fade out just before the
/// next line. The row is as tall as a lyric line, so nothing reflows.
fn gap_dots(ui: &mut egui::Ui, width: f32, progress: f32, lit: f32, secs_left: f32, p: &Palette) -> egui::Response {
    let height = LINE_SIZE * LINE_HEIGHT;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let time = ui.input(|i| i.time) as f32;
    let breathe = 1.0 + 0.08 * lit * (time * 2.5).sin();
    let fade_out = if lit > 0.0 { (secs_left / 0.3).clamp(0.0, 1.0) } else { 1.0 };
    let radius = DOT_RADIUS * breathe;
    for k in 0..3 {
        let fill = (progress * 3.0 - k as f32).clamp(0.0, 1.0);
        let on = lerp_color(p.ink_next, p.ink, fill);
        let color = lerp_color(p.ink_sung, on, lit).gamma_multiply(fade_out);
        let center = egui::pos2(rect.left() + DOT_RADIUS + k as f32 * DOT_SPACING, rect.center().y);
        ui.painter().circle_filled(center, radius, color);
    }
    resp
}

/// Soften where lines scroll under the header and off the bottom.
fn fade_edges(ui: &egui::Ui, area: egui::Rect, p: &Palette, top: bool) {
    const H: f32 = 36.0;
    let screen = ui.ctx().content_rect();
    // Background colour at a given y, matching the window gradient.
    let bg_at = |y: f32| {
        let t = ((y - screen.top()) / screen.height().max(1.0)).clamp(0.0, 1.0);
        lerp_color(p.bg_top, p.bg_bottom, t)
    };
    let clear = |c: Color32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 0);
    let band = |top: f32, solid_at_top: bool| {
        let rect = egui::Rect::from_x_y_ranges(area.x_range(), top..=top + H);
        let (a, b) = (bg_at(rect.top()), bg_at(rect.bottom()));
        let (ca, cb) = if solid_at_top { (a, clear(b)) } else { (clear(a), b) };
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.left_top(), ca);
        mesh.colored_vertex(rect.right_top(), ca);
        mesh.colored_vertex(rect.left_bottom(), cb);
        mesh.colored_vertex(rect.right_bottom(), cb);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        ui.painter().add(egui::Shape::mesh(mesh));
    };
    if top {
        band(area.top(), true);
    }
    band(area.bottom() - H, false);
}

/// Left-aligned block with the window's side margins.
fn padded<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .inner_margin(Margin { left: SIDE, right: SIDE, top: 0, bottom: 0 })
        .show(ui, add)
        .inner
}

/// Heading plus one line of help, placed a third of the way down.
fn message(ui: &mut egui::Ui, p: &Palette, heading: &str, body: &str) {
    ui.add_space((ui.available_height() * 0.3).max(16.0));
    padded(ui, |ui| {
        ui.set_max_width(380.0);
        ui.add(
            Label::new(RichText::new(heading).font(FontId::new(22.0, theme::bold_family())).color(p.ink))
                .wrap()
                .selectable(false),
        );
        if !body.is_empty() {
            ui.add_space(6.0);
            ui.add(Label::new(RichText::new(body).size(15.0).color(p.ink_soft)).wrap().selectable(false));
        }
        ui.add_space(14.0);
    });
}

/// Apply the user's timing offset (positive = lyrics earlier).
pub fn shift(pos: Duration, offset_ms: i64) -> Duration {
    if offset_ms >= 0 {
        pos + Duration::from_millis(offset_ms as u64)
    } else {
        pos.saturating_sub(Duration::from_millis((-offset_ms) as u64))
    }
}

/// Inverse of `shift`: the player position at which a lyric time is reached.
fn shift_back(time: Duration, offset_ms: i64) -> Duration {
    shift(time, -offset_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_round_trips() {
        let t = Duration::from_millis(10_000);
        for off in [-750, 0, 500] {
            assert_eq!(shift(shift_back(t, off), off), t);
        }
    }
}
