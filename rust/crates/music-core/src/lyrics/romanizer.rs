use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Japanese,
    General,
}

pub fn style_for(language: Option<&str>) -> Style {
    if language::base(language).as_deref() == Some("ja") {
        Style::Japanese
    } else {
        Style::General
    }
}

/// Each line's romanization, or None where there is nothing to add.
pub fn romanize(lines: &[String], language: Option<&str>) -> Vec<Option<String>> {
    let style = style_for(language);
    lines.iter().map(|l| romanize_line(l, style, language)).collect()
}

pub fn romanize_line(line: &str, style: Style, language: Option<&str>) -> Option<String> {
    if !needs_romanization(line) {
        return None;
    }
    let raw = match style {
        // No Japanese tokenizer here: the service's readings are asked for first
        // (`romanize_tokens`), and this is only without them.
        Style::Japanese => to_latin(line),
        Style::General => {
            let spelled = cyrillic(&hangul(line), language::base(language).as_deref());
            to_latin(&spelled).chars().filter(|c| *c != 'ʹ' && *c != 'ʺ').collect()
        }
    };
    let tidied = tidy(&raw);
    (!tidied.is_empty() && tidied != line).then_some(tidied)
}

/// Any script in Latin letters, as ICU's Any-Latin spells it closely enough to sing
/// along: Chinese characters a syllable each, spaced; the rest letter by letter.
pub fn to_latin(text: &str) -> String {
    let mut out = String::new();
    let mut last_was_han = false;
    for c in text.chars() {
        if is_latin(c) || !c.is_alphabetic() {
            out.push(c);
            last_was_han = false;
            continue;
        }
        let Some(spelled) = deunicode::deunicode_char(c) else {
            out.push(c);
            continue;
        };
        if language::is_han(c) {
            let syllable = spelled.trim().to_lowercase();
            if last_was_han || out.chars().last().is_some_and(|p| p.is_alphanumeric()) {
                out.push(' ');
            }
            out.push_str(&syllable);
            last_was_han = true;
        } else {
            out.push_str(spelled);
            last_was_han = false;
        }
    }
    out
}

/// Whether any letter is outside the Latin script.
pub fn needs_romanization(text: &str) -> bool {
    text.chars().any(|c| c.is_alphabetic() && !is_latin(c))
}

pub fn is_latin(c: char) -> bool {
    matches!(c as u32, 0x0000..=0x02FF | 0x0300..=0x036F | 0x1D00..=0x1DBF | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xAB30..=0xAB6F | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A)
}

/// One stretch of a Japanese line, with its reading, as the sonic service's MeCab gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
}

pub fn romanize_tokens(tokens: &[Token], line: &str) -> Option<String> {
    let tidied = tidy(&join_japanese(tokens));
    (!tidied.is_empty() && tidied != line).then_some(tidied)
}

pub fn join_japanese(tokens: &[Token]) -> String {
    let mut pieces = Vec::new();
    let mut latin_run = String::new();
    for token in tokens {
        if !needs_romanization(&token.text) {
            latin_run.push_str(&token.text);
            continue;
        }
        if !latin_run.is_empty() {
            pieces.push(std::mem::take(&mut latin_run));
        }
        pieces.push(reading_of(token));
    }
    if !latin_run.is_empty() {
        pieces.push(latin_run);
    }
    pieces.join(" ")
}

/// The particles は, へ and を are sung "wa", "e" and "o".
fn reading_of(token: &Token) -> String {
    match token.text.as_str() {
        "は" => "wa".into(),
        "へ" => "e".into(),
        "を" => "o".into(),
        _ => token.reading.clone().unwrap_or_else(|| to_latin(&token.text)),
    }
}

// Korean: Revised Romanization, a run of syllables at a time.

const INITIALS: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h",
];
const VOWELS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu",
    "ui", "i",
];
const FINALS: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng", "t",
    "t", "k", "t", "p", "t",
];
const LIAISON: [(&str, &str); 28] = [
    ("", ""),
    ("", "g"),
    ("", "kk"),
    ("k", "s"),
    ("", "n"),
    ("n", "j"),
    ("", "n"),
    ("", "d"),
    ("", "r"),
    ("l", "g"),
    ("l", "m"),
    ("l", "b"),
    ("l", "s"),
    ("l", "t"),
    ("l", "p"),
    ("", "r"),
    ("", "m"),
    ("", "b"),
    ("p", "s"),
    ("", "s"),
    ("", "ss"),
    ("ng", ""),
    ("", "j"),
    ("", "ch"),
    ("", "k"),
    ("", "t"),
    ("", "p"),
    ("", ""),
];

#[derive(Clone, Copy)]
struct Syllable {
    initial: usize,
    vowel: usize,
    last: usize,
}

fn syllable(c: char) -> Option<Syllable> {
    let v = c as u32;
    if !(0xAC00..=0xD7A3).contains(&v) {
        return None;
    }
    let index = (v - 0xAC00) as usize;
    Some(Syllable {
        initial: index / 588,
        vowel: index % 588 / 28,
        last: index % 28,
    })
}

pub fn hangul(text: &str) -> String {
    let mut result = String::new();
    let mut run = Vec::new();
    for c in text.chars() {
        if let Some(s) = syllable(c) {
            run.push(s);
            continue;
        }
        result += &revised(&run);
        run.clear();
        result.push(c);
    }
    result + &revised(&run)
}

fn revised(syllables: &[Syllable]) -> String {
    let mut result = String::new();
    let mut carried: Option<String> = None;
    for (index, s) in syllables.iter().enumerate() {
        result += carried.take().as_deref().unwrap_or(INITIALS[s.initial]);
        result += VOWELS[s.vowel];
        if s.last == 0 {
            continue;
        }
        let Some(next) = syllables.get(index + 1) else {
            result += FINALS[s.last];
            continue;
        };
        let (stays, moves) = joint(s.last, next.initial);
        result += &stays;
        carried = moves;
    }
    result
}

fn joint(last: usize, initial: usize) -> (String, Option<String>) {
    let aspirated = |i: usize| match i {
        0 => Some("k".to_string()),
        3 => Some("t".to_string()),
        12 => Some("ch".to_string()),
        _ => None,
    };
    match (last, initial) {
        (_, 11) => {
            let (stays, moves) = LIAISON[last];
            (stays.to_string(), (!moves.is_empty()).then(|| moves.to_string()))
        }
        (4, 5) | (8, 5) | (8, 2) => ("l".into(), Some("l".into())),
        (27 | 6 | 15, 0 | 3 | 12) => {
            let stays = match last {
                6 => "n",
                15 => "l",
                _ => "",
            };
            (stays.into(), aspirated(initial))
        }
        (_, 2) | (_, 6) => match FINALS[last] {
            "k" => ("ng".into(), None),
            "t" => ("n".into(), None),
            "p" => ("m".into(), None),
            spelling => (spelling.into(), None),
        },
        _ => (FINALS[last].into(), None),
    }
}

// Cyrillic: the common English spelling of Russian, with Ukrainian's and Belarusian's own
// letters, and the few that Ukrainian and Bulgarian say differently.

fn cyrillic_letter(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'д' => "d",
        'е' => "e",
        'ё' => "yo",
        'ж' => "zh",
        'з' => "z",
        'и' => "i",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' => "",
        'ы' => "y",
        'ь' => "",
        'э' => "e",
        'ю' => "yu",
        'я' => "ya",
        'і' => "i",
        'ї' => "yi",
        'є' => "ye",
        'ґ' => "g",
        'ў' => "w",
        _ => return None,
    })
}

fn cyrillic_override(language: Option<&str>, c: char) -> Option<&'static str> {
    match (language?, c) {
        ("uk", 'г') => Some("h"),
        ("uk", 'и') => Some("y"),
        ("bg", 'ъ') => Some("a"),
        ("bg", 'щ') => Some("sht"),
        ("bg", 'х') => Some("h"),
        _ => None,
    }
}

pub fn cyrillic(text: &str, language: Option<&str>) -> String {
    let mut result = String::new();
    for c in text.chars() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let Some(spelling) = cyrillic_override(language, lower).or_else(|| cyrillic_letter(lower)) else {
            result.push(c);
            continue;
        };
        if c.is_uppercase() {
            let mut chars = spelling.chars();
            if let Some(first) = chars.next() {
                result.extend(first.to_uppercase());
                result.push_str(chars.as_str());
            }
        } else {
            result.push_str(spelling);
        }
    }
    result
}

/// CJK punctuation in its Latin form, diacritics off, and spacing as English has it.
pub fn tidy(text: &str) -> String {
    let mut mapped = String::new();
    for c in text.chars() {
        match c {
            '、' | '､' => mapped.push(','),
            '。' | '｡' => mapped.push('.'),
            '「' | '『' | '《' | '〈' => mapped.push('“'),
            '」' | '』' | '》' | '〉' => mapped.push('”'),
            '【' | '〔' => mapped.push('['),
            '】' | '〕' => mapped.push(']'),
            '〜' | '～' => mapped.push('~'),
            '・' | '\u{3000}' => mapped.push(' '),
            _ => {
                let v = c as u32;
                if (0xFF01..=0xFF5E).contains(&v)
                    && let Some(narrow) = char::from_u32(v - 0xFEE0)
                {
                    mapped.push(narrow);
                    continue;
                }
                mapped.push(c);
            }
        }
    }
    let plain: String = mapped
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect::<String>()
        .nfc()
        .collect();
    respaced(&plain)
}

fn respaced(text: &str) -> String {
    let closing = [',', '.', '!', '?', ';', ':', ')', ']', '”', '’', '…'];
    let opening = ['(', '[', '“', '‘'];
    let pausing = [',', '.', '!', '?', ';', ':'];
    let mut output = String::new();
    let mut pending_space = false;
    let mut previous: Option<char> = None;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = previous.is_some();
            continue;
        }
        let after_pause = previous.is_some_and(|p| pausing.contains(&p));
        let wants_space = pending_space || (after_pause && (c.is_alphabetic() || opening.contains(&c)));
        if wants_space && !closing.contains(&c) && previous.is_some_and(|p| !opening.contains(&p)) {
            output.push(' ');
        }
        output.push(c);
        previous = Some(c);
        pending_space = false;
    }
    output
}
