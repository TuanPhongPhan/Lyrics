//! Reads the currently playing track from Windows' media session (SMTC).
//! Works with any app that shows up in the Windows volume/media flyout
//! (Spotify, browsers, Apple Music, foobar2000, ...).

use std::time::{Duration, Instant, SystemTime};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

#[derive(Debug, Clone)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<Duration>,
    /// Playback position at `sampled_at`.
    pub position: Duration,
    pub sampled_at: Instant,
    pub playing: bool,
}

impl NowPlaying {
    /// Key used to detect track changes.
    pub fn key(&self) -> (String, String) {
        (self.artist.clone(), self.title.clone())
    }

    /// Current position, extrapolated from the last sample while playing.
    pub fn position_now(&self) -> Duration {
        let pos = if self.playing {
            self.position + self.sampled_at.elapsed()
        } else {
            self.position
        };
        match self.duration {
            Some(d) if pos > d => d,
            _ => pos,
        }
    }
}

pub struct Media {
    manager: SessionManager,
}

impl Media {
    /// Must be called on a thread where WinRT is initialised.
    pub fn new() -> windows::core::Result<Self> {
        let manager = SessionManager::RequestAsync()?.join()?;
        Ok(Self { manager })
    }

    pub fn current(&self) -> Option<NowPlaying> {
        let session = self.manager.GetCurrentSession().ok()?;
        let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;

        let title = props.Title().ok()?.to_string_lossy();
        if title.trim().is_empty() {
            return None;
        }
        let artist = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
        let album = props.AlbumTitle().map(|s| s.to_string_lossy()).unwrap_or_default();

        let playing = session
            .GetPlaybackInfo()
            .and_then(|i| i.PlaybackStatus())
            .map(|s| s == Status::Playing)
            .unwrap_or(false);

        let mut duration = None;
        let mut position = Duration::ZERO;
        if let Ok(tl) = session.GetTimelineProperties() {
            let start = tl.StartTime().map(|t| t.duration).unwrap_or(0);
            let end = tl.EndTime().map(|t| t.duration).unwrap_or(0);
            if end > start {
                duration = Some(ticks(end - start));
            }
            let raw = tl.Position().map(|t| t.duration).unwrap_or(0) - start;
            position = ticks(raw.max(0));

            // Players only push timeline updates occasionally (e.g. on seek/pause),
            // so add the time elapsed since the player last reported its position.
            if playing {
                let since = tl
                    .LastUpdatedTime()
                    .ok()
                    .filter(|t| t.universal_time > 0)
                    .and_then(|t| SystemTime::try_from(t).ok())
                    .and_then(|t| SystemTime::now().duration_since(t).ok());
                if let Some(since) = since {
                    position += since;
                }
            }
            if let Some(d) = duration {
                position = position.min(d);
            }
        }

        Some(NowPlaying {
            title,
            artist,
            album,
            duration,
            position,
            sampled_at: Instant::now(),
            playing,
        })
    }
}

/// WinRT TimeSpan ticks (100 ns) → Duration.
fn ticks(t: i64) -> Duration {
    Duration::from_nanos(t.max(0) as u64 * 100)
}
