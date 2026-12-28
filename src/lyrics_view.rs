//! Full-mode lyrics: the scrolling synced list, plain lyrics, and the empty states.

use crate::karaoke::{self, Clock, Edges, Look};
use crate::lrc;
use crate::media::NowPlaying;
use crate::scroll::Scroller;
use crate::theme::{self, Palette, lerp_color};
use crate::worker::{Command, Lyrics};
use eframe::egui::{
    self, Color32, CursorIcon, FontFamily, FontId, Galley, Label, Margin, Painter, RichText, Sense, WidgetInfo, WidgetType,
    scroll_area::ScrollBarVisibility,
    text::{LayoutJob, TextFormat},
};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const MANUAL_SCROLL_HOLD: Duration = Duration::from_secs(4);
const SIDE: i8 = 22;
/// Space between lyric lines, in font sizes; clearly bigger than the spacing inside a wrapped line.
const LINE_GAP: f32 = 1.18;
/// Row height for wrapped lines, as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.3;
/// Seconds for a line to fade up to full brightness (or back down).
const FADE: f32 = 0.3;
const TOP_PAD: f32 = 16.0;
/// The list starts moving this long before the next line is sung.
const SCROLL_LEAD: Duration = Duration::from_millis(300);
/// Gap dots, in font sizes.
const DOT_RADIUS: f32 = 0.2;
const DOT_SPACING: f32 = 0.82;
/// Where the current line rests, as a share of the view height.
const READING_AT: f32 = 0.32;

/// How the synced list is set, which depends on the window's shape.
#[derive(Clone, Copy)]
pub struct Setting {
    pub font_size: f32,
    /// Start the first line at the reading position instead of at the top.
    pub start_low: bool,
    /// Height over which lines fade out at the top and bottom.
    pub fade: f32,
    /// Show how Chinese, Japanese and Korean lines are pronounced.
    pub roman: bool,
    /// How much larger than usual everything is, for fullscreen.
    pub scale: f32,
}

impl Setting {
    pub const NARROW: Self = Self { font_size: 22.0, start_low: false, fade: 36.0, roman: true, scale: 1.0 };

    /// Large lyrics beside a large cover, in a column this big.
    pub fn wide(column: egui::Vec2, scale: f32) -> Self {
        Self {
            font_size: (column.x / 14.0).clamp(28.0, 46.0 * scale).round(),
            start_low: true,
            fade: column.y * 0.14,
            roman: true,
            scale,
        }
    }
}

#[derive(Default)]
pub struct LyricsView {
    /// Row that was current last frame.
    last_line: Option<usize>,
    manual_scroll_at: Option<Instant>,
    /// Go back to the current line on the next frame.
    recenter: bool,
    /// False until the list has been placed once.
    placed: bool,
    scroller: Scroller,
    clock: Clock,
    last_frame: Option<f64>,
}

/// What the user asked for from inside the view.
pub enum ViewAction {
    None,
    OpenSearch,
}

impl LyricsView {
    /// Forget scroll state, e.g. on a track change or new lyrics.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        lyrics: &Lyrics,
        now: Option<&NowPlaying>,
        offset_ms: i64,
        setting: Setting,
        p: &Palette,
        commands: &Sender<Command>,
    ) -> ViewAction {
        let mut action = ViewAction::None;
        let scale = setting.scale;
        match lyrics {
            Lyrics::Idle => message(
                ui,
                p,
                scale,
                "Play something",
                "Lyrics show up here for whatever's playing in Spotify, your browser or any media app.",
            ),
            Lyrics::Loading => {
                let title = now.map(|n| n.title.as_str()).unwrap_or("this song");
                message(ui, p, scale, &format!("Finding lyrics for {title}…"), "");
            }
            Lyrics::Instrumental => message(ui, p, scale, "No words in this one.", "Enjoy the music."),
            Lyrics::NotFound => {
                message(ui, p, scale, "No lyrics found for this song.", "Search LRCLIB by hand to pick the right match.");
                padded(ui, |ui| {
                    if ui.button(RichText::new("Search by hand").size(15.0 * scale)).clicked() {
                        action = ViewAction::OpenSearch;
                    }
                });
            }
            Lyrics::Error(e) => {
                message(ui, p, scale, "Can't reach LRCLIB.", "Trying again in 15 seconds.");
                padded(ui, |ui| {
                    ui.label(RichText::new(e).size(12.0 * scale).color(p.ink_sung));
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
                                    .size(13.0 * scale)
                                    .color(p.ink_sung),
                            );
                            ui.add_space(10.0);
                            let size = 17.0 * scale;
                            ui.add(Label::new(RichText::new(text).size(size).line_height(Some(size * 1.45)).color(p.ink)).wrap());
                            ui.add_space(40.0);
                        });
                    });
            }
            Lyrics::Synced(lines) => {
                let playing = now.is_some_and(|n| n.playing);
                let time = ui.input(|i| i.time);
                let dt = time - self.last_frame.replace(time).unwrap_or(time);
                let reported = now.map(|n| n.position_now()).unwrap_or_default();
                let shown = self.clock.step(reported.as_secs_f64(), dt, playing);
                let pos = shift(Duration::from_secs_f64(shown.max(0.0)), offset_ms);
                let can_seek = now.is_some_and(|n| n.can_seek);
                self.synced(ui, lines, pos, playing, can_seek, offset_ms, setting, p, commands);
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
        setting: Setting,
        p: &Palette,
        commands: &Sender<Command>,
    ) {
        let rows = lrc::rows(lines);
        let current = lrc::current_row(&rows, pos);

        let ctx = ui.ctx().clone();
        let time = ui.input(|i| i.time);
        let area = ui.available_rect_before_wrap();
        let painter = ui.painter_at(area);
        let size = setting.font_size;
        let width = (area.width() - 2.0 * SIDE as f32).max(40.0);

        // Where each row goes, measured from the top of the list.
        let texts: Vec<Option<LineText>> = rows
            .iter()
            .map(|(_, row)| match *row {
                lrc::Row::Line(i) => Some(LineText::new(&painter, &lines[i], width, &setting)),
                lrc::Row::Gap { .. } => None,
            })
            .collect();
        let rest_at = (area.height() * READING_AT).round();
        let mut y = if setting.start_low { rest_at } else { TOP_PAD };
        let tops: Vec<f32> = texts
            .iter()
            .map(|t| {
                let top = y;
                y += t.as_ref().map_or(size * LINE_HEIGHT, LineText::height) + size * LINE_GAP;
                top
            })
            .collect();
        // Early lines stay at the top instead of scrolling to the reading position.
        let max_scroll = tops.last().map_or(0.0, |t| t - rest_at).max(0.0);
        let lead = lrc::current_row(&rows, pos + SCROLL_LEAD);
        let target = lead.map_or(0.0, |r| (tops[r] - rest_at).clamp(0.0, max_scroll)).round();

        // Scroll by wheel, touchpad or dragging; that pauses auto-follow for a moment.
        let drag = ui.interact(area, ui.id().with("lyrics-drag"), Sense::drag());
        let mut by = drag.drag_delta().y;
        if ui.rect_contains_pointer(area) {
            by += ui.input(|i| i.smooth_scroll_delta.y);
        }
        if by != 0.0 {
            self.manual_scroll_at = Some(Instant::now());
            let at = self.scroller.offset(lead.unwrap_or(0), time);
            self.scroller.snap((at - by).clamp(0.0, max_scroll));
        }
        if let Some(t) = self.manual_scroll_at {
            if t.elapsed() > MANUAL_SCROLL_HOLD {
                self.manual_scroll_at = None;
                self.recenter = true;
            } else {
                ctx.request_repaint_after(MANUAL_SCROLL_HOLD - t.elapsed());
            }
        }
        if lead != self.last_line {
            self.recenter = true;
            self.last_line = lead;
        }
        if self.manual_scroll_at.is_none() {
            if !self.placed {
                self.scroller.snap(target);
            } else if self.recenter {
                self.scroller.go(target, lead.unwrap_or(0), rows.len(), time);
            } else if self.scroller.target() != target {
                self.scroller.retarget(target); // the window was resized
            }
            self.placed = true;
            self.recenter = false;
        }

        // No top fade at the very top, so the first line isn't dimmed.
        let scrolled = (self.scroller.offset(0, time) / setting.fade).clamp(0.0, 1.0);
        let edges = Edges { y: area.y_range(), top: setting.fade * scrolled, bottom: setting.fade };

        for (r, (start, row)) in rows.iter().enumerate() {
            let is_current = Some(r) == current;
            // The current row fades up; the previous one fades back down.
            let lit =
                ctx.animate_value_with_time(ui.id().with(("lit", r)), if is_current { 1.0 } else { 0.0 }, FADE);
            let at = egui::pos2(area.left() + SIDE as f32, area.top() + tops[r] - self.scroller.offset(r, time));
            let height = texts[r].as_ref().map_or(size * LINE_HEIGHT, LineText::height);
            if at.y > area.bottom() || at.y + height < area.top() {
                continue;
            }
            let rest = if current.is_some_and(|c| r < c) { p.ink_sung } else { p.ink_next };

            match (*row, &texts[r]) {
                (lrc::Row::Line(i), Some(text)) => {
                    let line = &lines[i];
                    let rect = text.bounds(at).intersect(area);
                    let sense = if can_seek { Sense::click() } else { Sense::hover() };
                    let resp = ui.interact(rect, ui.id().with(("line", r)), sense);
                    let kind = if can_seek { WidgetType::Button } else { WidgetType::Label };
                    resp.widget_info(|| WidgetInfo::labeled(kind, true, &line.text));
                    let hovered = can_seek && resp.hovered();
                    if hovered {
                        ctx.set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        let _ = commands.send(Command::Seek(shift_back(line.time, offset_ms)));
                        self.manual_scroll_at = None;
                        self.recenter = true;
                    }
                    let look = Look {
                        size,
                        rest: if hovered { lerp_color(rest, p.ink, 0.6) } else { rest },
                        ink: p.ink,
                        lit,
                        pos,
                        start: *start,
                        edges,
                    };
                    text.paint(&painter, line, at, &look, p);
                }
                (lrc::Row::Gap { start, end }, _) => {
                    let dots = Dots {
                        progress: if is_current { lrc::gap_progress(start, end, pos) } else { 0.0 },
                        secs_left: end.saturating_sub(pos).as_secs_f32(),
                        lit,
                        size,
                        alpha: edges.alpha(at.y + height / 2.0),
                    };
                    dots.paint(&painter, egui::pos2(at.x, at.y + height / 2.0), time as f32, p);
                }
                _ => {}
            }
        }

        // Every frame counts while words sweep, dots breathe or lines move.
        let sweeping = current.is_some_and(|r| match rows[r].1 {
            lrc::Row::Line(i) => !lines[i].words.is_empty(),
            lrc::Row::Gap { .. } => true,
        });
        if (playing && sweeping) || self.scroller.moving(time) {
            ctx.request_repaint();
        }
    }
}

/// A lyric line, laid out, with its pronunciation in a pill under it.
struct LineText {
    main: Arc<Galley>,
    roman: Option<Pill>,
}

struct Pill {
    text: Arc<Galley>,
    font_size: f32,
    /// Distance from the line's top.
    top: f32,
    /// Space around the text.
    pad: egui::Vec2,
}

impl Pill {
    fn size(&self) -> egui::Vec2 {
        self.text.size() + 2.0 * self.pad
    }
}

impl LineText {
    fn new(painter: &Painter, line: &lrc::Line, width: f32, setting: &Setting) -> Self {
        let size = setting.font_size;
        let main = painter.layout_job(line_job(&line.text, &line.words, theme::bold_family(), size, width));
        let roman = line.roman.as_ref().filter(|_| setting.roman).map(|r| {
            let pad = egui::vec2(size * 0.28, size * 0.10).round();
            let font_size = (size * 0.5).round().max(13.0);
            let job = line_job(&r.text, &r.words, theme::strong_family(), font_size, width - 2.0 * pad.x);
            Pill { text: painter.layout_job(job), font_size, top: main.size().y + (size * 0.14).round(), pad }
        });
        Self { main, roman }
    }

    fn height(&self) -> f32 {
        self.roman.as_ref().map_or(self.main.size().y, |r| r.top + r.size().y)
    }

    /// Where the line can be hovered and clicked when it's drawn at `at`.
    fn bounds(&self, at: egui::Pos2) -> egui::Rect {
        let width = self.main.size().x.max(self.roman.as_ref().map_or(1.0, |r| r.size().x));
        egui::Rect::from_min_size(at, egui::vec2(width, self.height()))
    }

    fn paint(&self, painter: &Painter, line: &lrc::Line, at: egui::Pos2, look: &Look, p: &Palette) {
        karaoke::paint(painter, &self.main, &line.words, at, look);
        let (Some(pill), Some(roman)) = (&self.roman, &line.roman) else { return };
        let scale = karaoke::scale(look.lit);
        let top_left = at + egui::vec2(0.0, pill.top);
        // Shrinks to the left with its text.
        let (size, middle) = (pill.size() * scale, top_left.y + pill.size().y / 2.0);
        let rect = egui::Rect::from_min_size(egui::pos2(at.x, middle - size.y / 2.0), size);
        let alpha = look.edges.alpha(middle);
        let radius = (pill.font_size * 0.6).min(rect.height() / 2.0);
        let outline = egui::Stroke::new(1.0, p.ink.gamma_multiply(0.10 * alpha));
        painter.rect(rect, radius, p.ink.gamma_multiply(0.05 * alpha), outline, egui::StrokeKind::Inside);
        // Small text needs more contrast than the large line above it.
        let rest = if look.rest == p.ink_next { p.ink_soft } else { look.rest };
        let look = Look { size: pill.font_size, rest, ..*look };
        karaoke::paint(painter, &pill.text, &roman.words, top_left + egui::vec2(pill.pad.x * scale, pill.pad.y), &look);
    }
}

/// Text in the list's style, from its words if it has any. Colours are added when it's painted.
fn line_job(text: &str, words: &[lrc::Word], family: FontFamily, size: f32, width: f32) -> LayoutJob {
    let text = if words.is_empty() { text.to_owned() } else { words.iter().map(|w| w.text.as_str()).collect() };
    let format = TextFormat {
        font_id: FontId::new(size, family),
        line_height: Some(size * LINE_HEIGHT),
        color: Color32::WHITE,
        ..Default::default()
    };
    let mut job = LayoutJob::single_section(text, format);
    job.wrap.max_width = width;
    job
}

/// Three dots for an instrumental break. While current they fill up one by one
/// with the break's progress and gently breathe; they fade out just before the
/// next line. The row is as tall as a lyric line, so nothing reflows.
struct Dots {
    progress: f32,
    secs_left: f32,
    lit: f32,
    size: f32,
    alpha: f32,
}

impl Dots {
    fn paint(&self, painter: &Painter, left: egui::Pos2, time: f32, p: &Palette) {
        let breathe = 1.0 + 0.08 * self.lit * (time * 2.5).sin();
        let fade_out = if self.lit > 0.0 { (self.secs_left / 0.3).clamp(0.0, 1.0) } else { 1.0 };
        let radius = DOT_RADIUS * self.size;
        for k in 0..3 {
            let fill = (self.progress * 3.0 - k as f32).clamp(0.0, 1.0);
            let on = lerp_color(p.ink_next, p.ink, fill);
            let color = lerp_color(p.ink_sung, on, self.lit).gamma_multiply(fade_out * self.alpha);
            let center = left + egui::vec2(radius + k as f32 * DOT_SPACING * self.size, 0.0);
            painter.circle_filled(center, radius * breathe, color);
        }
    }
}

/// Left-aligned block with the window's side margins.
fn padded<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .inner_margin(Margin { left: SIDE, right: SIDE, top: 0, bottom: 0 })
        .show(ui, add)
        .inner
}

/// Heading plus one line of help, placed a third of the way down.
fn message(ui: &mut egui::Ui, p: &Palette, scale: f32, heading: &str, body: &str) {
    ui.add_space((ui.available_height() * 0.3).max(16.0));
    padded(ui, |ui| {
        ui.set_max_width(380.0 * scale);
        ui.add(
            Label::new(RichText::new(heading).font(FontId::new(22.0 * scale, theme::bold_family())).color(p.ink))
                .wrap()
                .selectable(false),
        );
        if !body.is_empty() {
            ui.add_space(6.0 * scale);
            ui.add(Label::new(RichText::new(body).size(15.0 * scale).color(p.ink_soft)).wrap().selectable(false));
        }
        ui.add_space(14.0 * scale);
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
