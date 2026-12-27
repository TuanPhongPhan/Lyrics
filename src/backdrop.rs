//! The moving background: the album cover, blurred until only its colours are left,
//! darkened so lyrics stay readable, and drifting slowly.

use crate::theme::{Palette, contrast};
use eframe::egui::{self, Color32, ColorImage, Mesh, Shape, TextureHandle, TextureOptions, epaint::Vertex, pos2};
use std::sync::Arc;

/// Side of the blurred picture. Tiny is enough: there is no detail left in it.
const SIDE: usize = 64;
const BLUR: usize = 7;
const SATURATION: f32 = 1.3;
const FADE: f64 = 0.8;
/// The picture is drawn on a grid whose points wander, which is what makes it flow.
const GRID: usize = 14;

/// Blur a cover into a background that `p`'s text can be read on.
pub fn image(cover: &ColorImage, p: &Palette) -> ColorImage {
    let [w, h] = cover.size;
    if w == 0 || h == 0 {
        return ColorImage::filled([1, 1], p.bg_top);
    }
    // Shrink, averaging a few pixels for each new one.
    let mut px: Vec<[f32; 3]> = Vec::with_capacity(SIDE * SIDE);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let mut sum = [0.0; 3];
            for (dx, dy) in [(1, 1), (3, 1), (1, 3), (3, 3)] {
                let sx = (x * 4 + dx) * w / (SIDE * 4);
                let sy = (y * 4 + dy) * h / (SIDE * 4);
                let c = cover.pixels[sy * w + sx];
                for (s, v) in sum.iter_mut().zip([c.r(), c.g(), c.b()]) {
                    *s += v as f32 / 4.0;
                }
            }
            px.push(sum);
        }
    }
    for _ in 0..3 {
        px = blur(&blur(&px, 1, SIDE), SIDE, 1);
    }
    let pixels = px.into_iter().map(|c| readable(saturate(c), p)).collect();
    ColorImage::new([SIDE, SIDE], pixels)
}

/// Box blur along one axis: `step` from a pixel to the next, `line` from a row to the next.
fn blur(px: &[[f32; 3]], step: usize, line: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0; 3]; px.len()];
    for l in 0..SIDE {
        for i in 0..SIDE {
            for d in 0..=2 * BLUR {
                let from = (i + d).saturating_sub(BLUR).min(SIDE - 1);
                for c in 0..3 {
                    out[l * line + i * step][c] += px[l * line + from * step][c] / (2 * BLUR + 1) as f32;
                }
            }
        }
    }
    out
}

fn saturate(c: [f32; 3]) -> [f32; 3] {
    let grey = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    c.map(|v| (grey + (v - grey) * SATURATION).clamp(0.0, 255.0))
}

/// Darken the colour just enough for every text colour to keep its contrast on it.
fn readable(c: [f32; 3], p: &Palette) -> Color32 {
    let at = |k: f32| Color32::from_rgb((c[0] * k) as u8, (c[1] * k) as u8, (c[2] * k) as u8);
    let fine = |bg: Color32| {
        contrast(p.ink, bg) >= 7.0
            && contrast(p.ink_soft, bg) >= 4.5
            && contrast(p.ink_next, bg) >= 3.0
            && contrast(p.ink_sung, bg) >= 3.0
    };
    // Even a dark cover is toned down a little, so the lyrics stand out.
    let (mut lo, mut hi) = (0.0, 0.8);
    if fine(at(hi)) {
        return at(hi);
    }
    for _ in 0..10 {
        let mid = (lo + hi) / 2.0;
        if fine(at(mid)) { lo = mid } else { hi = mid }
    }
    at(lo)
}

/// Paints the background, fading from one cover's to the next.
#[derive(Default)]
pub struct Backdrop {
    current: Option<TextureHandle>,
    /// The picture before, and how visible it was when it was replaced.
    previous: Option<(TextureHandle, f32)>,
    since: f64,
    /// Seconds of drift so far; stands still while the music is paused.
    drift: f64,
}

impl Backdrop {
    pub fn set(&mut self, ctx: &egui::Context, image: Option<&Arc<ColorImage>>) {
        let now = ctx.input(|i| i.time);
        let shown = self.fade(now);
        if let Some(tex) = self.current.take() {
            self.previous = Some((tex, shown));
        }
        self.current = image.map(|i| ctx.load_texture("backdrop", (**i).clone(), TextureOptions::LINEAR));
        self.since = now;
    }

    fn fade(&self, now: f64) -> f32 {
        ((now - self.since) / FADE).clamp(0.0, 1.0) as f32
    }

    /// Paint over the whole window, behind everything. `dt`: seconds since the last frame.
    pub fn paint(&mut self, ctx: &egui::Context, dt: f64, playing: bool) {
        if playing {
            self.drift += dt.min(0.1);
        }
        let t = self.fade(ctx.input(|i| i.time));
        if t < 1.0 {
            ctx.request_repaint();
        } else {
            self.previous = None;
        }
        let painter = ctx.layer_painter(egui::LayerId::background());
        if let Some((tex, alpha)) = &self.previous {
            let left = if self.current.is_some() { *alpha } else { alpha * (1.0 - t) };
            painter.add(Shape::mesh(self.mesh(ctx.content_rect(), tex, left)));
        }
        if let Some(tex) = &self.current {
            painter.add(Shape::mesh(self.mesh(ctx.content_rect(), tex, t)));
        }
    }

    fn mesh(&self, rect: egui::Rect, tex: &TextureHandle, alpha: f32) -> Mesh {
        let color = Color32::WHITE.gamma_multiply(alpha);
        let time = self.drift as f32;
        let mut mesh = Mesh::with_texture(tex.id());
        for j in 0..=GRID {
            for i in 0..=GRID {
                let (x, y) = (i as f32 / GRID as f32, j as f32 / GRID as f32);
                let u = 0.5 + (x - 0.5) * 0.7 + 0.10 * (time * 0.23 + y * 3.1).sin() + 0.05 * (time * 0.37 + x * 4.3).sin();
                let v = 0.5 + (y - 0.5) * 0.7 + 0.10 * (time * 0.19 + x * 2.7).cos() + 0.05 * (time * 0.31 + y * 3.9).sin();
                let pos = pos2(rect.left() + x * rect.width(), rect.top() + y * rect.height());
                mesh.vertices.push(Vertex { pos, uv: pos2(u, v), color });
            }
        }
        let stride = GRID as u32 + 1;
        for j in 0..GRID as u32 {
            for i in 0..GRID as u32 {
                let a = j * stride + i;
                mesh.add_triangle(a, a + 1, a + stride);
                mesh.add_triangle(a + 1, a + stride + 1, a + stride);
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_keeps_lyrics_readable() {
        let solid = |c| vec![c; 64 * 64];
        let busy = (0..64 * 64)
            .map(|i| Color32::from_rgb((i * 37 % 256) as u8, (i * 91 % 256) as u8, (i * 53 % 256) as u8))
            .collect();
        // Half white, half deep blue: the palette comes from the blue half.
        let split = (0..64 * 64)
            .map(|i| if i % 64 < 32 { Color32::WHITE } else { Color32::from_rgb(10, 20, 120) })
            .collect();
        for pixels in [solid(Color32::WHITE), solid(Color32::from_rgb(255, 238, 0)), solid(Color32::BLACK), busy, split] {
            let p = Palette::from_pixels(64, 64, &pixels);
            let img = image(&ColorImage::new([64, 64], pixels), &p);
            for px in &img.pixels {
                assert!(contrast(p.ink, *px) >= 7.0 && contrast(p.ink_soft, *px) >= 4.5);
                assert!(contrast(p.ink_next, *px) >= 3.0 && contrast(p.ink_sung, *px) >= 3.0);
            }
        }
    }

    #[test]
    fn keeps_the_covers_colours_in_place() {
        let (red, blue) = (Color32::from_rgb(120, 10, 10), Color32::from_rgb(10, 10, 120));
        let pixels = (0..64 * 64).map(|i| if i % 64 < 32 { red } else { blue }).collect();
        let img = image(&ColorImage::new([64, 64], pixels), &Palette::dusk());
        let (left, right) = (img.pixels[32 * SIDE], img.pixels[32 * SIDE + SIDE - 1]);
        assert!(left.r() > left.b() && right.b() > right.r());
    }

    #[test]
    fn odd_sizes_dont_panic() {
        for size in [[0, 0], [1, 1], [3, 500], [640, 360]] {
            image(&ColorImage::filled(size, Color32::RED), &Palette::dusk());
        }
    }
}
