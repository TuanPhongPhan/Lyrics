//! Background thread: polls the media session and fetches lyrics on track change.

use crate::better_lyrics;
use crate::lrc::{self, Line};
use crate::lrclib::{self, Client, Record};
use crate::media::{Media, NowPlaying};
use crate::theme::Palette;
use crate::unison;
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
/// Lyrics plus their "Source: Artist — Title" label.
pub type Found = (Lyrics, Option<String>);

#[derive(Debug, Default)]
pub struct Shared {
    pub now: Option<NowPlaying>,
    pub lyrics: Lyrics,
    /// "Source: Artist — Title" of the lyrics that were matched.
    pub matched: Option<String>,
    pub media_error: Option<String>,
    /// Lyrics per track. Also written by the UI when the user picks a search result,
    /// so a manual choice sticks when the same track plays again.
    pub cache: HashMap<TrackKey, Found>,
    /// Cover art of the current track, and the palette taken from it.
    pub cover: Option<Arc<ColorImage>>,
    /// The cover at a size for the wide layout, and blurred for the background.
    pub cover_large: Option<Arc<ColorImage>>,
    pub backdrop: Option<Arc<ColorImage>>,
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

    let sources = Sources::new();
    let mut current_key: Option<(String, String)> = None;
    let mut last_error: Option<Instant> = None;
    let mut covers = CoverWatch::default();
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
                if !covers.song_changed(now.as_ref()) {
                    s.cover = None;
                    s.cover_large = None;
                    s.backdrop = None;
                    s.palette = Palette::dusk();
                    s.cover_version += 1;
                }
                seek_hold = None;
            }
        }
        ctx.request_repaint();

        // Cover first: it's local and quick, so colours change before lyrics arrive.
        if covers.due() && let Some(bytes) = media.thumbnail() {
            let hash = hash_bytes(&bytes);
            if covers.wants(hash) && let Some(cover) = decode_cover(&bytes) {
                covers.shown = Some(hash);
                let mut s = state.lock().unwrap();
                s.cover = Some(Arc::new(cover.small));
                s.cover_large = Some(Arc::new(cover.large));
                s.backdrop = Some(Arc::new(cover.backdrop));
                s.palette = cover.palette;
                s.cover_version += 1;
                drop(s);
                ctx.request_repaint();
            }
        }

        if changed {
            current_key = key.clone();
            if let (Some(np), Some(key)) = (now, key) {
                let cached = state.lock().unwrap().cache.get(&key).cloned();
                let (lyrics, matched) = match cached {
                    Some(hit) => hit,
                    None => {
                        let result = sources.fetch(&np);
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

struct Cover {
    small: ColorImage,
    large: ColorImage,
    backdrop: ColorImage,
    palette: Palette,
}

fn decode_cover(bytes: &[u8]) -> Option<Cover> {
    let img = image::load_from_memory(bytes).ok()?;
    let fit = |side: u32| {
        // Only ever shrink: small covers look better scaled up on screen.
        let side = side.min(img.width().max(img.height()));
        let img = img.thumbnail(side, side).to_rgba8();
        ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
    };
    let (small, large) = (fit(256), fit(1024));
    let palette = Palette::from_pixels(small.size[0], small.size[1], &small.pixels);
    let backdrop = crate::backdrop::image(&small, &palette);
    Some(Cover { small, large, backdrop, palette })
}

/// Everywhere lyrics come from.
struct Sources {
    better: better_lyrics::Client,
    lrclib: Client,
    unison: unison::Client,
}

impl Sources {
    fn new() -> Self {
        Self { better: better_lyrics::Client::new(), lrclib: Client::new(), unison: unison::Client::new() }
    }

    /// Best lyrics for the track: word-timed ones from Better Lyrics (the most precise),
    /// LRCLIB, then Unison; then line-timed, then plain.
    fn fetch(&self, np: &NowPlaying) -> Found {
        let secs = np.duration.map(|d| d.as_secs_f64()).filter(|s| *s > 1.0);
        let mut last_resort: Option<Found> = None;
        // Word-timed lyrics from Better Lyrics; line-timed ones are kept for later.
        let mut better = |title: &str, artist: &str, secs: f64| {
            let lines = self.better.find(title, artist, &np.album, secs)?.lines;
            let found = (synced(lines), Some(format!("Better Lyrics: {artist} — {title}")));
            if has_words(&found.0) {
                return Some(found);
            }
            last_resort.get_or_insert(found);
            None
        };
        if let Some(found) = secs.and_then(|secs| better(&np.title, &np.artist, secs)) {
            return found;
        }

        let found = self.lrclib.find(&np.title, &np.artist, &np.album, secs).map(|r| r.map(from_record));
        let matched = match found {
            Ok(Some((found, _))) if matches!(found.0, Lyrics::Instrumental) || has_words(&found.0) => return found,
            other => other,
        };

        // Look for word timings under the matched song's own name: a video's title and length
        // can be quite different from the song's.
        let (title, artist, secs) = match &matched {
            Ok(Some((_, song))) => {
                let near = secs.filter(|s| (s - song.secs).abs() <= 10.0);
                (song.title.clone(), song.artist.clone(), near.or(Some(song.secs)).filter(|s| *s > 1.0))
            }
            _ => match lrclib::split_artist_title(&np.title) {
                Some((artist, title)) => (title, artist, secs),
                None => (lrclib::clean_title(&np.title), np.artist.clone(), secs),
            },
        };
        if let Some(secs) = secs {
            let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
            if !(same(&title, &np.title) && same(&artist, &np.artist)) {
                if let Some(found) = better(&title, &artist, secs) {
                    return found;
                }
            }
            if matches!(matched, Ok(Some(_))) {
                // A failure here only costs the word timings.
                if let Ok(Some(r)) = self.lrclib.find_word_timed(&title, &artist, secs) {
                    let (found, _) = from_record(r);
                    if has_words(&found.0) {
                        return found;
                    }
                }
            }
        }
        let other = self.unison.find(&title, &artist, &np.album, secs);
        if let Some(u) = other.as_ref().filter(|u| u.word_timed()) {
            return from_unison(u);
        }

        match (matched, last_resort.or(other.as_ref().map(from_unison))) {
            (Ok(Some((found, _))), _) if matches!(found.0, Lyrics::Synced(_)) => found,
            (_, Some(found)) => found,
            (Ok(Some((found, _))), None) => found,
            (Ok(None), None) => (Lyrics::NotFound, None),
            (Err(e), None) => (Lyrics::Error(e), None),
        }
    }
}

/// Timed lyrics, ready to show.
fn synced(mut lines: Vec<Line>) -> Lyrics {
    crate::roman::add(&mut lines);
    Lyrics::Synced(lines)
}

fn has_words(lyrics: &Lyrics) -> bool {
    matches!(lyrics, Lyrics::Synced(lines) if lines.iter().any(|l| !l.words.is_empty()))
}

/// The song an LRCLIB record is for.
pub struct Song {
    title: String,
    artist: String,
    secs: f64,
}

/// A record's lyrics with their label, and the song it is for.
pub fn from_record(r: Record) -> (Found, Song) {
    let song = Song { title: r.track_name.clone(), artist: r.artist_name.clone(), secs: r.duration };
    let label = format!("LRCLIB: {} — {}", r.artist_name, r.track_name);
    ((to_lyrics(r), Some(label)), song)
}

fn from_unison(u: &unison::Found) -> Found {
    (synced(u.lines.clone()), Some(format!("Unison: {} — {}", u.artist, u.title)))
}

fn to_lyrics(r: Record) -> Lyrics {
    if r.instrumental {
        return Lyrics::Instrumental;
    }
    // Word-by-word timings, when LRCLIB has them.
    if r.has_word_sync {
        if let Some(lines) = r.lyricsfile.as_deref().and_then(lrc::parse_lyricsfile) {
            if !lines.is_empty() {
                return synced(lines);
            }
        }
    }
    if let Some(text) = r.synced_lyrics.as_deref() {
        let lines = lrc::parse(text);
        if !lines.is_empty() {
            return synced(lines);
        }
    }
    match r.plain_lyrics {
        Some(p) if !p.trim().is_empty() => Lyrics::Plain(p),
        _ => Lyrics::NotFound,
    }
}

#[derive(Clone)]
struct CoverSong {
    key: TrackKey,
    album: String,
}

impl CoverSong {
    /// Whether they have the same cover: songs on one album do.
    fn same_cover(&self, other: &Self) -> bool {
        self.key == other.key || (!self.album.is_empty() && self.album == other.album)
    }
}

/// Works out which of the pictures the player hands out belong to the current song.
/// Pictures are told apart by their hash.
#[derive(Default)]
struct CoverWatch {
    song: Option<CoverSong>,
    /// The picture on screen.
    shown: Option<u64>,
    /// The last picture shown for an earlier song, and that song.
    old: Option<(u64, CoverSong)>,
    /// Checks left while waiting for this song's picture.
    tries: u8,
    polls: u32,
}

impl CoverWatch {
    /// Start on another song, or on none. Returns whether the picture on screen can stay.
    fn song_changed(&mut self, now: Option<&NowPlaying>) -> bool {
        let before = self.song.take();
        let was_shown = self.shown.take();
        if let (Some(picture), Some(song)) = (was_shown, before) {
            self.old = Some((picture, song));
        }
        self.tries = if now.is_some() { COVER_TRIES } else { 0 };
        let Some(now) = now else { return false };
        let song = CoverSong { key: now.key(), album: now.album.clone() };
        if self.old.as_ref().is_some_and(|(_, old)| old.same_cover(&song)) {
            // Not a leftover: it's this song's too. Another one still replaces it.
            self.old = None;
            self.shown = was_shown;
        }
        self.song = Some(song);
        self.shown.is_some()
    }

    /// Whether to look at the player's picture in this poll.
    fn due(&mut self) -> bool {
        self.polls = self.polls.wrapping_add(1);
        let waiting = self.tries > 0;
        if waiting {
            self.tries -= 1;
        }
        waiting || (self.song.is_some() && self.polls % COVER_RECHECK == 0)
    }

    /// Whether to show this picture. The earlier song's is most likely left over,
    /// so it's only accepted once there are no tries left.
    fn wants(&self, picture: u64) -> bool {
        let left_over = self.old.as_ref().is_some_and(|(old, _)| *old == picture);
        self.shown != Some(picture) && (!left_over || self.tries == 0)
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

    fn song(title: &str, album: &str) -> NowPlaying {
        NowPlaying {
            title: title.into(),
            artist: "Artist".into(),
            album: album.into(),
            duration: None,
            position: Duration::ZERO,
            sampled_at: Instant::now(),
            playing: true,
            can_seek: false,
        }
    }
    /// Polls until `picture` is shown.
    fn polls_until(covers: &mut CoverWatch, picture: u64) -> u32 {
        for n in 1..100 {
            if covers.due() && covers.wants(picture) {
                covers.shown = Some(picture);
                return n;
            }
        }
        panic!("never shown");
    }
    /// Watching a song from this album, with picture 1 on screen.
    fn playing(title: &str, album: &str) -> CoverWatch {
        let mut covers = CoverWatch::default();
        covers.song_changed(Some(&song(title, album)));
        assert_eq!(polls_until(&mut covers, 1), 1);
        covers
    }

    #[test]
    fn cover_stays_for_the_next_song_on_the_album() {
        let mut covers = playing("a", "Album");
        assert!(covers.song_changed(Some(&song("b", "Album"))));
        assert_eq!(covers.shown, Some(1));
        // Should it have its own picture after all, that is used.
        assert_eq!(polls_until(&mut covers, 2), 1);
    }

    #[test]
    fn cover_is_back_at_once_when_the_player_drops_out() {
        let mut covers = playing("a", "");
        assert!(!covers.song_changed(None));
        (0..30).for_each(|_| assert!(!covers.due()));
        covers.song_changed(Some(&song("a", "")));
        assert_eq!(polls_until(&mut covers, 1), 1);
    }

    #[test]
    fn leftover_cover_is_held_back() {
        for album in ["", "Other"] {
            let mut covers = playing("a", album);
            assert!(!covers.song_changed(Some(&song("b", if album.is_empty() { "" } else { "New" }))));
            assert!(covers.due() && !covers.wants(1));
            assert_eq!(polls_until(&mut covers, 2), 1);
        }
    }

    #[test]
    fn songs_that_share_a_picture_get_it_in_the_end() {
        let mut covers = playing("a", "");
        covers.song_changed(Some(&song("b", "")));
        assert_eq!(polls_until(&mut covers, 1), COVER_TRIES as u32);
    }

    #[test]
    fn late_cover_replaces_the_first() {
        let mut covers = playing("a", "");
        (0..COVER_TRIES).for_each(|_| assert!(!(covers.due() && covers.wants(1))));
        assert!(polls_until(&mut covers, 2) <= COVER_RECHECK);
    }

    #[test]
    fn hash_tells_pictures_apart() {
        assert_eq!(hash_bytes(b"abc"), hash_bytes(b"abc"));
        assert_ne!(hash_bytes(b"abc"), hash_bytes(b"abd"));
    }

    /// Asks the real services: `cargo test -- --ignored live_lookup --nocapture`.
    #[test]
    #[ignore = "needs the internet"]
    fn live_lookup_finds_word_timings() {
        let sources = Sources::new();
        let find = |title: &str, artist: &str, secs: u64| {
            let np = NowPlaying {
                title: title.into(),
                artist: artist.into(),
                album: String::new(),
                duration: Some(Duration::from_secs(secs)),
                position: Duration::ZERO,
                sampled_at: Instant::now(),
                playing: true,
                can_seek: false,
            };
            let began = Instant::now();
            let found = sources.fetch(&np);
            println!("{title}: {:?}, words: {}, {:?}", found.1, has_words(&found.0), began.elapsed());
            found
        };
        assert!(has_words(&find("the cure", "Olivia Rodrigo", 297).0));
        assert!(has_words(&find("Blinding Lights", "The Weeknd", 200).0));
        assert!(has_words(&find("Supernova", "aespa", 178).0));
        assert!(has_words(&find("Bohemian Rhapsody", "Queen", 354).0));
        find("99 Luftballons", "Nena", 233);
        find("Olivia Rodrigo - the cure (Official Video)", "OliviaRodrigoVEVO", 310);
        assert!(has_words(&find("APT.", "ROSÉ & Bruno Mars", 170).0));
        assert!(matches!(find("zzqqxx nothing", "nobody at all zz", 200).0, Lyrics::NotFound));
        let u = sources.unison.find("the cure", "Olivia Rodrigo", "", Some(297.0)).expect("on Unison");
        assert!(u.word_timed());
    }
}
