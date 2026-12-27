//! Synced lyrics: a minimal LRC parser and LRCLIB's word-timed Lyricsfile.

use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub time: Duration,
    pub text: String,
    /// When the line ends, if known.
    pub end: Option<Duration>,
    /// Word (or syllable) timings, if known. Word texts include their trailing space.
    pub words: Vec<Word>,
    /// How it's pronounced, for Chinese, Japanese and Korean.
    pub roman: Option<Roman>,
}

/// A line's pronunciation in Latin letters.
#[derive(Debug, Clone, PartialEq)]
pub struct Roman {
    pub text: String,
    /// Timed like the line's words; empty if it has none.
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: Duration,
    /// When it has been sung. Guessed from the next word if the source doesn't say.
    pub end: Duration,
    pub text: String,
}

/// Longest guessed word: a pause after a word isn't part of it.
const WORD_GUESS_MAX: Duration = Duration::from_millis(1500);
/// The same for each character of Chinese, Japanese and Korean, where a "word" can be
/// a whole phrase, as it has no spaces.
const CHAR_GUESS_MAX: Duration = Duration::from_millis(600);

/// A word before missing ends are filled in: start, end if known, text.
type RawWord = (Duration, Option<Duration>, String);

/// Fill in missing word ends from the next word's start, or the line's end for the last.
fn with_ends(raw: Vec<RawWord>, line_end: Option<Duration>) -> Vec<Word> {
    let starts: Vec<Duration> = raw.iter().map(|w| w.0).collect();
    raw.into_iter()
        .enumerate()
        .map(|(i, (start, end, text))| {
            let end = end.unwrap_or_else(|| {
                let chars = text.chars().filter(|c| crate::roman::is_foreign(*c)).count() as u32;
                let limit = start + WORD_GUESS_MAX.max(CHAR_GUESS_MAX * chars);
                starts.get(i + 1).copied().or(line_end).unwrap_or(limit).min(limit)
            });
            Word { start, end: end.max(start), text }
        })
        .collect()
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

        let (text, stamped) = split_word_stamps(rest.trim());
        // Word stamps are absolute, so they only fit a line that is sung once.
        let stamped = if times.len() == 1 { stamped } else { Vec::new() };
        for ms in times {
            lines.push((ms, text.clone(), stamped.clone()));
        }
    }

    // Positive offset means lyrics should appear earlier.
    let at = |ms: i64| Duration::from_millis((ms - offset_ms).max(0) as u64);
    lines.sort_by_key(|l| l.0);
    let starts: Vec<i64> = lines.iter().map(|l| l.0).collect();
    lines
        .into_iter()
        .enumerate()
        .map(|(i, (ms, text, stamped))| {
            let next = starts.get(i + 1).map(|n| at(*n));
            let raw = stamped.into_iter().map(|(start, end, t)| (at(start), end.map(at), t)).collect();
            Line { time: at(ms), text, words: with_ends(raw, next), ..Default::default() }
        })
        .collect()
}

/// Start and end in milliseconds, text.
type StampedWord = (i64, Option<i64>, String);

/// Take `<mm:ss.xx>` word stamps out of a line: its plain text, and its words.
/// A stamp with nothing after it only ends the word before.
fn split_word_stamps(text: &str) -> (String, Vec<StampedWord>) {
    let mut plain = String::new();
    let mut words: Vec<StampedWord> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let stamp = rest[open + 1..]
            .find('>')
            .and_then(|len| Some((parse_timestamp(&rest[open + 1..open + 1 + len])?, open + len + 2)));
        // A '<' that isn't a stamp is part of the lyrics.
        let cut = if stamp.is_some() { open } else { open + 1 };
        plain.push_str(&rest[..cut]);
        if let Some(word) = words.last_mut() {
            word.2.push_str(&rest[..cut]);
        }
        match stamp {
            Some((ms, after)) => {
                if let Some(word) = words.last_mut() {
                    word.1 = Some(ms);
                }
                words.push((ms, None, String::new()));
                rest = &rest[after..];
            }
            None => rest = &rest[cut..],
        }
    }
    plain.push_str(rest);
    if let Some(word) = words.last_mut() {
        word.2.push_str(rest);
    }
    // Some files put the space after the stamp: move it to the end of the word before.
    for i in 0..words.len() {
        if words[i].2.starts_with(' ') {
            words[i].2 = words[i].2.trim_start().to_string();
            if i > 0 && !words[i - 1].2.ends_with(' ') {
                words[i - 1].2.push(' ');
            }
        }
    }
    words.retain(|w| !w.2.trim().is_empty());
    (plain.split_whitespace().collect::<Vec<_>>().join(" "), words)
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
    end_ms: Option<u64>,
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
            let ms = Duration::from_millis;
            let mut raw: Vec<RawWord> =
                l.words.into_iter().map(|w| (ms(w.start_ms), w.end_ms.map(ms), w.text)).collect();
            raw.sort_by_key(|w| w.0);
            let words = with_ends(raw, l.end_ms.map(ms));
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
                roman: None,
            })
        })
        .collect();
    lines.sort_by_key(|l| l.time);
    Some(lines)
}

/// Lyrics from a TTML document (the format Unison uses).
#[derive(Debug, Clone, PartialEq)]
pub struct Ttml {
    pub lines: Vec<Line>,
    /// Length of the song they were timed to.
    pub duration: Option<Duration>,
}

/// What a TTML span holds.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Main,
    Backing,
    /// Translations.
    Skip,
}

/// A TTML line being read.
#[derive(Default)]
struct TtmlLine {
    /// Its id, which ties a pronunciation to its line.
    key: Option<String>,
    time: Option<Duration>,
    end: Option<Duration>,
    main: Vec<RawWord>,
    backing: Vec<RawWord>,
    /// Text outside any timed word (line-timed files).
    loose: String,
}

impl TtmlLine {
    fn words(&mut self, role: Role) -> &mut Vec<RawWord> {
        if role == Role::Backing { &mut self.backing } else { &mut self.main }
    }

    fn finish(self) -> Option<Line> {
        let mut raw = self.main;
        if let (Some(last), false) = (raw.last_mut(), self.backing.is_empty()) {
            if !last.2.ends_with(' ') {
                last.2.push(' ');
            }
        }
        raw.extend(self.backing);
        raw.retain(|w| !w.2.is_empty());
        let time = self.time.or_else(|| raw.first().map(|w| w.0))?;
        let text = if raw.is_empty() { self.loose } else { raw.iter().map(|w| w.2.as_str()).collect() };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then(|| Line { time, text, end: self.end, words: with_ends(raw, self.end), roman: None })
    }
}

/// Parse TTML. Syllables stay separate words with no space between them; backing vocals
/// go after the line's own words. `None` if it's malformed or has no timed lines.
pub fn parse_ttml(xml: &str) -> Option<Ttml> {
    use quick_xml::events::{BytesStart, Event};

    let attr = |e: &BytesStart, name: &str| -> Option<String> {
        let a = e.attributes().flatten().find(|a| a.key.as_ref() == name.as_bytes())?;
        String::from_utf8(a.value.to_vec()).ok()
    };
    let time = |e: &BytesStart, name: &str| attr(e, name).and_then(|v| ttml_time(&v));

    let mut reader = quick_xml::Reader::from_str(xml);
    let mut duration = None;
    let mut lines = Vec::new();
    let mut line: Option<TtmlLine> = None;
    // The role of each open <span>.
    let mut spans: Vec<Role> = Vec::new();
    // Pronunciations come first, in the head, by the key of their line.
    let mut romans: HashMap<String, Roman> = HashMap::new();
    let mut in_roman = false;

    loop {
        let mut text: Option<String> = None;
        match reader.read_event().ok()? {
            Event::Eof => break,
            Event::Start(e) => match e.local_name().as_ref() {
                b"body" => duration = time(&e, "dur"),
                b"p" => {
                    spans.clear();
                    line = Some(TtmlLine {
                        key: attr(&e, "itunes:key"),
                        time: time(&e, "begin"),
                        end: time(&e, "end"),
                        ..Default::default()
                    });
                }
                b"transliteration" => in_roman = attr(&e, "xml:lang").is_some_and(|l| l.ends_with("-Latn")),
                b"text" if in_roman => {
                    spans.clear();
                    // It has no time of its own; the line's is used.
                    line = Some(TtmlLine { key: attr(&e, "for"), time: Some(Duration::ZERO), ..Default::default() });
                }
                b"span" => {
                    let outer = spans.last().copied().unwrap_or(Role::Main);
                    let named = attr(&e, "ttm:role");
                    let role = match named.as_deref() {
                        _ if outer == Role::Skip => Role::Skip,
                        Some("x-bg") => Role::Backing,
                        Some(_) => Role::Skip,
                        None => outer,
                    };
                    // The span around backing vocals can be timed too; its words are inside it.
                    let start = time(&e, "begin").filter(|_| named.is_none() && role != Role::Skip);
                    if let (Some(line), Some(start)) = (line.as_mut(), start) {
                        line.words(role).push((start, time(&e, "end"), String::new()));
                    }
                    spans.push(role);
                }
                _ => {}
            },
            Event::Empty(e) if e.local_name().as_ref() == b"br" => text = Some(" ".into()),
            Event::End(e) => match e.local_name().as_ref() {
                b"span" => {
                    spans.pop();
                }
                b"transliteration" => in_roman = false,
                b"text" if in_roman => {
                    let Some(mut done) = line.take() else { continue };
                    if let (Some(key), Some(l)) = (done.key.take(), done.finish()) {
                        romans.insert(key, Roman { text: l.text, words: l.words });
                    }
                }
                b"p" => {
                    let Some(done) = line.take() else { continue };
                    let roman = done.key.as_ref().and_then(|k| romans.remove(k));
                    lines.extend(done.finish().map(|l| Line { roman, ..l }));
                }
                _ => {}
            },
            Event::Text(t) => text = Some(t.decode().ok()?.into_owned()),
            Event::GeneralRef(r) => {
                text = match r.resolve_char_ref().ok()? {
                    Some(c) => Some(c.to_string()),
                    None => quick_xml::escape::resolve_predefined_entity(&r.decode().ok()?).map(str::to_owned),
                };
            }
            _ => {}
        }

        let (Some(text), Some(line)) = (text, line.as_mut()) else { continue };
        let role = spans.last().copied().unwrap_or(Role::Main);
        if role == Role::Skip {
            continue;
        }
        let blank = text.trim().is_empty();
        match line.words(role).last_mut() {
            // Line breaks and indents in the file are just a space.
            Some(word) if blank => {
                if !word.2.ends_with(' ') {
                    word.2.push(' ');
                }
            }
            // Punctuation can come after the timed word it belongs to.
            Some(word) => word.2.push_str(&text),
            None => line.loose.push_str(&text),
        }
    }

    lines.sort_by_key(|l| l.time);
    (!lines.is_empty()).then_some(Ttml { lines, duration })
}

/// `h:mm:ss.fff`, `m:ss.fff` or `ss.fff`, with or without a trailing `s`.
fn ttml_time(v: &str) -> Option<Duration> {
    let mut secs = 0.0f64;
    for part in v.trim().trim_end_matches('s').split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
    }
    (0.0..1e6).contains(&secs).then(|| Duration::from_millis((secs * 1000.0).round() as u64))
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
        assert_eq!(l[0].words[1], Word { start: ms(13_822), end: ms(14_241), text: "feel ".into() });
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
            words: vec![Word { start: ms(t), end: ms(end), text: "w".into() }],
            roman: None,
        };
        // 1 s pause: no gap. 10 s pause: gap from the line's end.
        let r = rows(&[line(1000, 2000), line(3000, 5000), line(15_000, 16_000)]);
        assert_eq!(r.len(), 4);
        assert_eq!(r[2], (ms(5000), Row::Gap { start: ms(5000), end: ms(15_000) }));
        assert!((gap_progress(ms(5000), ms(15_000), ms(10_000)) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn guessed_word_ends() {
        let l = parse_lyricsfile(SAMPLE).unwrap();
        // From the next word, but never through a long pause.
        assert_eq!(l[0].words[1].end, ms(14_241));
        assert_eq!(l[0].words[0].end, ms(12_030 + 1500));
        // The last word runs to the line's end, with the same cap.
        assert_eq!(l[0].words[3].end, ms(14_489 + 1500));
    }

    #[test]
    fn parses_word_stamps() {
        let l = parse("[00:01.00]<00:01.00>Hi <00:01.50>there<00:02.00>\n[00:05.00] <00:05.00> a <00:05.20> b");
        assert_eq!(l[0].text, "Hi there");
        assert_eq!(l[0].words[0], Word { start: ms(1000), end: ms(1500), text: "Hi ".into() });
        assert_eq!(l[0].words[1], Word { start: ms(1500), end: ms(2000), text: "there".into() });
        assert_eq!(l[1].text, "a b");
        assert_eq!(l[1].words.iter().map(|w| w.text.as_str()).collect::<String>(), "a b");
        // Not a stamp: part of the lyrics.
        let l = parse("[00:01.00]I <3 you");
        assert_eq!((l[0].text.as_str(), l[0].words.len()), ("I <3 you", 0));
    }

    #[test]
    fn parses_ttml_words_and_syllables() {
        let xml = r#"<tt xmlns:ttm="x"><head><metadata><ttm:title>no</ttm:title></metadata></head><body dur="4:57.101"><div>
          <p begin="0:14.049" end="0:17.986"><span begin="0:14.049" end="0:14.238">pret</span><span begin="0:14.238" end="0:14.441">ty</span> <span begin="0:14.441" end="0:17.9">R&amp;B</span></p>
          <p begin="1:00" end="1:02">Just a line</p>
        </div></body></tt>"#;
        let t = parse_ttml(xml).unwrap();
        assert_eq!(t.duration, Some(ms(297_101)));
        assert_eq!(t.lines[0].text, "pretty R&B");
        assert_eq!(t.lines[0].words[1], Word { start: ms(14_238), end: ms(14_441), text: "ty ".into() });
        assert_eq!((t.lines[1].time, t.lines[1].text.as_str()), (ms(60_000), "Just a line"));
        assert!(t.lines[1].words.is_empty());
    }

    #[test]
    fn ttml_keeps_backing_vocals_and_skips_translations() {
        let xml = r#"<tt><body><p begin="1.0" end="4.0"><span begin="1.0" end="2.0">Go</span><span ttm:role="x-bg" begin="1.5" end="3.0"><span begin="1.5" end="2.5">(oh</span> <span begin="2.5" end="3.0">no)</span></span><span ttm:role="x-translation">Geh</span></p></body></tt>"#;
        let t = parse_ttml(xml).unwrap();
        assert_eq!(t.lines[0].text, "Go (oh no)");
        assert_eq!(t.lines[0].words.len(), 3);
        assert_eq!(t.lines[0].words[1].start, ms(1500));
    }

    #[test]
    fn ttml_brings_its_pronunciation() {
        let xml = r#"<tt><head><metadata><iTunesMetadata><translations><translation xml:lang="en-US"><text for="L1">Not this</text></translation></translations><transliterations><transliteration xml:lang="ko-Latn"><text for="L2"><span begin="3.0" end="3.5">sa</span><span begin="3.5" end="4.0">rang</span>)</text><text for="L3">jo a</text></transliteration></transliterations></iTunesMetadata></metadata></head><body dur="9.0"><div><p begin="1.0" end="2.0" itunes:key="L1">Hi</p><p begin="3.0" end="4.0" itunes:key="L2"><span begin="3.0" end="4.0">사랑</span></p><p begin="5.0" end="6.0" itunes:key="L3">좋아</p></div></body></tt>"#;
        let t = parse_ttml(xml).unwrap();
        assert_eq!(t.lines.len(), 3);
        assert_eq!(t.lines[0].roman, None);
        let roman = t.lines[1].roman.as_ref().unwrap();
        assert_eq!((roman.text.as_str(), roman.words.len(), roman.words[1].start), ("sarang)", 2, ms(3500)));
        assert_eq!(t.lines[2].roman, Some(Roman { text: "jo a".into(), words: Vec::new() }));
    }

    #[test]
    fn phrases_without_spaces_get_time_for_each_character() {
        let end = |text: &str, line_end| with_ends(vec![(ms(0), None, text.into())], Some(ms(line_end)))[0].end;
        assert_eq!(end("故事的小黃花從出生那年就飄著", 6400), ms(6400));
        assert_eq!(end("故事的", 6400), ms(1800));
        assert_eq!(end("我", 6400), ms(1500));
        assert_eq!(end("extraordinarily", 6400), ms(1500));
    }

    #[test]
    fn bad_ttml_is_none() {
        for bad in ["", "hello", "<tt><body></body></tt>", "<tt><body><p begin='1.0'>x</div>"] {
            assert_eq!(parse_ttml(bad), None, "{bad}");
        }
    }
}
