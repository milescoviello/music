//! Charts from the listening history: top songs, albums and artists of a week, month,
//! season, year or decade. (Swift: `Charts`, `ChartPeriod`, `ChartSpan`.)

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};

use music_core::models::Album;
use music_core::search::SearchRanking;
use serde::Serialize;

use crate::history::Play;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartSpan {
    Week,
    Month,
    Season,
    Year,
    Decade,
    All,
}

impl ChartSpan {
    pub const ALL: [ChartSpan; 6] = [
        ChartSpan::Week,
        ChartSpan::Month,
        ChartSpan::Season,
        ChartSpan::Year,
        ChartSpan::Decade,
        ChartSpan::All,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ChartSpan::Week => "Week",
            ChartSpan::Month => "Month",
            ChartSpan::Season => "Season",
            ChartSpan::Year => "Year",
            ChartSpan::Decade => "Decade",
            ChartSpan::All => "All Time",
        }
    }

    pub fn raw(self) -> &'static str {
        match self {
            ChartSpan::Week => "week",
            ChartSpan::Month => "month",
            ChartSpan::Season => "season",
            ChartSpan::Year => "year",
            ChartSpan::Decade => "decade",
            ChartSpan::All => "all",
        }
    }

    /// How far into the period it must be before it is shown rather than the last one.
    fn minimum_progress(self) -> Option<f64> {
        match self {
            ChartSpan::Week => Some(15.0),
            ChartSpan::Month => Some(20.0),
            ChartSpan::Season | ChartSpan::Year => Some(8.0),
            ChartSpan::Decade => Some(10.0),
            ChartSpan::All => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hemisphere {
    North,
    South,
}

/// Unix seconds, start inclusive, end exclusive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartPeriod {
    pub span: ChartSpan,
    pub start: f64,
    pub end: f64,
}

fn local_midnight(date: NaiveDate) -> f64 {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|d| d.timestamp() as f64)
        .unwrap_or_else(|| date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() as f64)
}

fn first_of(year: i32, month: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(NaiveDate::MIN)
}

fn add_months(date: NaiveDate, months: i32) -> NaiveDate {
    let total = date.year() * 12 + date.month0() as i32 + months;
    first_of(total.div_euclid(12), total.rem_euclid(12) as u32 + 1)
}

impl ChartPeriod {
    pub fn current(span: ChartSpan, now: f64) -> ChartPeriod {
        let containing = Self::containing(span, now);
        let Some(minimum) = span.minimum_progress() else {
            return containing;
        };
        let progress = (now - containing.start) / (containing.end - containing.start) * 100.0;
        if progress < minimum {
            containing.offset(-1)
        } else {
            containing
        }
    }

    pub fn now(span: ChartSpan) -> ChartPeriod {
        Self::current(span, Local::now().timestamp() as f64)
    }

    pub fn offset(&self, count: i32) -> ChartPeriod {
        if self.span == ChartSpan::All || count == 0 {
            return *self;
        }
        let start = Local
            .timestamp_opt(self.start as i64, 0)
            .single()
            .map(|d| d.date_naive())
            .unwrap_or(NaiveDate::MIN);
        let moved = match self.span {
            ChartSpan::Week => start + Duration::weeks(count as i64),
            ChartSpan::Month => add_months(start, count),
            ChartSpan::Season => add_months(start, 3 * count),
            ChartSpan::Year => first_of(start.year() + count, 1),
            ChartSpan::Decade => first_of(start.year() + 10 * count, 1),
            ChartSpan::All => start,
        };
        Self::containing(self.span, local_midnight(moved) + 3600.0)
    }

    pub fn contains(&self, at: f64) -> bool {
        at >= self.start && at < self.end
    }

    pub fn has_next(&self, now: f64) -> bool {
        self.span != ChartSpan::All && self.end <= now
    }

    fn containing(span: ChartSpan, at: f64) -> ChartPeriod {
        let date = Local
            .timestamp_opt(at as i64, 0)
            .single()
            .map(|d| d.date_naive())
            .unwrap_or(NaiveDate::MIN);
        let (start, end) = match span {
            ChartSpan::Week => {
                let monday = date - Duration::days(date.weekday().num_days_from_monday() as i64);
                (monday, monday + Duration::days(7))
            }
            ChartSpan::Month => {
                let s = first_of(date.year(), date.month());
                (s, add_months(s, 1))
            }
            ChartSpan::Season => {
                let (y, m) = (date.year(), date.month());
                let (sy, sm) = match m {
                    12 => (y, 12),
                    1 | 2 => (y - 1, 12),
                    3..=5 => (y, 3),
                    6..=8 => (y, 6),
                    _ => (y, 9),
                };
                let s = first_of(sy, sm);
                (s, add_months(s, 3))
            }
            ChartSpan::Year => (first_of(date.year(), 1), first_of(date.year() + 1, 1)),
            ChartSpan::Decade => {
                let first = date.year() - date.year().rem_euclid(10);
                (first_of(first, 1), first_of(first + 10, 1))
            }
            ChartSpan::All => {
                return ChartPeriod {
                    span,
                    start: f64::NEG_INFINITY,
                    end: f64::INFINITY,
                };
            }
        };
        ChartPeriod {
            span,
            start: local_midnight(start),
            end: local_midnight(end),
        }
    }

    pub fn start_date(&self) -> chrono::DateTime<Local> {
        Local
            .timestamp_opt(self.start as i64, 0)
            .single()
            .unwrap_or_else(Local::now)
    }

    pub fn title(&self, hemisphere: Hemisphere) -> String {
        let start = self.start_date();
        let year = start.year();
        match self.span {
            ChartSpan::Week => {
                let last = Local
                    .timestamp_opt(self.end as i64 - 86_400, 0)
                    .single()
                    .unwrap_or(start);
                format!("{} – {}", start.format("%b %-d, %Y"), last.format("%b %-d, %Y"))
            }
            ChartSpan::Month => start.format("%B %Y").to_string(),
            ChartSpan::Season => format!("{} {year}", season_name(start.month(), hemisphere)),
            ChartSpan::Year => year.to_string(),
            ChartSpan::Decade => format!("{year}s"),
            ChartSpan::All => "All Time".into(),
        }
    }
}

pub fn season_name(start_month: u32, hemisphere: Hemisphere) -> &'static str {
    let north = hemisphere == Hemisphere::North;
    match start_month {
        3 => {
            if north {
                "Spring"
            } else {
                "Fall"
            }
        }
        6 => {
            if north {
                "Summer"
            } else {
                "Winter"
            }
        }
        9 => {
            if north {
                "Fall"
            } else {
                "Spring"
            }
        }
        _ => {
            if north {
                "Winter"
            } else {
                "Summer"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartRow {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub plays: usize,
    #[serde(rename = "songID")]
    pub song_id: Option<String>,
    #[serde(rename = "albumID")]
    pub album_id: Option<String>,
    #[serde(rename = "artistID")]
    pub artist_id: Option<String>,
    pub cover_art: Option<String>,
    pub seconds: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartMeasure {
    Plays,
    Minutes,
}

pub const LIMITS: [usize; 4] = [10, 25, 50, 100];
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

pub fn listened(seconds: i64) -> String {
    let (hours, minutes) = (seconds / 3600, seconds % 3600 / 60);
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

/// A play's song, as the counts key it: copies of one recording are one song.
pub fn track_key(p: &Play) -> String {
    crate::same_recordings::counted_as(crate::play_counts::own_key(&p.title, &p.artist))
}

pub fn album_key(p: &Play) -> String {
    if p.album == UNKNOWN_ALBUM {
        return String::new();
    }
    format!(
        "{}\u{1F}{}",
        SearchRanking::normalised(&p.album),
        p.artist_id
            .clone()
            .unwrap_or_else(|| SearchRanking::normalised(&p.artist))
    )
}

pub fn artist_key(p: &Play) -> String {
    p.artist_id.clone().unwrap_or_else(|| p.artist.clone())
}

fn rank(
    plays: &[Play],
    period: &ChartPeriod,
    limit: usize,
    measure: ChartMeasure,
    key: impl Fn(&Play) -> String,
    row: impl Fn(&Play) -> ChartRow,
) -> Vec<ChartRow> {
    struct Count<'a> {
        count: usize,
        seconds: i64,
        latest: &'a Play,
        days: HashSet<i64>,
    }
    let mut counts: HashMap<String, Count> = HashMap::new();
    for p in plays {
        let at = p.unix();
        if !period.contains(at) {
            continue;
        }
        let name = key(p);
        if name.is_empty() {
            continue;
        }
        let offset = p.local().offset().local_minus_utc() as f64;
        let day = ((p.at.0 + offset) / 86_400.0).floor() as i64;
        match counts.get_mut(&name) {
            Some(c) => {
                c.count += 1;
                c.seconds += p.duration;
                if p.at.0 > c.latest.at.0 {
                    c.latest = p;
                }
                c.days.insert(day);
            }
            None => {
                counts.insert(
                    name,
                    Count {
                        count: 1,
                        seconds: p.duration,
                        latest: p,
                        days: HashSet::from([day]),
                    },
                );
            }
        }
    }
    let mut entries: Vec<Count> = counts.into_values().collect();
    entries.sort_by(|a, b| {
        let first = match measure {
            ChartMeasure::Plays => b.count.cmp(&a.count),
            ChartMeasure::Minutes => b.seconds.cmp(&a.seconds),
        };
        first.then_with(|| b.days.len().cmp(&a.days.len())).then_with(|| {
            b.latest
                .at
                .0
                .partial_cmp(&a.latest.at.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    entries
        .into_iter()
        .take(limit)
        .map(|e| {
            let mut r = row(e.latest);
            r.plays = e.count;
            r.seconds = e.seconds;
            r
        })
        .collect()
}

pub fn top_tracks(plays: &[Play], period: &ChartPeriod, limit: usize, measure: ChartMeasure) -> Vec<ChartRow> {
    rank(plays, period, limit, measure, track_key, |p| ChartRow {
        id: track_key(p),
        title: p.title.clone(),
        subtitle: Some(p.artist.clone()),
        plays: 0,
        song_id: Some(p.song_id.clone()),
        album_id: p.album_id.clone(),
        artist_id: p.artist_id.clone(),
        cover_art: p.cover_art.clone(),
        seconds: 0,
    })
}

pub fn top_albums(plays: &[Play], period: &ChartPeriod, limit: usize, measure: ChartMeasure) -> Vec<ChartRow> {
    rank(plays, period, limit, measure, album_key, |p| ChartRow {
        id: album_key(p),
        title: p.album.clone(),
        subtitle: Some(p.artist.clone()),
        plays: 0,
        song_id: None,
        album_id: p.album_id.clone(),
        artist_id: p.artist_id.clone(),
        cover_art: p.cover_art.clone(),
        seconds: 0,
    })
}

pub fn top_artists(plays: &[Play], period: &ChartPeriod, limit: usize, measure: ChartMeasure) -> Vec<ChartRow> {
    rank(plays, period, limit, measure, artist_key, |p| ChartRow {
        id: artist_key(p),
        title: p.artist.clone(),
        subtitle: None,
        plays: 0,
        song_id: None,
        album_id: None,
        artist_id: p.artist_id.clone(),
        cover_art: p.cover_art.clone(),
        seconds: 0,
    })
}

/// Copies of one album (re-imports, deluxe splits sharing a name and artist) folded into
/// the first, their plays added; most played first, ties in the order given.
pub fn merging_copies(albums: &[Album]) -> Vec<Album> {
    let key = |a: &Album| {
        format!(
            "{}\u{1F}{}",
            SearchRanking::normalised(&a.name),
            a.artist_id
                .clone()
                .unwrap_or_else(|| SearchRanking::normalised(a.artist.as_deref().unwrap_or("")))
        )
    };
    let mut order: Vec<String> = Vec::new();
    let mut first: HashMap<String, Album> = HashMap::new();
    let mut totals: HashMap<String, i64> = HashMap::new();
    for a in albums {
        let k = key(a);
        if !first.contains_key(&k) {
            order.push(k.clone());
            first.insert(k.clone(), a.clone());
        }
        *totals.entry(k).or_insert(0) += a.play_count.unwrap_or(0);
    }
    let mut merged: Vec<(usize, i64, Album)> = order
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            let mut a = first.remove(k)?;
            let total = totals[k];
            a.play_count = Some(total);
            Some((i, total, a))
        })
        .collect();
    merged.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    merged.into_iter().map(|m| m.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_shows_last_month_until_a_fifth_in() {
        // 3 December 2026, noon local: under 20% into December.
        let early = Local.with_ymd_and_hms(2026, 12, 3, 12, 0, 0).unwrap().timestamp() as f64;
        let p = ChartPeriod::current(ChartSpan::Month, early);
        assert_eq!(p.start_date().month(), 11);
        let later = Local.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap().timestamp() as f64;
        assert_eq!(ChartPeriod::current(ChartSpan::Month, later).start_date().month(), 12);
        assert_eq!(
            ChartPeriod::current(ChartSpan::Month, later).title(Hemisphere::North),
            "December 2026"
        );
    }

    #[test]
    fn seasons_and_offsets() {
        let jan = Local.with_ymd_and_hms(2027, 1, 20, 12, 0, 0).unwrap().timestamp() as f64;
        let winter = ChartPeriod::containing(ChartSpan::Season, jan);
        assert_eq!(winter.title(Hemisphere::North), "Winter 2026");
        assert_eq!(winter.offset(1).title(Hemisphere::North), "Spring 2027");
        assert_eq!(winter.offset(-1).title(Hemisphere::South), "Spring 2026");
        let decade = ChartPeriod::containing(ChartSpan::Decade, jan);
        assert_eq!(decade.title(Hemisphere::North), "2020s");
        assert_eq!(decade.offset(-1).title(Hemisphere::North), "2010s");
    }
}
