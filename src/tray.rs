//! Notification-area icon and global shortcuts.
//!
//! The tray icon, its menu and the hotkeys post events from Windows' message
//! loop; the handlers forward them over a channel and wake egui, and
//! `LyricsApp::logic` (which runs even while the window is hidden) acts on them.

use std::sync::mpsc::{self, Receiver};

use eframe::egui;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    ToggleVisible,
    ToggleMini,
    ToggleOnTop,
    Quit,
}

/// Windows caps notification-area tooltips at 127 characters.
const TOOLTIP_MAX: usize = 127;

pub struct Tray {
    icon: TrayIcon,
    // Dropping the manager unregisters the shortcuts.
    _hotkeys: Option<GlobalHotKeyManager>,
    show: MenuItem,
    mini: CheckMenuItem,
    on_top: CheckMenuItem,
    show_hint: &'static str,
    events: Receiver<TrayEvent>,
    shown: Option<(bool, bool, bool, String)>,
}

impl Tray {
    /// Must be called on the UI thread. Returns `None` if the tray icon can't be
    /// created (the app then simply runs without one).
    pub fn new(ctx: &egui::Context, icon: &egui::IconData) -> Option<Self> {
        let (tx, events) = mpsc::channel();

        // Shortcuts first, so the menu can show only the ones that registered.
        let toggle_key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyL);
        let mini_key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
        let (hotkeys, has_toggle, has_mini) = match GlobalHotKeyManager::new() {
            Ok(m) => {
                let t = m.register(toggle_key).is_ok();
                let n = m.register(mini_key).is_ok();
                (Some(m), t, n)
            }
            Err(_) => (None, false, false),
        };

        let show_hint = if has_toggle { "\tCtrl+Alt+L" } else { "" };
        let mini_hint = if has_mini { "\tCtrl+Alt+M" } else { "" };
        let show = MenuItem::new(format!("Hide lyrics{show_hint}"), true, None);
        let mini = CheckMenuItem::new(format!("Mini mode{mini_hint}"), true, false, None);
        let on_top = CheckMenuItem::new("Keep on top", true, false, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[&show, &mini, &on_top, &PredefinedMenuItem::separator(), &quit])
            .ok()?;

        let rgba = Icon::from_rgba(icon.rgba.clone(), icon.width, icon.height).ok()?;
        let tray = TrayIconBuilder::new()
            .with_icon(rgba)
            .with_tooltip("Lyrics")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .ok()?;

        // Left-click on the icon: show/hide.
        let (t, c) = (tx.clone(), ctx.clone());
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                let _ = t.send(TrayEvent::ToggleVisible);
                c.request_repaint();
            }
        }));

        let ids = [
            (show.id().clone(), TrayEvent::ToggleVisible),
            (mini.id().clone(), TrayEvent::ToggleMini),
            (on_top.id().clone(), TrayEvent::ToggleOnTop),
            (quit.id().clone(), TrayEvent::Quit),
        ];
        let (t, c) = (tx.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            if let Some((_, ev)) = ids.iter().find(|(id, _)| *id == e.id) {
                let _ = t.send(*ev);
                c.request_repaint();
            }
        })));

        let keys = [(toggle_key.id(), TrayEvent::ToggleVisible), (mini_key.id(), TrayEvent::ToggleMini)];
        let c = ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state != HotKeyState::Pressed {
                return;
            }
            if let Some((_, ev)) = keys.iter().find(|(id, _)| *id == e.id) {
                let _ = tx.send(*ev);
                c.request_repaint();
            }
        }));

        Some(Self {
            icon: tray,
            _hotkeys: hotkeys,
            show,
            mini,
            on_top,
            show_hint,
            events,
            shown: None,
        })
    }

    pub fn poll(&self) -> Option<TrayEvent> {
        self.events.try_recv().ok()
    }

    /// Keep the menu's labels and checks and the tooltip in step with the app.
    pub fn sync(&mut self, visible: bool, mini: bool, on_top: bool, tooltip: &str) {
        let state = (visible, mini, on_top, tooltip.to_owned());
        if self.shown.as_ref() == Some(&state) {
            return;
        }
        let verb = if visible { "Hide" } else { "Show" };
        self.show.set_text(format!("{verb} lyrics{}", self.show_hint));
        self.mini.set_checked(mini);
        self.on_top.set_checked(on_top);
        let _ = self.icon.set_tooltip(Some(truncate(tooltip, TOOLTIP_MAX)));
        self.shown = Some(state);
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_keeps_short_and_cuts_long() {
        assert_eq!(truncate("Lyrics", 10), "Lyrics");
        assert_eq!(truncate("abcdefghijk", 5), "abcd…");
        assert_eq!(truncate("가나다라마바", 4).chars().count(), 4);
    }
}
