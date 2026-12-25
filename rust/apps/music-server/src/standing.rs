use std::f64::consts::{PI, SQRT_2};
use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::fetch::Fetch;
use crate::kept::Kept;
use crate::library::live;
use crate::names::key;
use crate::numbers::rounded;
use crate::times::now;

pub const API: &str = "https://api.listenbrainz.org/1";
pub const ALL_TIME: &str = "all_time";
const SPANS: [&str; 3] = [ALL_TIME, "this_year", "year"];
const STATS_AGE: f64 = 7.0 * 86400.0;
const ID_AGE: f64 = 30.0 * 86400.0;
const MOST_ARTISTS: usize = 8;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Listener {
    listen_count: Option<i64>,
    pub user_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Listeners {
    total_user_count: Option<i64>,
    total_listen_count: Option<i64>,
    #[serde(default)]
    pub listeners: Vec<Listener>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Slot {
    Stats {
        at: f64,
        stats: Listeners,
        #[serde(default)]
        names: bool,
    },
    Id {
        at: f64,
        mbid: Option<String>,
    },
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Place {
    listeners: i64,
    average_plays: f64,
    times: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    rank: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exact: Option<bool>,
}

#[derive(Debug, Default, Serialize)]
pub struct Row {
    name: String,
    plays: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    mbid: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
}

fn share_above(deviations: f64) -> f64 {
    0.5 * libm::erfc(deviations / SQRT_2)
}

/// Newton's method from zero never passes the answer, as the curve bends one way from there.
fn deviations_leaving(share: f64) -> f64 {
    if share > 0.5 {
        return -deviations_leaving(1.0 - share);
    }
    let mut deviations = 0.0;
    for _ in 0..100 {
        let slope = (-deviations * deviations / 2.0_f64).exp() / (2.0 * PI).sqrt();
        let step = (share_above(deviations) - share) / slope;
        deviations += step;
        if step.abs() < 1e-14 {
            break;
        }
    }
    deviations
}

fn log_normal_share_above(plays: i64, mean: f64, listed: usize, lowest: i64, users: i64) -> Option<f64> {
    let deviations = deviations_leaving((listed as f64 - 0.5) / users as f64);
    let gap = deviations * deviations - 2.0 * ((lowest as f64).ln() - mean.ln());
    if gap < 0.0 {
        return None;
    }
    let spread = deviations - gap.sqrt();
    if spread <= 0.05 {
        return None;
    }
    let middle = mean.ln() - spread * spread / 2.0;
    let share = share_above(((plays as f64).ln() - middle) / spread);
    Some(share.max((listed + 1) as f64 / users as f64))
}

fn place(plays: i64, stats: &Listeners) -> Option<Place> {
    let users = stats.total_user_count.unwrap_or(0);
    let total = stats.total_listen_count.unwrap_or(0);
    if users <= 0 || total <= 0 || plays <= 0 {
        return None;
    }
    let mean = total as f64 / users as f64;
    let mut place = Place {
        listeners: users,
        average_plays: rounded(mean, 1),
        times: rounded(plays as f64 / mean, 1),
        ..Place::default()
    };
    let mut top: Vec<i64> = stats
        .listeners
        .iter()
        .filter_map(|listener| listener.listen_count)
        .filter(|count| *count > 0)
        .collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    match top.last() {
        Some(lowest) if plays >= *lowest => {
            let rank = top.iter().filter(|count| **count > plays).count() + 1;
            place.rank = Some(rank);
            place.top_percent = Some(rank as f64 / users as f64 * 100.0);
            place.exact = Some(true);
        }
        Some(lowest) if (top.len() as i64) < users => {
            if let Some(share) = log_normal_share_above(plays, mean, top.len(), *lowest, users) {
                place.top_percent = Some(share * 100.0);
                place.exact = Some(false);
            }
        }
        _ => {}
    }
    Some(place)
}

pub struct Standing {
    library: PathBuf,
    fetch: Fetch,
    kept: Kept<Slot>,
}

impl Standing {
    pub fn new(data: &std::path::Path, library: PathBuf, fetch: Fetch) -> Standing {
        Standing {
            library,
            fetch,
            kept: Kept::read(data.join("standing.json")),
        }
    }

    pub fn answer(&self, artists: &[(String, i64)], span: &str) -> Vec<Row> {
        let span = if SPANS.contains(&span) { span } else { ALL_TIME };
        let rows = artists
            .iter()
            .take(MOST_ARTISTS)
            .map(|(name, plays)| {
                let mut row = Row {
                    name: name.clone(),
                    plays: *plays,
                    ..Row::default()
                };
                if let Some(id) = self.id(name)
                    && let Some(stats) = self.stats(&id, span)
                {
                    row.place = place(*plays, &stats);
                    row.mbid = Some(id);
                }
                row
            })
            .collect();
        self.save();
        rows
    }

    pub fn save(&self) {
        self.kept.save();
    }

    pub fn stats(&self, id: &str, span: &str) -> Option<Listeners> {
        let whole = span == ALL_TIME;
        let (slot, query) = if whole {
            (format!("stats:{id}"), String::new())
        } else {
            (format!("stats:{span}:{id}"), format!("?range={span}"))
        };
        let kept = match self.kept.get(&slot) {
            Some(Slot::Stats { at, stats, names }) if now() - at < STATS_AGE && (whole || names) => return Some(stats),
            Some(Slot::Stats { stats, .. }) => Some(stats),
            _ => None,
        };
        let mut answer = match (self.fetch)(&format!("{API}/stats/artist/{id}/listeners{query}")) {
            Ok(answer) => answer,
            Err(failed) => {
                eprintln!("music-server: no listeners from ListenBrainz: {}", failed.message);
                return kept;
            }
        };
        let stats: Listeners = serde_json::from_value(answer["payload"].take()).unwrap_or_default();
        self.kept.put(
            slot,
            Slot::Stats {
                at: now(),
                stats: stats.clone(),
                names: true,
            },
        );
        Some(stats)
    }

    pub fn id(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        let slot = format!("id:{}", key(name));
        let kept = match self.kept.get(&slot) {
            Some(Slot::Id { at, mbid }) if now() - at < ID_AGE => return mbid,
            Some(Slot::Id { mbid, .. }) => mbid,
            _ => None,
        };
        let (tagged, recordings) = match live(&self.library).and_then(|library| known(&library, name)) {
            Ok(known) => known,
            Err(error) => {
                eprintln!("music-server: could not look up an artist's id: {error}");
                return kept;
            }
        };
        let found = if tagged.is_none() && !recordings.is_empty() {
            let ids = recordings.join(",");
            match (self.fetch)(&format!("{API}/metadata/recording/?recording_mbids={ids}&inc=artist")) {
                Ok(answer) => credited(&answer, &recordings, name),
                Err(_) => return kept,
            }
        } else {
            tagged
        };
        self.kept.put(
            slot,
            Slot::Id {
                at: now(),
                mbid: found.clone(),
            },
        );
        found
    }
}

fn known(library: &Connection, name: &str) -> rusqlite::Result<(Option<String>, Vec<String>)> {
    let tagged: Option<String> = library
        .query_row(
            "select mbz_artist_id from artist where name = ? collate nocase and coalesce(mbz_artist_id, '') != ''",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    let first = tagged
        .as_deref()
        .and_then(|ids| ids.split(';').next())
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if first.is_some() {
        return Ok((first.map(String::from), Vec::new()));
    }
    let recordings = library
        .prepare(
            "select mbz_recording_id from media_file where artist = ? collate nocase
             and coalesce(mbz_recording_id, '') != '' limit 3",
        )?
        .query_map([name], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok((None, recordings))
}

fn credited(answer: &Value, recordings: &[String], name: &str) -> Option<String> {
    let artists: Vec<&Value> = recordings
        .iter()
        .filter_map(|recording| answer[recording]["artist"]["artists"].as_array())
        .flatten()
        .collect();
    let wanted = key(name);
    artists
        .iter()
        .find(|artist| artist["name"].as_str().is_some_and(|other| key(other) == wanted))
        .or(artists.first())
        .and_then(|artist| artist["artist_mbid"].as_str())
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    fn stats() -> Value {
        json!({"total_user_count": 1000, "total_listen_count": 100_000,
            "listeners": [{"listen_count": 5000}, {"listen_count": 3000}, {"listen_count": 2000}]})
    }

    fn placed(plays: i64) -> Option<Place> {
        place(plays, &serde_json::from_value(stats()).unwrap())
    }

    #[test]
    fn ahead_of_a_listed_listener_is_an_exact_rank() {
        let place = placed(2500).unwrap();
        assert_eq!(
            (place.rank, place.exact, place.times, place.average_plays),
            (Some(3), Some(true), 25.0, 100.0)
        );
        assert!((place.top_percent.unwrap() - 0.3).abs() < 1e-12);
    }

    #[test]
    fn behind_them_is_an_estimate_that_falls_with_fewer_plays() {
        let share = |plays| placed(plays).unwrap().top_percent.unwrap();
        assert_eq!(placed(800).unwrap().exact, Some(false));
        assert!((share(800) - 1.509_412_473_831_462).abs() < 1e-9);
        assert!((share(60) - 35.941_395_603_429_87).abs() < 1e-9);
        assert!(share(1999) >= 0.4);
    }

    #[test]
    fn nothing_to_go_on_is_no_place() {
        assert_eq!(place(10, &Listeners::default()), None);
        assert_eq!(placed(0), None);
    }

    #[test]
    fn ids_come_from_the_library_or_a_recording_and_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let library = folder.path().join("library.db");
        Connection::open(&library)
            .unwrap()
            .execute_batch(
                "create table artist (name text, mbz_artist_id text);
                create table media_file (artist text, mbz_recording_id text);
                insert into artist values ('The Lanterns', 'aaaa-1; cccc-3'), ('Juniper Vale', '');
                insert into media_file values ('Juniper Vale', 'rec-9');",
            )
            .unwrap();
        let asked = Arc::new(AtomicUsize::new(0));
        let make = || {
            let asked = asked.clone();
            let fetch: Fetch = Arc::new(move |url| {
                asked.fetch_add(1, Ordering::Relaxed);
                Ok(if url.contains("/metadata/recording/") {
                    json!({"rec-9": {"artist": {"artists": [{"name": "Guest", "artist_mbid": "dddd-4"},
                        {"name": "Juniper Vale", "artist_mbid": "bbbb-2"}]}}})
                } else {
                    json!({"payload": stats()})
                })
            });
            Standing::new(folder.path(), library.clone(), fetch)
        };
        let artists = [("The Lanterns", 2500), ("Juniper Vale", 60), ("Nobody Here", 5)].map(|(n, p)| (n.into(), p));
        let rows = serde_json::to_value(make().answer(&artists, "forever")).unwrap();
        assert_eq!((&rows[0]["mbid"], &rows[0]["rank"]), (&json!("aaaa-1"), &json!(3)));
        assert_eq!(rows[1]["mbid"], "bbbb-2");
        assert_eq!(rows[2], json!({"name": "Nobody Here", "plays": 5}));
        let before = asked.load(Ordering::Relaxed);
        make().answer(&artists, ALL_TIME);
        assert_eq!(asked.load(Ordering::Relaxed), before);
    }
}
