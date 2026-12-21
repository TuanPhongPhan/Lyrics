//! Reads the currently playing track from Windows' media session (SMTC).
//! Works with any app that shows up in the Windows volume/media flyout
//! (Spotify, browsers, Apple Music, foobar2000, ...).

use std::time::{Duration, Instant, SystemTime};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IInputStream};
use windows::core::Interface;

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
    /// The player accepts seek requests from Windows.
    pub can_seek: bool,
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

    /// How far into the song we are, 0..=1 (None if the player gives no length).
    pub fn progress(&self) -> Option<f32> {
        let d = self.duration?;
        Some((self.position_now().as_secs_f32() / d.as_secs_f32().max(1.0)).clamp(0.0, 1.0))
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
        let session = self.session()?;
        let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;

        let title = props.Title().ok()?.to_string_lossy();
        if title.trim().is_empty() {
            return None;
        }
        let artist = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
        let album = props.AlbumTitle().map(|s| s.to_string_lossy()).unwrap_or_default();

        let info = session.GetPlaybackInfo().ok();
        let playing = info
            .as_ref()
            .and_then(|i| i.PlaybackStatus().ok())
            .is_some_and(|s| s == Status::Playing);
        let can_seek = info
            .as_ref()
            .and_then(|i| i.Controls().ok())
            .and_then(|c| c.IsPlaybackPositionEnabled().ok())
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
            can_seek,
        })
    }

    fn session(&self) -> Option<Session> {
        self.manager.GetCurrentSession().ok()
    }

    /// Encoded cover image (usually JPEG or PNG) of the current track, if the player gives one.
    pub fn thumbnail(&self) -> Option<Vec<u8>> {
        let props = self.session()?.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
        let size = u32::try_from(stream.Size().ok()?).ok().filter(|&n| n > 0 && n < 20_000_000)?;
        let reader = DataReader::CreateDataReader(&stream.cast::<IInputStream>().ok()?).ok()?;
        let loaded = reader.LoadAsync(size).ok()?.join().ok()?;
        let mut buf = vec![0u8; loaded as usize];
        reader.ReadBytes(&mut buf).ok()?;
        Some(buf)
    }

    /// Ask the player to jump to `pos` (measured from the start of the track).
    pub fn seek(&self, pos: Duration) -> bool {
        let Some(session) = self.session() else { return false };
        let start = session
            .GetTimelineProperties()
            .and_then(|t| t.StartTime())
            .map(|t| t.duration)
            .unwrap_or(0);
        let target = start + (pos.as_nanos() / 100) as i64;
        session
            .TryChangePlaybackPositionAsync(target)
            .and_then(|op| op.join())
            .unwrap_or(false)
    }

    pub fn play_pause(&self) {
        if let Some(s) = self.session() {
            let _ = s.TryTogglePlayPauseAsync().and_then(|op| op.join());
        }
    }

    pub fn next(&self) {
        if let Some(s) = self.session() {
            let _ = s.TrySkipNextAsync().and_then(|op| op.join());
        }
    }

    pub fn previous(&self) {
        if let Some(s) = self.session() {
            let _ = s.TrySkipPreviousAsync().and_then(|op| op.join());
        }
    }
}

/// WinRT TimeSpan ticks (100 ns) → Duration.
fn ticks(t: i64) -> Duration {
    Duration::from_nanos(t.max(0) as u64 * 100)
}
