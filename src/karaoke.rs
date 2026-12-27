//! Draws a lyric line karaoke style: light sweeps through each word, letters lift as they
//! light up, and fresh words glow. egui lays text out as one quad per letter; this moves
//! and recolours those quads.

use crate::lrc::Word;
use crate::theme::lerp_color;
use eframe::egui::{
    Color32, Galley, Painter, Pos2, Rangef, Rect, Shape, Vec2,
    epaint::{TextShape, Vertex},
    emath::GuiRounding as _,
    pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;

/// Width of the sweep's soft edge, in font sizes.
const SOFT: f32 = 0.9;
/// A word's sweep runs on this many seconds into the next, so the light never stops between words.
const TAIL: f32 = 0.12;
/// How far lit letters lift, in font sizes.
const LIFT: f32 = 0.045;
/// Seconds for a word's glow to die down after it's sung.
const GLOW_SECS: f32 = 0.9;
/// Glow radius, in font sizes.
const GLOW_RADIUS: f32 = 0.24;
/// Rings of faint copies that add up to the glow: (radius share, copies, opacity each).
const GLOW_RINGS: [(f32, usize, f32); 3] = [(0.3, 6, 0.050), (0.65, 10, 0.028), (1.0, 14, 0.014)];
/// A line that isn't sung is drawn slightly smaller.
const REST_SCALE: f32 = 0.96;

/// The playback position as shown: smooth, although players report theirs in small jumps.
#[derive(Clone, Default)]
pub struct Clock {
    shown: Option<f64>,
}

impl Clock {
    /// Advance by `dt` seconds towards the reported position. Small differences are
    /// made up by running a little fast or slow, never backwards; big ones are seeks.
    pub fn step(&mut self, reported: f64, dt: f64, playing: bool) -> f64 {
        let next = match self.shown {
            Some(shown) if playing => {
                let off = reported - (shown + dt);
                if off.abs() > 0.4 { reported } else { shown + dt * (1.0 + (off * 4.0).clamp(-0.5, 0.5)) }
            }
            _ => reported,
        };
        self.shown = Some(next);
        next
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed seconds from `from` to `to`.
fn secs(from: Duration, to: Duration) -> f32 {
    (to.as_secs_f64() - from.as_secs_f64()) as f32
}

/// How far the sweep through a word has come, 0..=1.
fn progress(word: &Word, pos: Duration) -> f32 {
    let length = secs(word.start, word.end) + TAIL;
    (secs(word.start, pos) / length).clamp(0.0, 1.0)
}

/// How lit the word is at `along` (0 its start, 1 its end), with a soft edge
/// `soft` word widths wide.
fn letter_lit(progress: f32, along: f32, soft: f32) -> f32 {
    ((progress * (1.0 + soft) - along) / soft).clamp(0.0, 1.0)
}

/// Glow strength of something sung from `start` to `end`.
fn glow(start: Duration, end: Duration, pos: Duration) -> f32 {
    if pos < start { 0.0 } else { 1.0 - smooth(secs(end, pos) / GLOW_SECS) }
}

/// How a line is drawn this frame.
pub struct Look {
    pub size: f32,
    /// Colour of unlit letters.
    pub rest: Color32,
    /// Colour of lit letters.
    pub ink: Color32,
    /// 1 while the line is sung, easing to 0 before and after.
    pub lit: f32,
    pub pos: Duration,
    /// When the line starts, for lines without word timings.
    pub start: Duration,
    pub edges: Edges,
}

/// Lines fade out towards the top and bottom of the lyrics.
#[derive(Clone, Copy)]
pub struct Edges {
    pub y: Rangef,
    pub top: f32,
    pub bottom: f32,
}

impl Edges {
    pub fn alpha(&self, y: f32) -> f32 {
        let side = |distance: f32, fade: f32| if fade <= 0.0 { 1.0 } else { smooth(distance / fade) };
        side(y - self.y.min, self.top) * side(self.y.max - y, self.bottom)
    }
}

/// Paint `galley` with its top left at `at`. `words` are the words it was laid out from,
/// in order; empty lights the whole line at once.
pub fn paint(painter: &Painter, galley: &Arc<Galley>, words: &[Word], at: Pos2, look: &Look) {
    // Text is snapped to whole pixels; carry the rest in the letters, so motion is smooth.
    let snapped = at.round_to_pixels(painter.pixels_per_point());
    let shift = at - snapped;
    let scale = REST_SCALE + (1.0 - REST_SCALE) * smooth(look.lit);
    let middle = galley.size().y / 2.0;
    let letters = letters(galley, words, look);
    let mut letters = letters.iter();

    let mut out = Galley::clone(galley);
    for placed in &mut out.rows {
        let origin = placed.pos.to_vec2();
        let row = Arc::make_mut(&mut placed.row);
        let mesh = &mut row.visuals.mesh;
        let mut halo: Vec<Vertex> = Vec::new();

        for glyph in &row.glyphs {
            let letter = letters.next().copied().unwrap_or_default();
            let first = glyph.first_vertex as usize;
            if glyph.uv_rect.is_nothing() || first + 4 > mesh.vertices.len() {
                continue;
            }
            let quad = &mut mesh.vertices[first..first + 4];
            let (left, right) = quad.iter().fold((f32::MAX, f32::MIN), |(l, r), v| (l.min(v.pos.x), r.max(v.pos.x)));
            let lift = LIFT * look.size * smooth((letter.lit.0 + letter.lit.1) / 2.0) * look.lit;
            for v in quad.iter_mut() {
                let side = if right > left { (v.pos.x - left) / (right - left) } else { 0.0 };
                let lit = letter.lit.0 + (letter.lit.1 - letter.lit.0) * side;
                let p = v.pos + origin;
                let p = pos2(p.x * scale, middle + (p.y - middle) * scale - lift) + shift;
                let alpha = look.edges.alpha(snapped.y + p.y);
                v.pos = p - origin;
                v.color = lerp_color(look.rest, look.ink, lit * look.lit).gamma_multiply(alpha);
            }
            let strength = letter.glow * look.lit;
            if strength > 0.01 {
                for (share, copies, opacity) in GLOW_RINGS {
                    for k in 0..copies {
                        let angle = std::f32::consts::TAU * (k as f32 + share) / copies as f32;
                        let offset = Vec2::angled(angle) * share * GLOW_RADIUS * look.size;
                        halo.extend(quad.iter().map(|v| Vertex {
                            pos: v.pos + offset,
                            uv: v.uv,
                            color: look.ink.gamma_multiply(opacity * strength * look.edges.alpha(snapped.y + v.pos.y + origin.y)),
                        }));
                    }
                }
            }
        }

        // The glow goes under the letters: its triangles come first.
        let base = mesh.vertices.len() as u32;
        let mut indices = Vec::with_capacity(mesh.indices.len() + halo.len() / 4 * 6);
        for quad in 0..(halo.len() / 4) as u32 {
            let i = base + quad * 4;
            // egui's order for a letter: left top, right top, left bottom, right bottom.
            indices.extend([i, i + 1, i + 2, i + 2, i + 1, i + 3]);
        }
        indices.append(&mut mesh.indices);
        mesh.indices = indices;
        mesh.vertices.append(&mut halo);
        row.visuals.mesh_bounds = row.visuals.mesh_bounds.expand(look.size * 0.5);
    }
    out.mesh_bounds = out.mesh_bounds.expand(look.size * 0.5);
    painter.add(Shape::Text(TextShape::new(snapped, Arc::new(out), look.ink)));
}

#[derive(Clone, Copy, Default)]
struct Letter {
    /// How lit its left and right sides are.
    lit: (f32, f32),
    glow: f32,
}

/// Every letter of the galley in text order.
fn letters(galley: &Galley, words: &[Word], look: &Look) -> Vec<Letter> {
    let widths: Vec<f32> = galley.rows.iter().flat_map(|r| r.glyphs.iter().map(|g| g.advance_width)).collect();
    if words.is_empty() {
        let glow = 0.7 * glow(look.start, look.start, look.pos);
        return vec![Letter { lit: (1.0, 1.0), glow }; widths.len()];
    }
    let mut out = Vec::with_capacity(widths.len());
    for word in words {
        let first = out.len();
        let last = (first + word.text.chars().count()).min(widths.len());
        // Measured along the word, so one that wraps still lights up in singing order.
        let total: f32 = widths[first..last].iter().sum::<f32>().max(1.0);
        let soft = (SOFT * look.size / total).min(1.5);
        let progress = progress(word, look.pos);
        let glow = glow(word.start, word.end, look.pos);
        let mut x = 0.0;
        for w in &widths[first..last] {
            let lit = (letter_lit(progress, x / total, soft), letter_lit(progress, (x + w) / total, soft));
            out.push(Letter { lit, glow: glow * lit.0 });
            x += w;
        }
    }
    out
}

/// Where a line drawn at `at` can be hovered and clicked.
pub fn bounds(galley: &Galley, at: Pos2) -> Rect {
    Rect::from_min_size(at, vec2(galley.size().x.max(1.0), galley.size().y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(start: u64, end: u64) -> Word {
        Word { start: Duration::from_millis(start), end: Duration::from_millis(end), text: "word".into() }
    }
    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn sweep_goes_from_dark_to_lit_in_order() {
        let w = word(1000, 2000);
        assert_eq!(progress(&w, ms(900)), 0.0);
        assert_eq!(progress(&w, ms(2200)), 1.0);
        for along in [0.0, 0.5, 1.0] {
            assert_eq!(letter_lit(0.0, along, 0.5), 0.0);
            assert_eq!(letter_lit(1.0, along, 0.5), 1.0);
        }
        // Halfway: earlier letters are always at least as lit, and both ends differ.
        let mid: Vec<f32> = (0..=10).map(|i| letter_lit(0.5, i as f32 / 10.0, 0.5)).collect();
        assert!(mid.windows(2).all(|p| p[0] >= p[1]));
        assert!(mid[0] == 1.0 && mid[10] == 0.0);
    }

    #[test]
    fn zero_length_word_is_fine() {
        let w = word(1000, 1000);
        assert_eq!(progress(&w, ms(1000)), 0.0);
        assert_eq!(progress(&w, ms(1200)), 1.0);
    }

    #[test]
    fn glow_dies_down() {
        let (a, b) = (ms(1000), ms(2000));
        assert_eq!(glow(a, b, ms(999)), 0.0);
        assert_eq!(glow(a, b, ms(1500)), 1.0);
        assert!(glow(a, b, ms(2400)) < 1.0);
        assert_eq!(glow(a, b, ms(3000)), 0.0);
    }

    #[test]
    fn clock_never_goes_back_while_playing() {
        let mut c = Clock::default();
        let mut last = c.step(10.0, 0.0, true);
        for i in 1..200 {
            // The player's position wobbles by up to 150 ms.
            let wobble = if i % 30 < 15 { 0.15 } else { -0.15 };
            let truth = 10.0 + i as f64 / 60.0;
            let shown = c.step(truth + wobble, 1.0 / 60.0, true);
            assert!(shown > last && (shown - truth).abs() < 0.2, "{shown} vs {truth}");
            last = shown;
        }
    }

    #[test]
    fn clock_jumps_on_a_seek_and_when_paused() {
        let mut c = Clock::default();
        c.step(10.0, 0.0, true);
        assert_eq!(c.step(60.0, 0.016, true), 60.0);
        assert_eq!(c.step(5.0, 0.016, true), 5.0);
        assert_eq!(c.step(4.9, 0.016, false), 4.9);
    }

    #[test]
    fn edges_fade_lines_out() {
        let e = Edges { y: Rangef::new(100.0, 500.0), top: 50.0, bottom: 50.0 };
        assert_eq!((e.alpha(100.0), e.alpha(300.0), e.alpha(500.0)), (0.0, 1.0, 0.0));
        assert_eq!(Edges { top: 0.0, ..e }.alpha(100.0), 1.0);
    }
}
