//! The words of a song's timed lines being timed by hand: each word held while it is sung,
//! pressed as it starts and let go as it ends, then the next. Going back a word or a line
//! clears what was timed from there, to time it again; the screen plays from a little
//! before it. Undo takes back the last press or going back. (Swift: `WordTimingSession`.)

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::lyrics::{Word as ShownWord, WordLine};
use crate::models::LyricLine;

/// How long before a place the song plays from when going back, in milliseconds.
pub const RUN_UP: i64 = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Where the line is in the lyrics the session was made from.
    pub index: usize,
    /// When the line starts, as its lyrics are timed.
    pub start: i64,
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub line: usize,
    pub word: usize,
}

/// A line as it is saved: times in milliseconds from the song's start.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SavedLine {
    pub start: i64,
    pub end: i64,
    pub text: String,
    pub words: Vec<SavedWord>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SavedWord {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

impl SavedLine {
    /// As the read-along takes word timing.
    pub fn word_line(&self) -> WordLine {
        WordLine {
            start: self.start,
            end: self.end,
            text: self.text.clone(),
            words: self
                .words
                .iter()
                .map(|w| ShownWord {
                    start: w.start,
                    text: w.text.clone(),
                })
                .collect(),
        }
    }
}

/// Where a song's line and word timing came from, as the sonic service keeps it
/// (`wordsync.py`): "manual" (timed by hand), "lrclib", "aligner"; `None` when it doesn't know
/// (lines: the file's own). (Swift: `SonicClient.TimingSources`.)
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TimingSources {
    pub lines: Option<String>,
    pub words: Option<String>,
}

impl TimingSources {
    /// What the lyrics menu says of it: `None` when neither was timed by hand.
    pub fn by_hand(&self) -> Option<&'static str> {
        let manual = |source: &Option<String>| source.as_deref() == Some("manual");
        match (manual(&self.lines), manual(&self.words)) {
            (true, true) => Some("Lines and Words Timed by Hand"),
            (true, false) => Some("Lines Timed by Hand"),
            (false, true) => Some("Words Timed by Hand"),
            (false, false) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WordTimingSession {
    lines: Vec<Line>,
    place: Option<Place>,
    pressed_at: Option<i64>,
    history: Vec<(Vec<Line>, Option<Place>)>,
}

impl WordTimingSession {
    /// The timed lines' words, split at spaces; lines without a time, or words, are left out.
    pub fn new(lines: &[LyricLine]) -> Self {
        let lines: Vec<Line> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| {
                let start = line.start?;
                let words: Vec<Word> = line
                    .value
                    .split_whitespace()
                    .map(|text| Word {
                        text: text.to_string(),
                        start: None,
                        end: None,
                    })
                    .collect();
                (!words.is_empty()).then(|| Line {
                    index,
                    start,
                    text: line.value.clone(),
                    words,
                })
            })
            .collect();
        let place = (!lines.is_empty()).then_some(Place { line: 0, word: 0 });
        WordTimingSession {
            lines,
            place,
            pressed_at: None,
            history: Vec::new(),
        }
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }
    /// The word the next press times; `None` once every word is timed.
    pub fn place(&self) -> Option<Place> {
        self.place
    }
    pub fn total(&self) -> usize {
        self.lines.iter().map(|l| l.words.len()).sum()
    }
    pub fn timed_count(&self) -> usize {
        self.lines
            .iter()
            .map(|l| l.words.iter().filter(|w| w.end.is_some()).count())
            .sum()
    }
    pub fn is_holding(&self) -> bool {
        self.pressed_at.is_some()
    }
    pub fn is_complete(&self) -> bool {
        self.place.is_none() && self.total() > 0
    }
    pub fn can_save(&self) -> bool {
        self.timed_count() > 0 && !self.is_holding()
    }
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty() && !self.is_holding()
    }

    pub fn press(&mut self, milliseconds: i64) {
        let (Some(place), None) = (self.place, self.pressed_at) else {
            return;
        };
        self.pressed_at = Some(milliseconds.max(0));
        self.lines[place.line].words[place.word].start = Some(milliseconds.max(0));
    }

    pub fn release(&mut self, milliseconds: i64) {
        let (Some(place), Some(pressed)) = (self.place, self.pressed_at) else {
            return;
        };
        self.pressed_at = None;
        self.lines[place.line].words[place.word].start = None;
        self.remember();
        let word = &mut self.lines[place.line].words[place.word];
        word.start = Some(pressed);
        word.end = Some(milliseconds.max(pressed + 1));
        self.place = self.after(place);
    }

    /// Back to the word before the one to time next (or the last, once all are timed), it
    /// and every later word cleared. Returns when to play from.
    pub fn back_word(&mut self) -> Option<i64> {
        let target = match self.place {
            Some(place) => self.before(place).or(Some(place)),
            None => self.last(),
        }?;
        let word = &self.lines[target.line].words[target.word];
        let from = word.start.unwrap_or(self.lines[target.line].start);
        self.remember();
        self.clear(target);
        Some((from - RUN_UP).max(0))
    }

    /// Back to the start of the line being timed, or of the line before when at a line's
    /// first word, its words and every later one cleared. Returns when to play from.
    pub fn back_line(&mut self) -> Option<i64> {
        let line = match self.place {
            Some(place) if place.word > 0 => place.line,
            Some(place) => place.line.saturating_sub(1),
            None => self.last()?.line,
        };
        self.remember();
        self.clear(Place { line, word: 0 });
        Some((self.lines[line].start - RUN_UP).max(0))
    }

    /// Back to before the last press or going back.
    pub fn undo(&mut self) {
        if self.is_holding() {
            return;
        }
        if let Some((lines, place)) = self.history.pop() {
            self.lines = lines;
            self.place = place;
        }
    }

    /// Each lyric line with a word timed, by its index in the lyrics the session was made
    /// from, and when its first timed word starts: where the line's own start moves to.
    pub fn line_starts(&self) -> BTreeMap<usize, i64> {
        self.lines
            .iter()
            .filter_map(|line| {
                let first = line.words.iter().find(|w| w.end.is_some())?;
                Some((line.index, first.start?))
            })
            .collect()
    }

    fn remember(&mut self) {
        self.history.push((self.lines.clone(), self.place));
    }

    /// The timed words, line by line: a line from its first timed word's start to its last's
    /// end. Lines with no word timed are left out.
    pub fn saved(&self) -> Vec<SavedLine> {
        self.lines
            .iter()
            .filter_map(|line| {
                let words: Vec<SavedWord> = line
                    .words
                    .iter()
                    .filter_map(|w| {
                        Some(SavedWord {
                            start: w.start?,
                            end: w.end?,
                            text: w.text.clone(),
                        })
                    })
                    .collect();
                let (first, last) = (words.first()?.start, words.last()?.end);
                Some(SavedLine {
                    start: first,
                    end: last,
                    text: line.text.clone(),
                    words,
                })
            })
            .collect()
    }

    fn last(&self) -> Option<Place> {
        let line = self.lines.len().checked_sub(1)?;
        Some(Place {
            line,
            word: self.lines[line].words.len() - 1,
        })
    }

    fn after(&self, place: Place) -> Option<Place> {
        if place.word + 1 < self.lines[place.line].words.len() {
            return Some(Place {
                line: place.line,
                word: place.word + 1,
            });
        }
        (place.line + 1 < self.lines.len()).then_some(Place {
            line: place.line + 1,
            word: 0,
        })
    }

    fn before(&self, place: Place) -> Option<Place> {
        if place.word > 0 {
            return Some(Place {
                line: place.line,
                word: place.word - 1,
            });
        }
        let line = place.line.checked_sub(1)?;
        Some(Place {
            line,
            word: self.lines[line].words.len() - 1,
        })
    }

    fn clear(&mut self, target: Place) {
        self.pressed_at = None;
        for (index, line) in self.lines.iter_mut().enumerate().skip(target.line) {
            let from = if index == target.line { target.word } else { 0 };
            for word in &mut line.words[from..] {
                word.start = None;
                word.end = None;
            }
        }
        self.place = Some(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<LyricLine> {
        vec![
            LyricLine {
                start: Some(10_000),
                value: "First light".into(),
            },
            LyricLine {
                start: None,
                value: "untimed line".into(),
            },
            LyricLine {
                start: Some(14_000),
                value: "over the water".into(),
            },
        ]
    }

    fn timed(session: &mut WordTimingSession, holds: &[(i64, i64)]) {
        for (start, end) in holds {
            session.press(*start);
            session.release(*end);
        }
    }

    #[test]
    fn each_hold_times_a_word_and_moves_on() {
        let mut session = WordTimingSession::new(&lines());
        assert_eq!(session.total(), 5);
        timed(&mut session, &[(10_100, 10_600), (10_700, 11_400)]);
        assert_eq!(session.place(), Some(Place { line: 1, word: 0 }));
        let saved = session.saved();
        assert_eq!(saved.len(), 1);
        assert_eq!((saved[0].start, saved[0].end), (10_100, 11_400));
        assert_eq!(saved[0].word_line().words[1].start, 10_700);
    }

    #[test]
    fn a_word_held_for_no_time_still_ends_after_it_starts() {
        let mut session = WordTimingSession::new(&lines());
        timed(&mut session, &[(5000, 4000)]);
        assert_eq!(session.lines()[0].words[0].end, Some(5001));
    }

    #[test]
    fn back_a_word_clears_it_and_plays_from_before_it() {
        let mut session = WordTimingSession::new(&lines());
        timed(&mut session, &[(10_100, 10_600), (10_700, 11_400)]);
        assert_eq!(session.back_word(), Some(8700));
        assert_eq!(session.place(), Some(Place { line: 0, word: 1 }));
        assert_eq!(session.lines()[0].words[1].start, None);
        assert_eq!(session.lines()[0].words[0].end, Some(10_600));
    }

    #[test]
    fn back_a_line_goes_to_the_line_start_or_the_line_before() {
        let mut session = WordTimingSession::new(&lines());
        timed(&mut session, &[(10_100, 10_600), (10_700, 11_400), (14_100, 14_500)]);
        assert_eq!(session.back_line(), Some(12_000));
        assert_eq!(session.place(), Some(Place { line: 1, word: 0 }));
        assert_eq!(session.back_line(), Some(8000));
        assert_eq!(session.timed_count(), 0);
    }

    #[test]
    fn once_every_word_is_timed_back_a_word_reopens_the_last() {
        let mut session = WordTimingSession::new(&[LyricLine {
            start: Some(0),
            value: "One".into(),
        }]);
        timed(&mut session, &[(100, 300)]);
        assert!(session.is_complete());
        assert_eq!(session.back_word(), Some(0));
        assert!(!session.is_complete());
    }

    #[test]
    fn undo_takes_back_the_last_press_then_the_going_back() {
        let mut session = WordTimingSession::new(&lines());
        assert!(!session.can_undo());
        timed(&mut session, &[(10_100, 10_600), (10_700, 11_400)]);
        session.back_line();
        assert_eq!(session.timed_count(), 0);
        session.undo();
        assert_eq!(session.timed_count(), 2);
        assert_eq!(session.place(), Some(Place { line: 1, word: 0 }));
        session.undo();
        assert_eq!(session.timed_count(), 1);
        assert_eq!(session.place(), Some(Place { line: 0, word: 1 }));
        assert_eq!(session.lines()[0].words[1].start, None);
        session.undo();
        assert_eq!(session.timed_count(), 0);
        assert!(!session.can_undo());
    }

    #[test]
    fn no_undo_while_a_word_is_held() {
        let mut session = WordTimingSession::new(&lines());
        timed(&mut session, &[(10_100, 10_600)]);
        session.press(10_700);
        assert!(!session.can_undo());
        session.undo();
        assert!(session.is_holding());
        assert_eq!(session.timed_count(), 1);
    }

    #[test]
    fn the_lyrics_menu_says_what_was_timed_by_hand() {
        let sources = |lines: Option<&str>, words: Option<&str>| TimingSources {
            lines: lines.map(str::to_string),
            words: words.map(str::to_string),
        };
        assert_eq!(sources(Some("lrclib"), None).by_hand(), None);
        assert_eq!(
            sources(Some("manual"), Some("lrclib")).by_hand(),
            Some("Lines Timed by Hand")
        );
        assert_eq!(sources(None, Some("manual")).by_hand(), Some("Words Timed by Hand"));
        assert_eq!(
            sources(Some("manual"), Some("manual")).by_hand(),
            Some("Lines and Words Timed by Hand")
        );
    }

    #[test]
    fn each_line_starts_at_its_first_timed_word() {
        let mut session = WordTimingSession::new(&lines());
        timed(&mut session, &[(10_100, 10_600), (10_700, 11_400), (13_900, 14_500)]);
        assert_eq!(session.line_starts(), BTreeMap::from([(0, 10_100), (2, 13_900)]));
    }
}
