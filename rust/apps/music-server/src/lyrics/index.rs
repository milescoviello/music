use std::io::{Read, Write};
use std::sync::Arc;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use serde::Serialize;

use super::{Line, Milliseconds, SongLyrics, normalised, without_the_page};
use crate::names::casefold;

const FEWEST_LETTERS: usize = 3;

const IN_ONE_LINE: u8 = 4;
const OVER_TWO_LINES: u8 = 3;
const EVERY_WORD_IN_A_LINE: u8 = 2;
const EVERY_WORD_IN_THE_SONG: u8 = 1;

/// The words as they are searched stay ready in memory; the ones as written, wanted only for the few
/// lines found, are kept packed, at under half the size.
struct Song {
    id: Box<str>,
    title: Box<str>,
    artist: Box<str>,
    searched: Box<str>,
    written: Box<[u8]>,
}

#[derive(Default)]
pub struct LyricIndex {
    songs: Vec<Arc<Song>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub id: String,
    title: String,
    artist: String,
    line: String,
    score: u8,
    at: Option<Milliseconds>,
}

struct Found<'a> {
    song: &'a Song,
    line: usize,
    score: u8,
}

/// One compressor for a whole library: each takes 300 KB, and a C library that does not reuse aligned
/// memory (glibc before 2.38) kept them all, 6.9 GB for 22,000 songs.
pub struct Packer(ZlibEncoder<Vec<u8>>);

impl Default for Packer {
    fn default() -> Packer {
        Packer(ZlibEncoder::new(Vec::new(), Compression::fast()))
    }
}

impl Packer {
    fn packed(&mut self, lines: &[Line]) -> std::io::Result<Box<[u8]>> {
        for line in lines {
            let start = line.start.unwrap_or(-1);
            writeln!(self.0, "{start}\t{}", line.words.replace('\n', " "))?;
        }
        Ok(self.0.reset(Vec::new())?.into_boxed_slice())
    }
}

impl Song {
    fn new(song: SongLyrics, packer: &mut Packer) -> Option<Song> {
        let lines = without_the_page(song.lines);
        if lines.is_empty() {
            return None;
        }
        let searched: Vec<String> = lines.iter().map(|line| normalised(&line.words)).collect();
        Some(Song {
            id: song.id.into(),
            title: song.title.into(),
            artist: song.artist.into(),
            searched: searched.join("\n").into(),
            written: packer.packed(&lines).ok()?,
        })
    }

    fn written(&self, line: usize) -> Option<(Option<Milliseconds>, String)> {
        let mut text = String::new();
        ZlibDecoder::new(&*self.written).read_to_string(&mut text).ok()?;
        let (start, words) = text.lines().nth(line)?.split_once('\t')?;
        Some((start.parse().ok().filter(|start| *start >= 0), words.to_string()))
    }

    fn best(&self, wanted: &str, words: &[&str]) -> Option<(usize, u8)> {
        if let Some(at) = self.searched.find(wanted) {
            return Some((self.searched[..at].matches('\n').count(), IN_ONE_LINE));
        }
        if words.len() < 2 || !words.iter().all(|word| self.searched.contains(word)) {
            return None;
        }
        let lines: Vec<&str> = self.searched.split('\n').collect();
        let over_two = lines
            .windows(2)
            .position(|pair| format!("{} {}", pair[0], pair[1]).contains(wanted));
        if let Some(line) = over_two {
            return Some((line, OVER_TWO_LINES));
        }
        let has = |line: &str, word: &str| line.split(' ').any(|other| other == word);
        if !words.iter().all(|word| lines.iter().any(|line| has(line, word))) {
            return None;
        }
        if let Some(line) = lines.iter().position(|line| words.iter().all(|word| has(line, word))) {
            return Some((line, EVERY_WORD_IN_A_LINE));
        }
        let line = lines.iter().position(|line| has(line, words[0])).unwrap_or(0);
        Some((line, EVERY_WORD_IN_THE_SONG))
    }
}

impl LyricIndex {
    pub fn add(&mut self, song: SongLyrics, packer: &mut Packer) {
        self.songs.extend(Song::new(song, packer).map(Arc::new));
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn with_song(&self, song: SongLyrics) -> LyricIndex {
        let others = self.songs.iter().filter(|other| *other.id != song.id).cloned();
        let mut index = LyricIndex {
            songs: others.collect(),
        };
        index.add(song, &mut Packer::default());
        index
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let wanted = normalised(query);
        if wanted.chars().count() < FEWEST_LETTERS {
            return Vec::new();
        }
        let words: Vec<&str> = wanted.split(' ').collect();
        let mut found: Vec<Found> = self
            .songs
            .iter()
            .filter_map(|song| {
                let (line, score) = song.best(&wanted, &words)?;
                Some(Found { song, line, score })
            })
            .collect();
        found.sort_by_cached_key(|found| {
            let title = &found.song.title;
            let order = (std::cmp::Reverse(found.score), title.chars().count(), casefold(title));
            (order, found.song.id.clone())
        });
        let mut seen = std::collections::HashSet::new();
        found
            .into_iter()
            .filter(|found| seen.insert((normalised(&found.song.title), normalised(&found.song.artist))))
            .take(limit)
            .filter_map(|found| {
                let (at, line) = found.song.written(found.line)?;
                Some(Hit {
                    id: found.song.id.to_string(),
                    title: found.song.title.to_string(),
                    artist: found.song.artist.to_string(),
                    line,
                    score: found.score,
                    at,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, title: &str, artist: &str, lines: &[&str]) -> SongLyrics {
        SongLyrics {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            lines: lines
                .iter()
                .map(|words| Line {
                    start: None,
                    words: words.to_string(),
                })
                .collect(),
        }
    }

    fn index() -> LyricIndex {
        let (mut index, mut packer) = (LyricIndex::default(), Packer::default());
        for song in [
            song(
                "a",
                "Low Tide Letters",
                "The Lanterns",
                &["Have you got salt in your hair?", "Do you ever hear the tide"],
            ),
            song(
                "b",
                "Somewhere Else",
                "Someone",
                &["the salt of the sea", "in your hair"],
            ),
            song("c", "Words Apart", "Band", &["hair wet, you got salt in it"]),
            song(
                "d",
                "Low Tide Letters (Live)",
                "The Lanterns",
                &["Have you got salt in your hair?"],
            ),
            song(
                "e",
                "Low Tide Letters",
                "The Lanterns",
                &["Have you got salt in your hair?"],
            ),
        ] {
            index.add(song, &mut packer);
        }
        index
    }

    fn found(query: &str) -> Vec<(String, u8)> {
        index()
            .search(query, 20)
            .into_iter()
            .map(|hit| (hit.id, hit.score))
            .collect()
    }

    #[test]
    fn a_phrase_is_found_best_first_with_one_row_a_song() {
        assert_eq!(found("got salt in your hair"), [("a".into(), 4), ("d".into(), 4)]);
        assert_eq!(found("salt of the sea in your"), [("b".into(), 3)]);
        assert_eq!(found("wet salt hair"), [("c".into(), 2)]);
        assert_eq!(found("tide salt"), [("a".into(), 1)]);
        assert_eq!(
            index().search("GOT salt, in your", 1)[0].line,
            "Have you got salt in your hair?"
        );
    }

    #[test]
    fn songs_packed_one_after_another_keep_their_own_lines() {
        let mut packer = Packer::default();
        let mut index = LyricIndex::default();
        for id in ["a", "b", "c"] {
            index.add(song(id, id, "Band", &[&format!("only in {id}"), "in all"]), &mut packer);
        }
        let lines: Vec<String> = index.search("only in", 5).into_iter().map(|hit| hit.line).collect();
        assert_eq!(lines, ["only in a", "only in b", "only in c"]);
    }

    #[test]
    fn part_of_a_word_counts_only_inside_a_phrase() {
        assert_eq!(found("alt of the se"), [("b".into(), 4)]);
        assert_eq!(found("sal hai"), []);
        assert_eq!((found("sa"), found("nothing like this")), (vec![], vec![]));
    }

    #[test]
    fn lyrics_just_saved_take_the_old_ones_place() {
        let before = index();
        let mut fixed = song("a", "Low Tide Letters", "The Lanterns", &["New words"]);
        fixed.lines[0].start = Some(4500);
        let after = before.with_song(fixed);
        assert_eq!(
            (before.search("ever hear", 5).len(), after.search("ever hear", 5).len()),
            (1, 0)
        );
        assert_eq!(after.search("new words", 5)[0].at, Some(4500));
        assert_eq!(after.len(), before.len());
    }
}
