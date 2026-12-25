use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};

use super::names::{artist_key, grouped, list, local, local_day, month_name, song_key};
use super::{Entry, Recap, longest_run};
use crate::history::Play;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistCard {
    pub id: String,
    pub rank: usize,
    pub name: String,
    pub cover_art: Option<String>,
    pub minutes: usize,
    pub plays: usize,
    pub songs: usize,
    pub share: f64,
    pub top_song: Option<String>,
    pub top_song_plays: usize,
    pub first_played: Option<f64>,
    pub is_new: bool,
    pub peak_month: Option<u32>,
    pub longest_run: usize,
    pub standout: String,
}

/// In a log that starts in the year, every artist would be "new this year".
pub fn artist_cards(top: &[Entry], plays: &[&Play], recap: &Recap, has_earlier_years: bool) -> Vec<ArtistCard> {
    top.iter()
        .enumerate()
        .map(|(place, entry)| {
            let theirs: Vec<&Play> = plays
                .iter()
                .copied()
                .filter(|p| artist_key(p).as_deref() == Some(entry.id.as_str()))
                .collect();
            let mut by_song: HashMap<String, Vec<&Play>> = HashMap::new();
            for play in &theirs {
                by_song
                    .entry(song_key(play).unwrap_or_default())
                    .or_default()
                    .push(play);
            }
            let best = by_song
                .iter()
                .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(a.0)))
                .map(|(k, g)| (k.clone(), g.clone()));
            let share = entry.minutes as f64 / recap.minutes.max(1) as f64;
            let is_new = has_earlier_years && entry.first_played.is_some_and(|at| local(at).year() == recap.year);
            let days: std::collections::HashSet<NaiveDate> = theirs.iter().map(|p| local_day(p.unix())).collect();
            let run = longest_run(&days);
            let topped: Vec<u32> = recap
                .months
                .iter()
                .filter(|m| m.artist.to_lowercase() == entry.id)
                .map(|m| m.month)
                .collect();

            let mut card = ArtistCard {
                id: entry.id.clone(),
                rank: place + 1,
                name: entry.name.clone(),
                cover_art: entry.cover_art.clone(),
                minutes: entry.minutes,
                plays: entry.plays,
                songs: by_song.len(),
                share,
                top_song: best
                    .as_ref()
                    .and_then(|(_, group)| group.first())
                    .map(|p| p.title.clone()),
                top_song_plays: best.as_ref().map(|(_, group)| group.len()).unwrap_or(0),
                first_played: entry.first_played,
                is_new,
                peak_month: entry.peak_month(),
                longest_run: run,
                standout: String::new(),
            };
            card.standout = standout(&card, &topped);
            card
        })
        .collect()
}

fn standout(card: &ArtistCard, topped: &[u32]) -> String {
    let percent = (card.share * 100.0).round() as i64;
    if card.rank == 1 && percent >= 15 {
        return format!("{percent}% of everything you played");
    }
    if card.is_new
        && let Some(first) = card.first_played
    {
        return format!("New to you this year, since {}", local(first).format("%B %-e"));
    }
    if topped.len() >= 2 {
        let names: Vec<String> = topped.iter().map(|m| month_name(*m).to_string()).collect();
        return format!("Your top artist in {}", list(&names));
    }
    if card.longest_run >= 5 {
        return format!("Played {} days in a row", card.longest_run);
    }
    if let Some(month) = topped.first() {
        return format!("Your top artist in {}", month_name(*month));
    }
    if let Some(month) = card.peak_month {
        return format!("Played most in {}", month_name(month));
    }
    format!("{} different songs", grouped(card.songs))
}
