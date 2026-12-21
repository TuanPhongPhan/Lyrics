//! Draws the app icon and writes `assets/icon.png` and `assets/icon.ico`.
//! Run once with `cargo run --example make_icon`; the outputs are committed.
//!
//! The design: a rounded square in the app's "dusk" gradient with three lyric
//! lines, the middle one highlighted in marigold like the current line.

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::{ExtendedColorType, Rgba, RgbaImage};
use std::fs::File;

const TOP: [f32; 3] = [0x2b as f32, 0x21 as f32, 0x40 as f32];
const BOTTOM: [f32; 3] = [0x13 as f32, 0x0f as f32, 0x1c as f32];
const MARIGOLD: [f32; 3] = [0xf9 as f32, 0xc7 as f32, 0x4f as f32];
const SOFT: [f32; 3] = [0xf6 as f32, 0xf0 as f32, 0xff as f32];

/// Signed distance from (px, py) to a rounded box centred at (cx, cy).
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Coverage of a shape at a pixel, given its signed distance (in pixels).
fn cover(sd: f32) -> f32 {
    (0.5 - sd).clamp(0.0, 1.0)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn render(size: u32) -> RgbaImage {
    let s = size as f32;
    // Lyric bars: (centre y, width) as fractions of the icon, left-aligned.
    let bars = [(0.33, 0.50, SOFT, 0.55), (0.50, 0.64, MARIGOLD, 1.0), (0.67, 0.40, SOFT, 0.55)];
    let left = 0.20 * s;
    let bar_h = (0.095 * s).max(2.0);

    RgbaImage::from_fn(size, size, |x, y| {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        // Background tile.
        let bg = cover(sd_round_box(px, py, s / 2.0, s / 2.0, s / 2.0, s / 2.0, 0.22 * s));
        let mut rgb = mix(TOP, BOTTOM, py / s);
        for (cy, w, color, alpha) in bars {
            let hw = w * s / 2.0;
            let a = cover(sd_round_box(px, py, left + hw, cy * s, hw, bar_h / 2.0, bar_h / 2.0)) * alpha;
            rgb = mix(rgb, color, a);
        }
        Rgba([rgb[0].round() as u8, rgb[1].round() as u8, rgb[2].round() as u8, (bg * 255.0).round() as u8])
    })
}

fn main() {
    std::fs::create_dir_all("assets").expect("create assets/");
    render(256).save("assets/icon.png").expect("write icon.png");

    let images: Vec<RgbaImage> = [16, 24, 32, 48, 64, 256].into_iter().map(render).collect();
    let frames: Vec<IcoFrame> = images
        .iter()
        .map(|img| IcoFrame::as_png(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgba8).expect("encode frame"))
        .collect();
    IcoEncoder::new(File::create("assets/icon.ico").expect("create icon.ico"))
        .encode_images(&frames)
        .expect("write icon.ico");
    println!("wrote assets/icon.png and assets/icon.ico");
}
