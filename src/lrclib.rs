//! Client for the LRCLIB API (https://lrclib.net/docs).

use serde::Deserialize;
use std::time::Duration;

const BASE: &str = "https://lrclib.net/api";
pub const USER_AGENT: &str = concat!("Lyrics v", env!("CARGO_PKG_VERSION"), " (local desktop app)");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: i64,
    pub track_name: String,
    pub artist_name: String,
    #[serde(default)]
    pub album_name: Option<String>,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
    /// True when `lyricsfile` has word-level timings.
    #[serde(default)]
    pub has_word_sync: bool,
    #[serde(default)]
    pub lyricsfile: Option<String>,
}

pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Self { agent }
    }

    /// Best-effort lookup: exact `/api/get` first, then `/api/search` fallbacks.
    /// Returns `Ok(None)` when nothing was found.
    pub fn find(
        &self,
        title: &str,
        artist: &str,
        album: &str,
        duration_secs: Option<f64>,
    ) -> Result<Option<Record>, String> {
        if !artist.is_empty() {
            if let Some(r) = self.get(title, artist, album, duration_secs)? {
                return Ok(Some(r));
            }
        }

        let clean = clean_title(title);
        if !artist.is_empty() {
            let q = [("track_name", clean.clone()), ("artist_name", artist.to_string())];
            if let Some(best) = pick_best(self.search(&q)?, duration_secs) {
                return Ok(Some(best));
            }
        }

        // Browser/YouTube titles often look like "Artist - Song", with the channel
        // (e.g. a dance studio) as the "artist". Use the artist from the title instead.
        if let Some((split_artist, song)) = split_artist_title(title) {
            let q = [("track_name", song.clone()), ("artist_name", split_artist.clone())];
            let results = self.search(&q)?;
            // Videos are often longer or shorter than the song (intros, outros), so if
            // nothing matches the length, still take the best match by name.
            let best = pick_best(results.clone(), duration_secs).or_else(|| pick_best(results, None));
            if let Some(best) = best {
                return Ok(Some(best));
            }
            let q = [("q", format!("{split_artist} {song}"))];
            if let Some(best) = pick_best(self.search(&q)?, duration_secs) {
                return Ok(Some(best));
            }
        }

        let q = [("q", format!("{artist} {clean}").trim().to_string())];
        Ok(pick_best(self.search(&q)?, duration_secs))
    }

    /// A version of this very song with word timings. Only one of the same length will do:
    /// another edit's words would be sung at other times.
    pub fn find_word_timed(&self, title: &str, artist: &str, secs: f64) -> Result<Option<Record>, String> {
        // Collaborations are often filed under the first artist alone.
        let first = first_artist(artist);
        for name in std::iter::once(artist).chain((first != artist).then_some(first)) {
            let q = [("track_name", clean_title(title)), ("artist_name", name.to_string())];
            if let Some(r) = pick_word_timed(self.search(&q)?, title, artist, secs) {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    fn get(
        &self,
        title: &str,
        artist: &str,
        album: &str,
        duration_secs: Option<f64>,
    ) -> Result<Option<Record>, String> {
        let mut params = vec![
            ("track_name", title.to_string()),
            ("artist_name", artist.to_string()),
        ];
        if !album.is_empty() {
            params.push(("album_name", album.to_string()));
        }
        if let Some(d) = duration_secs.filter(|d| (1.0..=3600.0).contains(d)) {
            params.push(("duration", (d.round() as u32).to_string()));
        }
        self.request::<Record>("/get", &params)
    }

    /// Free-text search over title, artist and album (for the manual search box).
    pub fn search_text(&self, query: &str) -> Result<Vec<Record>, String> {
        self.search(&[("q", query.trim().to_string())])
    }

    fn search(&self, params: &[(&str, String)]) -> Result<Vec<Record>, String> {
        Ok(self.request::<Vec<Record>>("/search", params)?.unwrap_or_default())
    }

    /// GET with retry on 429/503 (honours `Retry-After`). 404 → `Ok(None)`.
    fn request<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<Option<T>, String> {
        let url = format!("{BASE}{path}");
        for attempt in 0..3 {
            let mut req = self.agent.get(&url);
            for (k, v) in params {
                req = req.query(*k, v);
            }
            let mut resp = req.call().map_err(|e| format!("network error: {e}"))?;
            let status = resp.status().as_u16();
            match status {
                200 => {
                    return resp
                        .body_mut()
                        .read_json::<T>()
                        .map(Some)
                        .map_err(|e| format!("bad response from LRCLIB: {e}"));
                }
                404 => return Ok(None),
                429 | 503 if attempt < 2 => {
                    let wait = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok())
                        .unwrap_or(1)
                        .min(30);
                    std::thread::sleep(Duration::from_millis(wait * 1000 + 250 * attempt));
                }
                _ => {
                    let body = resp.body_mut().read_to_string().unwrap_or_default();
                    return Err(format!("LRCLIB returned {status}: {}", body.trim()));
                }
            }
        }
        Err("LRCLIB is busy, try again later".into())
    }
}

/// Prefer records with synced lyrics, then the closest duration (within 10s if known).
fn pick_best(results: Vec<Record>, duration_secs: Option<f64>) -> Option<Record> {
    let score = |r: &Record| {
        let has_lyrics = r.synced_lyrics.is_some() || r.plain_lyrics.is_some() || r.instrumental;
        let synced = r.synced_lyrics.is_some();
        let diff = duration_secs.map(|d| (r.duration - d).abs()).unwrap_or(0.0);
        (has_lyrics, synced, diff)
    };
    results
        .into_iter()
        .filter(|r| match duration_secs {
            Some(d) if d > 0.0 => (r.duration - d).abs() <= 10.0,
            _ => true,
        })
        .filter(|r| score(r).0)
        .min_by(|a, b| {
            let (_, sa, da) = score(a);
            let (_, sb, db) = score(b);
            sb.cmp(&sa).then(da.total_cmp(&db))
        })
}

/// How far a word-timed version's length may be from the song's, in seconds.
pub const LENGTH_SLACK: f64 = 3.0;

fn pick_word_timed(results: Vec<Record>, title: &str, artist: &str, secs: f64) -> Option<Record> {
    let off = |r: &Record| (r.duration - secs).abs();
    results
        .into_iter()
        .filter(|r| r.has_word_sync && r.lyricsfile.is_some() && off(r) <= LENGTH_SLACK)
        .filter(|r| same_song(&r.track_name, &r.artist_name, title, artist))
        .min_by(|a, b| off(a).total_cmp(&off(b)))
}

/// "ROSÉ & Bruno Mars" → "ROSÉ".
fn first_artist(artist: &str) -> &str {
    let cut = [", ", " & ", " x ", " feat. ", " ft. ", "; "].iter().filter_map(|sep| artist.find(sep)).min();
    artist[..cut.unwrap_or(artist.len())].trim()
}

/// Same title, and one artist credit contains the other ("ROSÉ" and "ROSÉ, Bruno Mars").
pub fn same_song(title_a: &str, artist_a: &str, title_b: &str, artist_b: &str) -> bool {
    let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    // A title of only symbols has no letters to compare; use it as it is.
    let title = |s: &str| Some(norm(&clean_title(s))).filter(|t| !t.is_empty()).unwrap_or_else(|| s.trim().into());
    let (a, b) = (norm(artist_a), norm(artist_b));
    title(title_a) == title(title_b) && !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// Split a video-style title like `Ariana Grande - we can't be friends (Official Video)`
/// into `("Ariana Grande", "we can't be friends")`. `None` if there's no separator.
pub fn split_artist_title(title: &str) -> Option<(String, String)> {
    let (artist, song) = [" - ", " – ", " — ", " | "]
        .iter()
        .find_map(|sep| title.split_once(sep))?;
    let trim = |s: &str| s.trim().trim_matches(['"', '“', '”', '\'']).trim().to_string();
    let artist = trim(&clean_title(artist));
    let song = trim(&clean_title(song));
    (!artist.is_empty() && !song.is_empty()).then_some((artist, song))
}

/// Remove common noise from titles: "(Official Video)", "- Remastered 2011", "[Lyrics]", "feat. X".
pub fn clean_title(title: &str) -> String {
    let mut s = title.to_string();

    // Drop bracketed parts that are noise: (...) and [...]
    let noise = [
        "official", "video", "audio", "lyric", "remaster", "live", "hd", "hq", "4k", "mv", "visualizer",
        "feat", "ft.", "explicit", "clean", "version",
    ];
    for (open, close) in [('(', ')'), ('[', ']')] {
        loop {
            let Some(start) = s.find(open) else { break };
            let Some(len) = s[start..].find(close) else { break };
            let inner = s[start + 1..start + len].to_lowercase();
            if noise.iter().any(|n| inner.contains(n)) {
                s.replace_range(start..start + len + 1, "");
            } else {
                // keep it but stop scanning to avoid looping forever
                break;
            }
        }
    }

    // " - Remastered 2011", " - Live at ..." suffixes
    if let Some(i) = s.rfind(" - ") {
        let tail = s[i + 3..].to_lowercase();
        if ["remaster", "live", "version", "mix", "edit", "mono", "stereo"].iter().any(|n| tail.contains(n)) {
            s.truncate(i);
        }
    }

    // trailing "feat. X" / "ft. X"
    let lower = s.to_lowercase();
    for marker in [" feat. ", " ft. ", " featuring "] {
        if let Some(i) = lower.find(marker) {
            s.truncate(i);
            break;
        }
    }

    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_titles() {
        assert_eq!(clean_title("Song (Official Video)"), "Song");
        assert_eq!(clean_title("Song - Remastered 2011"), "Song");
        assert_eq!(clean_title("Song [Lyrics] (feat. Bob)"), "Song");
        assert_eq!(clean_title("Song feat. Bob"), "Song");
        assert_eq!(clean_title("Song (Interlude)"), "Song (Interlude)");
        assert_eq!(clean_title("Plain"), "Plain");
    }

    #[test]
    fn splits_video_titles() {
        let s = split_artist_title;
        assert_eq!(
            s("Ariana Grande - we can't be friends (Official Video)"),
            Some(("Ariana Grande".into(), "we can't be friends".into()))
        );
        assert_eq!(s("Olivia Rodrigo – \"vampire\" [Lyrics]"), Some(("Olivia Rodrigo".into(), "vampire".into())));
        assert_eq!(s("Drake ft. Rihanna - Too Good"), Some(("Drake".into(), "Too Good".into())));
        assert_eq!(s("happier"), None);
        assert_eq!(s(" - song"), None);
    }

    fn rec(duration: f64, synced: bool) -> Record {
        Record {
            id: 0,
            track_name: String::new(),
            artist_name: String::new(),
            album_name: None,
            duration,
            instrumental: false,
            plain_lyrics: Some("x".into()),
            synced_lyrics: synced.then(|| "[00:01.00]x".into()),
            has_word_sync: false,
            lyricsfile: None,
        }
    }

    #[test]
    fn picks_synced_then_closest() {
        let best = pick_best(vec![rec(200.0, false), rec(205.0, true), rec(201.0, true)], Some(200.0)).unwrap();
        assert_eq!(best.duration, 201.0);
        assert!(pick_best(vec![rec(300.0, true)], Some(200.0)).is_none());
    }

    #[test]
    fn word_timed_must_match_length_and_name() {
        let word = |title: &str, artist: &str, duration: f64| Record {
            track_name: title.into(),
            artist_name: artist.into(),
            has_word_sync: true,
            lyricsfile: Some("x".into()),
            ..rec(duration, true)
        };
        let pick = |r: Record| pick_word_timed(vec![r], "the cure", "Olivia Rodrigo", 297.0);
        assert!(pick(word("The Cure (Explicit)", "Olivia Rodrigo", 298.0)).is_some());
        assert!(pick(word("the cure", "Olivia Rodrigo", 303.0)).is_none()); // another edit
        assert!(pick(word("the cure", "Lady Gaga", 297.0)).is_none());
        assert!(pick(word("the cure (sped up)", "Olivia Rodrigo", 297.0)).is_none());
        assert!(pick(rec(297.0, true)).is_none()); // no word timings
        let both = vec![word("APT.", "ROSÉ, Bruno Mars", 172.0), word("APT.", "ROSÉ", 170.0)];
        assert_eq!(pick_word_timed(both, "APT.", "ROSÉ", 169.9).unwrap().duration, 170.0);
    }

    #[test]
    fn finds_the_first_artist() {
        assert_eq!(first_artist("ROSÉ & Bruno Mars"), "ROSÉ");
        assert_eq!(first_artist("A, B & C"), "A");
        assert_eq!(first_artist("The Weeknd"), "The Weeknd");
    }
}
