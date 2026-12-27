# Karaoke view: design

Status: approved 2026-12-27.

## Intent
Bring the look and feel of Aeri's karaoke screen (https://github.com/grapedjuice/aeri) to this app:
light sweeping through each word, glow, smooth motion, and a big-cover layout.

## What gets built
- **Wide window:** large cover with title and artist on the left, large lyrics on the right, a thin
  progress line along the bottom edge. Narrow windows keep the current layout. Mini mode is unchanged.
- **Background:** soft, blurred cover colours that drift slowly.
- **Lyrics:** a left-to-right sweep inside each word, letters that lift as they are lit, a glow that
  decays, and eased line scrolling. Line-timed songs light a line at a time; word timing is never faked.
- **Sources, in order:** word-timed LRCLIB, word-timed Unison, line-timed lyrics (LRCLIB, then Unison),
  then plain lyrics.
- **Credit:** README credits Aeri and Better Lyrics, and names Unison as a source.

## Must keep working
Click a line to seek, manual scrolling with auto-return, per-song timing, gap dots, manual search,
CJK/Thai/Indic text, readable contrast on every cover.

## Constraints
- Our own implementation. No code copied from Aeri (GPL-3.0); this project has no licence yet.
- Never call `lyrics.aerimusic.app` (private to Aeri) or the Turnstile-gated Better Lyrics API.
- Unison receives only title, artist, album and length. If it fails, LRCLIB results still show.
- A word-timed result must match the song's length, so a different edit isn't picked for its timings.
- eframe 0.35, rustc 1.93.
- Animate at full frame rate only while something is moving and the window is visible.

## Not included
Vocal removal (needs the audio stream, which Windows media sessions don't give), Aeri's themes,
translations, romanization.

## Approaches
1. **Own smaller renderer (picked):** very close to Aeri, not identical; leaves the licence open.
2. **Port Aeri's renderer:** closest match, but about 5,300 lines tied to its theme system, and a
   shared app would have to be GPL-3.0.

## Left to the builder
Exact timings, sizes, the wide-layout breakpoint, and how the glow and background are drawn.
