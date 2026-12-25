use std::collections::HashSet;
use std::io::BufReader;
use std::sync::LazyLock;
use std::time::Duration;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use serde::Deserialize;

use super::Lines;
use super::names::{LANGUAGES, fold};
use crate::fetch;
use crate::latin::latin;
use crate::names::pattern;

const PATIENCE: Duration = Duration::from_secs(3 * 3600);
const MOST_LETTERS: usize = 40;
const SENSES: usize = 5;

const NOT_WORDS: [&str; 7] = [
    "name",
    "character",
    "romanization",
    "syllable",
    "soft-redirect",
    "symbol",
    "letter",
];
const POINTERS: [&str; 5] = ["form-of", "alt-of", "romanization", "misspelling", "obsolete"];
const SAYS_NOTHING: &str = " a an the of in into to on at by for from with and or as is are be been being it its this that \
    these those i me my you your he him his she her we our they them their not no do does did so than then there here one \
    ones something someone sb sth etc esp oneself about up down out over off very ";

static IN_BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\([^)]*\)"));
static ENGLISH: LazyLock<Regex> = LazyLock::new(|| pattern(r"[a-z]+"));

#[derive(Default, Deserialize)]
#[serde(default)]
struct Form {
    form: String,
    tags: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Sound {
    zh_pron: Option<serde_json::Value>,
    roman: Option<serde_json::Value>,
    other: Option<serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Sense {
    glosses: Vec<String>,
    form_of: Vec<serde_json::Value>,
    alt_of: Vec<serde_json::Value>,
    tags: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Entry {
    word: String,
    pos: String,
    forms: Vec<Form>,
    sounds: Vec<Sound>,
    senses: Vec<Sense>,
}

pub fn download(language: &str) -> Result<Lines, String> {
    let (_, name) = LANGUAGES
        .iter()
        .find(|(code, _)| *code == language)
        .ok_or_else(|| format!("no dictionary for {language}"))?;
    let quoted = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
    let file = quoted(&name.replace(' ', ""));
    let address = format!(
        "https://kaikki.org/dictionary/{}/kaikki.org-dictionary-{file}.jsonl",
        quoted(name)
    );
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(PATIENCE))
        .user_agent(fetch::PROJECT);
    let agent: ureq::Agent = config.build().into();
    let answer = agent.get(address).call().map_err(|e| e.to_string())?;
    Ok(Box::new(BufReader::new(answer.into_body().into_reader())))
}

pub fn gloss_words(glosses: &[String]) -> Vec<String> {
    let mut words = Vec::new();
    for gloss in glosses {
        let gloss = gloss.to_lowercase();
        let plain = IN_BRACKETS.replace_all(&gloss, " ");
        let found = ENGLISH.find_iter(&plain).map(|word| word.as_str());
        let telling = found.filter(|word| word.len() > 1 && !SAYS_NOTHING.contains(&format!(" {word} ")));
        words.extend(telling.map(String::from));
    }
    words
}

fn only_letters(text: &str) -> String {
    text.chars().filter(char::is_ascii_lowercase).collect()
}

fn shared_start(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(a, b)| a == b)
        .map(|(letter, _)| letter.len_utf8())
        .sum()
}

impl Entry {
    pub fn glosses(&self) -> Vec<String> {
        if NOT_WORDS.contains(&self.pos.as_str()) {
            return Vec::new();
        }
        let tells = |sense: &&Sense| {
            !sense.glosses.is_empty()
                && sense.form_of.is_empty()
                && sense.alt_of.is_empty()
                && !sense.tags.iter().any(|tag| POINTERS.contains(&tag.as_str()))
        };
        let senses = self.senses.iter().filter(tells).take(SENSES);
        senses.map(|sense| sense.glosses[0].clone()).collect()
    }

    /// A form written with the word's own start is romanized with the word's own romanization of that
    /// start ("始めました" as "hajime" + "mashita", from "始める", "hajimeru"), which a script with no
    /// spelling here cannot give.
    pub fn keys(&self) -> HashSet<String> {
        let word = fold(&self.word);
        let (mut forms, mut romanizations) = (Vec::new(), Vec::new());
        for form in &self.forms {
            let has = |tag: &str| form.tags.iter().any(|other| other == tag);
            let is_long = form.form.trim().contains(' ') && form.form.chars().count() > MOST_LETTERS;
            if form.form.is_empty() || has("table-tags") || has("inflection-template") || is_long {
                continue;
            }
            let written = fold(&form.form);
            if has("romanization") {
                romanizations.push(written);
            } else {
                forms.push(written);
            }
        }
        let mut keys: HashSet<String> = HashSet::from([word.clone()]);
        keys.extend(forms.iter().chain(&romanizations).cloned());
        let tail = word
            .chars()
            .next_back()
            .map(|last| latin(&last.to_string()))
            .unwrap_or_default();
        for romanized in romanizations.iter().map(|written| only_letters(written)) {
            if romanized.is_empty() || tail.is_empty() || !romanized.ends_with(&tail) {
                continue;
            }
            for form in &forms {
                let shared = shared_start(&word, form);
                let rest = latin(&word[shared..]);
                if shared > 0
                    && !rest.is_empty()
                    && let Some(start) = romanized.strip_suffix(&rest)
                {
                    keys.insert(format!("{start}{}", latin(&form[shared..])));
                }
            }
        }
        let sounds = self
            .sounds
            .iter()
            .flat_map(|sound| [&sound.zh_pron, &sound.roman, &sound.other]);
        let sounds = sounds.filter_map(|sound| sound.as_ref()?.as_str());
        keys.extend(sounds.filter(|sound| sound.chars().count() < MOST_LETTERS).map(fold));
        let spelt: Vec<String> = keys.iter().map(|key| latin(key)).collect();
        let is_plain = |letter: &char| letter.is_ascii_lowercase() || letter.is_ascii_digit();
        keys.extend(spelt.iter().map(|key| key.chars().filter(is_plain).collect()));
        keys.extend(spelt);
        keys.remove("");
        keys
    }
}
