//! How names and what is typed are compared: folded, in Latin letters, simplified, and
//! word against word, a letter or two apart at most.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A name as it is compared: compatibility forms and case folded, accents dropped from
/// Latin, Greek and Cyrillic letters (not the marks kana are spelt with), katakana as
/// hiragana, "&" as "and", and anything not a letter or a digit a space.
pub fn fold(text: &str) -> String {
    let lowered: String = text.nfkc().flat_map(char::to_lowercase).collect();
    let mut kept = String::with_capacity(lowered.len());
    let mut base: Option<char> = None;
    for c in lowered.nfd() {
        if is_combining_mark(c) {
            if base.is_some_and(|b| (b as u32) < 0x0530) {
                continue;
            }
        } else {
            base = Some(c);
        }
        kept.push(c);
    }
    let mut out = String::with_capacity(kept.len());
    for c in kept.nfc() {
        let c = match c as u32 {
            0x30A1..=0x30F6 => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            _ => c,
        };
        if c == '&' {
            out.push_str(" and ");
        } else if c.is_alphanumeric() || is_combining_mark(c) {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A folded name in Latin letters, so a name is found by its sound in any script:
/// "гавань" as "gavan", "そよかぜ" as "soyokaze". The marks a transliteration leaves for
/// soft and hard signs are dropped, not taken for the end of a word.
pub fn latin(folded: &str) -> String {
    if folded.is_ascii() {
        return folded.to_string();
    }
    let spelt = deunicode::deunicode(folded)
        .to_lowercase()
        .replace(['\'', '`', '"'], "");
    spelt
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A Latin word with the differences between ways of spelling one sound taken out, so
/// "ya", "ia" and "ja" are one, as are "kh" and "h", "ts" and "c", and a doubled letter
/// and a single one. Compared as well as the word, never instead of it.
pub fn skeleton(word: &str) -> String {
    let word = word
        .replace("shch", "sh")
        .replace("kh", "h")
        .replace("ts", "c")
        .replace("tz", "c")
        .replace("ph", "f")
        .replace("ck", "k")
        .replace("zh", "z");
    let mut out = String::with_capacity(word.len());
    let mut last = None;
    for c in word.chars() {
        let c = match c {
            'y' | 'j' => 'i',
            'w' => 'v',
            other => other,
        };
        if last != Some(c) {
            out.push(c);
        }
        last = Some(c);
    }
    out
}

/// An English word without its ending: "loving" as "lov", "cigarettes" as "cigarette",
/// "started" as "start", found by its start in "love", "cigarette" and "start". Words of other
/// languages and short words are themselves.
pub fn stem(word: &str) -> String {
    if !word.is_ascii() || word.len() < 4 {
        return word.to_string();
    }
    // Four letters: only a plural ("eyes", "cats"), not "this" or "bus".
    if word.len() == 4 {
        return match word.strip_suffix('s') {
            Some(rest) if !rest.ends_with(['s', 'i', 'u']) => rest.to_string(),
            _ => word.to_string(),
        };
    }
    for (ending, replacement) in [
        ("iness", "y"),
        ("ness", ""),
        ("ies", "y"),
        ("ied", "y"),
        ("ing", ""),
        ("ful", ""),
        ("ed", ""),
        ("ers", ""),
        ("er", ""),
        ("es", ""),
        ("al", ""),
        ("s", ""),
        ("ly", ""),
    ] {
        let sibilant = |rest: &str| ["s", "x", "z", "ch", "sh"].iter().any(|e| rest.ends_with(e));
        if let Some(rest) = word.strip_suffix(ending)
            && rest.len() >= 3
            && !(ending == "s" && rest.ends_with('s'))
            && (ending != "es" || sibilant(rest))
        {
            return format!("{rest}{replacement}");
        }
    }
    word.to_string()
}

/// Scripts whose words are not set apart by spaces: a word typed in one is looked for
/// anywhere in a name.
pub fn is_written_without_spaces(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x0E00..=0x0E7F)
}

/// The longest word compared letter by letter; a longer one matches only whole or by its
/// start.
const LONGEST: usize = 48;

/// A word as typed, kept with its letters for comparing.
pub struct Typed {
    pub text: String,
    letters: Vec<char>,
}

impl Typed {
    pub fn new(text: String) -> Typed {
        Typed {
            letters: text.chars().collect(),
            text,
        }
    }
}

/// 1 for the word itself, less for its start, or a longer word made from it, and with `slips`,
/// less again for a word a letter or two off (one up to seven letters, two from eight).
pub fn word_match(typed: &Typed, word: &str, word_length: usize, slips: bool) -> f32 {
    if typed.letters.is_empty() {
        return 0.0;
    }
    if word == typed.text {
        return 1.0;
    }
    if word.starts_with(&typed.text) {
        return 0.85;
    }
    let length = typed.letters.len();
    // A longer word made from it: "legendary" for "legend", "loneliness" for "lonely".
    if word_length >= 5 && length > word_length && typed.text.starts_with(word) {
        return 0.6;
    }
    if !slips || length < 4 || word_length > LONGEST {
        return 0.0;
    }
    let mut buffer = ['\0'; LONGEST];
    for (slot, c) in buffer.iter_mut().zip(word.chars()) {
        *slot = c;
    }
    let letters = &buffer[..word_length];
    // A slip is rarely in the first letter: words that do not start alike are not compared
    // letter by letter, which keeps a search over every word in the library quick.
    let a = &typed.letters;
    let starts_alike = letters[0] == a[0] || (word_length > 1 && letters[0] == a[1] && letters[1] == a[0]);
    if !starts_alike {
        return 0.0;
    }
    let allowed = if length >= 8 { 2 } else { 1 };
    if word_length.abs_diff(length) <= allowed && edits(a, letters, allowed) <= allowed {
        return 0.7;
    }
    // The start of a word, misspelt as it is being typed.
    if length >= 5 && word_length > length && edits(a, &letters[..length], 1) <= 1 {
        return 0.55;
    }
    0.0
}

/// Letters added, dropped, changed or swapped between two words, counted up to `limit`
/// and no further. Both at most `LONGEST` letters.
pub fn edits(a: &[char], b: &[char], limit: usize) -> usize {
    if a.len() > LONGEST || b.len() > LONGEST {
        return limit + 1;
    }
    let mut before = [0usize; LONGEST + 1];
    let mut previous = [0usize; LONGEST + 1];
    let mut row = [0usize; LONGEST + 1];
    for (j, cell) in previous.iter_mut().enumerate().take(b.len() + 1) {
        *cell = j;
    }
    for i in 1..=a.len() {
        row[0] = i;
        let mut lowest = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (previous[j] + 1).min(row[j - 1] + 1).min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before[j - 2] + 1);
            }
            row[j] = best;
            lowest = lowest.min(best);
        }
        if lowest > limit {
            return limit + 1;
        }
        before = previous;
        previous = row;
    }
    previous[b.len()]
}
