//! Japanese kana in Latin letters, in Hepburn spelling.

pub fn romaji(text: &str) -> String {
    let katakana = |c: char| match c {
        'ぁ'..='ゖ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
        _ => c,
    };
    let text: Vec<char> = text.chars().map(katakana).collect();
    let is_vowel = |c: char| "aiueo".contains(c);
    let mut out = String::new();
    let (mut stop, mut n) = (false, false);
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        match c {
            'ッ' => stop = true,
            'ン' => {
                out.push('n');
                n = true;
            }
            // Holds the vowel before it.
            'ー' => {
                if let Some(vowel) = out.chars().last().filter(|v| is_vowel(*v)) {
                    out.push(vowel);
                }
            }
            _ => {
                let mut sound = sound(c).map_or_else(|| c.to_string(), str::to_owned);
                if let Some((start, end)) = text.get(i).and_then(|small| blend(c, *small)) {
                    sound = format!("{start}{end}");
                    i += 1;
                }
                let first = sound.chars().next().unwrap_or(' ');
                if std::mem::take(&mut stop) && first.is_ascii_alphabetic() && !is_vowel(first) {
                    // The stop doubles the consonant after it.
                    out.push(if sound.starts_with("ch") { 't' } else { first });
                }
                if std::mem::take(&mut n) && (is_vowel(first) || first == 'y') {
                    out.push('\'');
                }
                out.push_str(&sound);
            }
        }
    }
    out
}

/// A kana on its own; `None` for anything else.
fn sound(c: char) -> Option<&'static str> {
    const ROWS: [(&str, [&str; 5]); 15] = [
        ("アイウエオ", ["a", "i", "u", "e", "o"]),
        ("カキクケコ", ["ka", "ki", "ku", "ke", "ko"]),
        ("ガギグゲゴ", ["ga", "gi", "gu", "ge", "go"]),
        ("サシスセソ", ["sa", "shi", "su", "se", "so"]),
        ("ザジズゼゾ", ["za", "ji", "zu", "ze", "zo"]),
        ("タチツテト", ["ta", "chi", "tsu", "te", "to"]),
        ("ダヂヅデド", ["da", "ji", "zu", "de", "do"]),
        ("ナニヌネノ", ["na", "ni", "nu", "ne", "no"]),
        ("ハヒフヘホ", ["ha", "hi", "fu", "he", "ho"]),
        ("バビブベボ", ["ba", "bi", "bu", "be", "bo"]),
        ("パピプペポ", ["pa", "pi", "pu", "pe", "po"]),
        ("マミムメモ", ["ma", "mi", "mu", "me", "mo"]),
        ("ラリルレロ", ["ra", "ri", "ru", "re", "ro"]),
        ("ァィゥェォ", ["a", "i", "u", "e", "o"]),
        // を is pronounced "o".
        ("ワヰヴヱヲ", ["wa", "wi", "vu", "we", "o"]),
    ];
    Some(match c {
        'ヤ' | 'ャ' => "ya",
        'ユ' | 'ュ' => "yu",
        'ヨ' | 'ョ' => "yo",
        'ヮ' => "wa",
        'ヵ' | 'ヶ' => "ka",
        _ => return ROWS.iter().find_map(|(row, sounds)| row.chars().position(|k| k == c).map(|i| sounds[i])),
    })
}

/// The consonant and vowel of a kana that forms one sound with the small kana after it,
/// as in キャ and ファ.
fn blend(c: char, small: char) -> Option<(&'static str, &'static str)> {
    let (vowel, y) = match small {
        'ャ' => ("a", true),
        'ュ' => ("u", true),
        'ョ' => ("o", true),
        'ァ' => ("a", false),
        'ィ' => ("i", false),
        'ゥ' => ("u", false),
        'ェ' => ("e", false),
        'ォ' => ("o", false),
        _ => return None,
    };
    let start = match (c, y) {
        ('シ', _) if y || vowel == "e" => "sh",
        ('チ', _) if y || vowel == "e" => "ch",
        ('ジ' | 'ヂ', _) if y || vowel == "e" => "j",
        ('キ', true) => "ky",
        ('ギ', true) => "gy",
        ('ニ', true) => "ny",
        ('ヒ', true) => "hy",
        ('ビ', true) => "by",
        ('ピ', true) => "py",
        ('ミ', true) => "my",
        ('リ', true) => "ry",
        ('テ', true) => "ty",
        ('デ', true) => "dy",
        ('フ', true) => "fy",
        ('ヴ', true) => "vy",
        // The same vowel again only holds it, as in ふぅ.
        ('フ', false) if vowel != "u" => "f",
        ('ヴ', false) if vowel != "u" => "v",
        ('ツ', false) if vowel != "u" => "ts",
        ('ウ', false) if vowel != "u" => "w",
        ('ク', false) if vowel != "u" => "kw",
        ('グ', false) if vowel != "u" => "gw",
        ('テ', false) if vowel == "i" => "t",
        ('デ', false) if vowel == "i" => "d",
        ('ト', false) if vowel == "u" => "t",
        ('ド', false) if vowel == "u" => "d",
        ('ス', false) if vowel == "i" => "s",
        ('ズ', false) if vowel == "i" => "z",
        ('イ', false) if vowel == "e" => "y",
        _ => return None,
    };
    Some((start, vowel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_kana() {
        for (kana, roman) in [
            ("メディア", "media"),
            ("パーティー", "paatii"),
            ("ラヴ", "ravu"),
            ("ヴァイオリン", "vaiorin"),
            ("ウィスキー", "wisukii"),
            ("ファイト", "faito"),
            ("チェック", "chekku"),
            ("キャッチ", "kyatchi"),
            ("ちょっと", "chotto"),
            ("じゅう", "juu"),
            ("デュエット", "dyuetto"),
            ("しんや", "shin'ya"),
            ("こんな", "konna"),
            ("ねぇ", "nee"),
            ("だってぇ", "dattee"),
            ("ふぅ", "fuu"),
            ("を", "o"),
            ("あっ", "a"),
        ] {
            assert_eq!(romaji(kana), roman, "{kana}");
        }
    }
}
