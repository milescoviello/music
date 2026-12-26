use std::collections::{HashMap, HashSet, VecDeque};

use music_core::models::Song;

use super::missing;
use crate::app::App;
use crate::station_service::keeping;

pub const SHOWN: usize = 6;
const SEEDS: usize = 6;
const ASKED_OF_EACH: i64 = 30;
const PER_ARTIST: usize = 2;

#[derive(Debug, Clone, Default)]
pub struct Suggestions {
    shown: Vec<Song>,
    waiting: VecDeque<Song>,
}

impl Suggestions {
    pub async fn sounding_like_the_end_of(app: &App, playlist: &[Song]) -> Suggestions {
        let near = app
            .sonic
            .similar_in_turn(app, &added_last(playlist), ASKED_OF_EACH)
            .await;
        Suggestions::of(
            &keeping(app, near.unwrap_or_default(), &app.library_scope()).await,
            playlist,
        )
    }

    fn of(near: &[Song], playlist: &[Song]) -> Suggestions {
        let mut by_artist: HashMap<Option<String>, usize> = HashMap::new();
        let mut waiting: VecDeque<Song> = missing(near, playlist)
            .into_iter()
            .filter(|s| !s.user_rating.is_some_and(|stars| (1..3).contains(&stars)))
            .filter(|s| {
                let count = by_artist.entry(s.artist.clone()).or_default();
                *count += 1;
                s.artist.is_none() || *count <= PER_ARTIST
            })
            .collect();
        let shown = waiting.drain(..waiting.len().min(SHOWN)).collect();
        Suggestions { shown, waiting }
    }

    pub fn shown(&self) -> &[Song] {
        &self.shown
    }

    pub fn has_run_short(&self) -> bool {
        self.shown.len() < SHOWN
    }

    pub fn leave_out(&mut self, present: &[Song]) {
        let waiting: Vec<Song> = self.waiting.drain(..).collect();
        self.waiting = missing(&waiting, present).into();
        self.shown = std::mem::take(&mut self.shown)
            .into_iter()
            .filter_map(|song| {
                if missing(std::slice::from_ref(&song), present).is_empty() {
                    self.waiting.pop_front()
                } else {
                    Some(song)
                }
            })
            .collect();
    }
}

fn added_last(playlist: &[Song]) -> Vec<String> {
    playlist.iter().rev().take(SEEDS).map(|s| s.id.clone()).collect()
}

pub fn taking_turns(lists: &[Vec<String>]) -> Vec<String> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = HashSet::new();
    (0..longest)
        .flat_map(|rank| lists.iter().filter_map(move |list| list.get(rank)))
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Song {
        serde_json::from_value(serde_json::json!({"id": id, "title": format!("Song {id}")})).unwrap()
    }

    fn songs(ids: &str) -> Vec<Song> {
        ids.split(' ').map(song).collect()
    }

    fn shown(suggestions: &Suggestions) -> String {
        let ids: Vec<&str> = suggestions.shown().iter().map(|s| s.id.as_str()).collect();
        ids.join(" ")
    }

    #[test]
    fn six_are_shown_without_the_playlists_own_or_the_disliked() {
        let mut near = songs("a b c d e f g h");
        near[2].user_rating = Some(2);
        near[3].user_rating = Some(4);
        let suggestions = Suggestions::of(&near, &songs("b x"));
        assert_eq!(shown(&suggestions), "a d e f g h");
        assert!(!suggestions.has_run_short());
    }

    #[test]
    fn an_added_song_makes_way_for_the_next_in_its_place() {
        let mut suggestions = Suggestions::of(&songs("a b c d e f g h"), &songs("x"));
        suggestions.leave_out(&songs("x c"));
        assert_eq!(shown(&suggestions), "a b g d e f");
        suggestions.leave_out(&songs("x c h a"));
        assert_eq!(shown(&suggestions), "b g d e f");
        assert!(suggestions.has_run_short());
    }

    #[test]
    fn the_songs_added_last_are_asked_about_newest_first() {
        assert_eq!(added_last(&songs("a b c d e f g h")), ["h", "g", "f", "e", "d", "c"]);
        assert_eq!(added_last(&songs("a b")), ["b", "a"]);
        assert!(added_last(&[]).is_empty());
    }

    #[test]
    fn each_recent_songs_nearest_come_in_turn() {
        let list = |ids: &str| ids.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(
            taking_turns(&[list("a b c"), list("d a"), list("e f g h")]),
            list("a d e b f c g h")
        );
        assert!(taking_turns(&[]).is_empty());
    }

    #[test]
    fn an_artist_is_suggested_at_most_twice() {
        let mut near = songs("a b c d");
        for song in &mut near[..3] {
            song.artist = Some("Test Artist".into());
        }
        assert_eq!(shown(&Suggestions::of(&near, &[])), "a b d");
    }
}
