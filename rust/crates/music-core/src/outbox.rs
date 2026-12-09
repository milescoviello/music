//! What is owed to the server: plays, stars, ratings, resume positions and playlist edits
//! made while it did not answer, sent when it does. (Swift: `ServerOutbox`.)
//!
//! One JSON file per item in `Outbox/`, named `<12-digit seconds>-<uuid>.json` so a plain
//! sort is the order they were made in -- the same files and fields as the Swift apps, so
//! anything still owed at the switch is sent by the Rust app.
//!
//! - A star, a rating or a bookmark replaces whatever is still waiting for the same thing:
//!   a star and the unstar straight after it must not race.
//! - A play sent once whose answer was lost is checked before sending again: the server
//!   cannot tell a repeat and would count it twice.
//! - One the server refuses (a song since deleted) does not hold up the rest; an unanswered
//!   one stops the flush, since everything after it would fail the same way. Forty tries
//!   and it is given up, on record.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::download_catalog::SwiftDate;
use crate::subsonic::{ClientError, StarKind, SubsonicClient};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Scrobble,
    Star,
    Unstar,
    Rating,
    Bookmark,
    PlaylistAdd,
    PlaylistRemove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<Kind>,
    #[serde(rename = "songID")]
    pub song_id: String,
    pub listened_at: SwiftDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconfirmed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempts: Option<i64>,
}

impl Pending {
    pub fn new(kind: Kind, song_id: &str, listened_at: SwiftDate) -> Self {
        Pending {
            kind: Some(kind),
            song_id: song_id.to_string(),
            listened_at,
            target: None,
            rating: None,
            position_ms: None,
            unconfirmed: None,
            index: None,
            attempts: Some(0),
        }
    }

    /// Older files have no kind: they are plays.
    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or(Kind::Scrobble)
    }

    pub fn attempts(&self) -> i64 {
        self.attempts.unwrap_or(0)
    }
}

/// "3 plays and 1 favourite or rating waiting to sync", or `None` when nothing waits.
pub fn waiting_text(counts: &BTreeMap<Kind, usize>) -> Option<String> {
    let count = |kinds: &[Kind]| kinds.iter().map(|k| counts.get(k).copied().unwrap_or(0)).sum::<usize>();
    let parts: Vec<String> = [
        (count(&[Kind::Scrobble]), "play", "plays"),
        (
            count(&[Kind::Star, Kind::Unstar, Kind::Rating]),
            "favourite or rating",
            "favourites and ratings",
        ),
        (
            count(&[Kind::PlaylistAdd, Kind::PlaylistRemove]),
            "playlist change",
            "playlist changes",
        ),
        (count(&[Kind::Bookmark]), "resume position", "resume positions"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
    .collect();
    if parts.is_empty() {
        return None;
    }
    let list = if parts.len() == 1 {
        parts[0].clone()
    } else {
        format!("{} and {}", parts[..parts.len() - 1].join(", "), parts[parts.len() - 1])
    };
    Some(format!("{list} waiting to sync"))
}

const MAXIMUM_ATTEMPTS: i64 = 40;

pub struct ServerOutbox {
    directory: PathBuf,
    flushing: Mutex<bool>,
    log: Box<dyn Fn(&str) + Send + Sync>,
}

impl ServerOutbox {
    pub fn new(directory: PathBuf, log: impl Fn(&str) + Send + Sync + 'static) -> Self {
        let _ = std::fs::create_dir_all(&directory);
        ServerOutbox {
            directory,
            flushing: Mutex::new(false),
            log: Box::new(log),
        }
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        files
    }

    fn read(path: &Path) -> Option<Pending> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn count(&self) -> usize {
        self.files().len()
    }

    pub fn summary(&self) -> BTreeMap<Kind, usize> {
        let mut result = BTreeMap::new();
        for file in self.files() {
            if let Some(p) = Self::read(&file) {
                *result.entry(p.kind()).or_insert(0) += 1;
            }
        }
        result
    }

    fn write(&self, pending: &Pending) {
        let stamp = format!("{:012}", pending.listened_at.unix() as i64);
        let name = format!("{stamp}-{}.json", uuid::Uuid::new_v4().to_string().to_uppercase());
        let Ok(data) = serde_json::to_vec(pending) else {
            return;
        };
        let path = self.directory.join(&name);
        let temporary = self.directory.join(format!(".{name}.new"));
        if std::fs::write(&temporary, data).is_ok() {
            let _ = std::fs::rename(&temporary, &path);
        }
        let note = if pending.unconfirmed == Some(true) {
            ", sent once but unanswered"
        } else {
            ""
        };
        (self.log)(&format!("waiting to send: {:?} of {}{note}", pending.kind(), pending.song_id).to_lowercase());
    }

    pub fn enqueue_play(&self, song_id: &str, listened_at: SwiftDate, unconfirmed: bool) {
        let mut p = Pending::new(Kind::Scrobble, song_id, listened_at);
        if unconfirmed {
            p.unconfirmed = Some(true);
        }
        self.write(&p);
    }

    pub fn enqueue_star(&self, id: &str, target: &str, starred: bool) {
        self.discard(id, &[Kind::Star, Kind::Unstar]);
        let mut p = Pending::new(if starred { Kind::Star } else { Kind::Unstar }, id, SwiftDate::now());
        p.target = Some(target.to_string());
        self.write(&p);
    }

    pub fn enqueue_rating(&self, id: &str, rating: i64) {
        self.discard(id, &[Kind::Rating]);
        let mut p = Pending::new(Kind::Rating, id, SwiftDate::now());
        p.rating = Some(rating);
        self.write(&p);
    }

    pub fn enqueue_bookmark(&self, id: &str, position_ms: Option<i64>) {
        self.discard(id, &[Kind::Bookmark]);
        let mut p = Pending::new(Kind::Bookmark, id, SwiftDate::now());
        p.position_ms = position_ms;
        self.write(&p);
    }

    pub fn enqueue_playlist_add(&self, song_ids: &[String], playlist_id: &str) {
        for id in song_ids {
            let mut p = Pending::new(Kind::PlaylistAdd, id, SwiftDate::now());
            p.target = Some(playlist_id.to_string());
            self.write(&p);
        }
    }

    pub fn enqueue_playlist_remove(&self, song_id: &str, shown_at: i64, playlist_id: &str) {
        let mut p = Pending::new(Kind::PlaylistRemove, song_id, SwiftDate::now());
        p.target = Some(playlist_id.to_string());
        p.index = Some(shown_at);
        self.write(&p);
    }

    pub fn has_playlist_edits(&self) -> bool {
        self.files()
            .iter()
            .filter_map(|f| Self::read(f))
            .any(|p| matches!(p.kind(), Kind::PlaylistAdd | Kind::PlaylistRemove))
    }

    pub fn discard(&self, id: &str, kinds: &[Kind]) {
        let kinds: HashSet<Kind> = kinds.iter().copied().collect();
        for file in self.files() {
            if let Some(p) = Self::read(&file)
                && p.song_id == id
                && kinds.contains(&p.kind())
            {
                let _ = std::fs::remove_file(&file);
            }
        }
    }

    /// Sends what is owed, oldest first. Returns how many went. One flush at a time: two
    /// together each read the same files and sent them both.
    pub async fn flush(&self, client: &SubsonicClient) -> usize {
        {
            let mut busy = self.flushing.lock().unwrap();
            if *busy {
                return 0;
            }
            *busy = true;
        }
        let mut sent = 0;
        for file in self.files() {
            let Some(mut pending) = Self::read(&file) else {
                // Undecodable: deleted rather than block the queue behind it.
                let _ = std::fs::remove_file(&file);
                continue;
            };
            let result = async {
                if pending.unconfirmed == Some(true) && self.is_on_server(&pending, client).await? {
                    (self.log)(
                        &format!(
                            "{:?} of {} was on the server already; not sent again",
                            pending.kind(),
                            pending.song_id
                        )
                        .to_lowercase(),
                    );
                    return Ok(());
                }
                Self::submit(&pending, client).await
            }
            .await;
            match result {
                Ok(()) => {
                    let _ = std::fs::remove_file(&file);
                    sent += 1;
                }
                Err(error) => {
                    pending.attempts = Some(pending.attempts() + 1);
                    if pending.kind() == Kind::Scrobble && error.is_unanswered() {
                        pending.unconfirmed = Some(true);
                    }
                    if pending.attempts() >= MAXIMUM_ATTEMPTS {
                        (self.log)(
                            &format!(
                                "gave up on {:?} of {} after {} tries: {error}",
                                pending.kind(),
                                pending.song_id,
                                pending.attempts()
                            )
                            .to_lowercase(),
                        );
                        let _ = std::fs::remove_file(&file);
                    } else if let Ok(data) = serde_json::to_vec(&pending) {
                        let _ = std::fs::write(&file, data);
                    }
                    // Refused, not unreachable: the server is there, carry on.
                    if matches!(error, ClientError::Rejected(_)) {
                        continue;
                    }
                    break;
                }
            }
        }
        if sent > 0 {
            (self.log)(&format!("sent {sent} that were waiting"));
        }
        *self.flushing.lock().unwrap() = false;
        sent
    }

    async fn is_on_server(&self, pending: &Pending, client: &SubsonicClient) -> Result<bool, ClientError> {
        if pending.kind() != Kind::Scrobble {
            return Ok(false);
        }
        let song = client.song(&pending.song_id).await?;
        Ok(song
            .last_played_at()
            .is_some_and(|played| (played.timestamp() as f64 - pending.listened_at.unix()).abs() < 2.0))
    }

    async fn submit(pending: &Pending, client: &SubsonicClient) -> Result<(), ClientError> {
        let star_kind = || match pending.target.as_deref() {
            Some("album") => StarKind::Album,
            Some("artist") => StarKind::Artist,
            _ => StarKind::Song,
        };
        match pending.kind() {
            Kind::Scrobble => {
                client
                    .scrobble(
                        &pending.song_id,
                        true,
                        Some((pending.listened_at.unix() * 1000.0) as i64),
                    )
                    .await
            }
            Kind::Star => client.star(&pending.song_id, star_kind()).await,
            Kind::Unstar => client.unstar(&pending.song_id, star_kind()).await,
            Kind::Rating => client.set_rating(&pending.song_id, pending.rating.unwrap_or(0)).await,
            Kind::Bookmark => match pending.position_ms {
                Some(position) => client.create_bookmark(&pending.song_id, position, None).await,
                None => client.delete_bookmark(&pending.song_id).await,
            },
            Kind::PlaylistAdd => {
                let Some(playlist) = pending.target.as_deref() else {
                    return Ok(());
                };
                let present = client.playlist_detail(playlist).await?;
                if present.songs().iter().any(|s| s.id == pending.song_id) {
                    return Ok(());
                }
                client
                    .add_to_playlist(playlist, std::slice::from_ref(&pending.song_id))
                    .await
            }
            Kind::PlaylistRemove => {
                let Some(playlist) = pending.target.as_deref() else {
                    return Ok(());
                };
                let detail = client.playlist_detail(playlist).await?;
                let shown = pending.index.unwrap_or(0);
                let position = detail
                    .songs()
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.id == pending.song_id)
                    .map(|(i, _)| i as i64)
                    .min_by_key(|i| (i - shown).abs());
                match position {
                    Some(p) => client.remove_from_playlist(playlist, &[p]).await,
                    None => Ok(()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_replaces_the_one_still_waiting_and_files_sort_by_time() {
        let dir = std::env::temp_dir().join(format!("outbox-{}", uuid::Uuid::new_v4()));
        let outbox = ServerOutbox::new(dir.clone(), |_| {});
        outbox.enqueue_play("s1", SwiftDate(800_000_000.0), false);
        outbox.enqueue_star("s1", "song", true);
        outbox.enqueue_star("s1", "song", false);
        let summary = outbox.summary();
        assert_eq!(summary.get(&Kind::Unstar), Some(&1));
        assert_eq!(summary.get(&Kind::Star), None);
        assert_eq!(
            waiting_text(&summary).as_deref(),
            Some("1 play and 1 favourite or rating waiting to sync")
        );
        let first = outbox.files().first().cloned().unwrap();
        assert_eq!(
            ServerOutbox::read(&first).unwrap().kind(),
            Kind::Scrobble,
            "the oldest first"
        );
    }

    #[test]
    fn reads_the_swift_files() {
        let p: Pending =
            serde_json::from_str(r#"{"songID":"s9","listenedAt":816970760.5,"unconfirmed":true}"#).unwrap();
        assert_eq!(p.kind(), Kind::Scrobble);
        assert_eq!(p.unconfirmed, Some(true));
        let star: Pending =
            serde_json::from_str(r#"{"kind":"playlistAdd","songID":"s9","listenedAt":1,"target":"pl","attempts":3}"#)
                .unwrap();
        assert_eq!(star.kind(), Kind::PlaylistAdd);
        assert_eq!(star.attempts(), 3);
    }
}
