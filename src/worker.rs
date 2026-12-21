//! Background thread: polls the media session and fetches lyrics on track change.

use crate::lrc::{self, Line};
use crate::lrclib::{Client, Record};
use crate::media::{Media, NowPlaying};
use crate::theme::Palette;
use eframe::egui::ColorImage;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Requests from the window to the player.
#[derive(Debug, Clone, Copy)]
pub enum Command {
    Seek(Duration),
    PlayPause,
    Next,
    Previous,
}

#[derive(Debug, Clone, Default)]
pub enum Lyrics {
    #[default]
    Idle,
    Loading,
    Synced(Vec<Line>),
    Plain(String),
    Instrumental,
    NotFound,
    Error(String),
}

pub type TrackKey = (String, String);
/// Lyrics plus the "Artist — Title" label of the LRCLIB record they came from.
pub type Found = (Lyrics, Option<String>);

#[derive(Debug, Default)]
pub struct Shared {
    pub now: Option<NowPlaying>,
    pub lyrics: Lyrics,
    /// "Artist — Title" of the LRCLIB record that was matched.
    pub matched: Option<String>,
    pub media_error: Option<String>,
    /// Lyrics per track. Also written by the UI when the user picks a search result,
    /// so a manual choice sticks when the same track plays again.
    pub cache: HashMap<TrackKey, Found>,
    /// Cover art of the current track, and the palette taken from it.
    pub cover: Option<Arc<ColorImage>>,
    pub palette: Palette,
    /// Bumped whenever `cover` changes, so the UI knows to reload its texture.
    pub cover_version: u64,
}

pub type State = Arc<Mutex<Shared>>;

const POLL: Duration = Duration::from_millis(500);
const ERROR_RETRY: Duration = Duration::from_secs(15);
/// Players often publish the new cover a moment after the new title (and until
/// then still hand out the previous song's); check every poll for this long.
const COVER_TRIES: u8 = 12;
/// After that, re-check the cover every this many polls in case the player swaps it late.
const COVER_RECHECK: u32 = 10;
/// After a seek, trust our own position for this long while the player catches up.
const SEEK_HOLD: Duration = Duration::from_millis(1500);

pub fn spawn(state: State, ctx: eframe::egui::Context) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("lyrics-worker".into())
        .spawn(move || run(state, ctx, rx))
        .expect("spawn worker thread");
    tx
}

fn run(state: State, ctx: eframe::egui::Context, commands: Receiver<Command>) {
    // SAFETY: initialise WinRT for this thread before using any WinRT API.
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        );
    }

    let media = loop {
        match Media::new() {
            Ok(m) => break m,
            Err(e) => {
                state.lock().unwrap().media_error = Some(format!("Media session unavailable: {e}"));
                ctx.request_repaint();
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    };
    state.lock().unwrap().media_error = None;

    let client = Client::new();
    let mut current_key: Option<(String, String)> = None;
    let mut last_error: Option<Instant> = None;
    let mut cover_tries: u8 = 0;
    let mut cover_check: u32 = 0;
    // Hash of the thumbnail currently shown, and of the previous song's.
    let mut cover_hash: Option<u64> = None;
    let mut stale_hash: Option<u64> = None;
    let mut seek_hold: Option<(Duration, Instant)> = None;

    loop {
        let mut now = media.current();
        let key = now.as_ref().map(NowPlaying::key);

        // Right after a seek the player may still report the old position.
        if let (Some(np), Some((pos, at))) = (now.as_mut(), seek_hold) {
            let expected = pos + at.elapsed();
            if at.elapsed() < SEEK_HOLD && np.position_now().abs_diff(expected) > Duration::from_millis(1200) {
                np.position = expected;
                np.sampled_at = Instant::now();
            } else if at.elapsed() >= SEEK_HOLD {
                seek_hold = None;
            }
        }

        let retry_error = matches!(state.lock().unwrap().lyrics, Lyrics::Error(_))
            && last_error.is_some_and(|t| t.elapsed() > ERROR_RETRY);
        let changed = key != current_key || retry_error;

        {
            let mut s = state.lock().unwrap();
            s.now = now.clone();
            if changed {
                s.lyrics = if now.is_some() { Lyrics::Loading } else { Lyrics::Idle };
                s.matched = None;
            }
            if key != current_key {
                s.cover = None;
                s.palette = Palette::dusk();
                s.cover_version += 1;
                cover_tries = if now.is_some() { COVER_TRIES } else { 0 };
                stale_hash = cover_hash.take().or(stale_hash);
                seek_hold = None;
            }
        }
        ctx.request_repaint();

        // Cover first: it's local and quick, so colours change before lyrics arrive.
        cover_check = cover_check.wrapping_add(1);
        let check = cover_tries > 0 || (now.is_some() && cover_check % COVER_RECHECK == 0);
        if check {
            let last_try = cover_tries == 1;
            cover_tries = cover_tries.saturating_sub(1);
            if let Some(bytes) = media.thumbnail() {
                let hash = hash_bytes(&bytes);
                // While retries remain, the previous song's picture is most likely stale.
                let stale = if cover_tries > 0 || last_try { stale_hash } else { None };
                if cover_action(hash, cover_hash, stale, last_try) == CoverAction::Apply {
                    if let Some((image, palette)) = decode_cover(&bytes) {
                        cover_hash = Some(hash);
                        let mut s = state.lock().unwrap();
                        s.cover = Some(Arc::new(image));
                        s.palette = palette;
                        s.cover_version += 1;
                        drop(s);
                        ctx.request_repaint();
                    }
                }
            }
        }

        if changed {
            current_key = key.clone();
            if let (Some(np), Some(key)) = (now, key) {
                let cached = state.lock().unwrap().cache.get(&key).cloned();
                let (lyrics, matched) = match cached {
                    Some(hit) => hit,
                    None => {
                        let result = fetch(&client, &np);
                        let mut s = state.lock().unwrap();
                        if let Some(picked) = s.cache.get(&key) {
                            // The user picked a search result while we were fetching: keep it.
                            picked.clone()
                        } else {
                            if matches!(result.0, Lyrics::Error(_)) {
                                last_error = Some(Instant::now());
                            } else {
                                s.cache.insert(key.clone(), result.clone());
                                last_error = None;
                            }
                            result
                        }
                    }
                };
                let mut s = state.lock().unwrap();
                s.lyrics = lyrics;
                s.matched = matched;
                drop(s);
                ctx.request_repaint();
            }
        }

        // Wait for the next poll, but react to button clicks straight away.
        match commands.recv_timeout(POLL) {
            Ok(cmd) => {
                for cmd in std::iter::once(cmd).chain(commands.try_iter()) {
                    match cmd {
                        Command::Seek(pos) => {
                            if media.seek(pos) {
                                seek_hold = Some((pos, Instant::now()));
                                if let Some(np) = state.lock().unwrap().now.as_mut() {
                                    np.position = pos;
                                    np.sampled_at = Instant::now();
                                }
                                ctx.request_repaint();
                            }
                        }
                        Command::PlayPause => media.play_pause(),
                        Command::Next => media.next(),
                        Command::Previous => media.previous(),
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return, // window closed
        }
    }
}

fn decode_cover(bytes: &[u8]) -> Option<(ColorImage, Palette)> {
    let img = image::load_from_memory(bytes).ok()?.thumbnail(256, 256).to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let palette = Palette::from_pixels(size[0], size[1], &image.pixels);
    Some((image, palette))
}

fn fetch(client: &Client, np: &NowPlaying) -> Found {
    let duration = np.duration.map(|d| d.as_secs_f64());
    match client.find(&np.title, &np.artist, &np.album, duration) {
        Ok(Some(r)) => {
            let matched = Some(format!("{} — {}", r.artist_name, r.track_name));
            (to_lyrics(r), matched)
        }
        Ok(None) => (Lyrics::NotFound, None),
        Err(e) => (Lyrics::Error(e), None),
    }
}

pub fn to_lyrics(r: Record) -> Lyrics {
    if r.instrumental {
        return Lyrics::Instrumental;
    }
    // Word-by-word timings, when LRCLIB has them.
    if r.has_word_sync {
        if let Some(lines) = r.lyricsfile.as_deref().and_then(lrc::parse_lyricsfile) {
            if !lines.is_empty() {
                return Lyrics::Synced(lines);
            }
        }
    }
    if let Some(synced) = r.synced_lyrics.as_deref() {
        let lines = lrc::parse(synced);
        if !lines.is_empty() {
            return Lyrics::Synced(lines);
        }
    }
    match r.plain_lyrics {
        Some(p) if !p.trim().is_empty() => Lyrics::Plain(p),
        _ => Lyrics::NotFound,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CoverAction {
    Skip,
    Apply,
}

/// Decide what to do with a thumbnail read from the player.
/// `shown` is the cover on screen; `stale` the previous song's cover (only
/// passed while we're still waiting for this song's); on the `last_try`
/// a stale-looking cover is accepted, since songs from one album share it.
fn cover_action(read: u64, shown: Option<u64>, stale: Option<u64>, last_try: bool) -> CoverAction {
    if shown == Some(read) || (stale == Some(read) && !last_try) {
        CoverAction::Skip
    } else {
        CoverAction::Apply
    }
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_songs_cover_is_rejected_while_waiting() {
        assert_eq!(cover_action(1, None, Some(1), false), CoverAction::Skip);
    }

    #[test]
    fn previous_songs_cover_is_accepted_on_last_try() {
        // Same album: the cover really is the same.
        assert_eq!(cover_action(1, None, Some(1), true), CoverAction::Apply);
    }

    #[test]
    fn unchanged_cover_is_skipped() {
        assert_eq!(cover_action(2, Some(2), None, false), CoverAction::Skip);
        assert_eq!(cover_action(2, Some(2), Some(1), true), CoverAction::Skip);
    }

    #[test]
    fn new_cover_is_applied() {
        assert_eq!(cover_action(3, None, Some(1), false), CoverAction::Apply);
        // A late swap after the first cover was shown.
        assert_eq!(cover_action(3, Some(2), None, false), CoverAction::Apply);
    }

    #[test]
    fn hash_tells_pictures_apart() {
        assert_eq!(hash_bytes(b"abc"), hash_bytes(b"abc"));
        assert_ne!(hash_bytes(b"abc"), hash_bytes(b"abd"));
    }
}
