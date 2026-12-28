//! Look of the app: per-song palette taken from the album cover, and fonts.

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, Stroke,
    epaint::text::{FontInsert, FontPriority, InsertFontFamily},
};
use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg_top: Color32,
    pub bg_bottom: Color32,
    /// Current lyric line, titles.
    pub ink: Color32,
    /// Lyric lines still to come (large bold text, so 3:1 is enough).
    pub ink_next: Color32,
    /// Secondary small text: artist, help text, widget labels (4.5:1).
    pub ink_soft: Color32,
    /// Lines already sung.
    pub ink_sung: Color32,
    /// Progress line, active icons, selection.
    pub accent: Color32,
}

impl Default for Palette {
    fn default() -> Self {
        Self::dusk()
    }
}

impl Palette {
    /// Used when the player gives no cover art.
    pub fn dusk() -> Self {
        Self::build(
            Color32::from_rgb(0x2b, 0x21, 0x40),
            Color32::from_rgb(0x13, 0x0f, 0x1c),
            Color32::from_rgb(0xf6, 0xf0, 0xff),
            Color32::from_rgb(0xf9, 0xc7, 0x4f),
        )
    }

    /// Build a palette from cover pixels (any size; sampled on a 24×24 grid).
    pub fn from_pixels(width: usize, height: usize, pixels: &[Color32]) -> Self {
        if width == 0 || height == 0 || pixels.len() < width * height {
            return Self::dusk();
        }

        // Hue buckets of 30°: weight, hue as a summed vector, summed s and l.
        const BUCKETS: usize = 12;
        #[derive(Clone, Copy, Default)]
        struct B {
            n: f32,
            hx: f32,
            hy: f32,
            s: f32,
            l: f32,
        }
        let mut buckets = [B::default(); BUCKETS];

        let grid = 24;
        for gy in 0..grid {
            for gx in 0..grid {
                let x = (gx * width + width / 2) / grid;
                let y = (gy * height + height / 2) / grid;
                let c = pixels[y.min(height - 1) * width + x.min(width - 1)];
                let (h, s, l) = to_hsl(c);
                if s < 0.18 || !(0.08..=0.92).contains(&l) {
                    continue;
                }
                let b = &mut buckets[((h / 30.0) as usize).min(BUCKETS - 1)];
                // Favour saturated pixels a little.
                let w = 0.5 + s;
                b.n += w;
                b.hx += h.to_radians().cos() * w;
                b.hy += h.to_radians().sin() * w;
                b.s += s * w;
                b.l += l * w;
            }
        }

        let total: f32 = buckets.iter().map(|b| b.n).sum();
        let avg = |b: &B| {
            let h = b.hy.atan2(b.hx).to_degrees().rem_euclid(360.0);
            (h, b.s / b.n, b.l / b.n)
        };

        let mut order: Vec<usize> = (0..BUCKETS).filter(|&i| buckets[i].n > 0.0).collect();
        order.sort_by(|&a, &b| buckets[b].n.total_cmp(&buckets[a].n));

        // Mostly grey/black/white cover: keep it neutral with a faint tint.
        if total < 0.08 * (grid * grid) as f32 || order.is_empty() {
            let tint = order.first().map(|&i| avg(&buckets[i]).0).unwrap_or(265.0);
            return Self::build(
                from_hsl(tint, 0.12, 0.17),
                from_hsl(tint, 0.10, 0.07),
                from_hsl(tint, 0.15, 0.96),
                from_hsl(tint, 0.45, 0.74),
            );
        }

        let (h1, s1, _) = avg(&buckets[order[0]]);
        // Second colour: next big bucket at least 45° away, else a hue shift.
        let (h2, s2) = order
            .iter()
            .skip(1)
            .map(|&i| avg(&buckets[i]))
            .find(|(h, _, _)| hue_dist(*h, h1) >= 45.0)
            .map(|(h, s, _)| (h, s))
            .unwrap_or(((h1 - 20.0).rem_euclid(360.0), s1));
        // Accent: most saturated bucket that is not tiny.
        let (ha, sa) = order
            .iter()
            .filter(|&&i| buckets[i].n >= 0.04 * total)
            .map(|&i| avg(&buckets[i]))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, s, _)| (h, s))
            .unwrap_or((h1, s1));

        Self::build(
            from_hsl(h1, s1.min(0.55), 0.20),
            from_hsl(h2, s2.min(0.50), 0.09),
            from_hsl(h1, 0.35, 0.96),
            from_hsl(ha, sa.clamp(0.55, 0.85), 0.72),
        )
    }

    fn build(bg_top: Color32, bg_bottom: Color32, ink: Color32, accent: Color32) -> Self {
        Self {
            bg_top,
            bg_bottom,
            ink,
            ink_next: dim_to(ink, bg_top, 0.50, 3.0),
            ink_soft: dim_to(ink, bg_top, 0.30, 4.5),
            ink_sung: dim_to(ink, bg_top, 0.62, 3.0),
            accent,
        }
    }

    pub fn lerp(a: &Self, b: &Self, t: f32) -> Self {
        let l = |x: Color32, y: Color32| lerp_color(x, y, t);
        Self {
            bg_top: l(a.bg_top, b.bg_top),
            bg_bottom: l(a.bg_bottom, b.bg_bottom),
            ink: l(a.ink, b.ink),
            ink_next: l(a.ink_next, b.ink_next),
            ink_soft: l(a.ink_soft, b.ink_soft),
            ink_sung: l(a.ink_sung, b.ink_sung),
            accent: l(a.accent, b.accent),
        }
    }
}

/// Blend `ink` toward `bg` by up to `max_t`, keeping at least `min_contrast`.
fn dim_to(ink: Color32, bg: Color32, max_t: f32, min_contrast: f32) -> Color32 {
    let (mut lo, mut hi) = (0.0f32, max_t);
    if contrast(lerp_color(ink, bg, hi), bg) >= min_contrast {
        return lerp_color(ink, bg, hi);
    }
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if contrast(lerp_color(ink, bg, mid), bg) >= min_contrast {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lerp_color(ink, bg, lo)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

/// WCAG contrast ratio.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

fn hue_dist(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

fn to_hsl(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s.clamp(0.0, 1.0), l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let f = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(r), f(g), f(b))
}

/// Tint egui's own widgets (search box, buttons, popovers) to the palette.
pub fn apply_visuals(ctx: &egui::Context, p: &Palette) {
    let mut v = egui::Visuals::dark();
    let glass = |a: u8| Color32::from_rgba_unmultiplied(p.ink.r(), p.ink.g(), p.ink.b(), a);

    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = lerp_color(p.bg_top, p.bg_bottom, 0.4);
    v.window_stroke = Stroke::new(1.0, glass(30));
    v.extreme_bg_color = Color32::from_rgba_unmultiplied(0, 0, 0, 70);
    v.faint_bg_color = glass(10);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 90);
    v.selection.stroke = Stroke::new(1.0, p.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, glass(22));
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.ink_soft);
    for (wv, a) in [(&mut w.inactive, 18u8), (&mut w.hovered, 34), (&mut w.active, 50), (&mut w.open, 34)] {
        wv.bg_fill = glass(a);
        wv.weak_bg_fill = glass(a);
        wv.bg_stroke = Stroke::NONE;
        wv.fg_stroke = Stroke::new(1.0, p.ink);
        wv.corner_radius = egui::CornerRadius::same(8);
    }
    w.inactive.fg_stroke = Stroke::new(1.0, p.ink_soft);
    ctx.set_visuals(v);
}

// ---------------------------------------------------------------------------
// Fonts (loaded from C:\Windows\Fonts at run time; nothing is bundled)
// ---------------------------------------------------------------------------

pub const TITLE: &str = "title";
pub const STRONG: &str = "strong";
pub const BOLD: &str = "bold";
pub const ICONS: &str = "icons";

pub fn title_family() -> FontFamily {
    FontFamily::Name(TITLE.into())
}
pub fn strong_family() -> FontFamily {
    FontFamily::Name(STRONG.into())
}
pub fn bold_family() -> FontFamily {
    FontFamily::Name(BOLD.into())
}
pub fn icon_family() -> FontFamily {
    FontFamily::Name(ICONS.into())
}

/// Segoe Fluent Icons / MDL2 code points.
pub mod icon {
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PREVIOUS: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const SEARCH: &str = "\u{E721}";
    pub const PIN: &str = "\u{E718}";
    pub const PINNED: &str = "\u{E840}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const MINI: &str = "\u{EE49}";
    pub const EXPAND: &str = "\u{EE47}";
    pub const FULLSCREEN: &str = "\u{E740}";
    pub const LEAVE_FULLSCREEN: &str = "\u{E73F}";
}

fn read_font(file: &str) -> Option<Vec<u8>> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    std::fs::read(format!(r"{dir}\Fonts\{file}")).ok()
}

/// Set up the base fonts. Missing files are skipped, so the app still runs
/// with egui's built-in fonts.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let builtin = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();

    let mut add = |name: &str, files: &[&str]| -> Option<String> {
        let bytes = files.iter().find_map(|f| read_font(f))?;
        defs.font_data.insert(name.to_owned(), FontData::from_owned(bytes).into());
        Some(name.to_owned())
    };
    let body = add("segoe", &["segoeui.ttf"]);
    let semi = add("segoe-semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let bold = add("segoe-bold", &["segoeuib.ttf", "seguisb.ttf"]);
    // Song title: Segoe UI Black, falling back to Bold.
    let title = add("segoe-black", &["seguibl.ttf", "segoeuib.ttf"]);
    let icons = add("fluent-icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let symbols = add("segoe-symbol", &["seguisym.ttf"]);

    let chain = |first: Option<String>| -> Vec<String> {
        let mut v: Vec<String> = first.into_iter().chain(body.clone()).collect();
        v.extend(builtin.iter().cloned());
        v.extend(symbols.clone());
        v.dedup();
        v
    };
    defs.families.insert(FontFamily::Proportional, chain(None));
    defs.families.insert(title_family(), chain(title));
    defs.families.insert(strong_family(), chain(semi));
    defs.families.insert(bold_family(), chain(bold));
    defs.families.insert(icon_family(), chain(icons));
    ctx.set_fonts(defs);
}

/// Writing systems that need an extra Windows font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Script {
    Hangul,
    Kana,
    Han,
    Indic,
    Thai,
}

pub fn detect_scripts(text: &str) -> HashSet<Script> {
    let mut out = HashSet::new();
    for c in text.chars() {
        let s = match c as u32 {
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => Script::Hangul,
            0x3040..=0x30FF | 0x31F0..=0x31FF => Script::Kana,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => Script::Han,
            0x0900..=0x0DFF => Script::Indic,
            0x0E00..=0x0E7F => Script::Thai,
            _ => continue,
        };
        out.insert(s);
    }
    out
}

/// Adds fallback fonts for the given scripts, each only once per run.
#[derive(Default)]
pub struct ScriptFonts {
    loaded: HashSet<Script>,
}

impl ScriptFonts {
    pub fn ensure(&mut self, ctx: &egui::Context, scripts: &HashSet<Script>) {
        // Japanese text: Yu Gothic before YaHei so kanji get Japanese shapes.
        let mut wanted: Vec<Script> = [Script::Hangul, Script::Kana, Script::Han, Script::Indic, Script::Thai]
            .into_iter()
            .filter(|s| scripts.contains(s) && !self.loaded.contains(s))
            .collect();
        if wanted.contains(&Script::Han) && scripts.contains(&Script::Kana) && !self.loaded.contains(&Script::Kana) {
            wanted.retain(|s| *s != Script::Kana);
            wanted.insert(0, Script::Kana);
        }
        for s in wanted {
            self.loaded.insert(s);
            let (name, files): (&str, &[&str]) = match s {
                Script::Hangul => ("malgun", &["malgun.ttf"]),
                Script::Kana => ("yugothic", &["YuGothM.ttc", "YuGothR.ttc", "msgothic.ttc"]),
                Script::Han => ("yahei", &["msyh.ttc", "simsun.ttc"]),
                Script::Indic => ("nirmala", &["Nirmala.ttc", "Nirmala.ttf"]),
                Script::Thai => ("leelawadee", &["LeelawUI.ttf"]),
            };
            let Some(bytes) = files.iter().find_map(|f| read_font(f)) else { continue };
            let families = [FontFamily::Proportional, title_family(), strong_family(), bold_family()]
                .into_iter()
                .map(|family| InsertFontFamily { family, priority: FontPriority::Lowest })
                .collect();
            ctx.add_font(FontInsert::new(name, FontData::from_owned(bytes), families));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(p: &Palette) {
        assert!(contrast(p.ink, p.bg_top) >= 7.0, "ink {:?}", p);
        // Upcoming lyric lines are 22 pt bold: WCAG "large text", so 3:1.
        assert!(contrast(p.ink_next, p.bg_top) >= 3.0, "next {:?}", p);
        assert!(contrast(p.ink_soft, p.bg_top) >= 4.5, "soft {:?}", p);
        assert!(contrast(p.ink_sung, p.bg_top) >= 3.0, "sung {:?}", p);
        assert!(contrast(p.ink, p.bg_bottom) >= 7.0);
    }

    fn solid(c: Color32) -> Palette {
        Palette::from_pixels(4, 4, &[c; 16])
    }

    #[test]
    fn palettes_stay_readable() {
        check(&Palette::dusk());
        check(&solid(Color32::WHITE));
        check(&solid(Color32::BLACK));
        check(&solid(Color32::from_rgb(0xf7, 0xc6, 0xd9))); // pastel pink
        check(&solid(Color32::from_rgb(0xff, 0xee, 0x00))); // bright yellow
        let busy: Vec<Color32> = (0..64)
            .map(|i| Color32::from_rgb((i * 37 % 256) as u8, (i * 91 % 256) as u8, (i * 53 % 256) as u8))
            .collect();
        check(&Palette::from_pixels(8, 8, &busy));
    }

    #[test]
    fn cover_hue_is_used() {
        let p = solid(Color32::from_rgb(0x10, 0x40, 0xd0)); // blue
        let (h, _, _) = to_hsl(p.bg_top);
        assert!(hue_dist(h, 225.0) < 20.0, "hue {h}");
    }

    #[test]
    fn lerp_endpoints() {
        let a = Palette::dusk();
        let b = solid(Color32::from_rgb(200, 30, 30));
        assert_eq!(Palette::lerp(&a, &b, 0.0), a);
        assert_eq!(Palette::lerp(&a, &b, 1.0), b);
    }

    #[test]
    fn detects_scripts() {
        let s = detect_scripts("사랑해 こんにちは 你好 hello");
        assert!(s.contains(&Script::Hangul) && s.contains(&Script::Kana) && s.contains(&Script::Han));
        assert!(detect_scripts("Xin chào, tôi yêu em").is_empty());
    }
}
