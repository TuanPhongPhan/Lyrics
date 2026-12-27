//! Pronunciation of Chinese, Japanese and Korean lyrics in Latin letters, worked out on
//! this computer for lyrics that don't bring their own.

use crate::kana::romaji;
use crate::lrc::{Line, Roman, Word};
use lindera::{dictionary::load_dictionary, mode::Mode, segmenter::Segmenter};
use pinyin::ToPinyin;
use std::time::Duration;

/// Give every line with Chinese, Japanese or Korean text its pronunciation.
pub fn add(lines: &mut [Line]) {
    let count = |test: fn(char) -> bool| lines.iter().flat_map(|l| l.text.chars()).filter(|c| test(*c)).count();
    let (kana, han) = (count(is_kana), count(is_han));
    // Kanji and Chinese characters are the same; the song's kana tells which it is.
    let japanese = kana * 20 > han;
    let mut segmenter = None;

    for line in lines {
        let text: Vec<char> = sung_text(line).chars().collect();
        if !text.iter().any(|c| is_foreign(*c)) {
            line.roman = None; // already readable
            continue;
        }
        if let Some(own) = line.roman.as_mut().filter(|r| !run_together(&r.text)) {
            let latin = |text: &mut String| *text = text.chars().map(latin_mark).collect();
            latin(&mut own.text);
            own.words.iter_mut().for_each(|w| latin(&mut w.text));
            continue;
        }
        let pieces = if text.iter().any(|c| is_hangul(*c)) {
            korean(&text)
        } else if japanese {
            let segmenter = segmenter.get_or_insert_with(|| {
                load_dictionary("embedded://ipadic").ok().map(|d| Segmenter::new(Mode::Normal, d, None))
            });
            let Some(pieces) = segmenter.as_ref().and_then(|s| self::japanese(&text, s)) else { continue };
            pieces
        } else {
            chinese(&text)
        };
        line.roman = Some(assemble(pieces, &char_times(line)));
    }
}

/// Whether the spaces are missing, as in some of the pronunciations that lyrics bring.
fn run_together(roman: &str) -> bool {
    roman.chars().count() > 20 && !roman.trim().contains(char::is_whitespace)
}

/// A character that `add` gives a pronunciation.
pub fn is_foreign(c: char) -> bool {
    is_hangul(c) || is_kana(c) || is_han(c)
}

fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}
fn is_kana(c: char) -> bool {
    // Not the ・ and ー marks, which turn up in other text too.
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ')
}
fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '々')
}

/// The line as it's displayed: its words, or its text if it has none.
fn sung_text(line: &Line) -> String {
    if line.words.is_empty() { line.text.clone() } else { line.words.iter().map(|w| w.text.as_str()).collect() }
}

/// When each character is sung, sharing a word's time among its characters.
fn char_times(line: &Line) -> Vec<(Duration, Duration)> {
    let mut out = Vec::new();
    for w in &line.words {
        let n = w.text.trim_end().chars().count().max(1) as u32;
        let step = w.end.saturating_sub(w.start) / n;
        for i in 0..w.text.chars().count() as u32 {
            // Trailing spaces take no time.
            out.push((w.start + step * i.min(n), w.start + step * (i + 1).min(n)));
        }
    }
    out
}

/// Some characters and how they are pronounced.
struct Piece {
    chars: std::ops::Range<usize>,
    text: String,
    /// Written without spaces, so it needs some in Latin letters.
    spaced: bool,
}

/// Join pieces with spaces where they're needed, timed like the characters they stand for.
fn assemble(pieces: Vec<Piece>, times: &[(Duration, Duration)]) -> Roman {
    let mut words: Vec<Word> = Vec::new();
    let mut spaced = false;
    for piece in pieces.into_iter().filter(|p| !p.text.is_empty()) {
        if let Some(last) = words.last_mut() {
            let open = last.text.ends_with(|c: char| c.is_whitespace() || "([\"'“".contains(c));
            let starts = piece.text.starts_with(|c: char| c.is_alphanumeric() || "(“".contains(c));
            if (spaced || piece.spaced) && !open && starts {
                last.text.push(' ');
            }
        }
        spaced = piece.spaced;
        let start = times.get(piece.chars.start).map_or(Duration::ZERO, |t| t.0);
        let end = times.get(piece.chars.end - 1).map_or(start, |t| t.1.max(start));
        words.push(Word { start, end, text: piece.text });
    }
    let text = words.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_string();
    if times.is_empty() {
        words = Vec::new(); // the line isn't timed by word
    }
    Roman { text, words }
}

/// East Asian punctuation in its Latin form.
fn latin_mark(c: char) -> char {
    match c {
        '、' => ',',
        '。' => '.',
        '「' | '『' => '“',
        '」' | '』' => '”',
        '・' | '\u{3000}' => ' ',
        '〜' => '~',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// Text that is left as it is, from `from` up to the next space or character that `stop`s it.
fn plain(text: &[char], from: usize, stop: impl Fn(char) -> bool) -> Piece {
    let mut to = from + 1;
    while to < text.len() && !stop(text[to]) && (!text[to - 1].is_whitespace() || text[to].is_whitespace()) {
        to += 1;
    }
    let mut out = String::new();
    for i in from..to {
        let mark = latin_mark(text[i]);
        out.push(mark);
        // Full-width marks include the space after them.
        if mark != text[i] && ",.!?:;".contains(mark) && text.get(i + 1).is_some_and(|c| c.is_alphanumeric()) {
            out.push(' ');
        }
    }
    Piece { chars: from..to, text: out, spaced: false }
}

// ---------------------------------------------------------------------------
// Chinese
// ---------------------------------------------------------------------------

/// Words in which a character isn't read the usual way: the word, and all its readings.
const PHRASES: [(&str, &str); 24] = [
    ("睡觉", "shui jiao"),
    ("睡覺", "shui jiao"),
    ("音乐", "yin yue"),
    ("音樂", "yin yue"),
    ("乐队", "yue dui"),
    ("重新", "chong xin"),
    ("重复", "chong fu"),
    ("重來", "chong lai"),
    ("重来", "chong lai"),
    ("长大", "zhang da"),
    ("長大", "zhang da"),
    ("成长", "cheng zhang"),
    ("成長", "cheng zhang"),
    ("银行", "yin hang"),
    ("一行行", "yi hang hang"),
    ("还给", "huan gei"),
    ("還給", "huan gei"),
    ("归还", "gui huan"),
    ("头发", "tou fa"),
    ("教室", "jiao shi"),
    ("角色", "jue se"),
    ("睡着", "shui zhao"),
    ("睡著", "shui zhao"),
    ("慢慢地", "man man de"),
];

/// Everyday characters whose most common reading in lyrics isn't the dictionary's first.
fn usual_reading(c: char) -> Option<&'static str> {
    Some(match c {
        '的' => "de",
        '了' => "le",
        '着' | '著' => "zhe",
        '得' => "de",
        '地' => "di",
        '还' | '還' => "hai",
        '都' => "dou",
        '长' | '長' => "chang",
        '重' => "zhong",
        '乐' | '樂' => "le",
        '行' => "xing",
        '觉' | '覺' => "jue",
        '说' | '說' => "shuo",
        '会' | '會' => "hui",
        '没' | '沒' => "mei",
        '谁' | '誰' => "shei",
        '那' => "na",
        '吗' | '嗎' => "ma",
        '呢' => "ne",
        '和' => "he",
        _ => return None,
    })
}

fn chinese(text: &[char]) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let phrase = PHRASES.iter().find(|(word, _)| {
            let mut n = 0;
            word.chars().all(|c| {
                n += 1;
                text.get(i + n - 1) == Some(&c)
            })
        });
        if let Some((_, readings)) = phrase {
            for reading in readings.split(' ') {
                out.push(Piece { chars: i..i + 1, text: reading.into(), spaced: true });
                i += 1;
            }
            continue;
        }
        let c = text[i];
        if is_han(c) {
            let reading = usual_reading(c).or_else(|| c.to_pinyin().map(|p| p.plain()));
            let reading = reading.map_or_else(|| c.to_string(), str::to_owned);
            out.push(Piece { chars: i..i + 1, text: reading, spaced: true });
            i += 1;
        } else {
            let piece = plain(text, i, is_han);
            i = piece.chars.end;
            out.push(piece);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Japanese
// ---------------------------------------------------------------------------

fn japanese(text: &[char], segmenter: &Segmenter) -> Option<Vec<Piece>> {
    let whole: String = text.iter().collect();
    let mut tokens = segmenter.segment(whole.as_str().into()).ok()?;

    // Words with their reading in kana, endings joined to the word they belong to.
    let mut words: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    // Whether the last word can take an ending.
    let mut inflected = false;
    for token in &mut tokens {
        let from = whole[..token.byte_start].chars().count();
        let surface = &whole[token.byte_start..token.byte_end];
        let to = from + surface.chars().count();
        let details: Vec<String> = token.details().iter().map(|d| d.to_string()).collect();
        let detail = |i: usize| details.get(i).map_or("", String::as_str);
        let (class, kind) = (detail(0), detail(1));
        if !surface.chars().any(|c| is_kana(c) || is_han(c)) {
            continue; // filled in below
        }
        let reading = match (class, surface) {
            ("助詞", "は") => "ワ",
            ("助詞", "へ") => "エ",
            _ if surface.chars().all(|c| is_kana(c) || c == 'ー') => surface,
            _ if !matches!(detail(7), "" | "*") => detail(7),
            _ => surface,
        };
        if let Some((range, last)) = words.last_mut().filter(|(r, _)| r.end == from) {
            // "alone" and "two people" are read as one word.
            let people = match (whole_word(text, range), surface) {
                ("一", "人") => Some("ヒトリ"),
                ("二", "人") => Some("フタリ"),
                _ => None,
            };
            if let Some(people) = people {
                *last = people.into();
                range.end = to;
                continue;
            }
            let ending = match class {
                // だ and なら stand on their own after a noun.
                "助動詞" => inflected,
                "助詞" => kind == "接続助詞" && matches!(surface, "て" | "で" | "ば" | "ちゃ" | "じゃ" | "たって" | "だって"),
                "動詞" => {
                    kind == "接尾"
                        || (kind == "非自立" && matches!(detail(6), "いる" | "る" | "てる" | "でる" | "ちゃう" | "じゃう" | "とく" | "どく"))
                }
                // The ん of んだ.
                "名詞" => kind == "接尾" || (kind == "非自立" && surface == "ん"),
                _ => false,
            } || last.ends_with(['ッ', 'っ']);
            if ending {
                last.push_str(reading);
                range.end = to;
                inflected = class != "名詞" || surface == "ん";
                continue;
            }
        }
        words.push((from..to, reading.to_string()));
        inflected = matches!(class, "動詞" | "形容詞" | "助動詞");
    }

    // Everything between the words is left as it is.
    let mut out = Vec::new();
    let mut i = 0;
    for (range, reading) in words {
        while i < range.start {
            let mut piece = plain(&text[..range.start], i, |_| false);
            i = piece.chars.end;
            piece.spaced = false;
            out.push(piece);
        }
        i = range.end;
        out.push(Piece { chars: range, text: romaji(&reading), spaced: true });
    }
    while i < text.len() {
        let piece = plain(text, i, |_| false);
        i = piece.chars.end;
        out.push(piece);
    }
    Some(out)
}

/// The characters in `range` if there is just one that matters here, else nothing.
fn whole_word(text: &[char], range: &std::ops::Range<usize>) -> &'static str {
    match &text[range.clone()] {
        ['一'] => "一",
        ['二'] => "二",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// Korean (Revised Romanization, with the sound changes between syllables)
// ---------------------------------------------------------------------------

const INITIALS: [&str; 19] =
    ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const VOWELS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu",
    "ui", "i",
];
/// Each final consonant: how it sounds at the end, and before a vowel (what stays, what moves on).
const FINALS: [(&str, &str, &str); 28] = [
    ("", "", ""),
    ("k", "", "g"),
    ("k", "", "kk"),
    ("k", "k", "s"),
    ("n", "", "n"),
    ("n", "n", "j"),
    ("n", "", "n"),
    ("t", "", "d"),
    ("l", "", "r"),
    ("k", "l", "g"),
    ("m", "l", "m"),
    ("l", "l", "b"),
    ("l", "l", "s"),
    ("l", "l", "t"),
    ("p", "l", "p"),
    ("l", "", "r"),
    ("m", "", "m"),
    ("p", "", "b"),
    ("p", "p", "s"),
    ("t", "", "s"),
    ("t", "", "ss"),
    ("ng", "ng", ""),
    ("t", "", "j"),
    ("t", "", "ch"),
    ("k", "", "k"),
    ("t", "", "t"),
    ("p", "", "p"),
    ("t", "", ""),
];

/// Initial, vowel and final of a Korean syllable.
fn split(c: char) -> (usize, usize, usize) {
    let s = c as usize - '가' as usize;
    (s / 588, s % 588 / 28, s % 28)
}

/// How a final consonant and the initial after it sound together.
fn meet(last: usize, initial: usize, vowel: usize) -> (&'static str, &'static str) {
    const N: usize = 2;
    const R: usize = 5;
    const M: usize = 6;
    const SILENT: usize = 11;
    const H: usize = 18;
    let (end, stays, moves) = FINALS[last];
    let nasal = |end: &'static str| match end {
        "k" => "ng",
        "t" => "n",
        "p" => "m",
        other => other,
    };
    let plain = INITIALS[initial];
    match (last, initial) {
        (0, _) => ("", plain),
        // 같이 gachi, 굳이 guji
        (25, SILENT) if vowel == 20 => ("", "ch"),
        (7, SILENT) if vowel == 20 => ("", "j"),
        (_, SILENT) => (stays, moves),
        // ㅎ makes its neighbour breathy: 좋다 jota, 많다 manta, 싫지 silchi
        (27 | 6 | 15, 0 | 3 | 12) => {
            (if last == 27 { "" } else { end }, ["k", "t", "ch"][[0, 3, 12].iter().position(|i| *i == initial).unwrap_or(0)])
        }
        (27, N) => ("n", "n"),
        (27, 9) => ("", "ss"),
        (22 | 5, H) => (if last == 5 { "n" } else { "" }, "ch"),
        (_, H) if matches!(end, "k" | "t" | "p") => ("", end),
        (_, N) if end == "l" => ("l", "l"),
        (_, N | M) => (nasal(end), plain),
        (_, R) if matches!(end, "n" | "l") => ("l", "l"),
        (_, R) => (nasal(end), "n"),
        _ => (end, plain),
    }
}

fn korean(text: &[char]) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut i = 0;
    let mut start: Option<&str> = None;
    while i < text.len() {
        if !is_hangul(text[i]) {
            let piece = plain(text, i, is_hangul);
            i = piece.chars.end;
            out.push(piece);
            continue;
        }
        let (initial, vowel, last) = split(text[i]);
        let first = start.take().unwrap_or(INITIALS[initial]);
        let end = match text.get(i + 1).filter(|c| is_hangul(**c)) {
            Some(next) => {
                let (next_initial, next_vowel, _) = split(*next);
                let (end, begins) = meet(last, next_initial, next_vowel);
                start = Some(begins);
                end
            }
            None => FINALS[last].0,
        };
        out.push(Piece { chars: i..i + 1, text: format!("{first}{}{end}", VOWELS[vowel]), spaced: false });
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line {
        Line { text: text.into(), ..Default::default() }
    }
    /// Pronunciation of the first line, in a song with these lines.
    fn read(song: &[&str]) -> Option<String> {
        let mut lines: Vec<Line> = song.iter().map(|t| line(t)).collect();
        add(&mut lines);
        lines.remove(0).roman.map(|r| r.text)
    }
    fn reads(text: &str, roman: &str) {
        assert_eq!(read(&[text]).as_deref(), Some(roman), "{text}");
    }

    #[test]
    fn reads_chinese() {
        reads("把披风上的荒寂抹去", "ba pi feng shang de huang ji mo qu");
        reads("让我变成会飞行的鱼", "rang wo bian cheng hui fei xing de yu");
        reads("爱你，baby 孤身走暗巷", "ai ni, baby gu shen zou an xiang");
        reads("我睡觉了", "wo shui jiao le");
    }

    #[test]
    fn reads_japanese() {
        reads("無敵の笑顔で荒らすメディア", "muteki no egao de arasu media");
        reads("君を待って泣いていた", "kimi o matte naiteita");
        reads("私は東京へ行く", "watashi wa toukyou e iku");
        reads("「さよなら」だけだった", "“sayonara” dake datta");
        reads("寂しい目をしてたんだ", "sabishii me o shitetanda");
        reads("溶かすから、忘れてしまいたくて", "tokasu kara, wasurete shimaitakute");
        reads("一人じゃない、二人なら", "hitori ja nai, futari nara");
        // Kanji alone is read as Japanese when the song has kana.
        assert_eq!(read(&["東京", "これはゆめですか"]).as_deref(), Some("toukyou"));
    }

    #[test]
    fn reads_korean() {
        for (text, roman) in [
            ("사랑해", "saranghae"),
            ("안녕하세요", "annyeonghaseyo"),
            ("같이", "gachi"),
            ("좋아", "joa"),
            ("좋다", "jota"),
            ("없어", "eopseo"),
            ("많이", "mani"),
            ("한국말", "hangungmal"),
            ("설날", "seollal"),
            ("신라", "silla"),
            ("독립", "dongnip"),
            ("왕십리", "wangsimni"),
            ("보고 싶다 baby", "bogo sipda baby"),
        ] {
            reads(text, roman);
        }
    }

    #[test]
    fn readable_lines_are_left_alone() {
        for text in ["Hello world", "Xin chào, tôi yêu em", "Привет", ""] {
            assert_eq!(read(&[text]), None, "{text}");
        }
    }

    #[test]
    fn follows_the_words_timing() {
        let ms = Duration::from_millis;
        let word = |start, end, text: &str| Word { start: ms(start), end: ms(end), text: text.into() };
        let mut lines = [Line {
            text: "我爱 你".into(),
            words: vec![word(1000, 2000, "我爱 "), word(3000, 3500, "你")],
            ..Default::default()
        }];
        add(&mut lines);
        let roman = lines[0].roman.clone().unwrap();
        assert_eq!(roman.text, "wo ai ni");
        assert_eq!(roman.words[0], word(1000, 1500, "wo "));
        assert_eq!(roman.words.last().unwrap(), &word(3000, 3500, "ni"));
    }

    #[test]
    fn keeps_what_the_lyrics_bring() {
        let own = Roman { text: "own".into(), words: Vec::new() };
        let mut lines = [line("사랑"), line("love")];
        lines.iter_mut().for_each(|l| l.roman = Some(own.clone()));
        add(&mut lines);
        assert_eq!(lines[0].roman, Some(own));
        assert_eq!(lines[1].roman, None);

        // Unless it can't be read for lack of spaces.
        let mut lines = [line("思い付く限り眩しい明日を")];
        lines[0].roman = Some(Roman { text: "omoitsukukagirimabushiiasuo".into(), words: Vec::new() });
        add(&mut lines);
        assert_eq!(lines[0].roman.as_ref().unwrap().text, "omoitsuku kagiri mabushii ashita o");
    }
}
