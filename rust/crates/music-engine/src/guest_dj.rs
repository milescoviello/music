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
    Flow,
}

impl GuestDJ {
    pub const ALL: [GuestDJ; 7] = [
        GuestDJ::Stretch,
        GuestDJ::Gemini,
        GuestDJ::Twofer,
        GuestDJ::Freeze,
        GuestDJ::Contempo,
        GuestDJ::Groupie,
        GuestDJ::Flow,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            GuestDJ::Stretch => "stretch",
            GuestDJ::Gemini => "gemini",
            GuestDJ::Twofer => "twofer",
            GuestDJ::Freeze => "freeze",
            GuestDJ::Contempo => "contempo",
            GuestDJ::Groupie => "groupie",
            GuestDJ::Flow => "flow",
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
            GuestDJ::Flow => "DJ Flow",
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
            GuestDJ::Flow => "Puts what is coming up in the order that flows best, and adds nothing.",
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
            GuestDJ::Flow => 0,
        }
    }

    pub fn pool_size(self) -> usize {
        if self == GuestDJ::Freeze { 75 } else { 50 }
    }
}

pub fn clean_title(title: &str) -> String {
    static TRAILING: OnceLock<regex::Regex> = OnceLock::new();
    static SPACES: OnceLock<regex::Regex> = OnceLock::new();
    let trailing = TRAILING.get_or_init(|| regex::Regex::new(r"^(.*[a-zA-Z ]+)[(\[].+[)\]]$").unwrap());
    let spaces = SPACES.get_or_init(|| regex::Regex::new(r" +").unwrap());
    let mut text = title;
    if trailing.is_match(title)
        && let Some(open) = title.rfind(['(', '['])
    {
        text = &title[..open];
    }
    spaces.replace_all(text, " ").trim().to_lowercase()
}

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
        queued_titles.insert(title);
    }
    picked
}

pub fn insertion_point(
    dj: GuestDJ,
    queue: &PlaybackQueue,
    generated: &HashSet<String>,
    processed: &HashSet<String>,
) -> Option<usize> {
    if dj.insert_count() == 0 {
        return None;
    }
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
    if dj == GuestDJ::Stretch && song_at(1).is_none() {
        return None;
    }
    Some(queue.position)
}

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
    fn dj_flow_adds_nothing() {
        let queue = crate::queue::PlaybackQueue::make(
            vec![crate::models::song("a", "A"), crate::models::song("b", "B")],
            0,
            false,
            "Album",
            crate::models::RepeatMode::Off,
            None,
            None,
        );
        let none = HashSet::new();
        assert_eq!(insertion_point(GuestDJ::Flow, &queue, &none, &none), None);
        assert_eq!(insertion_point(GuestDJ::Gemini, &queue, &none, &none), Some(0));
    }

    #[test]
    fn titles_lose_a_trailing_version() {
        assert_eq!(clean_title("Song Name (Live)"), "song name");
        assert_eq!(clean_title("Song  Name [2011 Remaster]"), "song name");
        assert_eq!(clean_title("(Intro)"), "(intro)");
    }
}
