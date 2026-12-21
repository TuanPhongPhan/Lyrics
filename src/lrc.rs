//! Synced lyrics: a minimal LRC parser and LRCLIB's word-timed Lyricsfile.

use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub time: Duration,
    pub text: String,
    /// When the line ends, if known (Lyricsfile only).
    pub end: Option<Duration>,
    /// Word timings, if known (Lyricsfile only). Word texts include their trailing space.
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: Duration,
    pub text: String,
}

/// Parse an LRC document into lines sorted by timestamp.
/// Supports multiple timestamps per line and the `[offset:+/-ms]` tag.
pub fn parse(src: &str) -> Vec<Line> {
    let mut offset_ms: i64 = 0;
    let mut lines = Vec::new();

    for raw in src.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();

        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let tag = &stripped[..end];
            rest = &stripped[end + 1..];

            if let Some(ms) = parse_timestamp(tag) {
                times.push(ms);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                offset_ms = v.trim().parse().unwrap_or(0);
            }
            // other metadata tags ([ar:], [ti:], ...) are ignored
        }

        let text = rest.trim().to_string();
        for ms in times {
            lines.push((ms, text.clone()));
        }
    }

    // Positive offset means lyrics should appear earlier.
    let mut out: Vec<Line> = lines
        .into_iter()
        .map(|(ms, text)| Line {
            time: Duration::from_millis((ms - offset_ms).max(0) as u64),
            text,
            ..Default::default()
        })
        .collect();
    out.sort_by_key(|l| l.time);
    out
}

/// `mm:ss`, `mm:ss.xx`, `mm:ss.xxx` (also `:` as fraction separator) → milliseconds.
fn parse_timestamp(tag: &str) -> Option<i64> {
    let (min, rest) = tag.split_once(':')?;
    let min: i64 = min.trim().parse().ok()?;
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    let sec: i64 = sec.trim().parse().ok()?;
    let frac_ms = if frac.is_empty() {
        0
    } else {
        if !frac.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let digits: String = frac.chars().take(3).collect();
        let v: i64 = digits.parse().ok()?;
        match digits.len() {
            1 => v * 100,
            2 => v * 10,
            _ => v,
        }
    };
    Some(min * 60_000 + sec * 1000 + frac_ms)
}

#[derive(Deserialize)]
struct LfDoc {
    #[serde(default)]
    lines: Vec<LfLine>,
}

#[derive(Deserialize)]
struct LfLine {
    #[serde(default)]
    text: String,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    #[serde(default)]
    words: Vec<LfWord>,
}

#[derive(Deserialize)]
struct LfWord {
    #[serde(default)]
    text: String,
    start_ms: u64,
}

/// Parse LRCLIB's Lyricsfile YAML. Returns `None` unless it has word timings.
pub fn parse_lyricsfile(yaml: &str) -> Option<Vec<Line>> {
    let doc: LfDoc = serde_norway::from_str(yaml).ok()?;
    if !doc.lines.iter().any(|l| !l.words.is_empty()) {
        return None;
    }
    let mut lines: Vec<Line> = doc
        .lines
        .into_iter()
        .filter_map(|l| {
            let start = l.start_ms.or_else(|| l.words.first().map(|w| w.start_ms))?;
            let mut words: Vec<Word> = l
                .words
                .into_iter()
                .map(|w| Word { start: Duration::from_millis(w.start_ms), text: w.text })
                .collect();
            words.sort_by_key(|w| w.start);
            let text = if l.text.trim().is_empty() {
                words.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_string()
            } else {
                l.text.trim().to_string()
            };
            Some(Line {
                time: Duration::from_millis(start),
                text,
                end: l.end_ms.map(Duration::from_millis),
                words,
            })
        })
        .collect();
    lines.sort_by_key(|l| l.time);
    Some(lines)
}

/// A row in the lyrics view: a lyric line, or an instrumental break shown as dots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    Line(usize),
    Gap { start: Duration, end: Duration },
}

/// Show an intro gap when the first line starts at least this late.
const INTRO_MIN: Duration = Duration::from_secs(3);
/// Show a gap after a word-timed line when the next one starts at least this much later.
const BREAK_MIN: Duration = Duration::from_secs(4);
/// Empty LRC lines (instrumental markers) shorter than this aren't worth dots.
const EMPTY_MIN: Duration = Duration::from_secs(2);

/// Rows to display, each with the time it becomes current, in time order.
pub fn rows(lines: &[Line]) -> Vec<(Duration, Row)> {
    let mut out = Vec::with_capacity(lines.len() + 4);
    if let Some(first) = lines.first() {
        if first.time >= INTRO_MIN {
            out.push((Duration::ZERO, Row::Gap { start: Duration::ZERO, end: first.time }));
        }
    }
    for (i, line) in lines.iter().enumerate() {
        let next = lines.get(i + 1).map(|n| n.time);
        if line.text.trim().is_empty() && line.words.is_empty() {
            // Instrumental marker: dots until the next line.
            if let Some(next) = next.filter(|n| n.saturating_sub(line.time) >= EMPTY_MIN) {
                out.push((line.time, Row::Gap { start: line.time, end: next }));
            }
            continue;
        }
        out.push((line.time, Row::Line(i)));
        // Word-timed lines know when they end: show dots in a long pause after them.
        if let (Some(end), Some(next)) = (line.end, next) {
            if end > line.time && next.saturating_sub(end) >= BREAK_MIN {
                out.push((end, Row::Gap { start: end, end: next }));
            }
        }
    }
    out
}

/// Index of the row that is current at `pos` (last row starting at or before it).
pub fn current_row(rows: &[(Duration, Row)], pos: Duration) -> Option<usize> {
    rows.partition_point(|(start, _)| *start <= pos).checked_sub(1)
}

/// How far through a gap `pos` is, 0.0–1.0.
pub fn gap_progress(start: Duration, end: Duration, pos: Duration) -> f32 {
    let span = end.saturating_sub(start).as_secs_f32().max(0.001);
    (pos.saturating_sub(start).as_secs_f32() / span).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn parses_basic_lines() {
        let l = parse("[00:12.34]Hello\n[01:02.5]World\n[ar:Someone]");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], Line { time: ms(12_340), text: "Hello".into(), ..Default::default() });
        assert_eq!(l[1], Line { time: ms(62_500), text: "World".into(), ..Default::default() });
    }

    #[test]
    fn three_digit_fraction_and_no_fraction() {
        let l = parse("[00:01.234]a\n[00:02]b");
        assert_eq!(l[0].time, ms(1234));
        assert_eq!(l[1].time, ms(2000));
    }

    #[test]
    fn multiple_timestamps_sorted() {
        let l = parse("[00:10.00][00:30.00]Chorus\n[00:20.00]Verse");
        let texts: Vec<_> = l.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Chorus", "Verse", "Chorus"]);
    }

    #[test]
    fn empty_text_lines_kept() {
        let l = parse("[00:05.00]\n[00:06.00]x");
        assert_eq!(l[0].text, "");
    }

    #[test]
    fn offset_tag_applied() {
        let l = parse("[offset:500]\n[00:02.00]x");
        assert_eq!(l[0].time, ms(1500));
    }

    const SAMPLE: &str = "version: '1.0'
metadata:
  title: less
lines:
- text: I feel it again
  start_ms: 12030
  end_ms: 16310
  words:
  - text: 'I '
    start_ms: 12030
  - text: 'feel '
    start_ms: 13822
  - text: 'it '
    start_ms: 14241
  - text: again
    start_ms: 14489
- text: My stomach's in knots
  start_ms: 24750
  words:
  - text: 'My '
    start_ms: 24750
  - text: 'stomach''s '
    start_ms: 25164
";

    #[test]
    fn parses_lyricsfile_words() {
        let l = parse_lyricsfile(SAMPLE).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].time, ms(12_030));
        assert_eq!(l[0].end, Some(ms(16_310)));
        assert_eq!(l[0].words.len(), 4);
        assert_eq!(l[0].words[1], Word { start: ms(13_822), text: "feel ".into() });
        // Missing end_ms is fine; quotes inside words survive.
        assert_eq!(l[1].end, None);
        assert_eq!(l[1].words[1].text, "stomach's ");
    }

    #[test]
    fn lyricsfile_without_words_is_none() {
        let yaml = "version: '1.0'\nlines:\n- text: hi\n  start_ms: 1000\n";
        assert!(parse_lyricsfile(yaml).is_none());
        assert!(parse_lyricsfile("not: [valid").is_none());
    }

    #[test]
    fn current_row_edges() {
        let l = parse("[00:01.00]a\n[00:03.00]b\n[00:05.00]c");
        let r = rows(&l);
        assert_eq!(r.len(), 3); // no intro gap: first line starts before 3 s
        assert_eq!(current_row(&r, ms(0)), None);
        assert_eq!(current_row(&r, ms(1000)), Some(0));
        assert_eq!(current_row(&r, ms(2999)), Some(0));
        assert_eq!(current_row(&r, ms(4000)), Some(1));
        assert_eq!(current_row(&r, ms(99_000)), Some(2));
        assert_eq!(current_row(&[], ms(1000)), None);
    }

    #[test]
    fn intro_and_empty_line_gaps() {
        let l = parse("[00:12.00]first\n[00:15.00]\n[00:30.00]after solo\n[00:31.00]\n[00:32.00]x");
        let r = rows(&l);
        assert_eq!(r[0], (ms(0), Row::Gap { start: ms(0), end: ms(12_000) }));
        assert_eq!(r[1], (ms(12_000), Row::Line(0)));
        assert_eq!(r[2], (ms(15_000), Row::Gap { start: ms(15_000), end: ms(30_000) }));
        assert_eq!(r[3], (ms(30_000), Row::Line(2)));
        // The 1 s empty line at 0:31 is too short for dots.
        assert_eq!(r[4], (ms(32_000), Row::Line(4)));
        assert_eq!(r.len(), 5);
        assert_eq!(current_row(&r, ms(20_000)), Some(2));
    }

    #[test]
    fn gap_after_word_timed_line() {
        let line = |t: u64, end: u64| Line {
            time: ms(t),
            text: "w".into(),
            end: Some(ms(end)),
            words: vec![Word { start: ms(t), text: "w".into() }],
        };
        // 1 s pause: no gap. 10 s pause: gap from the line's end.
        let r = rows(&[line(1000, 2000), line(3000, 5000), line(15_000, 16_000)]);
        assert_eq!(r.len(), 4);
        assert_eq!(r[2], (ms(5000), Row::Gap { start: ms(5000), end: ms(15_000) }));
        assert!((gap_progress(ms(5000), ms(15_000), ms(10_000)) - 0.5).abs() < 1e-6);
    }
}
