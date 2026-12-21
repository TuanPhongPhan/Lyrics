<p align="center">
  <img src="assets/icon.png" width="96" alt="Lyrics app icon">
</p>

<h1 align="center">Lyrics</h1>

<p align="center">
  Synced lyrics for whatever is playing on your Windows PC.<br>
  Spotify, YouTube in a browser, Apple Music, foobar2000: if it shows up in the Windows media controls, Lyrics follows along.
</p>

---

## Overview

Lyrics is a small desktop app written in Rust. It reads the current track from the Windows media session (SMTC), fetches time-synced lyrics from [LRCLIB](https://lrclib.net), and highlights each line as it's sung. Highlighting is word by word when the lyrics have word timings. The window takes its colours from the album cover, and it can shrink to a mini strip that sits in the corner of your screen, much like picture-in-picture video.

No account, API key or player plugin is needed.

## Features

### Lyrics
- **Synced lyrics** from LRCLIB that follow playback, with smooth fades between lines.
- **Word-by-word highlighting** for songs whose lyrics include word timings.
- **Gap dots (• • •)** that fill up during intros and instrumental breaks.
- **Click any line to jump** to that point in the song, if the player supports seeking.
- **Per-song timing fix:** nudge lyrics earlier or later in 250 ms steps. The fix is remembered for that song only.
- **Manual search:** when a track isn't matched automatically, search LRCLIB yourself and pick the right result.
- **Smart matching for video titles:** titles in the form "Artist - Song (Official Video)" are split and cleaned before searching.
- Korean, Japanese, Chinese, Thai and Indic scripts, using the fonts that come with Windows.

### Look and feel
- Colours taken from the album cover, with contrast checked against WCAG.
- **Mini mode:** a compact strip with the cover, the current line, the next line and a progress line. It moves to the bottom-right corner, and returns to its previous size and position when you expand it.
- Playback controls (previous, play/pause, next) appear when you hover over the window.
- Window size, position, mode and settings are remembered between launches.

### Desktop integration
- **Tray icon:** left-click to show or hide the window. Right-click for a menu: Show/Hide lyrics, Mini mode, Keep on top and Quit. The tooltip shows the current song.
- **Global shortcuts:** these work from any app.

  | Shortcut | Action |
  | --- | --- |
  | `Ctrl` + `Alt` + `L` | Show or hide the window |
  | `Ctrl` + `Alt` + `M` | Switch mini mode on or off |

  If another app already uses one of these shortcuts, Lyrics skips it and leaves it out of the tray menu.
- **Start with Windows:** an option in settings.
- **Keep on top:** keeps the window above other windows.

## Requirements

- Windows 10 or 11.
- An internet connection, to fetch lyrics from LRCLIB.
- To build from source: [Rust](https://rustup.rs) 1.93 or newer with the MSVC toolchain. Edition 2024 is used.

## Getting started

```powershell
git clone https://github.com/TuanPhongPhan/Lyrics.git
cd Lyrics
cargo build --release
.\target\release\Lyrics.exe
```

The release build is a single, self-contained `Lyrics.exe` with the icon built in. You can copy it anywhere. If you turn on **Start with Windows**, the exe's current location is saved, so move it to where you'll keep it first.

For development, run `cargo run`. Debug builds keep a console window open for logs.

## Usage

1. Start playing music in any player that appears in the Windows media controls.
2. Open Lyrics. It picks up the track and shows the lyrics within a moment.
3. Hover over the window to show the controls:

   | Button | Does |
   | --- | --- |
   | ⏮ ⏯ ⏭ | Previous, play/pause and next in your player |
   | 🔍 | Search LRCLIB by hand |
   | 📌 | Keep the window on top |
   | ↘ | Switch to mini mode |
   | ⚙ | Settings: timing for this song, Keep on top, Start with Windows |

4. In mini mode, drag the strip anywhere. Double-click it, or use the expand button, to go back to the full window.

### When the lyrics are early or late
Open **Settings → Timing for this song**, then use **−** to show lyrics later or **+** to show them earlier. The fix applies only to that song and is kept between launches.

## How it works

```
 Media player ──SMTC──▶ worker thread ──HTTP──▶ LRCLIB API
                         │  track, position, cover art
                         │  lyrics (LRC or word-timed), palette
                         ▼
                    shared state ──▶ egui UI (full window or mini strip)
                                              ▲
                     tray icon / global shortcuts ──┘
```

- **Background thread:** a worker checks the media session every 500 ms and reacts at once to button presses. Between player updates it estimates the playback position from the last reported one.
- **Lyrics lookup:** it tries LRCLIB's exact `/api/get` first. Then it falls back to a structured search, then the "Artist - Song" split, and finally a free-text search. Results whose length matches the track are preferred.
- **Word timings:** these come from LRCLIB's `lyricsfile` (YAML) when available. Otherwise standard LRC is used, including `[offset:]` tags and lines with several timestamps.
- **Cover colours:** the palette comes from grouping the cover's colours by hue, with contrast ratios enforced and covered by tests.

### Project layout

| Path | Purpose |
| --- | --- |
| `src/main.rs` | Entry point, window setup |
| `src/app.rs` | Main window, header, controls, settings |
| `src/lyrics_view.rs` | Scrolling synced lyrics, word highlighting, gap dots |
| `src/mini.rs` | Mini strip |
| `src/worker.rs` | Background polling, lyrics lookup, cover processing |
| `src/media.rs` | Windows media session (SMTC) access |
| `src/lrclib.rs` | LRCLIB client and matching |
| `src/lrc.rs` | LRC and word-timed lyrics parsing, display rows |
| `src/theme.rs` | Palette, fonts, visuals |
| `src/search.rs` | Manual search panel |
| `src/tray.rs` | Tray icon and global shortcuts |
| `src/autostart.rs` | Start with Windows (registry Run key) |
| `src/corner.rs` | Places mini mode in the screen corner |
| `assets/` | App icon (`icon.png`, `icon.ico`) and Windows resource script |
| `examples/make_icon.rs` | Draws the app icon again: `cargo run --example make_icon` |

## Development

```powershell
cargo test             # unit tests (parsing, matching, palette contrast, ...)
cargo build --release  # optimised build (thin LTO, stripped)
```

One test is ignored by default because it touches the real registry. It turns Start with Windows on and off, and leaves the setting as it found it:

```powershell
cargo test -- --ignored autostart
```

Settings are stored in `%APPDATA%\lyrics\data\app.ron`. Delete this file to reset the app.

## Credits

- Lyrics from [LRCLIB](https://lrclib.net), a free, community-run lyrics database. Missing or wrong lyrics can be fixed there.
- Built with [egui / eframe](https://github.com/emilk/egui), [windows-rs](https://github.com/microsoft/windows-rs), [tray-icon](https://github.com/tauri-apps/tray-icon) and [global-hotkey](https://github.com/tauri-apps/global-hotkey).

Lyrics shown by the app belong to their respective rights holders.
