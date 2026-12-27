# Karaoke View Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Aeri-style karaoke lyrics, wide layout and moving cover background, fed by more word timings.

**Architecture:** egui already lays text out as per-letter quads. We clone each visible line's galley and
recolour or move its vertices, so sweep, lift, glow, scaling and edge fades need no shaders. Animation
maths are pure functions with tests. Lyric lookup stays on the worker thread.

**Tech Stack:** Rust 1.93, eframe 0.35, ureq 3, quick-xml 0.41 (already in Cargo.lock).

**Spec:** docs/superpowers/specs/2026-12-27-karaoke-view-design.md

## Global Constraints
- No code copied from Aeri. Never call `lyrics.aerimusic.app` or the Turnstile-gated Better Lyrics API.
- Unison receives only title, artist, album, length. Its failure never hides LRCLIB results.
- Word-timed results must be within 3 s of the song's length.
- Mini mode's look, and the narrow layout, stay as they are.
- Repaint at full rate only while something moves and the window is visible.

## Review Focus
- Word with no end time before a long pause: sweep must not crawl through the pause (Task 1).
- Same title, different edit or artist: must not be chosen for its word timings (Task 2).
- Player reports its position in small jumps: the sweep must not go backwards (Task 3).
- Very bright cover: lyrics must stay readable on the moving background (Task 4).
- Unison returns malformed or empty lyrics: fall back quietly (Task 2).

### Task 1: Word ends and more formats (`src/lrc.rs`)
**Produces:** `Word { start, end: Duration, text }`; `parse` understands `<mm:ss.xx>` word stamps;
`parse_ttml(&str) -> Option<Ttml>`, `Ttml { lines: Vec<Line>, duration: Option<Duration> }`.
- [ ] Tests: `guessed_word_ends` (cap 1.5 s), `parses_word_stamps`, `parses_ttml_words_and_syllables`,
  `ttml_keeps_backing_vocals_and_skips_translations`, `bad_ttml_is_none`. Implement, pass.

### Task 2: Prefer word timings (`src/lrclib.rs`, new `src/unison.rs`, `src/worker.rs`)
**Produces:** `lrclib::same_song(title_a, artist_a, title_b, artist_b) -> bool`;
`lrclib::Client::find_word_timed(title, artist, secs) -> Result<Option<Record>, String>`;
`unison::Client::find(title, artist, album, secs) -> Option<unison::Found>`.
- [ ] Tests: `word_timed_must_match_length_and_name`, `reads_unison_reply`, `bad_unison_reply_is_none`,
  `unison_length_must_match`. Implement, pass.
- [ ] Order in `worker::fetch`: word-timed LRCLIB, word-timed Unison, line-timed LRCLIB, line-timed
  Unison, plain LRCLIB. LRCLIB errors still try Unison. Unison timeout 4 s.

### Task 3: Karaoke renderer (new `src/karaoke.rs`, new `src/scroll.rs`, `src/lyrics_view.rs`)
**Produces:** `karaoke::{Clock, letter_lit, glow, paint}`, `scroll::Scroller`.
- [ ] Tests: sweep endpoints and order, glow decays to 0, clock never goes back while playing and snaps
  on a seek, scroller settles on target, lower lines lag, manual scroll clamps. Implement, pass.

### Task 4: Wide layout and background (new `src/backdrop.rs`, `src/app.rs`, `src/worker.rs`)
**Produces:** `backdrop::image(&ColorImage, &Palette) -> ColorImage`, `backdrop::Backdrop`,
`app::is_wide(Vec2) -> bool` (width >= 760, height >= 400).
- [ ] Tests: `backdrop_keeps_lyrics_readable` over bright and busy covers, `wide_needs_room`. Implement, pass.

### Task 5: Check for real
- [ ] `cargo test`, `cargo clippy`, release build, live look-ups, screenshots narrow and wide, README.
