mod kana;
mod tagger;

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

pub use self::kana::sound;
use self::kana::{hiragana, romaji, symbol};
use self::tagger::{Tagger, Word};
use crate::names::pattern;

const HIRAGANA: u8 = 6;
const KATAKANA: u8 = 7;
const PUNCTUATION: &str = "補助記号";
const PARTICLE: &str = "助詞";
const AS_THEY_ARE_KNOWN: [(&str, &str); 8] = [
    ("ホッピー", "hoppy"),
    ("東京", "tokyo"),
    ("大阪", "osaka"),
    ("京都", "kyoto"),
    ("柔道", "judo"),
    ("弁当", "bento"),
    ("ヒルズ", "hills"),
    ("カービィ", "kirby"),
];

#[derive(Debug, PartialEq, Serialize)]
pub struct Token {
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<String>,
}

pub struct Readings {
    tagger: Tagger,
}

static DIGITS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\p{Nd}+$"));

fn romaji_of(word: &Word) -> String {
    let surface = word.surface.as_str();
    if let Some((_, known)) = AS_THEY_ARE_KNOWN.iter().find(|(name, _)| *name == surface) {
        return known.to_string();
    }
    if surface.is_ascii() || DIGITS.is_match(surface) {
        return surface.to_string();
    }
    if ["€", "¥"].contains(&surface) {
        return String::new();
    }
    if word.is_unknown {
        return match word.category {
            HIRAGANA | KATAKANA => romaji(&hiragana(surface)),
            _ => "?".repeat(surface.chars().count()),
        };
    }
    match (word.feature(tagger::PART_OF_SPEECH), word.feature(tagger::SAID)) {
        (PUNCTUATION, _) => symbol(surface).unwrap_or("").to_string(),
        (PARTICLE, "ワ") => "wa".into(),
        (PARTICLE, "エ") => "e".into(),
        _ => match word.feature(tagger::KANA) {
            "" => surface.to_string(),
            kana => romaji(&hiragana(kana)),
        },
    }
}

impl Readings {
    pub fn open(dictionary: &Path) -> Result<Readings, String> {
        Tagger::open(dictionary).map(|tagger| Readings { tagger })
    }

    /// The dictionary has no half-width katakana (ﾀﾞﾝｽ), so a word that has a plainer form is read in it.
    fn reading(&self, word: &Word) -> std::io::Result<String> {
        let plain: String = word.surface.nfkc().collect();
        if plain == word.surface {
            return Ok(romaji_of(word));
        }
        Ok(self.tagger.words(&plain)?.iter().map(romaji_of).collect())
    }

    pub fn tokens(&self, line: &str) -> std::io::Result<Vec<Token>> {
        let mut tokens = Vec::new();
        for word in self.tagger.words(line)? {
            let reading = self.reading(&word)?;
            if !word.space_before.is_empty() {
                tokens.push(Token {
                    text: word.space_before,
                    reading: None,
                });
            }
            tokens.push(Token {
                reading: (!reading.is_empty() && reading != word.surface).then(|| reading.to_lowercase()),
                text: word.surface,
            });
        }
        Ok(tokens)
    }
}

#[cfg(test)]
mod tests;
