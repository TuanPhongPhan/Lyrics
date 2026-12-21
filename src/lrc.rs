//! Minimal LRC (synced lyrics) parser.

use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub time: Duration,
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

/// Index of the line being sung at `pos` (last line whose time <= pos).
pub fn current_index(lines: &[Line], pos: Duration) -> Option<usize> {
    let n = lines.partition_point(|l| l.time <= pos);
    n.checked_sub(1)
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
        assert_eq!(l[0], Line { time: ms(12_340), text: "Hello".into() });
        assert_eq!(l[1], Line { time: ms(62_500), text: "World".into() });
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

    #[test]
    fn current_index_edges() {
        let l = parse("[00:01.00]a\n[00:03.00]b\n[00:05.00]c");
        assert_eq!(current_index(&l, ms(0)), None);
        assert_eq!(current_index(&l, ms(1000)), Some(0));
        assert_eq!(current_index(&l, ms(2999)), Some(0));
        assert_eq!(current_index(&l, ms(4000)), Some(1));
        assert_eq!(current_index(&l, ms(99_000)), Some(2));
        assert_eq!(current_index(&[], ms(1000)), None);
    }
}
