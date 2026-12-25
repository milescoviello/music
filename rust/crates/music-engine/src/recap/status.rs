use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};

use super::names::{artist_key, grouped, list, local, local_day, month_name, percent_text};
use super::{Entry, Recap};
use crate::history::Play;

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

pub fn sound_status(recap: &Recap, plays: &[&Play], artists: &[Entry], has_earlier_years: bool) -> Option<SoundStatus> {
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

    let mut days: HashMap<NaiveDate, Vec<&Play>> = HashMap::new();
    for play in plays {
        days.entry(local_day(play.unix())).or_default().push(play);
    }
    let loyal = days
        .values()
        .filter(|day| {
            let mut by_artist: HashMap<String, i64> = HashMap::new();
            for play in *day {
                *by_artist.entry(artist_key(play).unwrap_or_default()).or_insert(0) += play.duration;
            }
            let best = by_artist
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                .map(|(k, _)| k.clone());
            best.as_deref() == Some(top.id.as_str())
        })
        .count();
    let loyalty = loyal as f64 / days.len().max(1) as f64;

    // Two close favourites first: each of them owns half the days, which alone reads as married.
    if artists.len() > 1 {
        let second = &artists[1];
        if second.minutes as f64 >= top.minutes as f64 * 0.75 && (top.minutes + second.minutes) as f64 / total >= 0.25 {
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
            .filter(|e| e.first_played.is_some_and(|at| local(at).year() == recap.year))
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
    let mut by_month: Vec<(usize, usize)> = top.monthly_minutes.iter().copied().enumerate().collect();
    by_month.sort_by_key(|item| std::cmp::Reverse(item.1));
    let active_months = recap.months.len();
    if active_months >= 4 && by_month.len() >= 2 && (by_month[0].1 + by_month[1].1) as f64 >= top.minutes as f64 * 0.6 {
        let mut names = [by_month[0].0, by_month[1].0];
        names.sort();
        let names: Vec<String> = names.iter().map(|i| month_name(*i as u32 + 1).to_string()).collect();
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
