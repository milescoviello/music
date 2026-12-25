use std::collections::HashMap;

use chrono::{Datelike, NaiveDate, Timelike};

use crate::dates::Date;
use crate::history::Play;

mod age;
mod artists;
mod book;
mod company;
mod names;
mod place;
mod status;
#[cfg(test)]
mod tests;
mod time_machine;

pub use age::*;
pub use artists::*;
pub use book::*;
pub use company::*;
pub use names::*;
pub use place::*;
pub use status::*;
pub use time_machine::*;

use names::{local, local_day};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    #[serde(rename = "songID", default)]
    pub song_id: Option<String>,
    pub name: String,
    pub detail: Option<String>,
    pub cover_art: Option<String>,
    #[serde(rename = "albumID", default)]
    pub album_id: Option<String>,
    pub plays: usize,
    pub minutes: usize,
    pub monthly_plays: Vec<usize>,
    pub monthly_minutes: Vec<usize>,
    pub first_played: Option<f64>,
}

impl Entry {
    pub fn peak_month(&self) -> Option<u32> {
        let by = if self.monthly_minutes.iter().sum::<usize>() > 0 {
            &self.monthly_minutes[..]
        } else {
            &self.monthly_plays[..]
        };
        let best = *by.iter().max()?;
        if best == 0 {
            return None;
        }
        Some(by.iter().position(|v| *v == best)? as u32 + 1)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Month {
    pub month: u32,
    pub artist: String,
    pub minutes: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recap {
    pub year: i32,
    pub since: Option<f64>,
    pub plays: usize,
    pub minutes: usize,
    pub song_count: usize,
    pub artist_count: usize,
    pub album_count: usize,
    pub top_songs: Vec<Entry>,
    pub top_artists: Vec<Entry>,
    pub top_albums: Vec<Entry>,
    pub top_genres: Vec<Entry>,
    pub biggest_day: Option<(NaiveDate, usize)>,
    pub longest_streak: usize,
    pub favourite_hour: Option<u32>,
    pub months: Vec<Month>,
    pub intro_track: Option<Entry>,
    pub genre_songs: HashMap<String, Entry>,
    pub skips: usize,
    pub artist_cards: Vec<ArtistCard>,
    pub sound_status: Option<SoundStatus>,
    pub listening_age: Option<ListeningAge>,
    pub place: Option<ListeningPlace>,
    pub book: Option<YearBook>,
    pub time_machine: Option<TimeMachine>,
    pub artist_plays: Vec<(String, usize)>,
}

impl Recap {
    pub fn is_empty(&self) -> bool {
        self.plays == 0
    }
}

pub fn make_quick(all: &[Play], year: i32) -> Recap {
    make(all, year, 20, &[], None)
}

pub fn make(all: &[Play], year: i32, limit: usize, skips: &[Date], release_year: Option<&ReleaseYear>) -> Recap {
    let mut plays: Vec<&Play> = all.iter().filter(|p| p.local().year() == year).collect();
    plays.sort_by(|a, b| a.unix().partial_cmp(&b.unix()).unwrap_or(std::cmp::Ordering::Equal));
    let minutes = |group: &[&Play]| group.iter().map(|p| p.duration).sum::<i64>() as usize / 60;

    let mut first_song: HashMap<String, f64> = HashMap::new();
    let mut first_artist: HashMap<String, f64> = HashMap::new();
    let mut first_album: HashMap<String, f64> = HashMap::new();
    for play in all {
        if let Some(key) = song_key(play) {
            earliest(&mut first_song, &key, play.unix());
        }
        if let Some(key) = artist_key(play) {
            earliest(&mut first_artist, &key, play.unix());
        }
        if let Some(key) = album_key(play) {
            earliest(&mut first_album, &key, play.unix());
        }
    }
    let monthly = |group: &[&Play]| -> (Vec<usize>, Vec<usize>) {
        let mut counts = vec![0usize; 12];
        let mut seconds = [0i64; 12];
        for play in group {
            let month = (play.local().month() - 1) as usize;
            counts[month] += 1;
            seconds[month] += play.duration;
        }
        (counts, seconds.iter().map(|s| (*s / 60) as usize).collect())
    };

    // Copies of a song or an album in the two libraries count as one.
    let songs = rank(&plays, song_key, false, |key, group| {
        let months = monthly(&group);
        let first = first_song.get(&key).copied();
        Entry {
            id: key,
            song_id: group.last().map(|p| p.song_id.clone()).filter(|s| !s.is_empty()),
            name: group[0].title.clone(),
            detail: Some(group[0].artist.clone()),
            cover_art: group.last().and_then(|p| p.cover_art.clone()),
            album_id: group.last().and_then(|p| p.album_id.clone()),
            plays: group.len(),
            minutes: minutes(&group),
            monthly_plays: months.0,
            monthly_minutes: months.1,
            first_played: first,
        }
    });
    // Artists by time listened, as they are shown: by plays, a band of short songs
    // outranked one with fewer, longer ones while showing fewer minutes.
    let artists = rank(&plays, artist_key, true, |key, group| {
        let months = monthly(&group);
        let first = first_artist.get(&key).copied();
        Entry {
            id: key,
            song_id: None,
            name: group[0].artist.clone(),
            detail: None,
            cover_art: group.last().and_then(|p| p.cover_art.clone()),
            album_id: None,
            plays: group.len(),
            minutes: minutes(&group),
            monthly_plays: months.0,
            monthly_minutes: months.1,
            first_played: first,
        }
    });
    // A play with no known album names none, so it is no album here either.
    let albums = rank(&plays, album_key, false, |key, group| {
        let months = monthly(&group);
        let first = first_album.get(&key).copied();
        Entry {
            id: key,
            song_id: None,
            name: group[0].album.clone(),
            detail: Some(group[0].artist.clone()),
            cover_art: group.last().and_then(|p| p.cover_art.clone()),
            album_id: group.last().and_then(|p| p.album_id.clone()),
            plays: group.len(),
            minutes: minutes(&group),
            monthly_plays: months.0,
            monthly_minutes: months.1,
            first_played: first,
        }
    });
    let genres = rank(
        &plays,
        |p: &Play| p.genre.as_ref().filter(|g| !g.is_empty()).cloned(),
        true,
        |key, group| Entry {
            name: key.clone(),
            id: key,
            song_id: None,
            detail: None,
            cover_art: None,
            album_id: None,
            plays: group.len(),
            minutes: minutes(&group),
            monthly_plays: Vec::new(),
            monthly_minutes: Vec::new(),
            first_played: None,
        },
    );

    let mut by_day: HashMap<NaiveDate, i64> = HashMap::new();
    for play in &plays {
        *by_day.entry(local_day(play.unix())).or_insert(0) += play.duration;
    }
    let biggest = by_day
        .iter()
        .map(|(d, seconds)| (*d, (*seconds / 60) as usize))
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)));

    let longest = longest_run(&by_day.keys().copied().collect());

    let mut by_hour: HashMap<u32, usize> = HashMap::new();
    for play in &plays {
        *by_hour.entry(play.local().hour()).or_insert(0) += 1;
    }
    let hour = by_hour
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(h, _)| *h);

    let mut by_month: HashMap<u32, Vec<&Play>> = HashMap::new();
    for play in &plays {
        by_month.entry(play.local().month()).or_default().push(play);
    }
    let mut months: Vec<Month> = Vec::new();
    for (month, group) in by_month {
        let mut by_artist: HashMap<String, i64> = HashMap::new();
        for play in &group {
            *by_artist.entry(play.artist.clone()).or_insert(0) += play.duration;
        }
        let top = by_artist
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(name, seconds)| Month {
                month,
                artist: name.clone(),
                minutes: (*seconds / 60) as usize,
            });
        if let Some(top) = top {
            months.push(top);
        }
    }
    months.sort_by_key(|m| m.month);

    let mut recap = Recap {
        year,
        since: plays.first().map(|p| p.unix()),
        plays: plays.len(),
        minutes: minutes(&plays),
        song_count: songs.len(),
        artist_count: artists.len(),
        album_count: albums.len(),
        top_songs: songs.iter().take(limit).cloned().collect(),
        top_artists: artists.iter().take(limit).cloned().collect(),
        top_albums: albums.iter().take(limit).cloned().collect(),
        top_genres: genres.iter().take(5).cloned().collect(),
        biggest_day: biggest,
        longest_streak: longest,
        favourite_hour: hour,
        months,
        intro_track: None,
        genre_songs: HashMap::new(),
        skips: 0,
        artist_cards: Vec::new(),
        sound_status: None,
        listening_age: None,
        place: None,
        book: None,
        time_machine: None,
        artist_plays: Vec::new(),
    };
    if plays.is_empty() {
        return recap;
    }

    let entries: HashMap<String, Entry> = songs.iter().map(|e| (e.id.clone(), e.clone())).collect();
    recap.intro_track = song_key(plays[0]).and_then(|key| entries.get(&key).cloned());
    for genre in recap.top_genres.clone() {
        let top: HashMap<String, usize> = plays
            .iter()
            .copied()
            .filter(|p| p.genre.as_deref() == Some(genre.id.as_str()))
            .filter_map(song_key)
            .fold(HashMap::new(), |mut counts, key| {
                *counts.entry(key).or_insert(0) += 1;
                counts
            });
        let best = top
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(k, _)| k.clone());
        if let Some(key) = best
            && let Some(entry) = entries.get(&key)
        {
            recap.genre_songs.insert(genre.id.clone(), entry.clone());
        }
    }
    recap.skips = skips.iter().filter(|d| local(d.unix()).year() == year).count();
    let earlier: Vec<&Play> = all.iter().filter(|p| p.local().year() < year).collect();
    let has_earlier_years = !earlier.is_empty();
    recap.artist_cards = artist_cards(
        &artists.iter().take(5).cloned().collect::<Vec<_>>(),
        &plays,
        &recap,
        has_earlier_years,
    );
    recap.sound_status = sound_status(&recap, &plays, &artists, has_earlier_years);
    if let Some(release_year) = release_year {
        let last_year: Vec<&Play> = all.iter().filter(|p| p.local().year() == year - 1).collect();
        recap.listening_age = listening_age(year, &plays, &last_year, release_year);
    }
    let mut by_plays = artists.clone();
    by_plays.sort_by_key(|item| std::cmp::Reverse(item.plays));
    recap.artist_plays = by_plays.iter().take(100).map(|e| (e.name.clone(), e.plays)).collect();
    recap.place = listening_place(&recap);
    recap.book = year_book(&recap);
    recap.time_machine = time_machine(&earlier);
    recap
}

fn earliest(table: &mut HashMap<String, f64>, key: &str, at: f64) {
    if table.get(key).is_none_or(|known| at < *known) {
        table.insert(key.to_string(), at);
    }
}

fn rank<F>(plays: &[&Play], key: F, by_minutes: bool, make: impl Fn(String, Vec<&Play>) -> Entry) -> Vec<Entry>
where
    F: Fn(&Play) -> Option<String>,
{
    let mut groups: HashMap<String, Vec<&Play>> = HashMap::new();
    for play in plays {
        if let Some(k) = key(play) {
            groups.entry(k).or_default().push(play);
        }
    }
    let mut entries: Vec<Entry> = groups.into_iter().map(|(k, group)| make(k, group)).collect();
    entries.sort_by(|a, b| {
        let (first, second) = if by_minutes {
            (a.minutes, b.minutes)
        } else {
            (a.plays, b.plays)
        };
        let (third, fourth) = if by_minutes {
            (a.plays, b.plays)
        } else {
            (a.minutes, b.minutes)
        };
        second.cmp(&first).then(fourth.cmp(&third)).then(a.name.cmp(&b.name))
    });
    entries
}

pub fn longest_run(days: &std::collections::HashSet<NaiveDate>) -> usize {
    let mut sorted: Vec<NaiveDate> = days.iter().copied().collect();
    sorted.sort_unstable();
    let (mut longest, mut run) = (0usize, 0usize);
    let mut previous: Option<NaiveDate> = None;
    for day in sorted {
        run = if previous.is_some_and(|p| p.succ_opt() == Some(day)) {
            run + 1
        } else {
            1
        };
        longest = longest.max(run);
        previous = Some(day);
    }
    longest
}

pub fn years(list: &[crate::insights::Year], this_year: i32) -> Vec<crate::insights::Year> {
    let mut out: Vec<crate::insights::Year> = list
        .iter()
        .filter(|y| y.plays > 0 || y.year == this_year)
        .cloned()
        .collect();
    out.sort_by_key(|item| std::cmp::Reverse(item.year));
    out
}
