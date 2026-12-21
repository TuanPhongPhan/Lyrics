//! Background thread: polls the media session and fetches lyrics on track change.

use crate::lrc::{self, Line};
use crate::lrclib::{Client, Record};
use crate::media::{Media, NowPlaying};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

#[derive(Debug, Default)]
pub struct Shared {
    pub now: Option<NowPlaying>,
    pub lyrics: Lyrics,
    /// "Artist — Title" of the LRCLIB record that was matched.
    pub matched: Option<String>,
    pub media_error: Option<String>,
}

pub type State = Arc<Mutex<Shared>>;

const POLL: Duration = Duration::from_millis(500);
const ERROR_RETRY: Duration = Duration::from_secs(15);

pub fn spawn(state: State, ctx: eframe::egui::Context) {
    std::thread::Builder::new()
        .name("lyrics-worker".into())
        .spawn(move || run(state, ctx))
        .expect("spawn worker thread");
}

fn run(state: State, ctx: eframe::egui::Context) {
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
    let mut cache: HashMap<(String, String), (Lyrics, Option<String>)> = HashMap::new();
    let mut current_key: Option<(String, String)> = None;
    let mut last_error: Option<Instant> = None;

    loop {
        let now = media.current();
        let key = now.as_ref().map(NowPlaying::key);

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
        }
        ctx.request_repaint();

        if changed {
            current_key = key.clone();
            if let (Some(np), Some(key)) = (now, key) {
                let (lyrics, matched) = match cache.get(&key) {
                    Some(hit) => hit.clone(),
                    None => {
                        let result = fetch(&client, &np);
                        if !matches!(result.0, Lyrics::Error(_)) {
                            cache.insert(key, result.clone());
                            last_error = None;
                        } else {
                            last_error = Some(Instant::now());
                        }
                        result
                    }
                };
                let mut s = state.lock().unwrap();
                s.lyrics = lyrics;
                s.matched = matched;
                drop(s);
                ctx.request_repaint();
            }
        }

        std::thread::sleep(POLL);
    }
}

fn fetch(client: &Client, np: &NowPlaying) -> (Lyrics, Option<String>) {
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

fn to_lyrics(r: Record) -> Lyrics {
    if r.instrumental {
        return Lyrics::Instrumental;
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
