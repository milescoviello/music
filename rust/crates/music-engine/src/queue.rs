use serde::{Deserialize, Serialize};

use crate::models::{RepeatMode, Song};
use crate::stations::Station;

mod flow;
mod ordering;

pub type Ordering<'a> = Option<&'a dyn Fn(&[usize], &[Song]) -> Vec<usize>>;

/// `list_id` changes exactly when the list does, never for `position` or `repeat_mode`, and is the same
/// after a save and a load: the store and the sync both compare it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct PlaybackQueue {
    pub tracks: Vec<Song>,
    pub order: Vec<usize>,
    pub position: usize,
    pub repeat_mode: RepeatMode,
    pub is_shuffled: bool,
    pub source_description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_added_track_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<Station>,
    /// Those at this index and above were added after the queue began, which is what lets shuffling leave
    /// them where they were put.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_count: Option<usize>,
}

impl PartialEq for PlaybackQueue {
    fn eq(&self, other: &Self) -> bool {
        self.tracks == other.tracks
            && self.order == other.order
            && self.position == other.position
            && self.repeat_mode == other.repeat_mode
            && self.is_shuffled == other.is_shuffled
            && self.source_description == other.source_description
            && self.last_added_track_index == other.last_added_track_index
            && self.station == other.station
            && self.base_count == other.base_count
    }
}

impl PlaybackQueue {
    /// Shuffle starts on a random track: keeping the one at `starting_at` made every shuffle begin with
    /// track 1. Turning shuffle on during playback keeps the current track (`shuffle`).
    pub fn make(
        tracks: Vec<Song>,
        starting_at: usize,
        shuffled: bool,
        source: &str,
        repeat_mode: RepeatMode,
        station: Option<Station>,
        ordering: Ordering<'_>,
    ) -> Self {
        let mut queue = Self {
            order: (0..tracks.len()).collect(),
            position: if starting_at < tracks.len() { starting_at } else { 0 },
            repeat_mode,
            is_shuffled: false,
            source_description: source.into(),
            station,
            base_count: Some(tracks.len()),
            tracks,
            ..Self::default()
        };
        if shuffled {
            queue.shuffle(false, ordering);
        }
        queue
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn list_id(&self) -> String {
        use sha2::{Digest, Sha256};
        #[derive(Serialize)]
        struct List<'a> {
            tracks: &'a [Song],
            order: &'a [usize],
            is_shuffled: bool,
            source_description: &'a str,
            last_added_track_index: Option<usize>,
            station: Option<&'a Station>,
            base_count: Option<usize>,
        }
        let list = List {
            tracks: &self.tracks,
            order: &self.order,
            is_shuffled: self.is_shuffled,
            source_description: &self.source_description,
            last_added_track_index: self.last_added_track_index,
            station: self.station.as_ref(),
            base_count: self.base_count,
        };
        let digest = Sha256::digest(serde_json::to_string(&list).unwrap_or_default());
        let hex = hex(&digest);
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }

    pub fn current(&self) -> Option<&Song> {
        let index = *self.order.get(self.position)?;
        self.tracks.get(index)
    }

    pub fn upcoming(&self, count: usize) -> Vec<Song> {
        if self.order.is_empty() {
            return Vec::new();
        }
        let start = self.position + 1;
        if start >= self.order.len() {
            return Vec::new();
        }
        let end = (start + count).min(self.order.len());
        self.order[start..end]
            .iter()
            .filter_map(|&i| self.tracks.get(i).cloned())
            .collect()
    }

    /// Without building them: checked four times a second, on queues of 28,000.
    pub fn up_next_count(&self) -> usize {
        self.order.len().saturating_sub(self.position + 1)
    }

    pub fn has_up_next(&self) -> bool {
        self.up_next_count() > 0
    }

    pub fn up_next(&self) -> Vec<Song> {
        self.upcoming(self.up_next_count())
    }

    pub fn remaining_after_current(&self) -> usize {
        self.order.len().saturating_sub(self.position + 1)
    }

    pub fn earlier(&self) -> Vec<Song> {
        if self.position > 0 && self.position <= self.order.len() {
            return self.order[..self.position]
                .iter()
                .filter_map(|&i| self.tracks.get(i).cloned())
                .collect();
        }
        Vec::new()
    }

    /// Offered only once something added is still to come: before that, "after the last one added" means
    /// nothing.
    pub fn can_add_to_up_next(&self) -> bool {
        self.up_next_insertion_point().is_some()
    }

    fn up_next_insertion_point(&self) -> Option<usize> {
        let last = self.last_added_track_index?;
        let order_index = self.order.iter().position(|&i| i == last)?;
        if order_index >= self.position {
            Some(order_index)
        } else {
            None
        }
    }

    fn added_up_next(&self) -> Vec<usize> {
        let base = self.base_count.unwrap_or(self.tracks.len());
        if !self.order.indices().contains(&self.position) {
            return Vec::new();
        }
        self.order[self.position + 1..]
            .iter()
            .take_while(|&&i| i >= base)
            .copied()
            .collect()
    }

    /// Lists can hold both libraries' copies of a song, under two ids, and played it twice. The same id
    /// twice is kept: a playlist that repeats a song means to.
    pub fn one_copy_each(songs: &[Song], index: usize) -> (Vec<Song>, usize) {
        let mut first_by_recording: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut kept: Vec<Song> = Vec::new();
        let mut placed: Vec<usize> = Vec::new();
        for song in songs {
            let recording = crate::models::recording_key(song);
            if let Some(&first) = first_by_recording.get(&recording)
                && kept[first].id != song.id
                && crate::models::is_same_recording(&kept[first], song)
            {
                placed.push(first);
                continue;
            }
            first_by_recording.entry(recording).or_insert(kept.len());
            placed.push(kept.len());
            kept.push(song.clone());
        }
        (kept, placed.get(index).copied().unwrap_or(0))
    }

    pub fn advance(&mut self) -> bool {
        if self.order.is_empty() {
            return false;
        }
        match self.repeat_mode {
            RepeatMode::One => true,
            RepeatMode::Off => {
                if self.position + 1 < self.order.len() {
                    self.position += 1;
                    true
                } else {
                    false
                }
            }
            RepeatMode::All => {
                self.position = (self.position + 1) % self.order.len();
                true
            }
        }
    }

    pub fn rewind(&mut self) -> bool {
        if self.order.is_empty() {
            return false;
        }
        if self.position > 0 {
            self.position -= 1;
            return true;
        }
        if self.repeat_mode == RepeatMode::All {
            self.position = self.order.len() - 1;
            return true;
        }
        false
    }

    /// The first place after the current one, not the first in the queue: a song queued twice sent the
    /// position back to the earlier copy, and everything between played again.
    pub fn order_index_following(&self, song_id: &str) -> Option<usize> {
        let matches = |index: usize| {
            self.order
                .get(index)
                .is_some_and(|&t| self.tracks.get(t).is_some_and(|s| s.id == song_id))
        };
        let after = if self.order.indices().contains(&self.position) {
            self.position + 1
        } else {
            0
        };
        (after..self.order.len())
            .find(|&i| matches(i))
            .or_else(|| (0..after.min(self.order.len())).find(|&i| matches(i)))
    }

    pub fn jump(&mut self, to: usize) {
        if self.order.indices().contains(&to) {
            self.position = to;
        }
    }

    /// What was added before stays the place Add to Up Next goes on from: these went in ahead of it.
    pub fn insert_next(&mut self, songs: Vec<Song>) {
        let pending = self
            .up_next_insertion_point()
            .map(|order_index| self.order[order_index]);
        self.insert(songs, self.position);
        if let Some(pending) = pending {
            self.last_added_track_index = Some(pending);
        }
    }

    pub fn add_to_up_next(&mut self, songs: Vec<Song>) {
        let at = self.up_next_insertion_point().unwrap_or(self.position);
        self.insert(songs, at);
    }

    /// Not an addition for Add to Up Next's purposes: that would send the next one to the end as well.
    pub fn append(&mut self, songs: Vec<Song>) {
        if songs.is_empty() {
            return;
        }
        let insert_at = self.tracks.len();
        self.tracks.extend(songs);
        self.order.extend(insert_at..self.tracks.len());
    }

    fn insert(&mut self, songs: Vec<Song>, after_order_index: usize) {
        if songs.is_empty() {
            return;
        }
        let insert_at = self.tracks.len();
        self.tracks.extend(songs);
        let new_indices: Vec<usize> = (insert_at..self.tracks.len()).collect();
        let at = (after_order_index + 1).min(self.order.len());
        self.order.splice(at..at, new_indices.iter().copied());
        // A Guest DJ's picks can go in ahead of the track playing, by a place the queue has moved past.
        if at <= self.position && self.order.len() > new_indices.len() {
            self.position += new_indices.len();
        }
        self.last_added_track_index = new_indices.last().copied();
    }

    pub fn insert_picks(&mut self, songs: Vec<Song>, after_order_index: usize) {
        let yours = self.last_added_track_index;
        self.insert(songs, after_order_index);
        self.last_added_track_index = yours;
    }

    pub fn remove_upcoming(&mut self, ids: &std::collections::HashSet<String>) {
        if ids.is_empty() {
            return;
        }
        if self.order.len() <= self.position + 1 {
            return;
        }
        for index in (self.position + 1..self.order.len()).rev() {
            let remove = self
                .order
                .get(index)
                .and_then(|&t| self.tracks.get(t))
                .is_some_and(|song| ids.contains(song.id.as_str()));
            if remove {
                self.remove_at_order_index(index);
            }
        }
    }

    pub fn clear_all_but_current(&mut self) {
        match self.current().cloned() {
            Some(current) => {
                self.tracks = vec![current];
                self.order = vec![0];
                self.position = 0;
                self.is_shuffled = false;
                self.last_added_track_index = None;
                self.base_count = Some(1);
            }
            None => {
                let repeat = self.repeat_mode;
                *self = Self {
                    repeat_mode: repeat,
                    ..Self::default()
                };
            }
        }
    }

    pub fn remove_at_order_index(&mut self, index: usize) {
        let Some(&track_index) = self.order.get(index) else {
            return;
        };
        self.order.remove(index);

        // Out of `tracks` as well: `unshuffle` rebuilds the order from it, and brought every removed song back.
        if track_index >= self.tracks.len() {
            return;
        }
        self.tracks.remove(track_index);
        if let Some(base) = self.base_count
            && track_index < base
        {
            self.base_count = Some(base - 1);
        }

        for value in self.order.iter_mut() {
            if *value > track_index {
                *value -= 1;
            }
        }
        if let Some(last) = self.last_added_track_index {
            self.last_added_track_index = if last == track_index {
                None
            } else if last > track_index {
                Some(last - 1)
            } else {
                Some(last)
            };
        }

        if index < self.position {
            self.position -= 1;
        }
        self.position = self.position.min(self.order.len().saturating_sub(1));
    }

    /// `destination` counts the slots before the row is lifted out, as SwiftUI's `onMove` does.
    pub fn move_in_queue(&mut self, source: usize, destination: usize) {
        let Some(&value) = self.order.get(source) else {
            return;
        };
        let playing = self.order.get(self.position).copied();
        self.order.remove(source);
        let insert_at = if destination > source {
            destination - 1
        } else {
            destination
        };
        let insert_at = insert_at.min(self.order.len());
        self.order.insert(insert_at, value);
        if let Some(playing) = playing
            && let Some(index) = self.order.iter().position(|&v| v == playing)
        {
            self.position = index;
        }
    }
}

trait Indices {
    fn indices(&self) -> std::ops::Range<usize>;
}
impl Indices for Vec<usize> {
    fn indices(&self) -> std::ops::Range<usize> {
        0..self.len()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub queue: PlaybackQueue,
    pub position_seconds: f64,
    pub saved_at: crate::dates::Date,
}

#[cfg(test)]
mod invariant_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod up_next_tests;
