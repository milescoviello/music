//! Persists the queue so a relaunch resumes where you were (Swift
//! `PlaybackQueueStore`).
//!
//! In two files, because the queue is two very different things. The list -- every
//! track, the order, what it was started from -- can be tens of thousands of songs and
//! changes only when the queue is edited. Where it has got to -- the position, the
//! seconds into the track, the repeat mode -- changes on every track and every pause.
//! Written as one file, all of it was encoded and written for each of those: several
//! megabytes for a smart playlist of the whole library, every few minutes. Now the list
//! is written when its `list_id` differs from the one on disk, and the position always,
//! which is a few dozen bytes.
//!
//! The list is written first, and the position names the list it belongs to. A crash
//! between the two leaves a position for the previous list; on loading, that position
//! is found again in the new list by the current song's id, which is as close as it can
//! be got.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dates::Date;
use crate::models::Song;
use crate::queue::{PlaybackQueue, QueueSnapshot};
use crate::stations::Station;

/// Everything kept with the tracks: what changes only when the list does.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedList {
    id: String,
    tracks: Vec<Song>,
    order: Vec<usize>,
    is_shuffled: bool,
    source_description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_added_track_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    station: Option<Station>,
    /// Optional: lists saved before it read as "nothing added".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_count: Option<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedPosition {
    list_id: String,
    position: usize,
    /// To find the position again if the list on disk is not the one it was saved
    /// with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_id: Option<String>,
    repeat_mode: crate::models::RepeatMode,
    position_seconds: f64,
    saved_at: Date,
}

pub struct PlaybackQueueStore {
    directory: PathBuf,
    /// Where the whole queue used to be written. Read when the two files are not there
    /// yet, so the queue survives the update, and deleted once they are.
    legacy: Option<PathBuf>,
    /// The list on disk, so an unchanged one is not written again.
    written_list_id: Option<String>,
}

impl PlaybackQueueStore {
    pub fn new(directory: impl AsRef<Path>, legacy: Option<PathBuf>) -> Self {
        Self {
            directory: directory.as_ref().into(),
            legacy,
            written_list_id: None,
        }
    }

    fn list_url(&self) -> PathBuf {
        self.directory.join("queue-list.json")
    }

    fn position_url(&self) -> PathBuf {
        self.directory.join("queue-position.json")
    }

    pub fn load(&mut self) -> Option<QueueSnapshot> {
        let list_data = std::fs::read(self.list_url()).ok()?;
        let list: SavedList = serde_json::from_slice(&list_data).ok()?;

        let saved: Option<SavedPosition> = std::fs::read(self.position_url())
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok());

        let mut queue = PlaybackQueue {
            tracks: list.tracks,
            order: list.order,
            position: 0,
            repeat_mode: saved.as_ref().map(|s| s.repeat_mode).unwrap_or_default(),
            is_shuffled: list.is_shuffled,
            source_description: list.source_description,
            last_added_track_index: list.last_added_track_index,
            station: list.station,
            base_count: list.base_count,
        };
        // Whether the saved position still points at the track it was saved on.
        let mut is_same_track = false;
        if let Some(saved) = &saved {
            if saved.list_id == list.id {
                queue.position = saved.position;
                is_same_track = true;
            } else if let Some(current_id) = &saved.current_id {
                if let Some(index) = queue
                    .order
                    .iter()
                    .position(|&t| queue.tracks.get(t).map_or(false, |s| s.id == *current_id))
                {
                    queue.position = index;
                    is_same_track = true;
                }
            }
        }
        queue.position = queue.position.min(queue.order.len().saturating_sub(1));
        self.written_list_id = Some(list.id);

        Some(QueueSnapshot {
            queue,
            // Seconds into a track only mean something for the track they were saved for.
            position_seconds: if is_same_track {
                saved.as_ref().map(|s| s.position_seconds).unwrap_or(0.0)
            } else {
                0.0
            },
            saved_at: saved.map(|s| s.saved_at).unwrap_or_else(Date::distant_past),
        })
    }

    fn load_legacy(&self) -> Option<QueueSnapshot> {
        let legacy = self.legacy.as_ref()?;
        let data = std::fs::read(legacy).ok()?;
        serde_json::from_slice(&data).ok()
    }

    pub fn load_or_legacy(&mut self) -> Option<QueueSnapshot> {
        match self.load() {
            Some(snapshot) => Some(snapshot),
            None => self.load_legacy(),
        }
    }

    pub fn save(&mut self, snapshot: &QueueSnapshot) {
        let queue = &snapshot.queue;
        if self.written_list_id.as_deref() != Some(queue.list_id().as_str()) {
            let list = SavedList {
                id: queue.list_id(),
                tracks: queue.tracks.clone(),
                order: queue.order.clone(),
                is_shuffled: queue.is_shuffled,
                source_description: queue.source_description.clone(),
                last_added_track_index: queue.last_added_track_index,
                station: queue.station.clone(),
                base_count: queue.base_count,
            };
            // Atomic: a crash mid-write must not leave a half-written queue.
            if write_atomic(&self.list_url(), &serde_json::to_vec(&list).unwrap_or_default()).is_err() {
                return;
            }
            self.written_list_id = Some(list.id);
        }

        let position = SavedPosition {
            list_id: queue.list_id(),
            position: queue.position,
            current_id: queue.current().map(|s| s.id.clone()),
            repeat_mode: queue.repeat_mode,
            position_seconds: snapshot.position_seconds,
            saved_at: snapshot.saved_at,
        };
        if write_atomic(&self.position_url(), &serde_json::to_vec(&position).unwrap_or_default()).is_err() {
            return;
        }

        if let Some(legacy) = &self.legacy {
            let _ = std::fs::remove_file(legacy);
        }
    }

    pub fn clear(&mut self) {
        for url in [self.list_url(), self.position_url()]
            .into_iter()
            .chain(self.legacy.iter().cloned())
        {
            let _ = std::fs::remove_file(url);
        }
        self.written_list_id = None;
    }
}

/// Writes to a temp file and renames, as Swift's `.atomic` write does.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{RepeatMode, song};

    fn songs(count: usize) -> Vec<Song> {
        (1..=count)
            .map(|index| song(&format!("s{}", index), &format!("Track {}", index)))
            .collect()
    }

    fn directory() -> PathBuf {
        let url = std::env::temp_dir().join(format!("queue-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&url).unwrap();
        url
    }

    #[test]
    fn the_list_id_changes_with_the_list_and_not_with_the_position() {
        let mut queue = PlaybackQueue::make(songs(5), 0, false, "Album", RepeatMode::Off, None, None);
        let made = queue.list_id();

        let _ = queue.advance();
        queue.jump(3);
        queue.repeat_mode = RepeatMode::All;
        assert_eq!(queue.list_id(), made);

        queue.append(vec![song("x", "X")]);
        let appended = queue.list_id();
        assert_ne!(appended, made);

        queue.move_in_queue(4, 1);
        assert_ne!(queue.list_id(), appended);

        let moved = queue.list_id();
        queue.shuffle(true, None);
        assert_ne!(queue.list_id(), moved);
    }

    #[test]
    fn a_saved_queue_comes_back_as_it_was() {
        let folder = directory();
        let mut queue = PlaybackQueue::make(songs(6), 3, true, "Glass Harbor", RepeatMode::Off, None, None);
        queue.repeat_mode = RepeatMode::All;
        queue.insert_next(vec![song("next", "Next")]);
        let saved_at = Date::from_unix(1_000_000.0);

        PlaybackQueueStore::new(&folder, None).save(&QueueSnapshot {
            queue: queue.clone(),
            position_seconds: 42.5,
            saved_at,
        });
        let restored = PlaybackQueueStore::new(&folder, None).load().expect("saved queue");

        let ids: Vec<&str> = restored.queue.tracks.iter().map(|s| s.id.as_str()).collect();
        let want: Vec<&str> = queue.tracks.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, want);
        assert_eq!(restored.queue.order, queue.order);
        assert_eq!(restored.queue.position, queue.position);
        assert_eq!(
            restored.queue.current().map(|s| s.id.as_str()),
            queue.current().map(|s| s.id.as_str())
        );
        assert_eq!(restored.queue.repeat_mode, RepeatMode::All);
        assert!(restored.queue.is_shuffled);
        assert_eq!(restored.queue.source_description, "Glass Harbor");
        assert_eq!(restored.queue.last_added_track_index, queue.last_added_track_index);
        assert_eq!(restored.queue.list_id(), queue.list_id());
        assert_eq!(restored.position_seconds, 42.5);
        assert_eq!(restored.saved_at, saved_at);
    }

    /// The point of the split: moving on a track writes the position and nothing else.
    #[test]
    fn an_unchanged_list_is_not_written_again() {
        let folder = directory();
        let mut store = PlaybackQueueStore::new(&folder, None);
        let mut queue = PlaybackQueue::make(songs(4), 0, false, "Album", RepeatMode::Off, None, None);
        store.save(&QueueSnapshot {
            queue: queue.clone(),
            position_seconds: 0.0,
            saved_at: Date::now(),
        });

        // Gone from disk: if the next save wrote it, it would be back.
        std::fs::remove_file(store.list_url()).unwrap();
        let _ = queue.advance();
        store.save(&QueueSnapshot {
            queue: queue.clone(),
            position_seconds: 12.0,
            saved_at: Date::now(),
        });
        assert!(!store.list_url().exists());
        assert!(store.position_url().exists());

        queue.append(vec![song("x", "X")]);
        store.save(&QueueSnapshot {
            queue,
            position_seconds: 12.0,
            saved_at: Date::now(),
        });
        assert!(store.list_url().exists());
    }

    /// The format before the split, read once, so an update does not lose the queue.
    #[test]
    fn a_queue_saved_in_the_old_single_file_is_restored_and_moved_over() {
        let folder = directory();
        let legacy = folder.join("queue.json");
        let mut queue = PlaybackQueue::make(songs(5), 2, false, "Album", RepeatMode::Off, None, None);
        queue.repeat_mode = RepeatMode::One;
        let old = QueueSnapshot {
            queue: queue.clone(),
            position_seconds: 30.0,
            saved_at: Date::from_unix(5.0),
        };
        std::fs::write(&legacy, serde_json::to_string(&old).unwrap()).unwrap();

        let mut store = PlaybackQueueStore::new(&folder, Some(legacy.clone()));
        let restored = store.load_or_legacy().expect("legacy queue");
        let ids: Vec<&str> = restored.queue.tracks.iter().map(|s| s.id.as_str()).collect();
        let want: Vec<&str> = queue.tracks.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, want);
        assert_eq!(restored.queue.current().map(|s| s.id.as_str()), Some("s3"));
        assert_eq!(restored.queue.repeat_mode, RepeatMode::One);
        assert_eq!(restored.position_seconds, 30.0);

        store.save(&restored);
        assert!(!legacy.exists());
        let mut again = PlaybackQueueStore::new(&folder, Some(legacy));
        let again = again.load().expect("migrated queue");
        assert_eq!(again.queue.current().map(|s| s.id.as_str()), Some("s3"));
        assert_eq!(again.position_seconds, 30.0);
    }

    /// A crash between writing the list and the position leaves the position of the list
    /// before. The track playing is found again by its id rather than by an index that
    /// now means something else.
    #[test]
    fn a_position_saved_with_an_earlier_list_finds_its_track_by_id() {
        let folder = directory();
        let mut queue = PlaybackQueue::make(songs(5), 2, false, "Album", RepeatMode::Off, None, None);
        PlaybackQueueStore::new(&folder, None).save(&QueueSnapshot {
            queue: queue.clone(),
            position_seconds: 20.0,
            saved_at: Date::now(),
        });
        let earlier_position = std::fs::read(PositionFile::path(&folder)).unwrap();

        // Two tracks put in before the one playing, then the earlier position put back.
        insert_before(&mut queue, &[song("a", "A"), song("b", "B")], 0);
        PlaybackQueueStore::new(&folder, None).save(&QueueSnapshot {
            queue: queue.clone(),
            position_seconds: 20.0,
            saved_at: Date::now(),
        });
        std::fs::write(PositionFile::path(&folder), earlier_position).unwrap();

        let restored = PlaybackQueueStore::new(&folder, None).load().expect("queue");
        assert_eq!(restored.queue.current().map(|s| s.id.as_str()), Some("s3"));
        assert_eq!(restored.position_seconds, 20.0);
    }

    struct PositionFile;
    impl PositionFile {
        fn path(folder: &Path) -> PathBuf {
            folder.join("queue-position.json")
        }
    }

    /// Puts songs in ahead of an order index, the way no menu does, to move the current
    /// track's index without changing which track it is (the Swift test's private
    /// extension).
    fn insert_before(queue: &mut PlaybackQueue, songs: &[Song], order_index: usize) {
        let start = queue.tracks.len();
        queue.tracks.extend_from_slice(songs);
        queue.order.splice(order_index..order_index, start..queue.tracks.len());
        if order_index <= queue.position {
            queue.position += songs.len();
        }
    }
}
