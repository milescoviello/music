//! A year in music, from the play log: what Spotify calls Wrapped. Everything here is
//! counted from plays the apps recorded themselves, on every device that shares its
//! taste, so it starts when the log does and says so. (Swift: `Recap`, `RecapStories`.)
//!
//! The stories the 2026 Wrapped added are worked out from the play log the same way on
//! both clients. What needs other people's listening -- the party's top-fan percentages,
//! the gift -- comes from the sonic service (`v1/standing`, `v1/twin`) and is left to the
//! callers; `Company`, `Listener` and `FanStanding` here decode what it answers.

use std::collections::HashMap;

use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike};

use crate::charts::UNKNOWN_ALBUM;
use crate::dates::Date;
use crate::history::Play;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const SHORT_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Counts with thousands separators, as Foundation's `.formatted()` writes them.
pub fn grouped(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn percent_text(share: f64) -> String {
    format!("{}%", (share * 100.0).round() as i64)
}

/// "March", from 1-12.
pub fn month_name(month: u32) -> &'static str {
    MONTHS[(month.saturating_sub(1)).min(11) as usize]
}

pub fn short_month_name(month: u32) -> &'static str {
    SHORT_MONTHS[(month.saturating_sub(1)).min(11) as usize]
}

/// "9 PM", for the favourite hour.
pub fn hour_name(hour: u32) -> String {
    let suffix = if hour < 12 { "AM" } else { "PM" };
    let twelve = if hour % 12 == 0 { 12 } else { hour % 12 };
    format!("{twelve} {suffix}")
}

/// "A", "A and B", "A, B and C".
pub fn list(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        _ => format!(
            "{}, and {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        ),
    }
}

fn local_day(unix: f64) -> NaiveDate {
    Local
        .timestamp_opt(unix as i64, 0)
        .single()
        .map(|d| d.date_naive())
        .unwrap_or(NaiveDate::MIN)
}

fn local(unix: f64) -> chrono::DateTime<Local> {
    Local
        .timestamp_opt(unix as i64, 0)
        .single()
        .unwrap_or_else(Local::now)
}

/// How plays are told apart as one song, artist or album, here and in the stories.
pub fn song_key(play: &Play) -> Option<String> {
    Some(format!(
        "{}|{}",
        play.artist.to_lowercase(),
        play.title.to_lowercase()
    ))
}

pub fn artist_key(play: &Play) -> Option<String> {
    if play.artist.is_empty() {
        None
    } else {
        Some(play.artist.to_lowercase())
    }
}

pub fn album_key(play: &Play) -> Option<String> {
    if play.album == UNKNOWN_ALBUM {
        None
    } else {
        Some(format!(
            "{}|{}",
            play.artist.to_lowercase(),
            play.album.to_lowercase()
        ))
    }
}

/// One of the ranked lists' entries, with the receipt behind it: the months it was
/// played in, and when it was first heard anywhere in the log.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    /// For a song, the copy played last, to play it again. Swift spells it `songID`.
    #[serde(rename = "songID", default)]
    pub song_id: Option<String>,
    pub name: String,
    pub detail: Option<String>,
    pub cover_art: Option<String>,
    #[serde(rename = "albumID", default)]
    pub album_id: Option<String>,
    pub plays: usize,
    pub minutes: usize,
    /// Plays and minutes in each month of the year, January first: the receipt's breakdown.
    pub monthly_plays: Vec<usize>,
    pub monthly_minutes: Vec<usize>,
    /// The first play of it anywhere in the log, this year or before.
    pub first_played: Option<f64>,
}

impl Entry {
    /// 1-12, the month it was played most; nil when it never was.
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

/// One month of the year: its top artist and the minutes it gave them.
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
    /// The first play of the year in the log: before it, nothing was recorded.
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
    /// 0-23, the hour most listened in.
    pub favourite_hour: Option<u32>,
    pub months: Vec<Month>,
    // What the 2026 Wrapped added, worked out below.
    /// The year's first song, from the first play: Spotify's Intro Track.
    pub intro_track: Option<Entry>,
    /// Each genre's most played song, by the genre's id, for a sample of its sound.
    pub genre_songs: HashMap<String, Entry>,
    /// Early skips by hand this year (`SkipLog`), beside the plays.
    pub skips: usize,
    pub artist_cards: Vec<ArtistCard>,
    pub sound_status: Option<SoundStatus>,
    pub listening_age: Option<ListeningAge>,
    pub place: Option<ListeningPlace>,
    pub book: Option<YearBook>,
    pub time_machine: Option<TimeMachine>,
    /// The year's hundred top artists with their plays, for the listeners like you.
    pub artist_plays: Vec<(String, usize)>,
}

impl Recap {
    pub fn is_empty(&self) -> bool {
        self.plays == 0
    }
}

/// The defaults `Recap.make`'s signature carries: the top twenty, no skips, no release years.
pub fn make_quick(all: &[Play], year: i32) -> Recap {
    make(all, year, 20, &[], None)
}

/// `skips`: when each early skip was, every year. `release_year`: a play's album's year,
/// from the library's album list, for the Listening Age; without it there is none.
pub fn make(
    all: &[Play],
    year: i32,
    limit: usize,
    skips: &[Date],
    release_year: Option<&dyn Fn(&Play) -> Option<i32>>,
) -> Recap {
    let mut plays: Vec<&Play> = all.iter().filter(|p| p.local().year() == year).collect();
    plays.sort_by(|a, b| {
        a.unix()
            .partial_cmp(&b.unix())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let minutes = |group: &[&Play]| group.iter().map(|p| p.duration).sum::<i64>() as usize / 60;

    // When each song, artist and album was first played, over the whole log.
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
        let mut seconds = vec![0i64; 12];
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
            song_id: group
                .last()
                .map(|p| p.song_id.clone())
                .filter(|s| !s.is_empty()),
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
    // Genres by time too, as they are shown with their minutes.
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
    // The biggest day: the most minutes; on a tie, the earliest day.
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
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(h, _)| *h);

    let mut by_month: HashMap<u32, Vec<&Play>> = HashMap::new();
    for play in &plays {
        by_month.entry(play.local().month()).or_default().push(play);
    }
    let mut months: Vec<Month> = Vec::new();
    for (month, group) in by_month {
        // The month's top artist, by minutes; a tie takes the alphabetically first.
        let mut by_artist: HashMap<String, i64> = HashMap::new();
        for play in &group {
            *by_artist.entry(play.artist.clone()).or_insert(0) += play.duration;
        }
        let top = by_artist
            .iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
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
        // The most played, ties to the alphabetically first key.
        let best = top
            .iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
            .map(|(k, _)| k.clone());
        if let Some(key) = best {
            if let Some(entry) = entries.get(&key) {
                recap.genre_songs.insert(genre.id.clone(), entry.clone());
            }
        }
    }
    recap.skips = skips
        .iter()
        .filter(|d| local(d.unix()).year() == year)
        .count();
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
        let last_year: Vec<&Play> = all
            .iter()
            .filter(|p| p.local().year() == year - 1)
            .collect();
        recap.listening_age = listening_age(year, &plays, &last_year, release_year);
    }
    let mut by_plays = artists.clone();
    by_plays.sort_by(|a, b| b.plays.cmp(&a.plays));
    recap.artist_plays = by_plays
        .iter()
        .take(100)
        .map(|e| (e.name.clone(), e.plays))
        .collect();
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

/// Groups the year's plays by a key and ranks the groups: by minutes or by plays, the
/// other measure beside, then the name.
fn rank<F>(
    plays: &[&Play],
    key: F,
    by_minutes: bool,
    make: impl Fn(String, Vec<&Play>) -> Entry,
) -> Vec<Entry>
where
    F: Fn(&Play) -> Option<String>,
{
    let mut groups: HashMap<String, Vec<&Play>> = HashMap::new();
    for play in plays {
        if let Some(k) = key(play) {
            groups.entry(k).or_default().push(play);
        }
    }
    let mut entries: Vec<Entry> = groups
        .into_iter()
        .map(|(k, group)| make(k, group))
        .collect();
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
        second
            .cmp(&first)
            .then(fourth.cmp(&third))
            .then(a.name.cmp(&b.name))
    });
    entries
}

/// The most days in a row among `days`.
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

/// The years there is a Wrapped of, newest first: this one whatever was played, and every
/// other year with a play in the log. (Swift: `Recap.years`, over `ListeningShape.years`.)
pub fn years(list: &[crate::insights::Year], this_year: i32) -> Vec<crate::insights::Year> {
    let mut out: Vec<crate::insights::Year> = list
        .iter()
        .filter(|y| y.plays > 0 || y.year == this_year)
        .cloned()
        .collect();
    out.sort_by(|a, b| b.year.cmp(&a.year));
    out
}

// MARK: - The 2026 stories

/// One of the top five artists as a trading card: how the year was spent with them, and
/// the one thing that set them apart. (Swift: `Recap.ArtistCard`.)
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistCard {
    pub id: String,
    /// 1-5.
    pub rank: usize,
    pub name: String,
    pub cover_art: Option<String>,
    pub minutes: usize,
    pub plays: usize,
    /// Different songs of theirs played.
    pub songs: usize,
    /// Of all the year's minutes, 0-1.
    pub share: f64,
    pub top_song: Option<String>,
    pub top_song_plays: usize,
    pub first_played: Option<f64>,
    /// First played this year.
    pub is_new: bool,
    pub peak_month: Option<u32>,
    /// The most days in a row they were played.
    pub longest_run: usize,
    pub standout: String,
}

/// `has_earlier_years`: whether the log reaches back before the year; in a log that starts
/// in it, every artist was "new this year".
pub fn artist_cards(
    top: &[Entry],
    plays: &[&Play],
    recap: &Recap,
    has_earlier_years: bool,
) -> Vec<ArtistCard> {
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
                .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(&a.0)))
                .map(|(k, g)| (k.clone(), g.clone()));
            let share = entry.minutes as f64 / recap.minutes.max(1) as f64;
            let is_new = has_earlier_years
                && entry
                    .first_played
                    .is_some_and(|at| local(at).year() == recap.year);
            let days: std::collections::HashSet<NaiveDate> =
                theirs.iter().map(|p| local_day(p.unix())).collect();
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

/// What sets them apart, the first of these that holds.
fn standout(card: &ArtistCard, topped: &[u32]) -> String {
    let percent = (card.share * 100.0).round() as i64;
    if card.rank == 1 && percent >= 15 {
        return format!("{percent}% of everything you played");
    }
    if card.is_new {
        if let Some(first) = card.first_played {
            return format!(
                "New to you this year, since {}",
                local(first).format("%B %-e")
            );
        }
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

/// How committed the year's listening was, as a relationship: Spotify's Sound Status,
/// one of six, from how the days were shared between artists, how many were new and how
/// often a song was skipped. (Swift: `Recap.SoundStatus`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SoundStatusKind {
    Married,
    LoveTriangle,
    Single,
    Complicated,
    Situationship,
    Steady,
}

impl SoundStatusKind {
    pub fn title(self) -> &'static str {
        match self {
            SoundStatusKind::Married => "Married",
            SoundStatusKind::LoveTriangle => "Love Triangle",
            SoundStatusKind::Single => "Single",
            SoundStatusKind::Complicated => "It's Complicated",
            SoundStatusKind::Situationship => "Situationship",
            SoundStatusKind::Steady => "Going Steady",
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundStatus {
    pub kind: SoundStatusKind,
    pub line: String,
}

pub fn sound_status(
    recap: &Recap,
    plays: &[&Play],
    artists: &[Entry],
    has_earlier_years: bool,
) -> Option<SoundStatus> {
    let top = artists.first()?;
    if recap.minutes == 0 {
        return None;
    }
    let total = recap.minutes as f64;
    let top_share = top.minutes as f64 / total;
    let started = recap.plays + recap.skips;
    let skip_rate = if started > 0 {
        recap.skips as f64 / started as f64
    } else {
        0.0
    };

    // The days whose most played artist was the year's.
    let mut days: HashMap<NaiveDate, Vec<&Play>> = HashMap::new();
    for play in plays {
        days.entry(local_day(play.unix())).or_default().push(play);
    }
    let loyal = days
        .values()
        .filter(|day| {
            let mut by_artist: HashMap<String, i64> = HashMap::new();
            for play in *day {
                *by_artist
                    .entry(artist_key(play).unwrap_or_default())
                    .or_insert(0) += play.duration;
            }
            // The day's most played artist, by minutes; a tie takes the alphabetically first.
            let best = by_artist
                .iter()
                .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
                .map(|(k, _)| k.clone());
            best.as_deref() == Some(top.id.as_str())
        })
        .count();
    let loyalty = loyal as f64 / days.len().max(1) as f64;

    // Two close favourites first: each of them owns half the days, which alone reads as married.
    if artists.len() > 1 {
        let second = &artists[1];
        if second.minutes as f64 >= top.minutes as f64 * 0.75
            && (top.minutes + second.minutes) as f64 / total >= 0.25
        {
            return Some(SoundStatus {
                kind: SoundStatusKind::LoveTriangle,
                line: format!(
                    "{} and {} split your time almost evenly: {} and {} minutes.",
                    top.name,
                    second.name,
                    grouped(top.minutes),
                    grouped(second.minutes)
                ),
            });
        }
    }
    if loyalty >= 0.3 && skip_rate < 0.2 {
        return Some(SoundStatus {
            kind: SoundStatusKind::Married,
            line: format!(
                "{} of your listening days went to {}, and you rarely pressed skip.",
                percent_text(loyalty),
                top.name
            ),
        });
    }
    // New artists only mean something when the log reaches back before the year.
    if has_earlier_years && top_share < 0.12 {
        let new = artists
            .iter()
            .filter(|e| {
                e.first_played
                    .is_some_and(|at| local(at).year() == recap.year)
            })
            .count();
        if new as f64 / artists.len().max(1) as f64 >= 0.4 {
            return Some(SoundStatus {
                kind: SoundStatusKind::Single,
                line: format!(
                    "{} of your {} artists were new to you, and none of them got more than {} of your time.",
                    grouped(new),
                    grouped(artists.len()),
                    percent_text(top_share)
                ),
            });
        }
    }
    if skip_rate >= 0.3 {
        return Some(SoundStatus {
            kind: SoundStatusKind::Complicated,
            line: format!(
                "You skipped {} songs, {} of what you started.",
                grouped(recap.skips),
                percent_text(skip_rate)
            ),
        });
    }
    // The top artist's time packed into two months of a year that ran longer.
    let mut by_month: Vec<(usize, usize)> =
        top.monthly_minutes.iter().copied().enumerate().collect();
    by_month.sort_by(|a, b| b.1.cmp(&a.1));
    let active_months = recap.months.len();
    if active_months >= 4
        && by_month.len() >= 2
        && (by_month[0].1 + by_month[1].1) as f64 >= top.minutes as f64 * 0.6
    {
        let mut names = [by_month[0].0, by_month[1].0];
        names.sort();
        let names: Vec<String> = names
            .iter()
            .map(|i| month_name(*i as u32 + 1).to_string())
            .collect();
        return Some(SoundStatus {
            kind: SoundStatusKind::Situationship,
            line: format!(
                "{} took over in {} and {}, then things cooled off.",
                top.name, names[0], names[1]
            ),
        });
    }
    let favourites: Vec<String> = artists.iter().take(3).map(|e| e.name.clone()).collect();
    Some(SoundStatus {
        kind: SoundStatusKind::Steady,
        line: format!("You kept coming back to {}.", list(&favourites)),
    })
}

/// How old the music sounds: Spotify's Listening Age, from the release years of what was
/// played. People hold on to the music of their late teens, so the age is the years since
/// the middle of what was played, plus eighteen. (Swift: `Recap.ListeningAge`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgeChange {
    Younger,
    Older,
    Same,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningAge {
    pub age: i32,
    /// The release year in the middle of the year's listening, by time.
    pub era: i32,
    pub last_year_age: Option<i32>,
    pub last_year_era: Option<i32>,
}

impl ListeningAge {
    pub const FORMATIVE_AGE: i32 = 18;

    pub fn era_name(&self) -> String {
        Self::name(self.era)
    }

    /// The comparison with last year, for after the guess.
    pub fn change(&self) -> Option<AgeChange> {
        let last = self.last_year_age?;
        Some(if self.age < last {
            AgeChange::Younger
        } else if self.age > last {
            AgeChange::Older
        } else {
            AgeChange::Same
        })
    }

    pub fn change_line(&self) -> Option<String> {
        let (change, last_year_age, last_year_era) =
            (self.change()?, self.last_year_age?, self.last_year_era?);
        let before = Self::name(last_year_era);
        Some(match change {
            AgeChange::Younger if before == self.era_name() => format!(
                "You aged in reverse: {last_year_age} last year, still mostly {}.",
                self.era_name()
            ),
            AgeChange::Younger => format!(
                "You aged in reverse: your listening moved from {before} to {}.",
                self.era_name()
            ),
            AgeChange::Older if before == self.era_name() => format!(
                "You grew up a little: {last_year_age} last year, still mostly {}.",
                self.era_name()
            ),
            AgeChange::Older => format!(
                "You grew up: your listening went back from {before} to {}.",
                self.era_name()
            ),
            AgeChange::Same => format!(
                "The same age as last year: still mostly {}.",
                self.era_name()
            ),
        })
    }

    pub fn age_in(year: i32, era: i32) -> i32 {
        (year - era + Self::FORMATIVE_AGE).clamp(13, 99)
    }

    /// The release year that half the dated listening time falls on either side of; nil
    /// with too little dated to say.
    pub fn middle(plays: &[&Play], release_year: &dyn Fn(&Play) -> Option<i32>) -> Option<i32> {
        let dated: Vec<(i32, i64)> = plays
            .iter()
            .filter_map(|play| release_year(play).map(|year| (year, play.duration.max(1))))
            .collect();
        if dated.len() < 20 {
            return None;
        }
        let total: i64 = dated.iter().map(|(_, weight)| weight).sum();
        let mut sorted = dated;
        sorted.sort_by_key(|(year, _)| *year);
        let mut running = 0;
        for (year, weight) in sorted.iter() {
            running += weight;
            if running * 2 >= total {
                return Some(*year);
            }
        }
        sorted.last().map(|(year, _)| *year)
    }

    /// "the late 90s", "the early 2010s".
    pub fn name(year: i32) -> String {
        let part = if year % 10 < 4 {
            "early"
        } else if year % 10 < 7 {
            "mid"
        } else {
            "late"
        };
        let decade = year - year % 10;
        let decade_name = if decade < 2000 {
            format!("{:02}s", decade % 100)
        } else {
            format!("{decade}s")
        };
        format!("the {part} {decade_name}")
    }
}

pub fn listening_age(
    year: i32,
    plays: &[&Play],
    last_year: &[&Play],
    release_year: &dyn Fn(&Play) -> Option<i32>,
) -> Option<ListeningAge> {
    let era = ListeningAge::middle(plays, release_year)?;
    let mut age = ListeningAge {
        age: ListeningAge::age_in(year, era),
        era,
        last_year_age: None,
        last_year_era: None,
    };
    if let Some(before) = ListeningAge::middle(last_year, release_year) {
        age.last_year_age = Some(ListeningAge::age_in(year - 1, before));
        age.last_year_era = Some(before);
    }
    Some(age)
}

/// The kind of place the year sounded like, from the top genre and the hour it was
/// mostly played: Spotify's Listening Place, without its film. (Swift: `Recap.ListeningPlace`.)
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningPlace {
    pub name: String,
    pub reason: String,
    /// An icon name, for the phone.
    pub symbol: String,
}

struct Family {
    words: &'static [&'static str],
    night: (&'static str, &'static str),
    day: (&'static str, &'static str),
}

// Matched in order on the genre's name: the first family with a word in it.
const FAMILIES: &[Family] = &[
    Family {
        words: &["hip hop", "hip-hop", "rap", "trap", "drill", "grime"],
        night: ("A car parked outside a gas station at 2 AM", "car.fill"),
        day: ("A crowded bus with one earbud in", "bus.fill"),
    },
    Family {
        words: &[
            "house", "techno", "electro", "edm", "dance", "trance", "drum", "dubstep", "garage",
            "hyperpop",
        ],
        night: ("A warehouse after the doors close", "building.2.fill"),
        day: ("A rooftop at golden hour", "sun.horizon.fill"),
    },
    Family {
        words: &["metal", "punk", "hardcore", "grunge", "emo", "rock"],
        night: ("A basement show with the lights cut", "bolt.fill"),
        day: ("A garage with the door rolled up", "guitars.fill"),
    },
    Family {
        words: &["r&b", "rnb", "soul", "funk"],
        night: ("A hotel bar after midnight", "wineglass.fill"),
        day: ("A slow Sunday kitchen", "cup.and.saucer.fill"),
    },
    Family {
        words: &["jazz", "blues", "swing", "bossa"],
        night: ("A small club on its last set", "music.mic"),
        day: ("A corner table in a café", "cup.and.saucer.fill"),
    },
    Family {
        words: &[
            "classical",
            "orchestra",
            "soundtrack",
            "score",
            "ambient",
            "new age",
            "piano",
        ],
        night: ("A century-old library after closing", "books.vertical.fill"),
        day: ("A train window through the mountains", "tram.fill"),
    },
    Family {
        words: &[
            "country",
            "folk",
            "americana",
            "bluegrass",
            "singer-songwriter",
            "acoustic",
        ],
        night: ("A porch under string lights", "lightbulb.fill"),
        day: ("A long two-lane highway", "road.lanes"),
    },
    Family {
        words: &[
            "latin",
            "reggaeton",
            "salsa",
            "afro",
            "dancehall",
            "reggae",
            "cumbia",
            "bachata",
        ],
        night: ("A street party that won't end", "party.popper.fill"),
        day: ("A boardwalk by the beach", "beach.umbrella.fill"),
    },
    Family {
        words: &["lo-fi", "lofi", "chill", "downtempo", "trip hop"],
        night: ("A desk lamp and a rainy window", "cloud.rain.fill"),
        day: ("A shower with great acoustics", "shower.fill"),
    },
    Family {
        words: &[
            "indie",
            "alternative",
            "shoegaze",
            "dream",
            "bedroom",
            "post",
        ],
        night: ("An all-night diner booth", "fork.knife"),
        day: ("A record store on a rainy afternoon", "opticaldisc.fill"),
    },
    Family {
        words: &["pop"],
        night: ("A city at night through a car window", "car.side.fill"),
        day: ("A drive with the windows down", "sun.max.fill"),
    },
];

pub fn is_night(hour: u32) -> bool {
    hour >= 20 || hour < 5
}

pub fn listening_place(recap: &Recap) -> Option<ListeningPlace> {
    let genre = recap.top_genres.first()?.name.clone();
    let hour = recap.favourite_hour?;
    let lowered = genre.to_lowercase();
    let night = is_night(hour);
    let when = if night {
        "mostly after dark"
    } else if hour < 12 {
        "mostly in the morning"
    } else {
        "mostly in the daytime"
    };
    let reason = format!("Because you played {genre} most, {when}.");
    for family in FAMILIES {
        if family.words.iter().any(|word| lowered.contains(word)) {
            let (name, symbol) = if night { family.night } else { family.day };
            return Some(ListeningPlace {
                name: name.to_string(),
                reason: reason.clone(),
                symbol: symbol.to_string(),
            });
        }
    }
    if night {
        Some(ListeningPlace {
            name: "An empty city street at 3 AM".into(),
            reason,
            symbol: "moon.stars.fill".into(),
        })
    } else {
        Some(ListeningPlace {
            name: "A long walk with nowhere to be".into(),
            reason,
            symbol: "figure.walk".into(),
        })
    }
}

/// The year as a book title: Spotify's Your Year as a Book, from the Sound Status, the top
/// genre and when the music played. (Swift: `Recap.YearBook`.)
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearBook {
    pub title: String,
    pub subtitle: String,
}

pub fn year_book(recap: &Recap) -> Option<YearBook> {
    let status = recap.sound_status.as_ref()?;
    let genre = recap.top_genres.first().map(|g| g.name.clone());
    let artist = recap
        .top_artists
        .first()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "the music".to_string());
    let title = match status.kind {
        SoundStatusKind::Married => "Till Death Do Us Play".to_string(),
        SoundStatusKind::LoveTriangle => {
            if recap.top_artists.len() > 1 {
                format!(
                    "{}, {} and Me",
                    recap.top_artists[0].name, recap.top_artists[1].name
                )
            } else {
                "Two Hearts, One Queue".to_string()
            }
        }
        SoundStatusKind::Single => "Plenty of Songs in the Sea".to_string(),
        SoundStatusKind::Complicated => "Skip to the Good Part".to_string(),
        SoundStatusKind::Situationship => format!("The Summer of {artist}"),
        SoundStatusKind::Steady => "The Usual, Please".to_string(),
    };
    let mut parts: Vec<String> = Vec::new();
    match genre {
        Some(genre) => {
            let article = if "aeiou".contains(genre.to_lowercase().chars().next().unwrap_or('x')) {
                "an"
            } else {
                "a"
            };
            parts.push(format!("{article} {genre} story"));
        }
        None => parts.push("a story in songs".to_string()),
    }
    if let Some(hour) = recap.favourite_hour {
        parts.push(if is_night(hour) {
            "written mostly after dark".to_string()
        } else if hour < 12 {
            "written mostly before noon".to_string()
        } else {
            "written mostly by daylight".to_string()
        });
    }
    Some(YearBook {
        title,
        subtitle: capitalized_first(&parts.join(", ")),
    })
}

fn capitalized_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The years before this one, each by its top artist and song: Spotify's Time Machine.
/// (Swift: `Recap.TimeMachine`.)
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
    /// Newest first.
    pub years: Vec<Look>,
    /// The artist in the most of those years' top fives, when that is more than one.
    pub constant: Option<(String, usize)>,
    /// The year with the most minutes.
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
        // By seconds most, then the key, as the top five is taken.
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
            .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(&a.0)))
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
            top_song: best
                .as_ref()
                .and_then(|group| group.first())
                .map(|p| p.title.clone()),
            top_song_artist: best
                .as_ref()
                .and_then(|group| group.first())
                .map(|p| p.artist.clone()),
        });
    }
    looks.sort_by(|a, b| b.year.cmp(&a.year));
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

// MARK: - With other listeners

/// A song from their year's top songs you have never played: Spotify's gift from the twin.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gift {
    pub title: String,
    pub artist: String,
    #[serde(rename = "songID", default)]
    pub song_id: Option<String>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub in_library: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedArtist {
    pub name: String,
    pub listens: usize,
}

/// A listener on ListenBrainz whose year was close to yours, as the service finds them
/// (`server/sonic/sonic/twin.py`): never by name, only by the artist they play most.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listener {
    pub alias: String,
    /// 0-1, how alike your two years' artists were.
    pub similarity: f64,
    pub listens: usize,
    pub artists: usize,
    #[serde(rename = "topArtist")]
    pub top_artist: String,
    #[serde(rename = "topShare")]
    pub top_share: f64,
    /// Your artists they played too, under your spelling, the most shared first.
    pub shared: Vec<SharedArtist>,
    #[serde(default)]
    pub gift: Option<Gift>,
    #[serde(default)]
    pub weekday: Option<String>,
    #[serde(rename = "allTime", default)]
    pub all_time: Option<usize>,
}

impl Listener {
    pub fn id(&self) -> &str {
        &self.alias
    }
}

/// The Audio Twin and the listeners for the Wrapped Party, for one year.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Company {
    #[serde(default)]
    pub range: Option<String>,
    #[serde(default)]
    pub twin: Option<Listener>,
    pub party: Vec<Listener>,
}

/// Spotify's Wrapped Party, with the closest listeners on ListenBrainz for friends (no one
/// else listens on this server): the year side by side, an award each, and a quiz.
/// (Swift: `Recap.Party`.)
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guest {
    pub name: String,
    pub listens: usize,
    pub artists: usize,
    pub top_artist: String,
    pub top_share: f64,
    pub is_you: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Award {
    pub title: String,
    pub winner: String,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quiz {
    pub question: String,
    pub options: Vec<String>,
    pub answer: usize,
    pub reveal: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Party {
    pub guests: Vec<Guest>,
    pub awards: Vec<Award>,
    pub quiz: Option<Quiz>,
}

impl Party {
    pub fn make(recap: &Recap, company: &Company) -> Option<Party> {
        if company.party.is_empty() {
            return None;
        }
        let top = recap.top_artists.first()?;
        if recap.plays == 0 {
            return None;
        }
        let you = Guest {
            name: "You".into(),
            listens: recap.plays,
            artists: recap.artist_count,
            top_artist: top.name.clone(),
            top_share: top.plays as f64 / recap.plays as f64,
            is_you: true,
        };
        let mut guests = vec![you.clone()];
        guests.extend(company.party.iter().map(|l| Guest {
            name: l.alias.clone(),
            listens: l.listens,
            artists: l.artists,
            top_artist: l.top_artist.clone(),
            top_share: l.top_share,
            is_you: false,
        }));
        // The most of one measure, ties to the alphabetically first name.
        let best =
            |value: fn(&Guest) -> f64| best_of(&guests, value).unwrap_or_else(|| you.clone());
        let listener = best(|g: &Guest| g.listens as f64);
        let widest = best(|g: &Guest| g.artists as f64);
        let devoted = best(|g: &Guest| g.top_share);
        let mut awards = vec![
            Award {
                title: "Biggest Listener".into(),
                winner: listener.name.clone(),
                why: format!("{} plays this year", grouped(listener.listens)),
            },
            Award {
                title: "Widest Taste".into(),
                winner: widest.name.clone(),
                why: format!("{} different artists", grouped(widest.artists)),
            },
            Award {
                title: "Most Devoted".into(),
                winner: devoted.name.clone(),
                why: format!(
                    "{}% of {} year on {}",
                    (devoted.top_share * 100.0).round() as i64,
                    if devoted.is_you { "your" } else { "their" },
                    devoted.top_artist
                ),
            },
        ];
        if let Some(twin) = company.twin.as_ref().and_then(|t| t.shared.first()) {
            let twin = company.twin.as_ref().unwrap();
            awards.push(Award {
                title: "Closest to You".into(),
                winner: twin.alias.clone(),
                why: format!(
                    "{} of your artists in common, {} most of all",
                    twin.shared.len(),
                    twin.shared[0].name
                ),
            });
        }
        Some(Party {
            guests,
            awards,
            quiz: quiz(recap, company),
        })
    }
}

fn best_of(guests: &[Guest], value: impl Fn(&Guest) -> f64) -> Option<Guest> {
    guests
        .iter()
        .max_by(|a, b| {
            value(a)
                .partial_cmp(&value(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.name.cmp(&a.name))
        })
        .cloned()
}

/// "Who played X the most this year?", for one of your top artists two or more of the
/// party played too.
fn quiz(recap: &Recap, company: &Company) -> Option<Quiz> {
    // The top artists the party played, two or more of them each.
    let mut candidates: Vec<(usize, String, usize, Vec<(String, usize)>)> = Vec::new();
    for (place, artist) in recap.top_artists.iter().enumerate() {
        let fans: Vec<(String, usize)> = company
            .party
            .iter()
            .filter_map(|guest| {
                guest
                    .shared
                    .iter()
                    .find(|s| s.name.to_lowercase() == artist.name.to_lowercase())
                    .map(|s| (guest.alias.clone(), s.listens))
            })
            .collect();
        if fans.len() >= 2 {
            candidates.push((place, artist.name.clone(), artist.plays, fans));
        }
    }
    // The one with the most fans; a tie takes the earliest in the list.
    let (_, artist_name, artist_plays, fans) = candidates
        .into_iter()
        .max_by(|a, b| a.3.len().cmp(&b.3.len()).then(b.0.cmp(&a.0)))?;
    let mut field: Vec<(String, usize)> = vec![("You".to_string(), artist_plays)];
    field.extend(fans.into_iter().take(3));
    let winner = field
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.1.cmp(&b.1.1).then(b.0.cmp(&a.0)))?
        .0;
    let reveal = if winner == 0 {
        format!("You did, with {} plays.", grouped(artist_plays))
    } else {
        format!(
            "{}, with {} plays. You: {}.",
            field[winner].0,
            grouped(field[winner].1),
            grouped(artist_plays)
        )
    };
    Some(Quiz {
        question: format!("Who played {artist_name} the most this year?"),
        options: field.into_iter().map(|(name, _)| name).collect(),
        answer: winner,
        reveal,
    })
}

/// ListenBrainz's name for a Wrapped year's span, or nil for a year it no longer counts.
pub fn listen_brainz_range(year: i32, now: f64) -> Option<&'static str> {
    let this_year = local(now).year();
    if year == this_year {
        Some("this_year")
    } else if year == this_year - 1 {
        Some("year")
    } else {
        None
    }
}

/// Where you stand among an artist's ListenBrainz listeners, as a trading card says it:
/// Spotify's Top Fan percentage, and its Global Fan number when the rank is known.
/// (Swift: `Recap.FanStanding`.)
#[derive(Clone, Debug, PartialEq)]
pub struct FanStanding {
    pub headline: String,
    pub detail: String,
}

impl FanStanding {
    pub fn new(
        top_percent: Option<f64>,
        rank: Option<i32>,
        exact: Option<bool>,
        listeners: Option<usize>,
    ) -> Option<FanStanding> {
        let top_percent = top_percent.filter(|p| *p > 0.0)?;
        let share = if top_percent < 1.0 {
            format!("{top_percent:.2}")
        } else if top_percent < 10.0 {
            format!("{top_percent:.1}")
        } else {
            format!("{}", top_percent.round() as i64)
        };
        if exact == Some(true) {
            if let Some(rank) = rank {
                let headline = if rank == 1 {
                    "Their number one listener".to_string()
                } else {
                    format!("Top {share}% of listeners")
                };
                let detail = match listeners {
                    Some(listeners) => format!(
                        "Global fan #{rank} of {} on ListenBrainz",
                        grouped(listeners)
                    ),
                    None => format!("Global fan #{rank} on ListenBrainz"),
                };
                return Some(FanStanding { headline, detail });
            }
        }
        let detail = match listeners {
            Some(listeners) => format!(
                "Estimated, among {} listeners on ListenBrainz",
                grouped(listeners)
            ),
            None => "Estimated, on ListenBrainz".to_string(),
        };
        Some(FanStanding {
            headline: format!("Top {share}% of listeners"),
            detail,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_core::download_catalog::SwiftDate;

    fn play(
        title: &str,
        artist: &str,
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minutes: i64,
        genre: &str,
        album: &str,
    ) -> Play {
        let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, 0, 0)
            .unwrap();
        let at = Local.from_local_datetime(&naive).single().unwrap();
        Play {
            id: String::new(),
            song_id: String::new(),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            genre: Some(genre.into()),
            duration: minutes * 60,
            at: SwiftDate(at.timestamp() as f64 - music_core::download_catalog::REFERENCE_OFFSET),
            album_id: None,
            artist_id: None,
            cover_art: None,
        }
    }

    fn this_year_play(title: &str, artist: &str, month: u32, day: u32) -> Play {
        let year = Local::now().year();
        play(
            title,
            artist,
            year,
            month,
            day,
            21,
            4,
            "Indie",
            "Glass Harbor",
        )
    }

    fn at(month: u32, day: u32, hour: u32) -> f64 {
        let year = Local::now().year();
        let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, 0, 0)
            .unwrap();
        Local
            .from_local_datetime(&naive)
            .single()
            .unwrap()
            .timestamp() as f64
    }

    fn day(year: i32, month: u32, day: u32) -> f64 {
        let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(21, 0, 0)
            .unwrap();
        Local
            .from_local_datetime(&naive)
            .single()
            .unwrap()
            .timestamp() as f64
    }

    fn skip(at_unix: f64) -> Date {
        Date::from_unix(at_unix)
    }

    #[test]
    fn the_tops_and_the_totals() {
        let year = Local::now().year();
        let plays = vec![
            this_year_play("Paper Lanterns", "Mira Vale", 9, 1),
            this_year_play("Paper Lanterns", "Mira Vale", 9, 2),
            this_year_play("paper lanterns", "Mira Vale", 9, 3),
            this_year_play("Driftwood", "Northwind Choir", 9, 3),
            play(
                "Old",
                "Last Year",
                year - 1,
                12,
                31,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
        ];
        let recap = make_quick(&plays, year);
        assert_eq!(recap.plays, 4);
        assert_eq!(recap.minutes, 16);
        assert_eq!(
            recap.top_songs.first().map(|e| e.name.as_str()),
            Some("Paper Lanterns")
        );
        assert_eq!(recap.top_songs.first().map(|e| e.plays), Some(3));
        let artists: Vec<&str> = recap.top_artists.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(artists, ["Mira Vale", "Northwind Choir"]);
        assert_eq!(recap.song_count, 2);
    }

    #[test]
    fn artists_are_ranked_by_time_listened() {
        let year = Local::now().year();
        let plays = vec![
            play("A", "Short", year, 9, 1, 21, 2, "Indie", "Glass Harbor"),
            play("B", "Short", year, 9, 2, 21, 2, "Indie", "Glass Harbor"),
            play("C", "Long", year, 9, 3, 21, 9, "Indie", "Glass Harbor"),
        ];
        let recap = make_quick(&plays, year);
        let artists: Vec<&str> = recap.top_artists.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(artists, ["Long", "Short"]);
    }

    #[test]
    fn the_longest_run_of_days() {
        let year = Local::now().year();
        let plays: Vec<Play> = [1, 2, 3, 5, 6, 7, 8, 20]
            .iter()
            .map(|&d| {
                play(
                    "A",
                    "Mira Vale",
                    year,
                    10,
                    d,
                    21,
                    4,
                    "Indie",
                    "Glass Harbor",
                )
            })
            .collect();
        let recap = make_quick(&plays, year);
        assert_eq!(recap.longest_streak, 4);
    }

    #[test]
    fn the_biggest_day_the_hour_and_the_months() {
        let year = Local::now().year();
        let plays = vec![
            play("A", "Mira Vale", year, 10, 1, 9, 4, "Indie", "Glass Harbor"),
            play(
                "B",
                "Mira Vale",
                year,
                10,
                4,
                21,
                30,
                "Indie",
                "Glass Harbor",
            ),
            play(
                "C",
                "Mira Vale",
                year,
                10,
                4,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
            play(
                "D",
                "Northwind Choir",
                year,
                11,
                2,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
        ];
        let recap = make_quick(&plays, year);
        assert_eq!(recap.biggest_day.map(|(_, m)| m), Some(34));
        assert_eq!(recap.favourite_hour, Some(21));
        let months: Vec<u32> = recap.months.iter().map(|m| m.month).collect();
        assert_eq!(months, [10, 11]);
        assert_eq!(
            recap.months.last().map(|m| m.artist.as_str()),
            Some("Northwind Choir")
        );
        assert_eq!(hour_name(21), "9 PM");
        assert_eq!(hour_name(0), "12 AM");
    }

    #[test]
    fn nothing_played_is_empty() {
        assert!(make_quick(&[], Local::now().year()).is_empty());
    }

    #[test]
    fn every_year_with_plays_newest_first_and_this_year_always() {
        let this_year = Local::now().year();
        // This year and two back have no plays; the two before them have five each.
        let list: Vec<crate::insights::Year> = [
            (this_year, 0),
            (this_year - 1, 5),
            (this_year - 2, 0),
            (this_year - 3, 5),
        ]
        .iter()
        .map(|&(year, plays)| crate::insights::Year {
            year,
            plays,
            seconds: 0,
            top_artist: None,
        })
        .collect();
        let found = years(&list, this_year);
        let found_years: Vec<i32> = found.iter().map(|y| y.year).collect();
        assert_eq!(found_years, [this_year, this_year - 1, this_year - 3]);
        assert!(years(&[], this_year).is_empty());
    }

    #[test]
    fn the_receipt_counts_each_month_and_knows_when_a_song_was_first_played() {
        let year = Local::now().year();
        let plays = vec![
            play(
                "Paper Lanterns",
                "Mira Vale",
                year - 2,
                5,
                1,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
            this_year_play("Paper Lanterns", "Mira Vale", 1, 3),
            this_year_play("Paper Lanterns", "Mira Vale", 1, 9),
            play(
                "Paper Lanterns",
                "Mira Vale",
                year,
                3,
                2,
                21,
                6,
                "Indie",
                "Glass Harbor",
            ),
            this_year_play("Driftwood", "Northwind Choir", 2, 1),
        ];
        let recap = make_quick(&plays, year);
        let song = recap.top_songs[0].clone();
        assert_eq!(song.monthly_plays, [2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(song.monthly_minutes[2], 6);
        assert_eq!(song.peak_month(), Some(1));
        assert_eq!(song.first_played, Some(day(year - 2, 5, 1)));
        assert_eq!(
            recap.intro_track.as_ref().map(|e| e.name.as_str()),
            Some("Paper Lanterns")
        );
    }

    #[test]
    fn each_genre_has_its_most_played_song_for_a_sample() {
        let year = Local::now().year();
        let plays = vec![
            play(
                "Static Bloom",
                "Volt Hour",
                year,
                4,
                1,
                21,
                4,
                "Techno",
                "Glass Harbor",
            ),
            play(
                "Static Bloom",
                "Volt Hour",
                year,
                4,
                2,
                21,
                4,
                "Techno",
                "Glass Harbor",
            ),
            play(
                "Low Tide",
                "Volt Hour",
                year,
                4,
                3,
                21,
                4,
                "Techno",
                "Glass Harbor",
            ),
            this_year_play("Paper Lanterns", "Mira Vale", 4, 4),
        ];
        let recap = make_quick(&plays, year);
        assert_eq!(
            recap.genre_songs.get("Techno").map(|e| e.name.as_str()),
            Some("Static Bloom")
        );
        assert_eq!(
            recap.genre_songs.get("Indie").map(|e| e.name.as_str()),
            Some("Paper Lanterns")
        );
    }

    #[test]
    fn trading_cards_for_the_top_five_say_something_true() {
        let year = Local::now().year();
        let mut plays: Vec<Play> = (1..=10)
            .map(|d| {
                play(
                    "Paper Lanterns",
                    "Mira Vale",
                    year,
                    6,
                    d,
                    21,
                    10,
                    "Indie",
                    "Glass Harbor",
                )
            })
            .collect();
        plays.push(play(
            "Driftwood",
            "Northwind Choir",
            year,
            6,
            11,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ));
        plays.push(play(
            "Driftwood",
            "Northwind Choir",
            year - 1,
            1,
            1,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ));
        let recap = make_quick(&plays, year);
        let cards = recap.artist_cards.clone();
        let ranks: Vec<usize> = cards.iter().map(|c| c.rank).collect();
        assert_eq!(ranks, [1, 2]);
        assert_eq!(cards[0].standout, "96% of everything you played");
        assert_eq!(cards[0].longest_run, 10);
        assert_eq!(cards[0].top_song.as_deref(), Some("Paper Lanterns"));
        assert!(cards[0].is_new);
        assert!(!cards[1].is_new);
        // With nothing before the year, nobody is new.
        let fresh_plays: Vec<Play> = plays
            .iter()
            .filter(|p| p.local().year() == year)
            .cloned()
            .collect();
        let fresh = make_quick(&fresh_plays, year);
        assert!(!fresh.artist_cards[0].is_new);
    }

    #[test]
    fn sound_status_married_when_one_artist_owns_the_days() {
        let year = Local::now().year();
        let mut plays: Vec<Play> = (1..=20)
            .map(|d| {
                play(
                    "Paper Lanterns",
                    "Mira Vale",
                    year,
                    7,
                    d,
                    21,
                    4,
                    "Indie",
                    "Glass Harbor",
                )
            })
            .collect();
        plays.push(play(
            "Driftwood",
            "Northwind Choir",
            year,
            7,
            21,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ));
        let recap = make_quick(&plays, year);
        let status = recap.sound_status.as_ref().unwrap();
        assert_eq!(status.kind, SoundStatusKind::Married);
        assert!(
            status
                .line
                .starts_with("95% of your listening days went to Mira Vale")
        );
    }

    #[test]
    fn sound_status_love_triangle_when_two_artists_split_it() {
        // Each owns half the days, which alone would read as married.
        let year = Local::now().year();
        let plays: Vec<Play> = (1..=20)
            .map(|d| {
                if d % 2 == 0 {
                    play(
                        "Driftwood",
                        "Northwind Choir",
                        year,
                        7,
                        d,
                        21,
                        6,
                        "Indie",
                        "Glass Harbor",
                    )
                } else {
                    play(
                        "Paper Lanterns",
                        "Mira Vale",
                        year,
                        7,
                        d,
                        21,
                        5,
                        "Indie",
                        "Glass Harbor",
                    )
                }
            })
            .collect();
        let recap = make_quick(&plays, year);
        assert_eq!(
            recap.sound_status.as_ref().map(|s| s.kind),
            Some(SoundStatusKind::LoveTriangle)
        );
    }

    #[test]
    fn sound_status_complicated_when_half_of_it_is_skipped() {
        let year = Local::now().year();
        let plays: Vec<Play> = (1..=10)
            .map(|d| {
                play(
                    &format!("Song {d}"),
                    &format!("Artist {d}"),
                    year,
                    7,
                    d,
                    21,
                    4,
                    "Indie",
                    "Glass Harbor",
                )
            })
            .collect();
        let skips: Vec<Date> = (1..=10).map(|d| skip(at(7, d, 10))).collect();
        let recap = make(&plays, year, 20, &skips, None);
        assert_eq!(recap.skips, 10);
        let status = recap.sound_status.as_ref().unwrap();
        assert_eq!(status.kind, SoundStatusKind::Complicated);
        assert_eq!(
            status.line,
            "You skipped 10 songs, 50% of what you started."
        );
    }

    #[test]
    fn listening_age_from_the_middle_of_the_release_years() {
        let year = Local::now().year();
        let this_year: Vec<Play> = (1..=30)
            .map(|i| {
                play(
                    &format!("Song {i}"),
                    "Mira Vale",
                    year,
                    5,
                    (i % 28) + 1,
                    21,
                    4,
                    "Indie",
                    if i <= 20 { "Old" } else { "New" },
                )
            })
            .collect();
        let last_year: Vec<Play> = (1..=30)
            .map(|i| {
                play(
                    &format!("Song {i}"),
                    "Mira Vale",
                    year - 1,
                    5,
                    (i % 28) + 1,
                    21,
                    4,
                    "Indie",
                    "New",
                )
            })
            .collect();
        let release = |p: &Play| {
            if p.album == "Old" {
                Some(1998)
            } else {
                Some(2024)
            }
        };
        let mut all = this_year.clone();
        all.extend(last_year.clone());
        let recap = make(&all, year, 20, &[], Some(&release));
        let age = recap.listening_age.as_ref().unwrap();
        assert_eq!(age.era, 1998);
        assert_eq!(age.age, year - 1998 + 18);
        assert_eq!(age.era_name(), "the late 90s");
        assert_eq!(age.last_year_age, Some((year - 1) - 2024 + 18));
        assert_eq!(age.change(), Some(AgeChange::Older));
        assert_eq!(
            age.change_line().as_deref(),
            Some("You grew up: your listening went back from the mid 2020s to the late 90s.")
        );
        assert_eq!(ListeningAge::name(2011), "the early 2010s");
        assert_eq!(ListeningAge::name(2005), "the mid 2000s");
        // Too little with a year to say anything.
        fn always_2000(_p: &Play) -> Option<i32> {
            Some(2000)
        }
        let little: Vec<Play> = this_year.iter().take(5).cloned().collect();
        assert!(
            listening_age(year, &little.iter().collect::<Vec<_>>(), &[], &always_2000).is_none()
        );
    }

    #[test]
    fn a_place_and_a_book_from_the_genre_and_the_hour() {
        let year = Local::now().year();
        let plays: Vec<Play> = (1..=5)
            .map(|i| {
                play(
                    &format!("Static {i}"),
                    "Volt Hour",
                    year,
                    4,
                    i,
                    23,
                    4,
                    "Deep House",
                    "Glass Harbor",
                )
            })
            .collect();
        let recap = make_quick(&plays, year);
        let place = recap.place.as_ref().unwrap();
        assert_eq!(place.name, "A warehouse after the doors close");
        assert_eq!(
            place.reason,
            "Because you played Deep House most, mostly after dark."
        );
        let book = recap.book.as_ref().unwrap();
        assert_eq!(book.title, "Till Death Do Us Play");
        assert_eq!(
            book.subtitle,
            "A Deep House story, written mostly after dark"
        );
    }

    #[test]
    fn the_time_machine_looks_back_over_every_earlier_year() {
        let year = Local::now().year();
        let plays = vec![
            play(
                "Paper Lanterns",
                "Mira Vale",
                year - 3,
                3,
                1,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
            play(
                "Paper Lanterns",
                "Mira Vale",
                year - 3,
                3,
                2,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
            play(
                "Driftwood",
                "Northwind Choir",
                year - 2,
                3,
                1,
                21,
                30,
                "Indie",
                "Glass Harbor",
            ),
            play(
                "Paper Lanterns",
                "Mira Vale",
                year - 2,
                3,
                2,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ),
            this_year_play("Now", "Mira Vale", 3, 1),
        ];
        let machine_recap = make_quick(&plays, year);
        let machine = machine_recap.time_machine.as_ref().unwrap();
        let years: Vec<i32> = machine.years.iter().map(|l| l.year).collect();
        assert_eq!(years, [year - 2, year - 3]);
        assert_eq!(
            machine.years[0].top_artist.as_deref(),
            Some("Northwind Choir")
        );
        assert_eq!(machine.years[1].top_song.as_deref(), Some("Paper Lanterns"));
        assert_eq!(
            machine.constant.as_ref().map(|(n, _)| n.as_str()),
            Some("Mira Vale")
        );
        assert_eq!(machine.constant.as_ref().map(|(_, y)| y), Some(&2));
        assert_eq!(machine.biggest.as_ref().map(|l| l.year), Some(year - 2));
        assert!(
            make_quick(&[this_year_play("Now", "Mira Vale", 3, 1)], year)
                .time_machine
                .is_none()
        );
    }

    #[test]
    fn the_party_hands_out_awards_and_asks_who_played_one_artist_most() {
        let year = Local::now().year();
        let mut plays: Vec<Play> = (1..=20)
            .map(|d| {
                play(
                    "Paper Lanterns",
                    "Mira Vale",
                    year,
                    5,
                    d,
                    21,
                    4,
                    "Indie",
                    "Glass Harbor",
                )
            })
            .collect();
        for d in 1..=5 {
            plays.push(play(
                "Driftwood",
                "Northwind Choir",
                year,
                6,
                d,
                21,
                4,
                "Indie",
                "Glass Harbor",
            ));
        }
        let recap = make_quick(&plays, year);
        let listener = |alias: &str,
                        listens: usize,
                        artists: usize,
                        top: &str,
                        share: f64,
                        shared: Vec<(&str, usize)>| Listener {
            alias: alias.into(),
            similarity: 0.4,
            listens,
            artists,
            top_artist: top.into(),
            top_share: share,
            shared: shared
                .into_iter()
                .map(|(name, listens)| SharedArtist {
                    name: name.into(),
                    listens,
                })
                .collect(),
            gift: None,
            weekday: None,
            all_time: None,
        };
        let twin = listener(
            "The Mira Vale fan",
            900,
            120,
            "Mira Vale",
            0.3,
            vec![("Mira Vale", 270), ("Northwind Choir", 40)],
        );
        let other = listener(
            "The Volt Hour fan",
            50,
            300,
            "Volt Hour",
            0.9,
            vec![("Mira Vale", 3)],
        );
        let company = Company {
            range: Some("this_year".into()),
            twin: Some(twin.clone()),
            party: vec![twin.clone(), other.clone()],
        };
        let party = Party::make(&recap, &company).unwrap();
        let names: Vec<&str> = party.guests.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["You", "The Mira Vale fan", "The Volt Hour fan"]);
        let winners: Vec<&str> = party.awards.iter().map(|a| a.winner.as_str()).collect();
        assert_eq!(
            winners,
            [
                "The Mira Vale fan",
                "The Volt Hour fan",
                "The Volt Hour fan",
                "The Mira Vale fan"
            ]
        );
        assert_eq!(
            party.awards[3].why,
            "2 of your artists in common, Mira Vale most of all"
        );
        let quiz = party.quiz.as_ref().unwrap();
        assert_eq!(quiz.question, "Who played Mira Vale the most this year?");
        assert_eq!(
            quiz.options,
            ["You", "The Mira Vale fan", "The Volt Hour fan"]
        );
        assert_eq!(quiz.answer, 1);
        assert_eq!(quiz.reveal, "The Mira Vale fan, with 270 plays. You: 20.");
        assert!(
            Party::make(
                &recap,
                &Company {
                    range: None,
                    twin: None,
                    party: vec![]
                }
            )
            .is_none()
        );
    }

    #[test]
    fn the_fan_standing_says_the_rank_when_it_is_known() {
        let first = FanStanding::new(Some(0.0042), Some(1), Some(true), Some(23_800)).unwrap();
        assert_eq!(first.headline, "Their number one listener");
        assert_eq!(first.detail, "Global fan #1 of 23,800 on ListenBrainz");
        let ninth = FanStanding::new(Some(0.06), Some(9), Some(true), Some(14_939)).unwrap();
        assert_eq!(ninth.headline, "Top 0.06% of listeners");
        let guess = FanStanding::new(Some(3.42), None, Some(false), Some(5_000)).unwrap();
        assert_eq!(guess.headline, "Top 3.4% of listeners");
        assert_eq!(
            guess.detail,
            "Estimated, among 5,000 listeners on ListenBrainz"
        );
        assert!(FanStanding::new(None, None, None, None).is_none());
        let now = day(Local::now().year(), 12, 2);
        assert_eq!(
            listen_brainz_range(Local::now().year(), now),
            Some("this_year")
        );
        assert_eq!(
            listen_brainz_range(Local::now().year() - 1, now),
            Some("year")
        );
        assert_eq!(listen_brainz_range(Local::now().year() - 3, now), None);
    }

    #[test]
    fn the_company_decodes_as_the_service_sends_it() {
        let json = r#"{"range": "this_year", "twin": {"alias": "The Mira Vale fan", "similarity": 0.34, "listens": 900, "artists": 120,
          "topArtist": "Mira Vale", "topShare": 0.3, "shared": [{"name": "Mira Vale", "listens": 270}],
          "gift": {"title": "Low Tide", "artist": "Volt Hour", "songID": "s1", "coverArt": "al-1", "inLibrary": true},
          "weekday": "Sunday", "allTime": 12345},
         "party": [{"alias": "The Mira Vale fan", "similarity": 0.34, "listens": 900, "artists": 120, "topArtist": "Mira Vale",
          "topShare": 0.3, "shared": []}]}"#;
        let company: Company = serde_json::from_str(json).unwrap();
        assert_eq!(
            company
                .twin
                .as_ref()
                .and_then(|t| t.gift.as_ref())
                .and_then(|g| g.song_id.as_deref()),
            Some("s1")
        );
        assert_eq!(
            company.twin.as_ref().and_then(|t| t.weekday.as_deref()),
            Some("Sunday")
        );
        assert!(company.party.first().unwrap().gift.is_none());
    }
}
