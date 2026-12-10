//! Lyrics as every screen reads them: cleaned of what a lyrics site left in the tags, the set
//! to show, the language they are in and the lines worth translating, their romanization,
//! word-by-word timing laid over them, timing by hand, and a translation placed under its
//! lines. (Swift: `LyricsCleanup`, `StructuredLyrics.shown`, `LyricsLanguage`, `Romanizer`,
//! `WordTiming`, `LyricsTiming`, `LyricTranslationStore.placed`.)

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::models::{LyricLine, StructuredLyrics};

// MARK: - Cleanup

/// What a lyrics site's page leaves in a file's lyrics tag when a tagger copies all of it:
/// "9 ContributorsMiss Ann Lyrics" before the first line, "You might also like" and
/// "12Embed" through and after them -- and, for an instrumental, the site's whole album page.
pub mod cleanup {
    use super::*;

    /// The lines with the page taken out; empty when there were no lyrics in it at all.
    pub fn clean(lines: &[LyricLine]) -> Vec<LyricLine> {
        let text = lines.iter().map(|l| l.value.as_str()).collect::<Vec<_>>().join("\n");
        if is_page(&text) {
            return Vec::new();
        }
        let mut kept = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            // An LRC file's tags ("[ti:Title]", "[by:...]") left in untimed lyrics are not words.
            if is_lrc_tag(&line.value) {
                continue;
            }
            let mut value = line.value.clone();
            if index == 0 {
                value = without_header(&value);
            }
            value = without_footer(&value);
            // A line that was nothing but a header or a footer goes.
            if value.trim().is_empty() && !line.value.trim().is_empty() {
                continue;
            }
            kept.push(LyricLine {
                start: line.start,
                value,
            });
        }
        kept
    }

    /// "[ar:Artist]", "[length:03:37.93]": an LRC ID tag on a line of its own.
    pub fn is_lrc_tag(line: &str) -> bool {
        static TAG: OnceLock<regex::Regex> = OnceLock::new();
        let tag = TAG.get_or_init(|| {
            regex::Regex::new(r"^\s*\[(ti|ar|al|au|lr|length|by|offset|re|tool|ve|#):[^\]]*\]\s*$").unwrap()
        });
        tag.is_match(line)
    }

    /// "9 ContributorsMiss Ann Lyrics" (and what such a header runs into), at the start.
    pub fn without_header(line: &str) -> String {
        static HEADER: OnceLock<regex::Regex> = OnceLock::new();
        let header = HEADER.get_or_init(|| regex::Regex::new(r"^\s*\d+\s*Contributors?").unwrap());
        let Some(found) = header.find(line) else {
            return line.to_string();
        };
        let rest = &line[found.end()..];
        // The page title ends at its first "Lyrics"; what follows on the same line is the song.
        match rest.find("Lyrics") {
            Some(at) => rest[at + "Lyrics".len()..].trim_matches(' ').to_string(),
            None => String::new(),
        }
    }

    /// "You might also like" run into a line, and "12Embed" at the very end.
    pub fn without_footer(line: &str) -> String {
        static EMBED: OnceLock<regex::Regex> = OnceLock::new();
        let embed = EMBED.get_or_init(|| regex::Regex::new(r"(\d+Embed|^Embed)\s*$").unwrap());
        let value = line.replace("You might also like", "");
        match embed.find(&value) {
            Some(found) => format!("{}{}", &value[..found.start()], &value[found.end()..]),
            None => value,
        }
    }

    /// A site's album or artist page rather than a song's words.
    pub fn is_page(text: &str) -> bool {
        [
            "Discographies:",
            "Album History",
            "Don't hesitate and leave EP/album suggestions",
        ]
        .iter()
        .any(|m| text.contains(m))
    }
}

/// This set as it should be shown; None when nothing in it is lyrics.
pub fn cleaned(lyrics: &StructuredLyrics) -> Option<StructuredLyrics> {
    let mut copy = lyrics.clone();
    let lines = cleanup::clean(lyrics.lines());
    if lines.is_empty() {
        return None;
    }
    copy.line = Some(lines);
    Some(copy)
}

/// The reader's language, as Foundation's `Locale.preferredLanguages.first` has it on Linux.
pub fn preferred_language() -> Option<String> {
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let first = value
                .split(':')
                .next()
                .unwrap_or("")
                .split(['.', '@'])
                .next()
                .unwrap_or("")
                .replace('_', "-");
            if !first.is_empty() && first != "C" && first != "POSIX" {
                return Some(first);
            }
        }
    }
    Some("en".into())
}

/// The set the lyrics screens show: a synced one in the reader's language, else any synced
/// one, else the first.
pub fn shown(sets: &[StructuredLyrics], language: Option<&str>) -> Option<StructuredLyrics> {
    let preferred: String = language
        .unwrap_or("")
        .chars()
        .take(2)
        .collect::<String>()
        .to_lowercase();
    let sets: Vec<StructuredLyrics> = sets.iter().filter_map(cleaned).collect();
    let synced: Vec<&StructuredLyrics> = sets.iter().filter(|s| s.synced).collect();
    synced
        .iter()
        .find(|s| {
            s.lang
                .as_deref()
                .is_some_and(|l| l.to_lowercase().starts_with(&preferred))
        })
        .or_else(|| synced.first())
        .map(|s| (*s).clone())
        .or_else(|| sets.first().cloned())
}

/// The kept copy is replaced by what the server answered when it has lyrics and they
/// differ. None keeps the kept copy: offline, an error, or a server with none.
pub fn update(kept: &[StructuredLyrics], server: Option<&[StructuredLyrics]>) -> Option<Vec<StructuredLyrics>> {
    let server = server?;
    (!server.is_empty() && server != kept).then(|| server.to_vec())
}

// MARK: - Word by word

/// A line of lyrics as LRCLIB times it word by word, in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordLine {
    pub start: i64,
    pub end: i64,
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub start: i64,
    pub text: String,
}

/// A word of a line, and when it is sung: milliseconds after the line starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordCue {
    pub offset: i64,
    pub text: String,
}

/// LRCLIB's word timing laid over the lines shown: each line takes the words of LRCLIB's
/// line with the same words (of several, the nearest in time once the two are in step).
pub mod word_timing {
    use super::*;

    pub fn align(lines: &[LyricLine], timed: &[WordLine]) -> HashMap<usize, Vec<WordCue>> {
        let mut by_words: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, line) in timed.iter().enumerate() {
            by_words.entry(key(&line.text)).or_default().push(i);
        }
        let mut shown_counts: HashMap<String, usize> = HashMap::new();
        for line in lines {
            *shown_counts.entry(key(&line.value)).or_default() += 1;
        }
        // How far apart the two are, typically: the middle of the gaps between lines whose
        // words appear just once in both.
        let mut gaps = Vec::new();
        for line in lines {
            let words = key(&line.value);
            let Some(start) = line.start else { continue };
            if words.is_empty() || shown_counts.get(&words) != Some(&1) {
                continue;
            }
            if let Some(twins) = by_words.get(&words).filter(|t| t.len() == 1) {
                gaps.push(start - timed[twins[0]].start);
            }
        }
        gaps.sort();
        let shift = if gaps.is_empty() { 0 } else { gaps[gaps.len() / 2] };
        let mut cues = HashMap::new();
        for (index, line) in lines.iter().enumerate() {
            let words = key(&line.value);
            let (Some(start), Some(twins)) = (line.start, by_words.get(&words)) else {
                continue;
            };
            if words.is_empty() {
                continue;
            }
            let Some(&twin) = twins.iter().min_by_key(|t| (timed[**t].start + shift - start).abs()) else {
                continue;
            };
            let source = &timed[twin];
            cues.insert(
                index,
                source
                    .words
                    .iter()
                    .map(|w| WordCue {
                        offset: (w.start - source.start).max(0),
                        text: w.text.clone(),
                    })
                    .collect(),
            );
        }
        cues
    }

    /// How many of the words are sung `elapsed` milliseconds into the line.
    pub fn sung(cues: &[WordCue], elapsed: i64) -> usize {
        cues.iter()
            .rposition(|c| c.offset <= elapsed)
            .map(|i| i + 1)
            .unwrap_or(0)
    }

    /// Words alone, for comparing: lower case, letters and digits, single spaces.
    pub fn key(text: &str) -> String {
        let folded: String = text
            .nfd()
            .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
            .flat_map(|c| c.to_lowercase())
            .collect();
        let kept: String = folded
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();
        kept.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

// MARK: - Language

pub mod language {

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
        "no", "ga", "wo", "o", "wa", "ni", "de", "to", "mo", "ne", "yo", "ka", "sa", "na", "kara", "made", "dake",
        "demo",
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
}

// MARK: - Romanization

pub mod romanizer {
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
        "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu",
        "eu", "ui", "i",
    ];
    const FINALS: [&str; 28] = [
        "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng",
        "t", "t", "k", "t", "p", "t",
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
}

// MARK: - Timing by hand

/// A song's lyrics being timed by hand, before they are saved into its file: every line
/// moved at once, and lines timed one at a time as they are sung. Timing a line that had a
/// time moves every later line by as much.
#[derive(Debug, Clone, PartialEq)]
pub struct LyricsTiming {
    pub original: Vec<String>,
    pub was_synced: bool,
    lines: Vec<LyricLine>,
    next: Option<usize>,
    shift: i64,
    starting: Vec<LyricLine>,
    history: Vec<(Vec<LyricLine>, Option<usize>, i64)>,
}

impl LyricsTiming {
    pub fn new(lyrics: &StructuredLyrics) -> LyricsTiming {
        let original: Vec<String> = lyrics.lines().iter().map(|l| l.value.clone()).collect();
        let (lines, next) = if lyrics.synced {
            let offset = lyrics.offset.unwrap_or(0);
            (
                lyrics
                    .lines()
                    .iter()
                    .map(|l| LyricLine {
                        start: l.start.map(|s| (s - offset).max(0)),
                        value: l.value.clone(),
                    })
                    .collect::<Vec<_>>(),
                None,
            )
        } else {
            let lines: Vec<LyricLine> = lyrics
                .lines()
                .iter()
                .filter(|l| !is_blank(&l.value))
                .map(|l| LyricLine {
                    start: None,
                    value: l.value.clone(),
                })
                .collect();
            let next = (!lines.is_empty()).then_some(0);
            (lines, next)
        };
        LyricsTiming {
            original,
            was_synced: lyrics.synced,
            starting: lines.clone(),
            lines,
            next,
            shift: 0,
            history: Vec::new(),
        }
    }

    pub fn lines(&self) -> &[LyricLine] {
        &self.lines
    }
    pub fn next(&self) -> Option<usize> {
        self.next
    }
    pub fn shift(&self) -> i64 {
        self.shift
    }
    pub fn is_timed(&self) -> bool {
        self.lines.iter().any(|l| l.start.is_some())
    }
    pub fn timed_count(&self) -> usize {
        self.lines.iter().filter(|l| l.start.is_some()).count()
    }
    pub fn is_complete(&self) -> bool {
        !self.lines.is_empty() && self.lines.iter().all(|l| l.start.is_some())
    }
    pub fn has_changes(&self) -> bool {
        self.lines != self.starting
    }
    pub fn can_save(&self) -> bool {
        self.has_changes() && !self.lines.is_empty() && (self.is_complete() || (!self.was_synced && !self.is_timed()))
    }
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn mark(&mut self, index: Option<usize>) {
        self.next = index.filter(|i| *i < self.lines.len() && !is_blank(&self.lines[*i].value));
    }

    pub fn nudge(&mut self, milliseconds: i64) {
        if !self.is_timed() || milliseconds == 0 {
            return;
        }
        self.remember();
        for line in &mut self.lines {
            line.start = line.start.map(|s| (s + milliseconds).max(0));
        }
        self.shift += milliseconds;
    }

    pub fn time_next(&mut self, milliseconds: i64) {
        let Some(index) = self.next else { return };
        self.remember();
        let time = milliseconds.max(0);
        if let Some(old) = self.lines[index].start {
            let moved = time - old;
            for later in &mut self.lines[index + 1..] {
                later.start = later.start.map(|s| (s + moved).max(0));
            }
        }
        self.lines[index].start = Some(time);
        for (other, line) in self.lines.iter_mut().enumerate() {
            if other == index {
                continue;
            }
            let Some(start) = line.start else { continue };
            if (other < index && start > time) || (other > index && start < time) {
                line.start = Some(time);
            }
        }
        self.next = (index + 1..self.lines.len()).find(|i| !is_blank(&self.lines[*i].value));
    }

    pub fn edit(&mut self, index: usize, text: &str) {
        let words = text.trim();
        if index >= self.lines.len() || words.is_empty() || words == self.lines[index].value {
            return;
        }
        self.remember();
        self.lines[index] = LyricLine {
            start: self.lines[index].start,
            value: words.to_string(),
        };
    }

    pub fn delete(&mut self, index: usize) {
        if index >= self.lines.len() || self.lines.len() <= 1 {
            return;
        }
        self.remember();
        self.lines.remove(index);
        if let Some(marked) = self.next {
            if marked > index {
                self.next = Some(marked - 1);
            } else if marked == index {
                self.mark(Some(index.min(self.lines.len() - 1)));
            }
        }
    }

    pub fn undo(&mut self) {
        if let Some((lines, next, shift)) = self.history.pop() {
            self.lines = lines;
            self.next = next;
            self.shift = shift;
        }
    }

    /// The lyrics as saved: timed, with no offset of their own, or the words alone.
    pub fn saved(&self, lyrics: &StructuredLyrics) -> StructuredLyrics {
        let mut saved = lyrics.clone();
        saved.synced = self.is_complete();
        saved.offset = None;
        saved.line = Some(self.lines.clone());
        saved
    }

    /// The line being sung at `milliseconds`: the last one started by then.
    pub fn current(milliseconds: i64, lines: &[LyricLine]) -> Option<usize> {
        let mut found = None;
        for (index, line) in lines.iter().enumerate() {
            let Some(start) = line.start else { continue };
            if start > milliseconds {
                break;
            }
            found = Some(index);
        }
        found
    }

    fn remember(&mut self) {
        self.history.push((self.lines.clone(), self.next, self.shift));
        if self.history.len() > 500 {
            self.history.remove(0);
        }
    }
}

fn is_blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

/// The line being sung at `now` (milliseconds, the set's offset already added): the last
/// line started by then, by binary search over the stamps.
pub fn line_at(lines: &[LyricLine], now: i64) -> Option<usize> {
    let starts: Vec<i64> = lines.iter().map(|l| l.start.unwrap_or(0)).collect();
    let (mut low, mut high) = (0i64, starts.len() as i64 - 1);
    let mut found = None;
    while low <= high {
        let middle = (low + high) / 2;
        if starts[middle as usize] <= now {
            found = Some(middle as usize);
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    found
}

// MARK: - Translations

/// The engines the server's whole-song translations come from.
pub const WHOLE_SONG_ENGINES: [&str; 2] = ["flash-next", "claude"];

pub fn is_whole_song(engine: Option<&str>) -> bool {
    engine.is_some_and(|e| WHOLE_SONG_ENGINES.contains(&e))
}

/// English for `asked` (the indices of the lines sent), placed under the lines it
/// translates; None under a line where it would only repeat it.
pub fn placed(
    english: &[String],
    notes: &[Option<String>],
    asked: &[usize],
    lines: &[String],
) -> (Vec<Option<String>>, Vec<Option<String>>) {
    let mut placed_lines = vec![None; lines.len()];
    let mut placed_notes = vec![None; lines.len()];
    for (k, &index) in asked.iter().enumerate() {
        if k >= english.len() || index >= lines.len() {
            continue;
        }
        placed_lines[index] = shown_translation(&english[k], &lines[index]);
        placed_notes[index] = if placed_lines[index].is_none() {
            None
        } else {
            notes.get(k).cloned().flatten()
        };
    }
    (placed_lines, placed_notes)
}

/// A translation worth showing under its line, or None when it would only repeat it.
pub fn shown_translation(translated: &str, original: &str) -> Option<String> {
    let trimmed = translated.trim();
    (!trimmed.is_empty() && comparable(trimmed) != comparable(original)).then(|| trimmed.to_string())
}

fn comparable(text: &str) -> String {
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Lyric search with no server: the first line of each song's kept lyrics holding every
/// word of the query.
pub fn kept_matches<'a, S>(
    query: &str,
    songs: impl IntoIterator<Item = (&'a S, &'a [StructuredLyrics])>,
    limit: usize,
) -> Vec<(&'a S, String)> {
    let words: Vec<String> = word_timing::key(query)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    if words.is_empty() || words.concat().chars().count() < 3 {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (song, sets) in songs {
        let Some(shown) = shown(sets, preferred_language().as_deref()) else {
            continue;
        };
        let hit = shown.lines().iter().find(|line| {
            let line_words: HashSet<String> = word_timing::key(&line.value).split(' ').map(str::to_string).collect();
            words.iter().all(|w| line_words.contains(w))
        });
        if let Some(line) = hit {
            found.push((song, line.value.clone()));
            if found.len() == limit {
                break;
            }
        }
    }
    found
}

/// Lines of the lyrics kept with downloads, searched with no server: the first line of each
/// song that holds every word typed. (Swift: `KeptLyricsSearch`.)
pub mod kept_search {
    use super::*;
    use crate::models::Song;

    /// At most `limit`, songs in the order given; nothing for under three letters typed.
    pub fn matches<'a>(
        query: &str,
        songs: impl IntoIterator<Item = (&'a Song, &'a [StructuredLyrics])>,
        limit: usize,
        language: Option<&str>,
    ) -> Vec<(Song, String)> {
        let typed = word_timing::key(query);
        let words: Vec<&str> = typed.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() || words.concat().chars().count() < 3 {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (song, sets) in songs {
            let Some(lines) = shown(sets, language).and_then(|s| s.line) else {
                continue;
            };
            let matching = lines.iter().find(|line| {
                let key = word_timing::key(&line.value);
                let have: HashSet<&str> = key.split(' ').collect();
                words.iter().all(|w| have.contains(w))
            });
            if let Some(line) = matching {
                found.push((song.clone(), line.value.clone()));
                if found.len() == limit {
                    break;
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: Option<i64>, value: &str) -> LyricLine {
        LyricLine {
            start,
            value: value.into(),
        }
    }

    #[test]
    fn kept_lyrics_are_found_by_every_word_of_a_line() {
        let song = |id: &str| crate::models::Song {
            id: id.into(),
            title: format!("Song {id}"),
            ..Default::default()
        };
        let lyrics = |lines: &[&str]| {
            vec![StructuredLyrics {
                display_artist: None,
                display_title: None,
                lang: None,
                offset: None,
                synced: false,
                line: Some(lines.iter().map(|v| line(None, v)).collect()),
            }]
        };
        let (a, b) = (song("a"), song("b"));
        let (la, lb) = (
            lyrics(&["Walking down the road", "Under a Paper Moon"]),
            lyrics(&["Nothing here", "Another paper moon tonight"]),
        );
        let kept = [(&a, la.as_slice()), (&b, lb.as_slice())];
        let found = kept_search::matches("paper moon", kept, 5, None);
        let found: Vec<(&str, &str)> = found.iter().map(|(s, l)| (s.id.as_str(), l.as_str())).collect();
        assert_eq!(
            found,
            [("a", "Under a Paper Moon"), ("b", "Another paper moon tonight")]
        );
        assert_eq!(
            kept_search::matches("moon paper", kept, 1, None).len(),
            1,
            "the limit holds"
        );
        assert!(
            kept_search::matches("road moon", kept, 5, None).is_empty(),
            "every word, in one line"
        );
        assert!(
            kept_search::matches("ab", kept, 5, None).is_empty(),
            "too short to search"
        );
    }

    #[test]
    fn a_sites_header_and_footer_go() {
        let lines = vec![
            line(None, "9 ContributorsMiss Ann LyricsFirst line"),
            line(None, "Second You might also like"),
            line(None, "Last12Embed"),
        ];
        let cleaned = cleanup::clean(&lines);
        assert_eq!(
            cleaned.iter().map(|l| l.value.as_str()).collect::<Vec<_>>(),
            ["First line", "Second ", "Last"]
        );
        assert!(cleanup::clean(&[line(None, "Album History"), line(None, "x")]).is_empty());
    }

    #[test]
    fn languages_from_tags_and_scripts() {
        assert_eq!(language::code_from_tag(Some("jpn")).as_deref(), Some("ja"));
        assert_eq!(language::code_from_tag(Some("ger")).as_deref(), Some("de"));
        assert_eq!(language::code_from_tag(Some("und")), None);
        let japanese = vec!["君の名前を呼んでいる".to_string()];
        assert_eq!(language::detect(&japanese, None).as_deref(), Some("ja"));
        let korean = vec!["사랑해 너를".to_string()];
        assert_eq!(language::detect(&korean, None).as_deref(), Some("ko"));
        let russian = vec!["Я тебя люблю, ты моя звезда, это наша жизнь".to_string()];
        assert_eq!(language::detect(&russian, Some("eng")).as_deref(), Some("ru"));
        let english =
            vec!["We walked along the river while the evening light was on the water all the time".to_string()];
        assert_eq!(language::detect(&english, None).as_deref(), Some("en"));
        let mixed = vec!["君が好き".to_string(), "Oh baby".to_string(), "♪".to_string()];
        assert_eq!(language::lines_to_translate(&mixed), vec![0]);
    }

    #[test]
    fn romanized_as_readers_expect() {
        assert_eq!(romanizer::hangul("사랑해"), "saranghae");
        assert_eq!(romanizer::hangul("한국어"), "hangugeo");
        assert_eq!(romanizer::hangul("합니다"), "hamnida");
        assert_eq!(romanizer::cyrillic("Я тебя люблю", Some("ru")), "Ya tebya lyublyu");
        assert_eq!(romanizer::cyrillic("гарно", Some("uk")), "harno");
        let tokens = vec![
            romanizer::Token {
                text: "君".into(),
                reading: Some("kimi".into()),
            },
            romanizer::Token {
                text: "は".into(),
                reading: Some("ha".into()),
            },
            romanizer::Token {
                text: "、".into(),
                reading: None,
            },
            romanizer::Token {
                text: "Tokyo".into(),
                reading: None,
            },
        ];
        assert_eq!(
            romanizer::romanize_tokens(&tokens, "君は、Tokyo").as_deref(),
            Some("kimi wa, Tokyo")
        );
        assert_eq!(romanizer::romanize_line("Hello", romanizer::Style::General, None), None);
        assert_eq!(
            romanizer::romanize_line("中国", romanizer::Style::General, Some("zh")).as_deref(),
            Some("zhong guo")
        );
        assert_eq!(romanizer::tidy("Tōkyō （ok）"), "Tokyo (ok)");
    }

    #[test]
    fn words_laid_over_their_line() {
        let lines = vec![line(Some(10_000), "Hello there"), line(Some(20_000), "General Kenobi")];
        let timed = vec![
            WordLine {
                start: 9_000,
                end: 11_000,
                text: "hello there".into(),
                words: vec![
                    Word {
                        start: 9_000,
                        text: "hello ".into(),
                    },
                    Word {
                        start: 9_500,
                        text: "there".into(),
                    },
                ],
            },
            WordLine {
                start: 19_000,
                end: 21_000,
                text: "General Kenobi!".into(),
                words: vec![
                    Word {
                        start: 19_000,
                        text: "General ".into(),
                    },
                    Word {
                        start: 19_800,
                        text: "Kenobi!".into(),
                    },
                ],
            },
        ];
        let cues = word_timing::align(&lines, &timed);
        assert_eq!(
            cues[&1][1],
            WordCue {
                offset: 800,
                text: "Kenobi!".into()
            }
        );
        assert_eq!(word_timing::sung(&cues[&1], 900), 2);
        assert_eq!(word_timing::sung(&cues[&1], -1), 0);
    }

    #[test]
    fn timing_by_hand_carries_later_lines() {
        let lyrics = StructuredLyrics {
            display_artist: None,
            display_title: None,
            lang: None,
            offset: Some(500),
            synced: true,
            line: Some(vec![
                line(Some(1_000), "a"),
                line(Some(5_000), "b"),
                line(Some(9_000), "c"),
            ]),
        };
        let mut timing = LyricsTiming::new(&lyrics);
        assert_eq!(timing.lines()[0].start, Some(500));
        timing.mark(Some(1));
        timing.time_next(6_000);
        assert_eq!(timing.lines()[2].start, Some(10_000));
        assert_eq!(timing.next(), Some(2));
        assert!(timing.can_save());
        timing.undo();
        assert!(!timing.can_save());
        timing.nudge(-100);
        assert_eq!(timing.shift(), -100);
        assert_eq!(LyricsTiming::current(4_600, timing.lines()), Some(1));
        assert_eq!(line_at(lyrics.lines(), 5_000), Some(1));
    }

    #[test]
    fn translations_placed_under_their_lines() {
        let lines = vec!["君が好き".to_string(), "Oh baby".to_string(), "名前".to_string()];
        let (placed_lines, notes) = placed(
            &["I love you".into(), "Name".into()],
            &[Some("a note".into()), None],
            &[0, 2],
            &lines,
        );
        assert_eq!(placed_lines, vec![Some("I love you".into()), None, Some("Name".into())]);
        assert_eq!(notes[0].as_deref(), Some("a note"));
        assert_eq!(shown_translation("Oh, baby", "Oh baby"), None);
    }
}

#[cfg(test)]
mod lrc_tag_tests {
    use super::*;

    #[test]
    fn lrc_tags_left_in_untimed_lyrics_are_dropped() {
        let lines: Vec<LyricLine> = [
            "[ti:Made Up Song]",
            "[ar:Invented Band]",
            "[length:03:37.93]",
            "[by:LRCLIB via sonic]",
            "First real line",
            "[Chorus]",
            "Second line",
        ]
        .iter()
        .map(|v| LyricLine {
            start: None,
            value: v.to_string(),
        })
        .collect();
        let kept: Vec<String> = cleanup::clean(&lines).into_iter().map(|l| l.value).collect();
        assert_eq!(kept, vec!["First real line", "[Chorus]", "Second line"]);
    }
}
