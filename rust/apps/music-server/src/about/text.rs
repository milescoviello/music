use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use unicode_normalization::UnicodeNormalization;

use crate::lyrics::lrclib::plain_title;
use crate::names::{casefold, pattern};

pub static DISAMBIGUATION: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)may (also )?refer to|может означать|может относиться|曖昧さ回避"));
pub static SONG_WORDS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(song|single|track|ballad|anthem)\b|песн|сингл|曲|シングル|楽曲"));

static BETWEEN_NAMES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\s*(?:[()&,/;•·+]|\bfeat\.?|\bft\.?|\bwith\b|\band\b|\bx\b)\s*"));
static AFTER_THE_FIRST: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\s*(?:[&,/;•·+]|\bfeat\.?|\bft\.?|\bwith\b|\bx\b)\s*"));
static OTHER_TAKE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(live|remix|demo|acoustic|instrumental|cover|karaoke|sped up|slowed)\b"));
/// Genius names a song in another script with its romanization after it.
static ROMANIZED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^\s*(.*?[^\x00-\x7f].*?)\s*[(（]\s*([\x00-\x7f]+?)\s*[)）]\s*$"));
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*[()]\s*"));
static IN_BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*[(\[][^)\]]*[)\]]"));
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| pattern(r"\n{3,}"));

const FEWEST_LETTERS: usize = 2;

pub fn words(text: &str) -> Regex {
    RegexBuilder::new(text)
        .case_insensitive(true)
        .size_limit(1 << 24)
        .build()
        .expect("a pattern written in the source")
}

pub fn plain(text: &str) -> String {
    let folded = casefold(&text.nfkc().collect::<String>()).replace('ё', "е");
    folded.chars().filter(|letter| letter.is_alphanumeric()).collect()
}

pub fn letters(text: &str) -> usize {
    text.chars().count()
}

pub fn start(text: &str, count: usize) -> &str {
    text.char_indices().nth(count).map_or(text, |(at, _)| &text[..at])
}

fn long_enough(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for name in names {
        if letters(&name) >= FEWEST_LETTERS && !kept.contains(&name) {
            kept.push(name);
        }
    }
    kept
}

pub fn names(artist: &str) -> Vec<String> {
    let parts = BETWEEN_NAMES.split(artist).map(plain);
    long_enough(std::iter::once(plain(artist)).chain(parts))
}

pub fn first_name(artist: &str) -> &str {
    AFTER_THE_FIRST.split(artist).next().unwrap_or("")
}

/// A short title is never found inside a long one, only one that ends in a gloss of itself.
fn is_alike(theirs: &str, ours: &str) -> bool {
    let (a, b) = (plain(&plain_title(theirs)), plain(&plain_title(ours)));
    let (shorter, longer) = if letters(&a) <= letters(&b) { (a, b) } else { (b, a) };
    let count = letters(&shorter);
    !shorter.is_empty()
        && (shorter == longer || (longer.starts_with(&shorter) && count >= 4 && count * 2 >= letters(&longer)))
}

/// A live take's page is another recording's, unless this song is that take too.
pub fn same_title(theirs: &str, ours: &str) -> bool {
    if let Some(take) = OTHER_TAKE.find(theirs)
        && !OTHER_TAKE
            .find_iter(ours)
            .any(|other| other.as_str().eq_ignore_ascii_case(take.as_str()))
    {
        return false;
    }
    let romanized = ROMANIZED.captures(theirs);
    romanized.is_some_and(|names| is_alike(&names[2], ours) || is_alike(&names[1], ours)) || is_alike(theirs, ours)
}

pub fn same_artist(theirs: &str, ours: &str) -> bool {
    let theirs = names(theirs);
    names(ours).iter().any(|mine| {
        theirs.iter().any(|other| {
            let is_long = letters(mine).min(letters(other)) >= 3;
            mine == other || (is_long && (mine.contains(other.as_str()) || other.contains(mine.as_str())))
        })
    })
}

/// Never the parts of "Hart & Vale": a page for "Hart" is not theirs.
fn whole_names(name: &str) -> BTreeSet<String> {
    let parts = BRACKETS.split(name).map(plain);
    long_enough(std::iter::once(plain(name)).chain(parts))
        .into_iter()
        .collect()
}

pub fn same_name(theirs: &str, ours: &str) -> bool {
    !whole_names(theirs).is_disjoint(&whole_names(ours))
}

pub fn same_album(theirs: &str, ours: &str) -> bool {
    let core = |title: &str| plain(&IN_BRACKETS.replace_all(&plain_title(title), ""));
    let ours = core(ours);
    !ours.is_empty() && core(theirs) == ours
}

#[derive(Debug, PartialEq)]
pub struct Part {
    pub heading: String,
    pub under: String,
    pub text: String,
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let line = line.trim_end();
    let marks = |text: &str| text.len() - text.trim_start_matches('=').len();
    let level = marks(line).min(line.len() - line.trim_end_matches('=').len());
    (level > 0 && line.len() > level * 2).then(|| (level, line[level..line.len() - level].trim()))
}

pub fn parts(extract: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = vec![Part {
        heading: String::new(),
        under: String::new(),
        text: String::new(),
    }];
    let mut top = String::new();
    for line in extract.lines() {
        if let Some((level, name)) = heading(line) {
            if level <= 2 {
                top = name.to_string();
            }
            parts.push(Part {
                heading: name.into(),
                under: top.clone(),
                text: String::new(),
            });
        } else if let Some(part) = parts.last_mut() {
            part.text.push_str(line);
            part.text.push('\n');
        }
    }
    for part in &mut parts {
        part.text = part.text.trim().to_string();
    }
    parts.retain(|part| !part.text.is_empty());
    parts
}

pub fn capped(text: &str, most: usize) -> String {
    let text = BLANK_LINES.replace_all(text.trim(), "\n\n");
    let cut = start(&text, most);
    if cut.len() == text.len() {
        return text.into_owned();
    }
    let ends = [(". ", 1), (".\n", 1), ("。", "。".len())];
    let end = ends
        .iter()
        .filter_map(|(mark, size)| Some(cut.rfind(mark)? + size))
        .max();
    let whole = end.map(|end| &cut[..end]).filter(|whole| letters(whole) > most / 2 + 1);
    format!("{} …", whole.unwrap_or_else(|| cut.trim_end()))
}

/// A subsection counts only under a wanted section: "Composition" under "Cover versions" is the
/// cover's.
pub fn quoted(
    parts: &[Part],
    wanted: &Regex,
    unwanted: &Regex,
    most: usize,
    most_letters: usize,
) -> Vec<(String, String)> {
    let Some((opening, rest)) = parts.split_first() else {
        return Vec::new();
    };
    let is_wanted = |part: &&Part| {
        (wanted.is_match(&part.heading) || wanted.is_match(&part.under))
            && !unwanted.is_match(&part.heading)
            && !unwanted.is_match(&part.under)
    };
    std::iter::once(opening)
        .chain(rest.iter().filter(is_wanted))
        .take(most)
        .map(|part| (part.heading.clone(), capped(&part.text, most_letters)))
        .collect()
}
