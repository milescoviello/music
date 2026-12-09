//! The phone and the desktop learning together: each device's plays and skips, shared
//! through the sonic service on the server (Swift: `TasteSync`).
//!
//! Every device kept its own play log and its own skips, and the mixes, radio, shuffle and
//! stats read only those, so a song skipped twice on the desktop was still served on the
//! phone. Now each device sends what it recorded and takes in what the others did. Records
//! keep their own ids, so the same one arriving twice is recognised, and sending looks from
//! a day before the last send, so nothing is missed at the edges. Of those, only the ones
//! the server does not have yet go: every record sent or taken in is remembered by id for
//! as long as the look-back can reach it.
//!
//! The server's own play log -- other players' and the import's -- is read through the
//! service back to the first play; `merge` keeps every play once, so reading again only
//! fills gaps.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::dates::{Date, REF_EPOCH, SwiftUuid};
use crate::history::Play;
use crate::skip::Skip;

use crate::app::App;
use crate::context::Network;

/// Raised when every install should read the other devices' plays and the server's log
/// again from the start, once. 1: the copy here held at most 20,000 plays until 11-27, and
/// a build from before then that took in an imported history dropped its oldest plays to
/// fit. Both cursors were past them by then, so nothing brought them back, not even the
/// build with room for them. `merge` keeps every play once, so reading again only fills gaps.
pub const READ_AGAIN_VERSION: i64 = 1;

/// One record, as it goes out and comes in. `at` in seconds since 1970, as Swift's is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TasteEvent {
    pub id: String,
    pub kind: String,
    pub at: f64,
    #[serde(rename = "songID")]
    pub song_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<f64>,
    #[serde(rename = "albumID", default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(rename = "artistID", default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TasteBatch<'a> {
    device: &'a str,
    events: &'a [TasteEvent],
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TastePage {
    pub events: Vec<TasteEvent>,
    pub seq: i64,
}

/// A play in the music server's own log, read through sonic.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPlay {
    pub id: String,
    pub at: f64,
    #[serde(rename = "songID")]
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(rename = "albumID", default)]
    pub album_id: Option<String>,
    #[serde(rename = "artistID", default)]
    pub artist_id: Option<String>,
    #[serde(rename = "coverArt", default)]
    pub cover_art: Option<String>,
    pub duration: i64,
    #[serde(default)]
    pub genres: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPlays {
    pub plays: Vec<ServerPlay>,
    /// The cursor for the next page: a row of the log, not a time.
    pub after: i64,
    pub more: bool,
}

/// The server's whole play log in a few numbers.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPlaysSummary {
    pub plays: i64,
    /// Every play's full length, as the server counts listening.
    pub seconds: i64,
    /// Seconds since 1970.
    pub first: Option<f64>,
    pub last: Option<f64>,
    /// The newest row: past it, the copy has not read yet.
    #[serde(rename = "lastRow")]
    pub last_row: i64,
}

#[derive(Default)]
pub struct TasteSync {
    syncing: AtomicBool,
    checked_against_server: AtomicBool,
}

fn play_event(play: &Play) -> TasteEvent {
    TasteEvent {
        id: play.id.clone(),
        kind: "play".into(),
        at: play.at.0 + REF_EPOCH,
        song_id: play.song_id.clone(),
        title: play.title.clone(),
        artist: play.artist.clone(),
        album: Some(play.album.clone()),
        genre: play.genre.clone(),
        duration: Some(play.duration),
        position: None,
        album_id: play.album_id.clone(),
        artist_id: play.artist_id.clone(),
        cover_art: play.cover_art.clone(),
    }
}

fn skip_event(skip: &Skip) -> TasteEvent {
    TasteEvent {
        id: skip.id.to_string(),
        kind: "skip".into(),
        at: skip.at.0 + REF_EPOCH,
        song_id: skip.song_id.clone(),
        title: skip.title.clone(),
        artist: skip.artist.clone(),
        album: None,
        genre: None,
        duration: None,
        position: Some(skip.position),
        album_id: None,
        artist_id: None,
        cover_art: None,
    }
}

fn play_of(event: &TasteEvent) -> Option<Play> {
    let id = SwiftUuid::parse_str(&event.id).ok()?;
    Some(Play {
        id: id.to_string(),
        song_id: event.song_id.clone(),
        title: event.title.clone(),
        artist: event.artist.clone(),
        album: event.album.clone().unwrap_or_else(|| "Unknown Album".into()),
        genre: event.genre.clone(),
        duration: event.duration.unwrap_or(0),
        at: music_core::download_catalog::SwiftDate(event.at - REF_EPOCH),
        album_id: event.album_id.clone(),
        artist_id: event.artist_id.clone(),
        cover_art: event.cover_art.clone(),
    })
}

fn skip_of(event: &TasteEvent) -> Option<Skip> {
    let id = SwiftUuid::parse_str(&event.id).ok()?;
    Some(Skip {
        id,
        song_id: event.song_id.clone(),
        title: event.title.clone(),
        artist: event.artist.clone(),
        at: Date(event.at - REF_EPOCH),
        position: event.position.unwrap_or(0.0),
    })
}

fn server_play(entry: &ServerPlay) -> Option<Play> {
    let id = SwiftUuid::parse_str(&entry.id).ok()?;
    Some(Play {
        id: id.to_string(),
        song_id: entry.song_id.clone(),
        title: entry.title.clone(),
        artist: entry.artist.clone(),
        album: entry.album.clone(),
        genre: music_core::genre::MainGenre::pick(&entry.genres),
        duration: entry.duration,
        at: music_core::download_catalog::SwiftDate(entry.at - REF_EPOCH),
        album_id: entry.album_id.clone(),
        artist_id: entry.artist_id.clone(),
        cover_art: entry.cover_art.clone(),
    })
}

/// "Dec 7", as Swift's abbreviated date formats it.
fn day(seconds_since_1970: f64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_opt(seconds_since_1970 as i64, 0).single() {
        Some(at) => at.format("%b %-d").to_string(),
        None => "none".into(),
    }
}

impl TasteSync {
    /// After the history was cleared: the server's own play log is read again from its
    /// first row at the next sync, so clearing loses only the plays the server never got,
    /// and the statistics stay all time.
    pub fn read_server_log_again(app: &App) {
        app.settings.remove("taste.serverLogRow");
    }

    /// The 15-minute look, as at launch and coming back: a desktop app stays open for days.
    pub fn start(app: &Arc<App>) {
        let a = app.clone();
        app.runtime.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15 * 60)).await;
                Self::sync(&a).await;
                // Once a day: plays that point at ids the server has replaced.
                crate::history_repair::run_if_due(&a).await;
            }
        });
    }

    pub async fn sync(app: &Arc<App>) {
        if app.network() == Network::Offline {
            return;
        }
        if app.taste_sync.syncing.swap(true, Ordering::SeqCst) {
            return;
        }
        Self::sync_inner(app).await;
        app.taste_sync.syncing.store(false, Ordering::SeqCst);
    }

    async fn sync_inner(app: &Arc<App>) {
        app.history.wait_loaded();
        let sonic = app.sonic.client(app);
        let device = crate::opinion_store::taste_device(app);

        // Out: what this device recorded since a day before the last send, less what the
        // server already has.
        let since: Option<f64> = app.settings.json::<f64>("taste.pushedThrough").map(|d| d - 86_400.0);
        let mut known: HashMap<String, f64> = app.settings.json("taste.knownIDs").unwrap_or_default();
        let plays: Vec<TasteEvent> = {
            let history = app.history.plays();
            history
                .iter()
                .filter(|p| since.map(|s| p.at.0 >= s).unwrap_or(true))
                .map(play_event)
                .filter(|e| !known.contains_key(&e.id))
                .collect()
        };
        let skips: Vec<TasteEvent> = {
            let skips = app.skips.lock().unwrap();
            skips
                .skips()
                .iter()
                .filter(|s| since.map(|s0| s.at.0 >= s0).unwrap_or(true))
                .map(skip_event)
                .filter(|e| !known.contains_key(&e.id))
                .collect()
        };
        let outgoing: Vec<TasteEvent> = plays.iter().chain(skips.iter()).cloned().collect();
        // A test copy sends nothing (AGENTS.md: a test copy never writes).
        if !app.is_test_copy() {
            for chunk in outgoing.chunks(2_000) {
                let batch = TasteBatch {
                    device: &device,
                    events: chunk,
                };
                let (_, status) = match sonic.post("v1/taste", &batch, Duration::from_secs(30)).await {
                    Ok(answer) => answer,
                    Err(error) => {
                        app.log("taste", &format!("could not send {}: {error}", outgoing.len()));
                        return;
                    }
                };
                if !(200..300).contains(&status) {
                    app.log("taste", &format!("could not send {}: status {status}", outgoing.len()));
                    return;
                }
            }
        }
        app.settings.set("taste.pushedThrough", Date::now().0);
        for event in &outgoing {
            known.insert(event.id.clone(), event.at);
        }

        // In: the other devices', a page at a time.
        let reads_again = app.settings.int("taste.readAgainVersion").unwrap_or(0) < READ_AGAIN_VERSION;
        if reads_again {
            Self::read_server_log_again(app);
        }
        let mut seq = if reads_again {
            0
        } else {
            app.settings.int("taste.seq").unwrap_or(0)
        };
        let mut new_plays: Vec<Play> = Vec::new();
        let mut new_skips: Vec<Skip> = Vec::new();
        loop {
            let page = match sonic
                .get::<TastePage>(
                    "v1/taste",
                    &[("device".into(), device.clone()), ("since".into(), seq.to_string())],
                    Duration::from_secs(30),
                )
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    app.log("taste", &format!("could not read the other devices': {error}"));
                    break;
                }
            };
            for event in &page.events {
                known.insert(event.id.clone(), event.at);
                match event.kind.as_str() {
                    "play" => {
                        if let Some(play) = play_of(event) {
                            new_plays.push(play);
                        }
                    }
                    "skip" => {
                        if let Some(skip) = skip_of(event) {
                            new_skips.push(skip);
                        }
                    }
                    _ => {}
                }
            }
            let advanced = page.seq > seq;
            seq = page.seq;
            if page.events.is_empty() || !advanced {
                break;
            }
        }
        let added_plays = app.history.merge(&new_plays);
        let added_skips = app.skips.lock().unwrap().merge(new_skips);
        let from_server = Self::take_in_server_log(app).await;
        Self::check_against_server(app).await;
        app.settings.set("taste.seq", seq);
        // Set with the cursor, not before: a launch that ends first reads again next time.
        if reads_again {
            app.settings.set("taste.readAgainVersion", READ_AGAIN_VERSION);
            app.log(
                "taste",
                "read every device's plays and the server's log again from the start",
            );
        }
        // Only as far back as the next send can look: a day before this one, and a day of
        // slack for a clock that moved.
        let horizon = Date::now().0 + REF_EPOCH - 2.0 * 86_400.0;
        known.retain(|_, at| *at >= horizon);
        app.settings.set_json("taste.knownIDs", &known);
        if !outgoing.is_empty() || added_plays + added_skips + from_server > 0 {
            let from = if from_server > 0 {
                format!(", and {from_server} plays from the server's own log")
            } else {
                String::new()
            };
            app.log(
                "taste",
                &format!(
                    "sent {} plays and {} skips; took in {} plays and {} skips from other devices{from}",
                    plays.len(),
                    skips.len(),
                    added_plays,
                    added_skips
                ),
            );
        }
    }

    /// The music server's own play log, read through sonic: what other players (desktop
    /// Feishin, the web page) and the Plex import recorded, back to the first play. A play
    /// this app recorded is in it too, scrobbled with the same start time; `merge` keeps
    /// that one once.
    async fn take_in_server_log(app: &Arc<App>) -> usize {
        let sonic = app.sonic.client(app);
        let user = app.sign_in_secret().map(|(username, _)| username).unwrap_or_default();
        let mut after = app.settings.int("taste.serverLogRow").unwrap_or(0);
        let mut incoming: Vec<Play> = Vec::new();
        loop {
            let page = match sonic
                .get_if_present::<ServerPlays>(
                    "v1/history/plays",
                    &[("after".into(), after.to_string()), ("user".into(), user.clone())],
                    Duration::from_secs(30),
                )
                .await
            {
                Ok(Some(page)) => page,
                // A service too old to have the log.
                Ok(None) => break,
                Err(error) => {
                    app.log("taste", &format!("could not read the server's play log: {error}"));
                    break;
                }
            };
            incoming.extend(page.plays.iter().filter_map(server_play));
            if page.after <= after {
                break;
            }
            after = page.after;
            if !page.more {
                break;
            }
        }
        let added = app.history.merge(&incoming);
        app.settings.set("taste.serverLogRow", after);
        added
    }

    /// Once a launch, the copy of the history held here against the server's own count of
    /// its log, both said in the log -- so a report says at once whether an all-time figure
    /// is short because the copy is, or because that is all the server has. A copy short by
    /// more than a little reads the server's log again from its first row.
    async fn check_against_server(app: &Arc<App>) {
        if app.taste_sync.checked_against_server.load(Ordering::SeqCst) {
            return;
        }
        let sonic = app.sonic.client(app);
        let user = app.sign_in_secret().map(|(username, _)| username).unwrap_or_default();
        let summary = match sonic
            .get_if_present::<ServerPlaysSummary>(
                "v1/history/summary",
                &[("user".into(), user)],
                Duration::from_secs(30),
            )
            .await
        {
            Ok(Some(summary)) => summary,
            Ok(None) => return,
            Err(error) => {
                app.log("history", &format!("could not count the server's play log: {error}"));
                return;
            }
        };
        app.taste_sync.checked_against_server.store(true, Ordering::SeqCst);
        let (count, seconds, unmeasured, first) = {
            let history = app.history.plays();
            (
                history.len(),
                history.iter().map(|p| p.duration.max(0)).sum::<i64>(),
                history.iter().filter(|p| p.duration <= 0).count(),
                history
                    .first()
                    .map(|p| day(p.at.0 + REF_EPOCH))
                    .unwrap_or_else(|| "none".into()),
            )
        };
        let server_first = summary.first.map(day).unwrap_or_else(|| "none".into());
        app.log(
            "history",
            &format!(
                "here: {count} plays, {} h ({} min), since {first}, {unmeasured} with no length; the server's log: {} plays, {} h, since {server_first}, read here to row {} of {}",
                seconds / 3600,
                seconds / 60,
                summary.plays,
                summary.seconds / 3600,
                app.settings.int("taste.serverLogRow").unwrap_or(0),
                summary.last_row
            ),
        );
        if count as i64 + 25 < summary.plays * 98 / 100 {
            Self::read_server_log_again(app);
            let added = Self::take_in_server_log(app).await;
            app.log(
                "history",
                &format!(
                    "{} plays short of the server's log: read it again from the start, {added} added",
                    summary.plays - count as i64
                ),
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_play_and_a_skip_go_out_and_come_back_the_same() {
        let play = Play {
            id: "0C5C05E2-5E5E-4A5E-9E5E-000000000001".into(),
            song_id: "s1".into(),
            title: "Song A".into(),
            artist: "Test Artist".into(),
            album: "Test Album".into(),
            genre: Some("Rock".into()),
            duration: 201,
            at: music_core::download_catalog::SwiftDate(1000.0),
            album_id: None,
            artist_id: None,
            cover_art: None,
        };
        let event = play_event(&play);
        assert_eq!(event.kind, "play");
        assert!((event.at - (1000.0 + REF_EPOCH)).abs() < 1e-9, "unix seconds out");
        let back = play_of(&event).expect("the id survives");
        assert_eq!(back.id, play.id);
        assert_eq!(back.at.0, play.at.0);
        assert_eq!(
            (back.title.as_str(), back.artist.as_str(), back.album.as_str()),
            ("Song A", "Test Artist", "Test Album")
        );
        assert_eq!(back.duration, 201);
        assert_eq!(back.genre.as_deref(), Some("Rock"));

        let skip = Skip::new("s2", "Song B", "Test Artist", Date(500.0), 12.5);
        let event = skip_event(&skip);
        assert_eq!(event.kind, "skip");
        assert_eq!(event.position, Some(12.5));
        let back = skip_of(&event).expect("the id survives");
        assert_eq!(back.id, skip.id);
        assert_eq!(back.at.0, skip.at.0);
        assert_eq!(back.position, 12.5);
    }

    #[test]
    fn a_record_without_a_uuid_is_dropped() {
        let event = TasteEvent {
            id: "not-a-uuid".into(),
            kind: "play".into(),
            at: 0.0,
            song_id: "s1".into(),
            title: "T".into(),
            artist: "A".into(),
            album: None,
            genre: None,
            duration: None,
            position: None,
            album_id: None,
            artist_id: None,
            cover_art: None,
        };
        assert!(play_of(&event).is_none());
        assert!(skip_of(&event).is_none());
    }

    #[test]
    fn the_wire_shape_is_what_swift_wrote() {
        let event = TasteEvent {
            id: "0C5C05E2-5E5E-4A5E-9E5E-000000000001".into(),
            kind: "play".into(),
            at: 1_765_000_000.0,
            song_id: "s1".into(),
            title: "Song A".into(),
            artist: "Test Artist".into(),
            album: Some("Test Album".into()),
            genre: None,
            duration: Some(201),
            position: None,
            album_id: Some("al1".into()),
            artist_id: None,
            cover_art: None,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["songID"], "s1");
        assert_eq!(json["albumID"], "al1");
        assert!(json.get("coverArt").is_none(), "absent optionals stay absent");
        let again: TasteEvent = serde_json::from_value(json).unwrap();
        assert_eq!(again, event);
    }
}
