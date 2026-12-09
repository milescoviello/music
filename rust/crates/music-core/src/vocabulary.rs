//! Every word in the library's names, for "Showing results for": a word not in the library
//! is put right by the closest one that is, or split into two that are. (Swift:
//! `SearchVocabulary`.)
//!
//! Kept as `search-vocabulary.json` in the metadata folder, as Swift's Codable wrote it:
//! `{"words":[..],"counts":[..],"spellings":[..],"builtAt":<since 2001>}`, words sorted.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::download_catalog::SwiftDate;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchVocabulary {
    pub words: Vec<String>,
    pub counts: Vec<i64>,
    pub spellings: Vec<String>,
    pub built_at: SwiftDate,
}

const WRAPPING: &[char] = &[
    '(', ')', '[', ']', '{', '}', '"', '“', '”', '‘', '’', '\'', '«', '»', ',', ';', ':', '!', '?',
];

/// Case, accents and width folded away, only letters and digits kept.
pub fn normalised(text: &str) -> String {
    text.nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .nfc()
        .collect()
}

impl SearchVocabulary {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn count(&self) -> usize {
        self.words.len()
    }

    pub fn build<'a>(names: impl IntoIterator<Item = &'a str>, at: SwiftDate) -> SearchVocabulary {
        let mut tally: HashMap<String, HashMap<String, i64>> = HashMap::new();
        for name in names {
            for token in name.split_whitespace() {
                let spelling = token.trim_matches(WRAPPING);
                let key = normalised(spelling);
                if key.is_empty() {
                    continue;
                }
                *tally.entry(key).or_default().entry(spelling.to_string()).or_insert(0) += 1;
            }
        }
        let mut keys: Vec<String> = tally.keys().cloned().collect();
        keys.sort();
        let mut v = SearchVocabulary {
            built_at: at,
            ..Default::default()
        };
        for key in keys {
            let spellings = &tally[&key];
            let Some(best) = spellings.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))) else {
                continue;
            };
            v.words.push(key.clone());
            v.counts.push(spellings.values().sum());
            v.spellings.push(best.0.clone());
        }
        v
    }

    pub fn correction(&self, query: &str) -> Option<String> {
        let tokens: Vec<&str> = query.split_whitespace().collect();
        if tokens.is_empty() || self.is_empty() {
            return None;
        }
        let mut changed = false;
        let corrected: Vec<String> = tokens
            .iter()
            .map(|t| match self.correction_for_word(t) {
                Some(better) => {
                    changed = true;
                    better
                }
                None => t.to_string(),
            })
            .collect();
        changed.then(|| corrected.join(" "))
    }

    pub fn correction_for_word(&self, token: &str) -> Option<String> {
        let key = normalised(token);
        if key.is_empty() {
            return None;
        }
        if let Some(i) = self.index_of(&key) {
            let spelling = &self.spellings[i];
            return (spelling.to_lowercase() != token.to_lowercase()).then(|| spelling.clone());
        }
        if self.is_prefix(&key) {
            return None;
        }
        let typed: Vec<char> = key.chars().collect();
        let allowed = allowed_edits(typed.len());
        if allowed > 0 {
            if let Some(i) = self.closest(&typed, 1) {
                return Some(self.spellings[i].clone());
            }
        }
        if let Some(split) = self.split(&key) {
            return Some(split);
        }
        if allowed > 1 {
            if let Some(i) = self.closest(&typed, allowed) {
                return Some(self.spellings[i].clone());
            }
        }
        None
    }

    fn closest(&self, typed: &[char], limit: usize) -> Option<usize> {
        let mut best: Option<(usize, usize, bool, bool, i64)> = None;
        for (index, word) in self.words.iter().enumerate() {
            let candidate: Vec<char> = word.chars().collect();
            if candidate.len().abs_diff(typed.len()) > limit {
                continue;
            }
            let Some(d) = distance(typed, &candidate, limit) else {
                continue;
            };
            let contains = is_subsequence(typed, &candidate);
            let same_start = candidate.first() == typed.first();
            if typed.len() <= 3 && !(contains && same_start) {
                continue;
            }
            if let Some(current) = &best {
                let mine = (d, !contains as u8, !same_start as u8, -self.counts[index]);
                let theirs = (current.1, !current.2 as u8, !current.3 as u8, -current.4);
                if mine >= theirs {
                    continue;
                }
            }
            best = Some((index, d, contains, same_start, self.counts[index]));
        }
        best.map(|b| b.0)
    }

    fn split(&self, key: &str) -> Option<String> {
        let chars: Vec<char> = key.chars().collect();
        if chars.len() < 5 {
            return None;
        }
        let mut best: Option<(String, i64)> = None;
        for cut in 2..=(chars.len() - 2) {
            let left: String = chars[..cut].iter().collect();
            let right: String = chars[cut..].iter().collect();
            let (Some(l), Some(r)) = (self.index_of(&left), self.index_of(&right)) else {
                continue;
            };
            let weight = self.counts[l].min(self.counts[r]);
            if weight > best.as_ref().map(|b| b.1).unwrap_or(0) {
                best = Some((format!("{} {}", self.spellings[l], self.spellings[r]), weight));
            }
        }
        best.map(|b| b.0)
    }

    fn lower_bound(&self, key: &str) -> usize {
        self.words.partition_point(|w| w.as_str() < key)
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        let i = self.lower_bound(key);
        (i < self.words.len() && self.words[i] == key).then_some(i)
    }

    fn is_prefix(&self, key: &str) -> bool {
        let i = self.lower_bound(key);
        i < self.words.len() && self.words[i].starts_with(key)
    }
}

pub fn allowed_edits(length: usize) -> usize {
    match length {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    }
}

fn is_subsequence(short: &[char], long: &[char]) -> bool {
    let mut rest = short.iter().peekable();
    for c in long {
        if rest.peek() == Some(&c) {
            rest.next();
            if rest.peek().is_none() {
                return true;
            }
        }
    }
    rest.peek().is_none()
}

/// Damerau-Levenshtein (optimal string alignment), given up past `limit`.
pub fn distance(a: &[char], b: &[char], limit: usize) -> Option<usize> {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > limit {
        return None;
    }
    if n == 0 {
        return (m <= limit).then_some(m);
    }
    let mut before_last = vec![0usize; m + 1];
    let mut last: Vec<usize> = (0..=m).collect();
    let mut row = vec![0usize; m + 1];
    for i in 1..=n {
        row[0] = i;
        let mut minimum = i;
        for j in 1..=m {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            let mut value = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                value = value.min(before_last[j - 2] + 1);
            }
            row[j] = value;
            minimum = minimum.min(value);
        }
        if minimum > limit {
            return None;
        }
        std::mem::swap(&mut before_last, &mut last);
        std::mem::swap(&mut last, &mut row);
    }
    (last[m] <= limit).then_some(last[m])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_right_a_typo_and_splits_a_run_on() {
        let v = SearchVocabulary::build(
            ["Cloud Nine", "Night Owl", "Owl Hollow", "Moonlight Drive"],
            SwiftDate(0.0),
        );
        assert_eq!(v.correction("clod").as_deref(), Some("Cloud"));
        assert_eq!(v.correction("nightowl").as_deref(), Some("Night Owl"));
        assert_eq!(v.correction("cloud"), None, "a word in the library stands");
        assert_eq!(v.correction("moonl"), None, "the start of a word is not a typo");
        assert_eq!(normalised("Café"), "cafe");
    }
}
