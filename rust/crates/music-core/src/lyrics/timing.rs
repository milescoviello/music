use std::collections::BTreeMap;

use crate::models::{LyricLine, StructuredLyrics};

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

    /// Each line in `starts`, by index, starts when its first word timed by hand does
    /// (`WordTimingSession::line_starts`); the lines around it stay in order.
    pub fn follow(&mut self, starts: &BTreeMap<usize, i64>) {
        let moves: Vec<(usize, i64)> = starts
            .iter()
            .map(|(index, time)| (*index, (*time).max(0)))
            .filter(|(index, time)| self.lines.get(*index).is_some_and(|l| l.start != Some(*time)))
            .collect();
        if moves.is_empty() {
            return;
        }
        self.remember();
        for (index, time) in moves {
            self.lines[index].start = Some(time);
            for (other, line) in self.lines.iter_mut().enumerate() {
                let Some(start) = line.start else { continue };
                if (other < index && start > time) || (other > index && start < time) {
                    line.start = Some(time);
                }
            }
        }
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
