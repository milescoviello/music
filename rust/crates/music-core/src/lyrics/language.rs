const UNKNOWN: [&str; 5] = ["xxx", "und", "zxx", "mul", "mis"];

/// ISO 639-2 codes to two letters: the "B" codes and the common "T" ones.
fn three_to_two(code: &str) -> Option<&'static str> {
    Some(match code {
        "chi" | "zho" => "zh",
        "fre" | "fra" => "fr",
        "ger" | "deu" => "de",
        "dut" | "nld" => "nl",
        "gre" | "ell" => "el",
        "per" | "fas" => "fa",
        "cze" | "ces" => "cs",
        "rum" | "ron" => "ro",
        "slo" | "slk" => "sk",
        "arm" | "hye" => "hy",
        "geo" | "kat" => "ka",
        "alb" | "sqi" => "sq",
        "baq" | "eus" => "eu",
        "bur" | "mya" => "my",
        "mac" | "mkd" => "mk",
        "may" | "msa" => "ms",
        "tib" | "bod" => "bo",
        "wel" | "cym" => "cy",
        "ice" | "isl" => "is",
        "eng" => "en",
        "jpn" => "ja",
        "kor" => "ko",
        "spa" => "es",
        "por" => "pt",
        "ita" => "it",
        "rus" => "ru",
        "ukr" => "uk",
        "bul" => "bg",
        "bel" => "be",
        "srp" => "sr",
        "hrv" => "hr",
        "pol" => "pl",
        "swe" => "sv",
        "nor" => "no",
        "nob" => "nb",
        "dan" => "da",
        "fin" => "fi",
        "hun" => "hu",
        "tur" => "tr",
        "ara" => "ar",
        "heb" => "he",
        "hin" => "hi",
        "tha" => "th",
        "vie" => "vi",
        "ind" => "id",
        "tgl" => "tl",
        "lat" => "la",
        "gle" => "ga",
        "cat" => "ca",
        "glg" => "gl",
        "est" => "et",
        "lav" => "lv",
        "lit" => "lt",
        "slv" => "sl",
        "afr" => "af",
        "swa" => "sw",
        "urd" => "ur",
        "ben" => "bn",
        "pan" => "pa",
        "tam" => "ta",
        "tel" => "te",
        "yid" => "yi",
        _ => return None,
    })
}

/// A language code from the server's `lang` tag, two letters where there is one.
pub fn code_from_tag(tag: Option<&str>) -> Option<String> {
    let base = base(tag)?;
    if UNKNOWN.contains(&base.as_str()) {
        return None;
    }
    if base.chars().count() == 2 {
        return Some(base);
    }
    Some(three_to_two(&base).map(str::to_string).unwrap_or(base))
}

/// The language with any region or script dropped: "zh-Hans" is "zh", "en_GB" "en".
pub fn base(code: Option<&str>) -> Option<String> {
    let code = code?.trim().to_lowercase();
    if code.is_empty() {
        return None;
    }
    Some(code.chars().take_while(|c| *c != '-' && *c != '_').collect())
}

pub fn is_english(code: Option<&str>) -> bool {
    base(code).as_deref() == Some("en")
}

/// Lyrics the desktop romanizes from the sonic service's readings.
pub fn reads_on_server(code: Option<&str>) -> bool {
    base(code).as_deref() == Some("ja")
}

pub fn resolve(lines: &[String], tag: Option<&str>, detected: Option<String>) -> Option<String> {
    let scripts = Scripts::of(lines);
    if scripts.mostly_other() {
        if scripts.kana > 0 && scripts.kana * 5 >= scripts.kana + scripts.han {
            return Some("ja".into());
        }
        if scripts.hangul * 2 >= scripts.other {
            return Some("ko".into());
        }
    } else if looks_romanized_japanese(lines) {
        return Some("ja".into());
    }
    detected.or_else(|| code_from_tag(tag))
}

const PARTICLES: [&str; 18] = [
    "no", "ga", "wo", "o", "wa", "ni", "de", "to", "mo", "ne", "yo", "ka", "sa", "na", "kara", "made", "dake", "demo",
];

fn words(line: &str) -> Vec<String> {
    line.to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn looks_romanized_japanese(lines: &[String]) -> bool {
    let split: Vec<Vec<String>> = lines.iter().map(|l| words(l)).filter(|w| !w.is_empty()).collect();
    let count: usize = split.iter().map(Vec::len).sum();
    if count < 20 {
        return false;
    }
    let spelled: Vec<&String> = split
        .iter()
        .filter(|w| {
            w.iter().all(|x| is_romaji_syllables(x))
                && (w.len() >= 3 || w.iter().any(|x| PARTICLES.contains(&x.as_str())))
        })
        .flatten()
        .collect();
    if spelled.is_empty() || spelled.len() * 5 < count * 2 {
        return false;
    }
    let particled = spelled.iter().filter(|w| PARTICLES.contains(&w.as_str())).count();
    let hard = spelled
        .iter()
        .filter(|w| w.chars().any(|c| "stdgzbjry".contains(c)))
        .count();
    particled * 10 >= spelled.len() && hard * 4 >= spelled.len()
}

pub fn is_romaji_syllables(word: &str) -> bool {
    let letters: Vec<char> = word.chars().collect();
    let vowels = [
        'a', 'i', 'u', 'e', 'o', 'ā', 'ī', 'ū', 'ē', 'ō', 'â', 'î', 'û', 'ê', 'ô',
    ];
    let is_vowel = |at: usize| at < letters.len() && vowels.contains(&letters[at]);
    let pairs = ["ch", "sh", "ts", "ky", "gy", "ny", "hy", "by", "py", "my", "ry"];
    let mut at = 0;
    while at < letters.len() {
        if letters[at] == 'n' && (at + 1 == letters.len() || (!is_vowel(at + 1) && letters[at + 1] != 'y')) {
            at += 1;
            continue;
        }
        if at + 1 < letters.len()
            && "kstpgdzbfjhc".contains(letters[at])
            && (letters[at + 1] == letters[at] || (letters[at] == 't' && letters[at + 1] == 'c'))
        {
            at += 1;
        }
        if at + 1 < letters.len() && pairs.contains(&letters[at..=at + 1].iter().collect::<String>().as_str()) {
            at += 2;
        } else if at < letters.len() && "kgsztdnhbpmyrwfjv".contains(letters[at]) {
            at += 1;
        }
        if !is_vowel(at) {
            return false;
        }
        while is_vowel(at) {
            at += 1;
        }
    }
    true
}

/// The lyrics' language as the desktop reads it: the letters alone, then `resolve`.
pub fn detect(lines: &[String], tag: Option<&str>) -> Option<String> {
    resolve(lines, tag, guess(lines))
}

/// Which Cyrillic language, from the letters; English from its commonest small words.
pub fn guess(lines: &[String]) -> Option<String> {
    let (mut cyrillic, mut ukrainian, mut russian, mut hard, mut belarusian) = (0, 0, 0, 0, 0);
    for line in lines {
        for c in line
            .to_lowercase()
            .chars()
            .filter(|c| ('\u{0400}'..='\u{04FF}').contains(c))
        {
            cyrillic += 1;
            match c {
                'і' | 'ї' | 'є' | 'ґ' => ukrainian += 1,
                'ы' | 'э' | 'ё' => russian += 1,
                'ъ' => hard += 1,
                'ў' => belarusian += 1,
                _ => {}
            }
        }
    }
    if cyrillic < 20 {
        return looks_english(lines).then(|| "en".to_string());
    }
    if belarusian > 0 {
        return Some("be".into());
    }
    if ukrainian > 0 && ukrainian >= russian {
        return Some("uk".into());
    }
    if russian > 0 {
        return Some("ru".into());
    }
    if hard * 100 >= cyrillic {
        return Some("bg".into());
    }
    None
}

const ENGLISH: &[&str] = &[
    "the", "and", "you", "your", "you're", "to", "of", "is", "that", "it", "it's", "i'm", "don't", "my", "with",
    "what", "this", "be", "for", "we", "when", "are", "was", "have", "can", "just", "know", "like", "all", "but",
    "they", "she", "he", "her", "his", "there", "if", "not", "get", "got", "want", "never", "feel", "yeah", "baby",
    "love", "can't", "i'll", "i've", "won't",
];

pub fn looks_english(lines: &[String]) -> bool {
    let text = lines.join(" ").to_lowercase();
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphabetic() && c != '\'' && c != '’')
        .filter(|w| !w.is_empty())
        .map(|w| w.replace('’', "'"))
        .collect();
    if words.len() < 12 {
        return false;
    }
    let common = words.iter().filter(|w| ENGLISH.contains(&w.as_str())).count();
    common * 8 >= words.len()
}

/// The lines to send for translation: never lines with no letters; when the song is
/// mostly in another script, only the lines in it.
pub fn lines_to_translate(lines: &[String]) -> Vec<usize> {
    let mostly_other = Scripts::of(lines).mostly_other();
    (0..lines.len())
        .filter(|i| {
            let line = &lines[*i];
            line.chars().any(char::is_alphabetic) && (!mostly_other || super::romanizer::needs_romanization(line))
        })
        .collect()
}

#[derive(Default)]
struct Scripts {
    latin: usize,
    other: usize,
    kana: usize,
    han: usize,
    hangul: usize,
}

impl Scripts {
    fn of(lines: &[String]) -> Scripts {
        let mut s = Scripts::default();
        for line in lines {
            for c in line.chars().filter(|c| c.is_alphabetic()) {
                if super::romanizer::is_latin(c) {
                    s.latin += 1;
                } else {
                    s.other += 1;
                    if is_kana(c) {
                        s.kana += 1;
                    }
                    if is_han(c) {
                        s.han += 1;
                    }
                    if is_hangul(c) {
                        s.hangul += 1;
                    }
                }
            }
        }
        s
    }

    /// A fifth, not a half: one kanji says what three or four Latin letters do.
    fn mostly_other(&self) -> bool {
        self.other > 0 && self.other * 5 >= self.latin + self.other
    }
}

pub fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x309F | 0x30A1..=0x30FA | 0x30FD..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9D)
}

pub fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3005..=0x3007 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF)
}

pub fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3131..=0x318E)
}
