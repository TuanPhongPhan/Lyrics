//! Where windows go on the screen. The mini strip sits in the bottom-right corner of the
//! current monitor, above the taskbar, like a picture-in-picture player.

use eframe::egui::{self, Pos2, Rect, Vec2};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};

const MARGIN: f32 = 16.0;
/// What Windows adds around a window's content: borders and title bar.
const FRAME: Vec2 = Vec2::new(16.0, 39.0);
/// The part of the side and bottom borders that can't be seen.
const HIDDEN_BORDER: f32 = 8.0;

/// Outer position (in points) that puts a window of `size` in the bottom-right
/// corner of the monitor the window is on now. `None` if Windows can't tell us.
pub fn bottom_right(ctx: &egui::Context, size: Vec2) -> Option<Pos2> {
    let work = work_area(ctx, None)?;
    Some(work.max - size - Vec2::splat(MARGIN))
}

/// The monitor without its taskbar, in points: the one nearest to `at`, or else the one
/// the window is on now. `None` if Windows can't tell us.
pub fn work_area(ctx: &egui::Context, at: Option<Pos2>) -> Option<Rect> {
    let (rect, ppp) = ctx.input(|i| {
        let v = i.viewport();
        (v.outer_rect, v.native_pixels_per_point)
    });
    let ppp = ppp.unwrap_or(1.0);
    let at = at.or(rect.map(|r| r.center())).unwrap_or_default();
    let pt = POINT { x: (at.x * ppp) as i32, y: (at.y * ppp) as i32 };

    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: plain Win32 queries; `info` is a properly sized MONITORINFO.
    let ok = unsafe {
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    let work = info.rcWork;
    ok.then(|| {
        Rect::from_min_max(
            Pos2::new(work.left as f32 / ppp, work.top as f32 / ppp),
            Pos2::new(work.right as f32 / ppp, work.bottom as f32 / ppp),
        )
    })
}

/// The content size to open a window at: the one we want, or most of a smaller screen.
pub fn fit(size: Vec2, work: Rect) -> Vec2 {
    size.min(work.size() * 0.9)
}

/// Move a window with this content size just enough to be all on screen.
pub fn keep_on_screen(pos: Pos2, size: Vec2, work: Rect) -> Pos2 {
    let outer = size + FRAME;
    let most = Pos2::new(work.right() + HIDDEN_BORDER, work.bottom() + HIDDEN_BORDER) - outer;
    let least = Pos2::new(work.left() - HIDDEN_BORDER, work.top());
    pos.min(most).max(least)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, 0.0), Vec2::new(w, h))
    }

    #[test]
    fn opens_smaller_on_small_screens() {
        let want = Vec2::new(1200.0, 780.0);
        assert_eq!(fit(want, screen(0.0, 2560.0, 1392.0)), want);
        assert_eq!(fit(want, screen(0.0, 1280.0, 720.0)), Vec2::new(1152.0, 648.0));
    }

    #[test]
    fn windows_stay_where_they_were_if_they_fit() {
        let (size, work) = (Vec2::new(1200.0, 780.0), screen(0.0, 2560.0, 1392.0));
        for pos in [Pos2::new(122.0, 341.0), Pos2::new(-8.0, 0.0)] {
            assert_eq!(keep_on_screen(pos, size, work), pos);
        }
        // Too low, too far right, and on a screen to the left that's gone.
        assert_eq!(keep_on_screen(Pos2::new(122.0, 900.0), size, work), Pos2::new(122.0, 581.0));
        assert_eq!(keep_on_screen(Pos2::new(2400.0, 10.0), size, work), Pos2::new(1352.0, 10.0));
        assert_eq!(keep_on_screen(Pos2::new(-1900.0, 10.0), size, work), Pos2::new(-8.0, 10.0));
        let left = screen(-1920.0, 1920.0, 1040.0);
        assert_eq!(keep_on_screen(Pos2::new(-1900.0, 10.0), size, left), Pos2::new(-1900.0, 10.0));
    }
}
