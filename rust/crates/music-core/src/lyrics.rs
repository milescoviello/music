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

pub mod language;

// MARK: - Romanization

pub mod romanizer;

// MARK: - Timing by hand

mod timing;
pub use timing::{LyricsTiming, line_at};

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
    fn lines_follow_their_first_words_timed_by_hand() {
        let lyrics = StructuredLyrics {
            display_artist: None,
            display_title: None,
            lang: None,
            offset: None,
            synced: true,
            line: Some(vec![
                line(Some(1_000), "a"),
                line(Some(5_000), "b"),
                line(Some(5_200), "c"),
                line(Some(9_000), "d"),
            ]),
        };
        let mut timing = LyricsTiming::new(&lyrics);
        timing.follow(&std::collections::BTreeMap::from([(0, 1_100), (1, 5_400), (7, 1)]));
        let starts: Vec<_> = timing.lines().iter().map(|l| l.start).collect();
        assert_eq!(starts, vec![Some(1_100), Some(5_400), Some(5_400), Some(9_000)]);
        assert!(timing.can_save());
        timing.undo();
        assert!(!timing.has_changes());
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
