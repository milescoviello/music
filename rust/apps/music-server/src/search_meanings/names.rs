use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

use super::Glosses;
use super::dictionary::gloss_words;
use crate::latin::latin;
use crate::names::pattern;

pub const LANGUAGES: [(&str, &str); 33] = [
    ("ar", "Arabic"),
    ("bn", "Bengali"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("es", "Spanish"),
    ("fa", "Persian"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("ga", "Irish"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("nl", "Dutch"),
    ("no", "Norwegian Bokmål"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sv", "Swedish"),
    ("sw", "Swahili"),
    ("th", "Thai"),
    ("tl", "Tagalog"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("vi", "Vietnamese"),
    ("zh", "Chinese"),
];
const LONGEST_PIECE: usize = 10;
const LONG_WORD: usize = 6;
const MOST_WORDS: usize = 120;

static SPACELESS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"[\x{0e00}-\x{0e7f}\x{3040}-\x{30ff}\x{3400}-\x{4dbf}\x{4e00}-\x{9fff}々ー]+"));
static BETWEEN_WORDS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\p{L}\p{N}_]+"));

pub struct Name {
    pub text: String,
    pub ids: BTreeSet<String>,
    pub languages: BTreeSet<&'static str>,
}

/// Accents come off Latin, Greek and Cyrillic letters, not the marks kana are spelt with.
pub fn fold(text: &str) -> String {
    let lowered = text.nfkc().collect::<String>().to_lowercase();
    let mut kept = String::with_capacity(lowered.len());
    let mut base = None;
    for letter in lowered.nfd() {
        if canonical_combining_class(letter) == 0 {
            base = Some(letter);
        } else if base.is_some_and(|base| (base as u32) < 0x0530) {
            continue;
        }
        kept.push(letter);
    }
    kept.nfc().collect::<String>().replace('ё', "е")
}

fn words_of(folded: &str) -> Vec<&str> {
    BETWEEN_WORDS.split(folded).filter(|word| !word.is_empty()).collect()
}

fn script_languages(name: &str) -> BTreeSet<&'static str> {
    let of = |letter: char| -> &[&'static str] {
        match letter {
            '\u{400}'..='\u{4ff}' => &["ru", "uk"],
            '\u{370}'..='\u{3ff}' => &["el"],
            '\u{590}'..='\u{5ff}' => &["he"],
            '\u{600}'..='\u{6ff}' => &["ar", "fa", "ur"],
            '\u{900}'..='\u{97f}' => &["hi"],
            '\u{980}'..='\u{9ff}' => &["bn"],
            '\u{e00}'..='\u{e7f}' => &["th"],
            '\u{3040}'..='\u{30ff}' => &["ja"],
            '\u{ac00}'..='\u{d7af}' => &["ko"],
            '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' => &["zh", "ja"],
            _ => &[],
        }
    };
    name.chars().flat_map(of).copied().collect()
}

fn is_spaceless(word: &str) -> bool {
    SPACELESS.find(word).is_some_and(|found| found.len() == word.len())
}

fn letters(text: &str) -> usize {
    text.chars().count()
}

/// The parts of a name that may be several words run together. An English word in a title sung in
/// another language ("machine") is not split into a romanization's pieces.
fn runs(folded: &str, english: &HashSet<String>) -> Vec<String> {
    let is_foreign = |word: &&str| !(word.is_ascii() && english.contains(*word));
    let spelt = latin(folded);
    let spelt: Vec<&str> = spelt.split_whitespace().filter(is_foreign).collect();
    let mut runs: Vec<String> = SPACELESS
        .find_iter(folded)
        .map(|run| run.as_str().to_string())
        .collect();
    let words = words_of(folded)
        .into_iter()
        .filter(is_foreign)
        .chain(spelt.iter().copied());
    let long = words.filter(|word| letters(word) >= LONG_WORD && !is_spaceless(word));
    runs.extend(long.map(String::from));
    let together = spelt.concat();
    if (2..=4).contains(&spelt.len()) && letters(&together) <= LONGEST_PIECE * 2 {
        runs.push(together);
    }
    runs
}

fn phrases(folded: &str) -> Vec<String> {
    let words = words_of(folded);
    let pairs = words.windows(2).map(|words| words.join(" "));
    pairs.chain(words.windows(3).map(|words| words.join(" "))).collect()
}

pub fn pieces(name: &str, english: &HashSet<String>) -> HashSet<String> {
    let folded = fold(name);
    let mut pieces: HashSet<String> = words_of(&folded).into_iter().map(String::from).collect();
    pieces.extend(latin(&folded).split_whitespace().map(String::from));
    pieces.extend(phrases(&folded));
    for run in runs(&folded, english) {
        let ends: Vec<usize> = run.char_indices().map(|(at, _)| at).chain([run.len()]).collect();
        for start in 0..ends.len() - 1 {
            let last = (start + LONGEST_PIECE).min(ends.len() - 1);
            pieces.extend((start + 1..=last).map(|end| run[ends[start]..ends[end]].to_string()));
        }
    }
    pieces.remove("");
    pieces
}

/// In a script without spaces, a letter that is not part of a known word is passed over. A word in Latin
/// letters is split only into known pieces that make up the whole of it, and those under three letters
/// do not count: they are syllables that mean anything.
fn split(run: &str, known: &Glosses) -> Vec<String> {
    let is_latin = run.is_ascii();
    let ends: Vec<usize> = run.char_indices().map(|(at, _)| at).chain([run.len()]).collect();
    let count = ends.len() - 1;
    let piece = |from: usize, to: usize| &run[ends[from]..ends[to]];
    let mut best: Vec<Option<(i64, usize)>> = vec![None; count + 1];
    best[0] = Some((0, 0));
    for to in 1..=count {
        for from in to.saturating_sub(LONGEST_PIECE)..to {
            let Some((before, _)) = best[from] else {
                continue;
            };
            let length = to - from;
            let score = if known.contains_key(piece(from, to)) && (length >= 2 || !is_latin) {
                before + (length * length) as i64
            } else if is_latin {
                continue;
            } else {
                before - 1
            };
            if best[to].is_none_or(|(other, _)| score > other) {
                best[to] = Some((score, from));
            }
        }
    }
    let least = if is_latin { 3 } else { 1 };
    let mut glosses: Vec<String> = Vec::new();
    let mut to = count;
    while to > 0
        && let Some((_, from)) = best[to]
    {
        if to - from >= least {
            glosses.extend(known.get(piece(from, to)).into_iter().flatten().cloned());
        }
        to = from;
    }
    if is_latin {
        for from in 0..count {
            for to in from + 5..=(from + LONGEST_PIECE).min(count) {
                for gloss in known.get(piece(from, to)).into_iter().flatten() {
                    if !glosses.contains(gloss) {
                        glosses.push(gloss.clone());
                    }
                }
            }
        }
    }
    glosses
}

pub fn meaning(name: &Name, found: &HashMap<&str, Glosses>, english: &HashSet<String>) -> Vec<String> {
    let folded = fold(&name.text);
    let spelt = latin(&folded);
    let mut whole = phrases(&folded);
    whole.extend(
        words_of(&folded)
            .into_iter()
            .chain(spelt.split_whitespace())
            .map(String::from),
    );
    let runs = runs(&folded, english);
    let mut glosses: Vec<String> = Vec::new();
    for known in name.languages.iter().filter_map(|language| found.get(language)) {
        glosses.extend(whole.iter().filter_map(|word| known.get(word)).flatten().cloned());
        for run in &runs {
            match known.get(run) {
                Some(meant) => glosses.extend(meant.iter().cloned()),
                None => glosses.extend(split(run, known)),
            }
        }
    }
    let mut seen = HashSet::new();
    let words = gloss_words(&glosses)
        .into_iter()
        .filter(|word| seen.insert(word.clone()));
    words.take(MOST_WORDS).collect()
}

#[derive(Deserialize)]
struct Translation {
    language: Option<String>,
}

pub fn sung_in(translations: &Path) -> HashMap<String, &'static str> {
    let files = std::fs::read_dir(translations).into_iter().flatten().flatten();
    let language = |path: &Path| {
        let song: Translation = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let language = song.language?;
        LANGUAGES
            .iter()
            .find(|(code, _)| *code == language)
            .map(|(code, _)| *code)
    };
    files
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .filter_map(|path| Some((path.file_stem()?.to_string_lossy().into_owned(), language(&path)?)))
        .collect()
}

#[derive(Default)]
struct Names {
    places: HashMap<String, usize>,
    names: Vec<Name>,
}

type Sung = HashMap<String, BTreeSet<&'static str>>;

impl Names {
    fn add(&mut self, id: String, text: String, sung: impl IntoIterator<Item = &'static str>) {
        let mut languages = script_languages(&text);
        languages.extend(sung);
        if text.is_empty() || languages.is_empty() {
            return;
        }
        let place = *self.places.entry(text.clone()).or_insert(self.names.len());
        if place == self.names.len() {
            self.names.push(Name {
                text,
                ids: BTreeSet::new(),
                languages: BTreeSet::new(),
            });
        }
        self.names[place].ids.insert(id);
        self.names[place].languages.extend(languages);
    }
}

pub fn of_library(library: &Connection, sung_in: &HashMap<String, &'static str>) -> rusqlite::Result<Vec<Name>> {
    let (mut names, mut by_album, mut by_artist) = (Names::default(), Sung::new(), Sung::new());
    let mut songs = library.prepare("select id, title, album_id, artist_id from media_file where missing = 0")?;
    let mut rows = songs.query([])?;
    while let Some(row) = rows.next()? {
        let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
        let id = text(0)?;
        let language = sung_in.get(&id).copied();
        if let Some(language) = language {
            by_album.entry(text(2)?).or_default().insert(language);
            by_artist.entry(text(3)?).or_default().insert(language);
        }
        names.add(id, text(1)?, language);
    }
    for (query, sung) in [
        ("select id, name from album", by_album),
        ("select id, name from artist", by_artist),
    ] {
        let mut statement = library.prepare(query)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let languages = sung.get(&id).cloned().unwrap_or_default();
            names.add(id, row.get::<_, Option<String>>(1)?.unwrap_or_default(), languages);
        }
    }
    Ok(names.names)
}
