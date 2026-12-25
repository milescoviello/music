use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

pub fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a pattern written in the source")
}

static GUESTS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\((feat|ft|with)\.?[^)]*\)|\[[^\]]*\]"));
static BRACKETED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\([^)]*(remaster|version|edit|mix|mono|stereo|deluxe|live)[^)]*\)"));
static TAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s-\s.*(remaster|version|edit|mix).*$"));
static FEATURING: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(feat|ft)\.?\s.*$"));
static NOT_LETTERS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\p{L}\p{N}]+"));
static IN_BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\(([^)]*)\)|\[([^\]]*)\]"));
static AFTER_DASH: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s-\s(.*)$"));
static MIX: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bmix(ed)?\b"));
static OTHER_TAKES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("mix", r"\bre-?mix|\brework"),
        ("live", r"\blive\b|\bunplugged\b"),
        ("demo", r"\bdemo\b"),
        ("acoustic", r"\bacoustic\b"),
        ("instrumental", r"\binstrumental\b|\boff vocal\b"),
        ("karaoke", r"\bkaraoke\b"),
        ("snippet", r"\bsnippet\b"),
        ("a cappella", r"\ba ?cappella\b"),
        ("sped up", r"\bsped up\b|\bnightcore\b"),
        ("slowed", r"\bslowed\b"),
    ]
    .into_iter()
    .map(|(take, text)| (take, pattern(text)))
    .collect()
});

pub fn casefold(text: &str) -> String {
    caseless::default_case_fold_str(text)
}

/// Accents come off Latin letters only: a mark on another script's letter makes it another letter.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.nfkd() {
        if canonical_combining_class(letter) != 0 && out.chars().next_back().is_some_and(|last| last.is_ascii()) {
            continue;
        }
        out.push(letter);
    }
    casefold(&out.nfkc().collect::<String>())
}

/// The " - 2012 Remaster" tail goes after the brackets: first, it would take "(2012 - Remaster)" apart.
pub fn key(text: &str) -> String {
    let mut text = fold(text);
    for noise in [&GUESTS, &BRACKETED, &TAIL, &FEATURING, &NOT_LETTERS] {
        text = noise.replace_all(&text, "").into_owned();
    }
    text
}

fn is_another_mix(part: &str) -> bool {
    const SAME_TAKE: [&str; 5] = ["mono ", "stereo ", "single ", "album ", "original "];
    MIX.find_iter(part)
        .any(|found| !SAME_TAKE.iter().any(|word| part[..found.start()].ends_with(word)))
}

pub fn takes(title: &str) -> BTreeSet<&'static str> {
    let text = fold(title);
    let mut parts: Vec<&str> = IN_BRACKETS
        .captures_iter(&text)
        .filter_map(|found| found.get(1).or(found.get(2)))
        .map(|part| part.as_str())
        .collect();
    parts.extend(
        AFTER_DASH
            .captures(&text)
            .and_then(|found| found.get(1))
            .map(|part| part.as_str()),
    );
    let mut takes: BTreeSet<&str> = OTHER_TAKES
        .iter()
        .filter(|(_, pattern)| parts.iter().any(|part| pattern.is_match(part)))
        .map(|(take, _)| *take)
        .collect();
    if parts.iter().any(|part| is_another_mix(part)) {
        takes.insert("mix");
    }
    takes
}

#[derive(Debug, Default)]
pub struct Aliases(HashMap<String, String>);

impl Aliases {
    pub fn read(path: &Path) -> Result<Aliases, String> {
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Aliases::default()),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let names: HashMap<String, String> =
            serde_json::from_slice(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Aliases(
            names.iter().map(|(name, other)| (key(name), key(other))).collect(),
        ))
    }

    pub fn who(&self, artist: &str) -> String {
        self.other_name(key(artist))
    }

    pub fn other_name(&self, key: String) -> String {
        self.0.get(&key).cloned().unwrap_or(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_no_latin_letters_is_not_every_such_name() {
        assert_eq!(key("Ωμέγα"), "ωμέγα");
        assert_ne!(key("Ωμέγα"), key("Δέλτα"));
        assert_eq!(key("Beyoncé Café"), key("beyonce cafe"));
        assert_eq!(key("Straße"), key("STRASSE"));
        assert_eq!(key("ＡＢＣ がらす"), "abcがらす");
    }

    #[test]
    fn a_remaster_is_the_same_song() {
        for name in [
            "Paper Moons (2012 - Remaster)",
            "Paper Moons - 2012 Remaster",
            "Paper Moons feat. Guest",
            "Paper Moons [Bonus]",
            "PAPER_MOONS (ft. Guest)",
        ] {
            assert_eq!(key(name), "papermoons", "{name}");
        }
    }

    #[test]
    fn brackets_and_tails_name_another_recording() {
        assert!(takes("Live Wires").is_empty());
        assert!(takes("Forever (Mono Mix)").is_empty());
        assert_eq!(takes("Forever - Live at the Hall"), ["live"].into());
        assert_eq!(takes("F-L-Y (1991 Mix)"), ["mix"].into());
        assert_eq!(takes("Low Light [Club Remix] (Acoustic)"), ["acoustic", "mix"].into());
    }

    #[test]
    fn a_broken_alias_file_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("artist-aliases.json");
        assert_eq!(Aliases::read(&path).unwrap().who("Other Name"), "othername");
        std::fs::write(&path, r#"{"Other Name": "Test Artist"}"#).unwrap();
        assert_eq!(Aliases::read(&path).unwrap().who("other name"), "testartist");
        std::fs::write(&path, "{not json").unwrap();
        assert!(Aliases::read(&path).is_err());
    }
}
