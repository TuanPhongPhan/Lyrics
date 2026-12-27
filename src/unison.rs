//! Client for Unison (https://unison.betterlyrics.org), the community lyrics database
//! of Better Lyrics. Used for word timings LRCLIB doesn't have.

use crate::lrc::{self, Line};
use crate::lrclib::{LENGTH_SLACK, USER_AGENT, same_song};
use serde::Deserialize;
use std::time::Duration;

const URL: &str = "https://unison.betterlyrics.org/lyrics";
/// Short, because LRCLIB's lyrics may be waiting on this.
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Deserialize)]
struct Reply {
    data: Option<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    song: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    lyrics: String,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub title: String,
    pub artist: String,
    pub lines: Vec<Line>,
    /// Length of the song the lyrics were timed to, if they say.
    duration: Option<Duration>,
}

impl Found {
    pub fn word_timed(&self) -> bool {
        self.lines.iter().any(|l| !l.words.is_empty())
    }

    /// Whether these can be used for a song this long. Word timings need a known, matching
    /// length; line timings (a last resort) only must not contradict it.
    fn fits(&self, secs: Option<f64>) -> bool {
        match (self.duration, secs) {
            (Some(d), Some(secs)) => (d.as_secs_f64() - secs).abs() <= LENGTH_SLACK,
            _ if self.word_timed() => false,
            (None, Some(secs)) => self.lines.last().is_some_and(|l| l.time.as_secs_f64() <= secs),
            (_, None) => true,
        }
    }
}

pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Self { agent }
    }

    /// Timed lyrics for the song. Any failure is `None`: this is only ever an extra source.
    pub fn find(&self, title: &str, artist: &str, album: &str, secs: Option<f64>) -> Option<Found> {
        if title.is_empty() || artist.is_empty() {
            return None;
        }
        let mut req = self.agent.get(URL).query("song", title).query("artist", artist);
        if !album.is_empty() {
            req = req.query("album", album);
        }
        if let Some(secs) = secs {
            req = req.query("duration", (secs.round() as u32).to_string());
        }
        let body = req.call().ok()?.body_mut().read_to_string().ok()?;
        read(&body).filter(|f| same_song(&f.title, &f.artist, title, artist) && f.fits(secs))
    }
}

fn read(body: &str) -> Option<Found> {
    let e = serde_json::from_str::<Reply>(body).ok()?.data?;
    let (lines, duration) = match e.format.as_str() {
        "ttml" => {
            let t = lrc::parse_ttml(&e.lyrics)?;
            (t.lines, t.duration)
        }
        "lrc" => (lrc::parse(&e.lyrics), None),
        _ => return None,
    };
    (!lines.is_empty()).then_some(Found { title: e.song, artist: e.artist, lines, duration })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(format: &str, lyrics: &str) -> String {
        serde_json::json!({ "success": true, "data": {
            "song": "S", "artist": "A", "album": null, "format": format, "lyrics": lyrics,
        }})
        .to_string()
    }
    const TTML: &str =
        r#"<tt><body dur="3:20"><p begin="1.0" end="2.0"><span begin="1.0" end="2.0">Hi</span></p></body></tt>"#;

    #[test]
    fn reads_unison_reply() {
        let f = read(&reply("ttml", TTML)).unwrap();
        assert!(f.word_timed());
        assert_eq!((f.title.as_str(), f.lines[0].text.as_str()), ("S", "Hi"));
        assert!(!read(&reply("lrc", "[00:01.00]Hi")).unwrap().word_timed());
    }

    #[test]
    fn bad_unison_reply_is_none() {
        for bad in ["", "<html>", "{}", r#"{"success":false,"error":"Lyrics not found"}"#] {
            assert!(read(bad).is_none(), "{bad}");
        }
        assert!(read(&reply("ttml", "<tt><body>")).is_none());
        assert!(read(&reply("plain", "Hi")).is_none());
        assert!(read(&reply("lrc", "Hi")).is_none());
    }

    #[test]
    fn unison_length_must_match() {
        let f = read(&reply("ttml", TTML)).unwrap();
        assert!(f.fits(Some(201.5)));
        assert!(!f.fits(Some(210.0)));
        assert!(!f.fits(None));
        // Word timings of unknown length are refused; line timings are a last resort.
        assert!(!read(&reply("lrc", "[00:01.00]<00:01.00>Hi")).unwrap().fits(Some(200.0)));
        let lines = read(&reply("lrc", "[03:00.00]Hi")).unwrap();
        assert!(lines.fits(Some(200.0)) && !lines.fits(Some(100.0)));
    }
}
