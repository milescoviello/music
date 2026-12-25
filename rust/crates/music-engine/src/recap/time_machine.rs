use std::collections::HashMap;

use chrono::Datelike;

use super::names::{artist_key, song_key};
use crate::history::Play;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub year: i32,
    pub minutes: usize,
    pub top_artist: Option<String>,
    pub top_artist_cover: Option<String>,
    pub top_song: Option<String>,
    pub top_song_artist: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeMachine {
    pub years: Vec<Look>,
    pub constant: Option<(String, usize)>,
    pub biggest: Option<Look>,
}

impl PartialEq for TimeMachine {
    fn eq(&self, other: &Self) -> bool {
        self.years == other.years && self.constant == other.constant
    }
}

pub fn time_machine(earlier: &[&Play]) -> Option<TimeMachine> {
    if earlier.is_empty() {
        return None;
    }
    let mut fives: HashMap<String, (String, usize)> = HashMap::new();
    let mut by_year: HashMap<i32, Vec<&Play>> = HashMap::new();
    for play in earlier {
        by_year.entry(play.local().year()).or_default().push(play);
    }
    let mut looks: Vec<Look> = Vec::new();
    for (year, plays) in by_year {
        let mut by_artist: HashMap<String, Vec<&Play>> = HashMap::new();
        for play in &plays {
            if let Some(key) = artist_key(play) {
                by_artist.entry(key).or_default().push(play);
            }
        }
        let mut ranked: Vec<(String, Vec<&Play>, i64)> = by_artist
            .into_iter()
            .map(|(key, group)| {
                let seconds = group.iter().map(|p| p.duration).sum();
                (key, group, seconds)
            })
            .collect();
        ranked.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        for (key, group, _) in ranked.iter().take(5) {
            let display = group[0].artist.clone();
            let e = fives.entry(key.clone()).or_insert((display, 0));
            e.1 += 1;
        }
        let mut by_song: HashMap<String, Vec<&Play>> = HashMap::new();
        for play in &plays {
            by_song
                .entry(song_key(play).unwrap_or_default())
                .or_default()
                .push(play);
        }
        let best = by_song
            .iter()
            .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(a.0)))
            .map(|(_, group)| group.clone());
        let top_artist = ranked.first().map(|(_, group, _)| group[0].artist.clone());
        let top_artist_cover = ranked
            .first()
            .and_then(|(_, group, _)| group.last())
            .and_then(|p| p.cover_art.clone());
        looks.push(Look {
            year,
            minutes: plays.iter().map(|p| p.duration).sum::<i64>() as usize / 60,
            top_artist,
            top_artist_cover,
            top_song: best.as_ref().and_then(|group| group.first()).map(|p| p.title.clone()),
            top_song_artist: best.as_ref().and_then(|group| group.first()).map(|p| p.artist.clone()),
        });
    }
    looks.sort_by_key(|item| std::cmp::Reverse(item.year));
    let constant = fives
        .values()
        .filter(|(_, years)| *years >= 2)
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(name, years)| (name.clone(), *years));
    let biggest = looks
        .iter()
        .max_by(|a, b| a.minutes.cmp(&b.minutes).then(b.year.cmp(&a.year)))
        .cloned();
    Some(TimeMachine {
        years: looks,
        constant,
        biggest,
    })
}
