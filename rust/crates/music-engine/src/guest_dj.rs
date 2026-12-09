//! Plexamp's guest DJs: songs slipped into the queue between the ones chosen. (Swift:
//! `GuestDJ`, `GuestDJRules`.)

use std::collections::HashSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::models::Song;
use crate::queue::PlaybackQueue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GuestDJ {
    Stretch,
    Gemini,
    Twofer,
    Freeze,
    Contempo,
    Groupie,
}

impl GuestDJ {
    pub const ALL: [GuestDJ; 6] = [
        GuestDJ::Stretch,
        GuestDJ::Gemini,
        GuestDJ::Twofer,
        GuestDJ::Freeze,
        GuestDJ::Contempo,
        GuestDJ::Groupie,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            GuestDJ::Stretch => "stretch",
            GuestDJ::Gemini => "gemini",
            GuestDJ::Twofer => "twofer",
            GuestDJ::Freeze => "freeze",
            GuestDJ::Contempo => "contempo",
            GuestDJ::Groupie => "groupie",
        }
    }

    pub fn from_raw(raw: &str) -> Option<GuestDJ> {
        GuestDJ::ALL.into_iter().find(|d| d.raw() == raw)
    }

    pub fn name(self) -> &'static str {
        match self {
            GuestDJ::Stretch => "DJ Stretch",
            GuestDJ::Gemini => "DJ Gemini",
            GuestDJ::Twofer => "DJ Twofer",
            GuestDJ::Freeze => "DJ Freeze",
            GuestDJ::Contempo => "DJ Contempo",
            GuestDJ::Groupie => "DJ Groupie",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            GuestDJ::Stretch => "Inserts a short bridge of related tracks between each pair of tracks.",
            GuestDJ::Gemini => "Inserts the closest related track by another artist after each track.",
            GuestDJ::Twofer => "Inserts another track by the same artist after each track.",
            GuestDJ::Freeze => "Keeps the mood going with tracks related to the current one.",
            GuestDJ::Contempo => "Keeps the mood going with tracks from the same era.",
            GuestDJ::Groupie => "Keeps queueing tracks from the same artist.",
        }
    }

    pub fn keeps_the_next_two(self) -> bool {
        matches!(self, GuestDJ::Freeze | GuestDJ::Contempo | GuestDJ::Groupie)
    }

    pub fn insert_count(self) -> usize {
        match self {
            GuestDJ::Stretch => 3,
            GuestDJ::Gemini | GuestDJ::Twofer => 1,
            GuestDJ::Freeze | GuestDJ::Contempo | GuestDJ::Groupie => 2,
        }
    }

    pub fn pool_size(self) -> usize {
        if self == GuestDJ::Freeze { 75 } else { 50 }
    }
}

/// Plexamp's title cleaning: a trailing "(Live)" or "[2011 Remaster]" goes, so a DJ does
/// not queue a second version of something already there.
pub fn clean_title(title: &str) -> String {
    static TRAILING: OnceLock<regex::Regex> = OnceLock::new();
    static SPACES: OnceLock<regex::Regex> = OnceLock::new();
    let trailing = TRAILING.get_or_init(|| regex::Regex::new(r"^(.*[a-zA-Z ]+)[(\[].+[)\]]$").unwrap());
    let spaces = SPACES.get_or_init(|| regex::Regex::new(r" +").unwrap());
    let mut text = title;
    if trailing.is_match(title) {
        if let Some(open) = title.rfind(['(', '[']) {
            text = &title[..open];
        }
    }
    spaces.replace_all(text, " ").trim().to_lowercase()
}

/// Candidates a DJ may queue: not queued already (by id or cleaned title), not made by it
/// before, not rated one or two stars, between 90 seconds and ten minutes long.
pub fn filter(candidates: &[Song], queue: &[Song], generated: &[String]) -> Vec<Song> {
    let queued_ids: HashSet<&str> = queue.iter().map(|s| s.id.as_str()).collect();
    let generated: HashSet<&str> = generated.iter().map(String::as_str).collect();
    let mut queued_titles: HashSet<String> = queue.iter().map(|s| clean_title(&s.title)).collect();
    let mut picked = Vec::new();
    for song in candidates {
        if queued_ids.contains(song.id.as_str()) || generated.contains(song.id.as_str()) {
            continue;
        }
        let title = clean_title(&song.title);
        if queued_titles.contains(&title) {
            continue;
        }
        if song.user_rating.is_some_and(|r| r > 0 && r < 3) {
            continue;
        }
        if song.duration.is_some_and(|d| d <= 90 || d >= 600) {
            continue;
        }
        picked.push(song.clone());
        // Two candidates with one title are one song, for this purpose.
        queued_titles.insert(title);
    }
    picked
}

/// Where a DJ's songs go in the queue now, or nowhere.
pub fn insertion_point(
    dj: GuestDJ,
    queue: &PlaybackQueue,
    generated: &HashSet<String>,
    processed: &HashSet<String>,
) -> Option<usize> {
    let current = queue.current()?;
    let song_at = |offset: usize| -> Option<&Song> {
        let index = queue.position + offset;
        let track = *queue.order.get(index)?;
        queue.tracks.get(track)
    };
    if dj.keeps_the_next_two() {
        let next_is_theirs = song_at(1).is_some_and(|s| generated.contains(&s.id));
        let after_next_is_theirs = song_at(2).is_some_and(|s| generated.contains(&s.id));
        if next_is_theirs && after_next_is_theirs {
            return None;
        }
        return Some(if next_is_theirs {
            queue.position + 1
        } else {
            queue.position
        });
    }
    if generated.contains(&current.id) || processed.contains(&current.id) {
        return None;
    }
    // Stretch builds a bridge *to* the next track, so it needs one.
    if dj == GuestDJ::Stretch && song_at(1).is_none() {
        return None;
    }
    Some(queue.position)
}

/// A bridge between two songs from each one's related songs: what they share first, then
/// each side in turn; ordered from the outgoing side, through the shared, to the incoming.
pub fn bridge(outgoing: &[Song], incoming: &[Song], count: usize) -> Vec<Song> {
    let incoming_ids: HashSet<&str> = incoming.iter().map(|s| s.id.as_str()).collect();
    let outgoing_ids: HashSet<&str> = outgoing.iter().map(|s| s.id.as_str()).collect();
    let mut picked: Vec<Song> = outgoing
        .iter()
        .filter(|s| incoming_ids.contains(s.id.as_str()))
        .take(count)
        .cloned()
        .collect();
    let mut seen: HashSet<String> = picked.iter().map(|s| s.id.clone()).collect();
    let mut outgoing_rest = outgoing
        .iter()
        .filter(|s| !seen.contains(&s.id))
        .cloned()
        .collect::<Vec<_>>()
        .into_iter();
    let mut incoming_rest = incoming
        .iter()
        .filter(|s| !seen.contains(&s.id))
        .cloned()
        .collect::<Vec<_>>()
        .into_iter();
    let mut take_outgoing = true;
    while picked.len() < count {
        let next = if take_outgoing {
            outgoing_rest.next().or_else(|| incoming_rest.next())
        } else {
            incoming_rest.next().or_else(|| outgoing_rest.next())
        };
        let Some(song) = next else { break };
        take_outgoing = !take_outgoing;
        if !seen.insert(song.id.clone()) {
            continue;
        }
        picked.push(song);
    }
    let side = |s: &Song| match (
        outgoing_ids.contains(s.id.as_str()),
        incoming_ids.contains(s.id.as_str()),
    ) {
        (true, false) => 0,
        (true, true) => 1,
        _ => 2,
    };
    (0..3)
        .flat_map(|group| {
            picked
                .iter()
                .filter(move |s| side(s) == group)
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_a_trailing_version() {
        assert_eq!(clean_title("Song Name (Live)"), "song name");
        assert_eq!(clean_title("Song  Name [2011 Remaster]"), "song name");
        assert_eq!(clean_title("(Intro)"), "(intro)");
    }
}
