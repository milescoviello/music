//! The arithmetic behind the daily mixes (App/Core/MixEngine.swift).
//!
//! Everything here is deterministic: the same history and the same day give the same
//! mix, byte for byte. Day boundaries are the device's local midnight, as Swift's
//! `Calendar.current` makes them.

use std::collections::{HashMap, HashSet};

use crate::dates::Date;
use crate::models::Song;

/// Affinity halves every 30 days.
///
/// So a play last week counts about 1.2× one from a month ago and 8× one from three
/// months ago: the mixes follow what someone is into now rather than settling
/// permanently on an all-time favourite.
pub const HALF_LIFE_DAYS: f64 = 30.0;

/// Plays per artist per day that count towards affinity. An album on repeat all
/// afternoon is one enthusiasm, not fourteen; uncapped, a single evening owns the mixes
/// for the next month.
pub const DAILY_CAP: f64 = 5.0;

/// One past play, reduced to what a mix needs to know about it.
#[derive(Clone, Debug)]
pub struct Sample {
    pub song_id: String,
    pub artist: String,
    pub genre: Option<String>,
    pub at: Date,
    /// Usually one play. A cold start has no play *events* -- only the server's
    /// per-track counts, which reach back through the Plex import -- so those rows
    /// arrive as a single sample weighted by how often the track was played.
    pub weight: f64,
}

impl Sample {
    pub fn new(song_id: &str, artist: &str, at: Date) -> Self {
        Self {
            song_id: song_id.into(),
            artist: artist.into(),
            genre: None,
            at,
            weight: 1.0,
        }
    }
}

/// The identity two copies of the same recording share.
///
/// This library has two overlapping folders: roughly 40% of tracks have a twin, and
/// 4,957 title-and-artist groups are duplicated. Without collapsing them a mix shows the
/// same song twice, which reads as carelessness rather than as a library problem.
pub fn identity(title: &str, artist: Option<&str>) -> String {
    let title = title.trim().to_lowercase();
    let artist = artist.unwrap_or("").trim().to_lowercase();
    format!("{}|{}", artist, title)
}

pub fn song_identity(song: &Song) -> String {
    identity(&song.title, song.artist.as_deref())
}

/// An artist as the taste scores key it.
pub fn artist_key(artist: Option<&str>) -> String {
    artist.unwrap_or("").trim().to_lowercase()
}

/// Local midnight of `date`, as a unix timestamp.
fn local_midnight(date: Date) -> Option<chrono::DateTime<chrono::Local>> {
    let utc = chrono::DateTime::from_timestamp(date.unix() as i64, 0)?;
    Some(utc.with_timezone(&chrono::Local))
}

/// Whole local days from `from` to `to` (Swift's `dateComponents([.day], from:to:)`
/// between two start-of-day dates).
fn days_between(from: Date, to: Date) -> i64 {
    match (local_midnight(from), local_midnight(to)) {
        (Some(a), Some(b)) => (b.date_naive() - a.date_naive()).num_days(),
        _ => 0,
    }
}

/// Half-life weighted totals, capped per key per day.
fn scores(samples: &[Sample], now: Date, by: impl Fn(&Sample) -> Option<String>) -> HashMap<String, f64> {
    // Summed per day first, so the cap applies to a day's listening rather than to the
    // whole history.
    let mut daily: HashMap<String, HashMap<Date, f64>> = HashMap::new();
    for sample in samples {
        let Some(name) = by(sample) else { continue };
        if name.is_empty() {
            continue;
        }
        // Grouped by local day, not by the raw instant.
        let day = match local_midnight(sample.at) {
            Some(midnight) => Date::from_unix(midnight.timestamp() as f64),
            None => sample.at,
        };
        *daily.entry(name).or_default().entry(day).or_default() += sample.weight;
    }

    let today = local_midnight(now);
    let mut totals: HashMap<String, f64> = HashMap::new();
    for (name, days) in daily {
        let mut total = 0.0;
        for (day, plays) in days {
            let elapsed = match (local_midnight(day), today) {
                (Some(a), Some(b)) => (b.date_naive() - a.date_naive()).num_days(),
                _ => 0,
            };
            // A play stamped in the future (clock skew, an import) counts as today
            // rather than being weighted up beyond 1.
            let decay = 0.5f64.powf(elapsed.max(0) as f64 / HALF_LIFE_DAYS);
            total += plays.min(DAILY_CAP) * decay;
        }
        totals.insert(name, total);
    }
    totals
}

pub fn artist_scores(samples: &[Sample], now: Date) -> HashMap<String, f64> {
    scores(samples, now, |sample| Some(sample.artist.clone()))
}

pub fn genre_scores(samples: &[Sample], now: Date) -> HashMap<String, f64> {
    scores(samples, now, |sample| sample.genre.clone())
}

/// Highest score first. Ties broken by name, because dictionary order is not stable
/// between runs and a mix that reorders itself for no reason looks like a bug.
pub fn ranked(scores: &HashMap<String, f64>, limit: usize) -> Vec<String> {
    let mut entries: Vec<(&String, &f64)> = scores.iter().collect();
    entries.sort_by(|a, b| {
        b.1.partial_cmp(a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.0.cmp(a.0))
    });
    entries.into_iter().take(limit).map(|(key, _)| (*key).clone()).collect()
}

/// Songs played in the last `days` days.
///
/// Excluded from Heavy Rotation: a mix built from a favourite artist is worth having, a
/// mix of the six tracks already played this morning is not.
pub fn song_ids(samples: &[Sample], days: i64, now: Date) -> HashSet<String> {
    let cutoff = now.adding(-(days as f64) * 86_400.0);
    samples
        .iter()
        .filter(|sample| sample.at >= cutoff)
        .map(|sample| sample.song_id.clone())
        .collect()
}

/// One copy's plays, as the server counts them.
#[derive(Clone, Debug)]
pub struct Counted {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub plays: i64,
    pub last_played: Option<Date>,
}

/// A recording someone plays, with every copy of it that was found.
#[derive(Clone, Debug)]
pub struct Played {
    /// Most-played copy first. The library has most songs twice, and each copy keeps
    /// its own count, so one song can be 70 plays here and 65 there.
    pub ids: Vec<String>,
    pub title: String,
    pub artist: Option<String>,
    pub plays: i64,
    pub last_played: Option<Date>,
    pub score: f64,
}

impl Played {
    pub fn identity(&self) -> String {
        identity(&self.title, self.artist.as_deref())
    }
}

/// What someone plays most lately, best first, one entry per recording.
///
/// Heavy Rotation used to be the server's top songs *by* the most-played artists:
/// Last.fm's chart for each, matched to the library, so it was full of songs never once
/// played, and every extension was mostly radio. This is the songs themselves.
///
/// Two signals, added. The server's counts reach back through every device and the Plex
/// import, but only know when a song was last played, so they count logarithmically and
/// fade with that date: 135 plays two months ago still ranks, and does not drown out
/// this week. The phone's own log knows each play, so a song on repeat this month counts
/// every day it was played, up to `dailyCap` a day, fading with the same half-life as
/// the artist scores. Early skips, from `SkipMemory`, count against a song at two points
/// each.
pub fn heavy_rotation(
    counted: &[Counted],
    samples: &[Sample],
    skipped: &HashMap<String, f64>,
    now: Date,
) -> Vec<Played> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<Counted>> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for copy in counted {
        if copy.plays <= 0 || !seen.insert(copy.id.as_str()) {
            continue;
        }
        let key = identity(&copy.title, copy.artist.as_deref());
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(copy.clone());
    }
    let mut recording_of: HashMap<&str, &str> = HashMap::new();
    for (key, copies) in &groups {
        for copy in copies {
            recording_of.insert(copy.id.as_str(), key.as_str());
        }
    }
    let local = scores(samples, now, |sample| {
        recording_of.get(sample.song_id.as_str()).map(|key| (*key).to_string())
    });

    let mut played: Vec<(usize, Played)> = Vec::new();
    for (offset, key) in order.iter().enumerate() {
        let Some(copies) = groups.get(key) else {
            continue;
        };
        let mut copies: Vec<Counted> = copies.clone();
        copies.sort_by_key(|item| std::cmp::Reverse(item.plays));
        let Some(first) = copies.first() else {
            continue;
        };
        let plays: i64 = copies.iter().map(|copy| copy.plays).sum();
        let last = copies
            .iter()
            .filter_map(|copy| copy.last_played)
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        // A count with no date is an old import: weighed as half a year ago.
        let fade = match last {
            None => 0.5f64.powf(180.0 / HALF_LIFE_DAYS),
            Some(date) => 0.5f64.powf(days_between(date, now).max(0) as f64 / HALF_LIFE_DAYS),
        };
        played.push((
            offset,
            Played {
                ids: copies.iter().map(|copy| copy.id.clone()).collect(),
                title: first.title.clone(),
                artist: first.artist.clone(),
                plays,
                last_played: last,
                score: (1.0 + plays as f64).log2() * fade + local.get(key).copied().unwrap_or(0.0)
                    - 2.0 * skipped.get(key).copied().unwrap_or(0.0),
            },
        ));
    }
    // Highest score first, ties by the order it was found in.
    played.sort_by(|a, b| {
        let ordering = b.1.score.partial_cmp(&a.1.score).unwrap_or(std::cmp::Ordering::Equal);
        if ordering != std::cmp::Ordering::Equal {
            ordering
        } else {
            a.0.cmp(&b.0)
        }
    });
    played.into_iter().map(|(_, entry)| entry).collect()
}

/// A day's pick from the ranking: shuffled among the best `reach` not yet in a mix, so
/// the mix changes from day to day but never reaches far down, and each extension carries
/// on from where the last one stopped rather than starting again at the top.
pub fn pick_played(
    ranked: &[Played],
    limit: usize,
    reach: usize,
    per_artist: usize,
    excluding_ids: &HashSet<String>,
    excluding_identities: &HashSet<String>,
    generator: &mut DayRandom,
) -> Vec<Played> {
    let fresh: Vec<Played> = ranked
        .iter()
        .filter(|entry| {
            !excluding_identities.contains(&entry.identity()) && !entry.ids.iter().any(|id| excluding_ids.contains(id))
        })
        .cloned()
        .collect();
    let mut chosen: Vec<Played> = Vec::new();
    let mut per_artist_count: HashMap<String, usize> = HashMap::new();
    let mut window: Vec<Played> = fresh.into_iter().take(reach).collect();
    generator.shuffle(&mut window);
    for entry in window {
        if chosen.len() >= limit {
            break;
        }
        let artist = entry_artist(&entry);
        let count = per_artist_count.entry(artist).or_insert(0);
        if *count >= per_artist {
            continue;
        }
        *count += 1;
        chosen.push(entry);
    }
    chosen
}

fn entry_artist(entry: &Played) -> String {
    entry.artist.clone().unwrap_or_default()
}

/// Deterministic randomness, keyed on the day.
///
/// `shuffle` and friends differ every run, so without this the mixes would change on
/// every redraw and could not be tested at all. Salted per mix so the three of them do
/// not make identical choices out of overlapping candidates.
pub struct DayRandom {
    state: u64,
}

impl DayRandom {
    pub fn new(day: Date, salt: u64) -> Self {
        let start = local_midnight(day).map(|midnight| midnight.timestamp()).unwrap_or(0);
        let mut state = (start as u64) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        // A zero state would emit zeros forever, which is a real possibility here
        // since the seed is arithmetic on a date rather than random bits.
        if state == 0 {
            state = 0x9E37_79B9_7F4A_7C15;
        }
        Self { state }
    }

    /// splitmix64: three lines, well-distributed, and identical on every platform --
    /// which matters because a test asserts on the numbers it produces.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Fisher-Yates with this generator (Swift's `shuffled(using:)`).
    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = (self.next_u64() % (i as u64 + 1)) as usize;
            slice.swap(i, j);
        }
    }

    pub fn random_below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

/// Pick up to `limit` songs, at most `perArtist` by any one artist, skipping anything an
/// earlier mix already used and any second copy of the same recording.
///
/// Shuffled with the day's generator rather than taken in order, so Heavy Rotation is
/// not the same three tracks off the top of each artist every single day.
pub fn choose(
    candidates: &[Song],
    limit: usize,
    per_artist: usize,
    excluding_used: &HashSet<String>,
    used_identities: &HashSet<String>,
    generator: &mut DayRandom,
) -> Vec<Song> {
    let mut per_artist_count: HashMap<String, usize> = HashMap::new();
    let mut identities: HashSet<String> = used_identities.clone();
    let mut chosen: Vec<Song> = Vec::new();

    let mut shuffled: Vec<Song> = candidates.to_vec();
    generator.shuffle(&mut shuffled);
    for song in shuffled {
        if chosen.len() >= limit {
            break;
        }
        if excluding_used.contains(&song.id) {
            continue;
        }
        let song_id = song_identity(&song);
        if identities.contains(&song_id) {
            continue;
        }
        let artist = song.artist.clone().unwrap_or_default();
        let count = per_artist_count.entry(artist).or_insert(0);
        if *count >= per_artist {
            continue;
        }
        *count += 1;
        identities.insert(song_id);
        chosen.push(song);
    }
    chosen
}

/// Radio for the mixes: among the nearest-sounding candidates, artists already played
/// first, and no more than `unknownShare` of the batch from artists never played.
///
/// The server's similar songs come from Last.fm listeners, which is why one artist's
/// radio was right and the next was full of things never listened to; the sound analysis
/// finds what sounds alike, and this keeps it near what is actually played.
pub fn pick_radio(
    candidates: &[Song],
    affinity: &HashMap<String, f64>,
    limit: usize,
    per_artist: usize,
    unknown_share: f64,
    excluding_used: &HashSet<String>,
    used_identities: &HashSet<String>,
    generator: &mut DayRandom,
) -> Vec<Song> {
    let mut seen: HashSet<String> = used_identities.clone();
    let mut nearest: Vec<Song> = Vec::new();
    for song in candidates {
        if excluding_used.contains(&song.id) {
            continue;
        }
        let song_id = song_identity(song);
        if seen.insert(song_id) {
            nearest.push(song.clone());
            if nearest.len() >= limit * 3 {
                break;
            }
        }
    }
    let is_known = |song: &Song| {
        affinity
            .get(&artist_key(song.artist.as_deref()))
            .copied()
            .unwrap_or(0.0)
            > 0.0
    };
    let mut known: Vec<Song> = nearest.iter().filter(|song| is_known(song)).cloned().collect();
    let mut unknown: Vec<Song> = nearest.iter().filter(|song| !is_known(song)).cloned().collect();
    generator.shuffle(&mut known);
    generator.shuffle(&mut unknown);
    let unknown_cap = ((limit as f64 * unknown_share).floor()) as usize;

    let mut per_artist_count: HashMap<String, usize> = HashMap::new();
    let mut chosen: Vec<Song> = Vec::new();
    let mut unknown_taken = 0;
    for song in known.into_iter().chain(unknown) {
        if chosen.len() >= limit {
            break;
        }
        let artist = artist_key(song.artist.as_deref());
        let count = per_artist_count.entry(artist).or_insert(0);
        if *count >= per_artist {
            continue;
        }
        if !is_known(&song) {
            if unknown_taken >= unknown_cap {
                continue;
            }
            unknown_taken += 1;
        }
        *count += 1;
        chosen.push(song);
    }
    generator.shuffle(&mut chosen);
    chosen
}

/// How much each artist is played, by `artistKey`: the play log's scores and the ranked
/// songs', less their early skips.
pub fn affinity(
    samples: &[Sample],
    played: &[Played],
    skipped: &HashMap<String, f64>,
    now: Date,
) -> HashMap<String, f64> {
    let mut totals: HashMap<String, f64> = HashMap::new();
    for (artist, score) in artist_scores(samples, now) {
        *totals.entry(artist_key(Some(&artist))).or_default() += score;
    }
    for entry in played {
        *totals.entry(artist_key(entry.artist.as_deref())).or_default() += entry.score;
    }
    for (recording, penalty) in skipped {
        let artist = recording.split('|').next().unwrap_or("");
        *totals.entry(artist.to_string()).or_default() -= penalty;
    }
    totals
}

/// Up to four covers for a mix's tiled card. Distinct albums, so a mix that happens to
/// open with three tracks off one record still looks like a mix.
///
/// Told apart by album, not by cover id: with the art embedded in the files, Navidrome
/// gives every track its own id (`mf-…`), so two tracks off one record were two
/// "different" covers of the same picture. By name as well as by id, since this library
/// holds twin copies of some albums under two ids.
pub fn covers(of: &[Song], limit: usize) -> Vec<String> {
    let mut albums: HashSet<String> = HashSet::new();
    let mut covers: Vec<String> = Vec::new();
    for song in of {
        let Some(art) = song.cover_art.as_ref() else {
            continue;
        };
        if covers.contains(art) {
            continue;
        }
        let name = song
            .album
            .as_ref()
            .map(|album| format!("{}|{}", album.to_lowercase(), artist_key(song.artist.as_deref())));
        let keys: Vec<String> = [song.album_id.clone(), name].into_iter().flatten().collect();
        if keys.iter().any(|key| albums.contains(key)) {
            continue;
        }
        for key in keys {
            albums.insert(key);
        }
        covers.push(art.clone());
        if covers.len() == limit {
            break;
        }
    }
    covers
}

/// A stored date that a bad write pushed a year into the future, read back as the 1970
/// seconds it should have been (Swift `StoredDate.repaired`, App/Core/PlayMerge.swift).
pub fn repaired_date(date: Date, now: Date) -> Date {
    let slack = 86_400.0;
    if date.time_interval_since(now) <= slack {
        return date;
    }
    // The same number read as seconds since 1970 instead of since 2001.
    let as_1970 = Date::from_unix(date.0);
    if as_1970.time_interval_since(now) <= slack {
        as_1970
    } else {
        date
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::song;

    #[test]
    fn identity_collapses_copies() {
        assert_eq!(identity("Song", Some("Band")), identity(" song ", Some(" band ")));
        assert_eq!(identity("A", None), "|a");
    }

    #[test]
    fn day_random_is_the_day_and_the_salt() {
        let day = Date::from_unix(1_793_700_000.0);
        let mut a = DayRandom::new(day, 0);
        let mut b = DayRandom::new(day, 0);
        let mut c = DayRandom::new(day, 1);
        assert_eq!(a.next_u64(), b.next_u64());
        assert_ne!(a.next_u64(), c.next_u64());
    }

    #[test]
    fn skips_lower_a_songs_place_in_heavy_rotation() {
        let now = Date::from_unix(1_793_700_000.0);
        let counted = vec![
            Counted {
                id: "a".into(),
                title: "Skipped".into(),
                artist: Some("Band".into()),
                plays: 40,
                last_played: Some(now),
            },
            Counted {
                id: "b".into(),
                title: "Kept".into(),
                artist: Some("Band".into()),
                plays: 30,
                last_played: Some(now),
            },
        ];
        let plain = heavy_rotation(&counted, &[], &HashMap::new(), now);
        assert_eq!(plain.first().unwrap().title, "Skipped");
        let mut skipped = HashMap::new();
        skipped.insert(identity("Skipped", Some("Band")), 1.0);
        let skipped = heavy_rotation(&counted, &[], &skipped, now);
        assert_eq!(skipped.first().unwrap().title, "Kept");
    }

    #[test]
    fn at_most_a_third_from_artists_never_played() {
        // Twelve by four played artists, then strangers: all twelve go in, and strangers
        // only up to a third of 24, so the batch comes out short rather than strange.
        let candidates: Vec<Song> = (0..60)
            .map(|index| {
                let mut song = song(&format!("s{}", index), &format!("Song {}", index));
                song.artist = Some(if index < 12 {
                    format!("Known {}", index % 4)
                } else {
                    format!("Stranger {}", index)
                });
                song
            })
            .collect();
        let mut affinity: HashMap<String, f64> = HashMap::new();
        for index in 0..4 {
            affinity.insert(artist_key(Some(&format!("Known {}", index))), 1.0);
        }
        let mut generator = DayRandom::new(Date::now(), 0);
        let picked = pick_radio(
            &candidates,
            &affinity,
            24,
            3,
            1.0 / 3.0,
            &HashSet::new(),
            &HashSet::new(),
            &mut generator,
        );
        assert_eq!(
            picked
                .iter()
                .filter(|song| song.artist.as_deref().is_some_and(|a| a.starts_with("Known")))
                .count(),
            12
        );
        assert_eq!(
            picked
                .iter()
                .filter(|song| song.artist.as_deref().is_some_and(|a| a.starts_with("Stranger")))
                .count(),
            8
        );
    }

    #[test]
    fn artists_skipped_a_lot_count_as_unplayed() {
        let now = Date::now();
        let samples = vec![Sample::new("x", "Band", now)];
        let mut skipped = HashMap::new();
        skipped.insert(identity("One", Some("Band")), 1.0);
        skipped.insert(identity("Two", Some("Band")), 1.0);
        let affinity = affinity(&samples, &[], &skipped, now);
        assert!(affinity.get(&artist_key(Some("Band"))).copied().unwrap_or(1.0) <= 0.0);
    }

    #[test]
    fn a_bad_write_ahead_of_now_is_read_back() {
        let now = Date::from_unix(1_793_700_000.0);
        // A skip stored with 1970 seconds read as reference seconds lands ~31 years out.
        let bad = Date::from_unix(1_000_000_000.0 + 978_307_200.0);
        assert!(bad.time_interval_since(now) > 86_400.0);
        let repaired = repaired_date(bad, now);
        assert_eq!(repaired.unix(), 1_000_000_000.0);
    }
}
