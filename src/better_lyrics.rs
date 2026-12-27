//! Client for the public Better Lyrics API (https://docs.betterlyrics.org): lyrics with a
//! start and end for every syllable. Without a key it only serves songs in its cache.

use crate::lrc::{self, Ttml};
use crate::lrclib::{LENGTH_SLACK, USER_AGENT};
use serde::Deserialize;
use std::time::Duration;

const URL: &str = "https://api.betterlyrics.org/getLyrics";
/// Short, because the other sources wait on this.
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Deserialize)]
struct Reply {
    ttml: String,
}

pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Self { agent }
    }

    /// Lyrics for a song this long, with word or only line timings.
    /// Any failure is `None`: the other sources take over.
    pub fn find(&self, title: &str, artist: &str, album: &str, secs: f64) -> Option<Ttml> {
        if title.is_empty() || artist.is_empty() {
            return None;
        }
        // The cache goes by album too, and players don't always name it the same way.
        let albums: &[&str] = if album.is_empty() { &[""] } else { &[album, ""] };
        for album in albums {
            let mut req = self.agent.get(URL).query("s", title).query("a", artist);
            if !album.is_empty() {
                req = req.query("al", *album);
            }
            let mut resp = req.query("d", (secs.round() as u32).to_string()).call().ok()?;
            match resp.status().as_u16() {
                200 => {
                    let found = read(&resp.body_mut().read_to_string().ok()?, secs);
                    if found.is_some() {
                        return found;
                    }
                }
                401 | 404 => {}   // not in its cache
                _ => return None, // busy or down: don't ask again
            }
        }
        None
    }
}

/// The lyrics in a reply, unless they were timed to a version of another length.
fn read(body: &str, secs: f64) -> Option<Ttml> {
    let reply: Reply = serde_json::from_str(body).ok()?;
    let fits = |d: Duration| (d.as_secs_f64() - secs).abs() <= LENGTH_SLACK;
    lrc::parse_ttml(&reply.ttml).filter(|t| t.duration.is_some_and(fits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(dur: &str) -> String {
        // Romanized lines in the head must not end up among the lyrics.
        let ttml = format!(
            r#"<tt><head><metadata><transliteration><text for="L1"><span begin="1.0" end="1.5">a</span></text></transliteration></metadata></head><body {dur}><div><p begin="1.0" end="2.0"><span begin="1.0" end="1.5">아</span><span begin="1.5" end="2.0">파트</span></p></div></body></tt>"#
        );
        serde_json::json!({ "ttml": ttml }).to_string()
    }

    #[test]
    fn reads_reply_of_matching_length() {
        let t = read(&reply(r#"dur="2:49.917""#), 170.0).unwrap();
        assert_eq!(t.lines.len(), 1);
        assert_eq!((t.lines[0].text.as_str(), t.lines[0].words.len()), ("아파트", 2));
    }

    #[test]
    fn refuses_other_lengths_and_bad_replies() {
        assert!(read(&reply(r#"dur="2:49.917""#), 180.0).is_none());
        assert!(read(&reply(""), 170.0).is_none());
        for bad in ["", "Too Many Requests", r#"{"error":"API key required"}"#, r#"{"ttml":""}"#] {
            assert!(read(bad, 170.0).is_none(), "{bad}");
        }
    }
}
