//! Where to put the mini strip: the bottom-right corner of the current monitor,
//! above the taskbar, like a picture-in-picture player.

use eframe::egui::{self, Pos2, Vec2};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};

const MARGIN: f32 = 16.0;

/// Outer position (in points) that puts a window of `size` in the bottom-right
/// corner of the monitor the window is on now. `None` if Windows can't tell us.
pub fn bottom_right(ctx: &egui::Context, size: Vec2) -> Option<Pos2> {
    let (rect, ppp) = ctx.input(|i| {
        let v = i.viewport();
        (v.outer_rect, v.native_pixels_per_point)
    });
    let ppp = ppp.unwrap_or(1.0);
    let center = rect.map(|r| r.center()).unwrap_or_default();
    let pt = POINT { x: (center.x * ppp) as i32, y: (center.y * ppp) as i32 };

    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: plain Win32 queries; `info` is a properly sized MONITORINFO.
    let ok = unsafe {
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    if !ok {
        return None;
    }
    let work = info.rcWork;
    Some(Pos2::new(
        work.right as f32 / ppp - size.x - MARGIN,
        work.bottom as f32 / ppp - size.y - MARGIN,
    ))
}
