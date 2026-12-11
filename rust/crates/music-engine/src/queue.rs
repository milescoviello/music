//! The logical queue, independent of any player (App/Core/PlaybackQueue.swift).
//!
//! Shuffle is stored as a **permutation** rather than a shuffled copy of the array.
//! That makes un-shuffling exact, keeps "Up Next" stable across toggles, and keeps
//! the snapshot small.

use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

use crate::models::{RepeatMode, Song};
use crate::stations::Station;

/// How a shuffle orders the indices it is given: `SmartShuffle`, when that is the
/// setting. `None` is the plain random shuffle.
pub type Ordering<'a> = Option<&'a dyn Fn(&[usize], &[Song]) -> Vec<usize>>;

/// The queue itself. `list_id` is Swift's `listID`: a value that changes whenever the
/// list does -- the tracks, their order, or anything kept with them -- and never for
/// `position` or `repeat_mode`. Swift regenerates a random UUID on each change; here it
/// is a hash of the list's contents, which changes exactly when the contents do and is
/// the same after a save/load round trip. The store and the sync both compare it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct PlaybackQueue {
    /// Always the original, unshuffled order.
    pub tracks: Vec<Song>,
    /// A permutation of indices into `tracks`; the identity when unshuffled.
    pub order: Vec<usize>,
    /// Index into `order`, not into `tracks`.
    pub position: usize,
    pub repeat_mode: RepeatMode,
    pub is_shuffled: bool,
    /// "Glass Harbor", "Road Trip" -- shown in the player as the source of the queue.
    pub source_description: String,
    /// Index into `tracks` of the last song put in with Play Next or Add to Up Next:
    /// where the next Add to Up Next goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_added_track_index: Option<usize>,
    /// Set when the queue is a station, which tops itself up as it plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<Station>,
    /// How many of `tracks` the queue was started with: the album or playlist itself.
    /// Those at this index and above were added after -- Play Next, Add to Up Next, Add
    /// to Queue, picks -- which is what lets shuffling leave them where they were put.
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
    /// Swift's `make`: the queue starting at `index`, shuffled or not.
    ///
    /// `keepingCurrent: false` on purpose. Pressing Shuffle should start on a random
    /// track; keeping the current one pinned it to position 0, so shuffle always began
    /// with track 1 and only the rest was random. Toggling shuffle *during* playback is
    /// the opposite case and still keeps the current track -- see `shuffle`.
    pub fn make(
        tracks: Vec<Song>,
        starting_at: usize,
        shuffled: bool,
        source: &str,
        repeat_mode: RepeatMode,
        station: Option<Station>,
        ordering: Ordering<'_>,
    ) -> Self {
        // Swift: `queue.position = queue.order.firstIndex(of: index) ?? 0` -- the
        // identity order, so `starting_at` is the position when it is in range, and 0
        // when it is not.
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

    /// The change key: what makes the list news (Swift `listID`).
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
        // Shaped like a UUID so anything reading it as one keeps working.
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

    /// How many tracks follow the current one -- without building them, which for a
    /// 28,000-track queue is what made checking it four times a second expensive.
    pub fn up_next_count(&self) -> usize {
        self.order.len().saturating_sub(self.position + 1)
    }

    pub fn has_up_next(&self) -> bool {
        self.up_next_count() > 0
    }

    /// Everything after the current track, for the queue view.
    pub fn up_next(&self) -> Vec<Song> {
        self.upcoming(self.up_next_count())
    }

    /// Tracks left after the current one, station top-ups watch this (Swift's
    /// `order.count - (position + 1)`).
    pub fn remaining_after_current(&self) -> usize {
        self.order.len().saturating_sub(self.position + 1)
    }

    /// What already played, oldest first: the queue view's Earlier tab.
    pub fn earlier(&self) -> Vec<Song> {
        if self.position > 0 && self.position <= self.order.len() {
            return self.order[..self.position]
                .iter()
                .filter_map(|&i| self.tracks.get(i).cloned())
                .collect();
        }
        Vec::new()
    }

    /// Plexamp offers Add to Up Next only once something has been added and is still to
    /// come: before that, "after the last thing you added" means nothing.
    pub fn can_add_to_up_next(&self) -> bool {
        self.up_next_insertion_point().is_some()
    }

    /// The order index after which Add to Up Next inserts, when there is one.
    fn up_next_insertion_point(&self) -> Option<usize> {
        let last = self.last_added_track_index?;
        let order_index = self.order.iter().position(|&i| i == last)?;
        if order_index >= self.position {
            Some(order_index)
        } else {
            None
        }
    }

    /// The songs added after the queue began that come straight after the track playing:
    /// what Play Next and Add to Up Next put there, in their order.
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

    /// With `keeping_current`, what was added to come next stays next, in its order, and
    /// everything else is shuffled behind it. Shuffling it in with the rest scattered
    /// songs chosen to play next across the whole queue.
    pub fn shuffle(&mut self, keeping_current: bool, ordering: Ordering<'_>) {
        if self.order.is_empty() {
            return;
        }
        let current_track_index = self.order.get(self.position).copied();
        if keeping_current && let Some(current) = current_track_index {
            let mut kept = vec![current];
            kept.extend(self.added_up_next());
            let kept_set: std::collections::HashSet<usize> = kept.iter().copied().collect();
            let rest: Vec<usize> = (0..self.tracks.len()).filter(|i| !kept_set.contains(i)).collect();
            let arranged = arrange(rest, &self.tracks, ordering);
            let mut order = kept;
            order.extend(arranged);
            self.order = order;
            self.position = 0;
            self.is_shuffled = true;
            return;
        }
        let all: Vec<usize> = (0..self.tracks.len()).collect();
        self.order = arrange(all, &self.tracks, ordering);
        self.position = 0;
        self.is_shuffled = true;
    }

    /// The songs still to come, after the one playing and what was added to come next, as
    /// song ids in their order: what Smooth Shuffle sends the sonic service to put in order.
    pub fn upcoming_shuffled_ids(&self) -> Vec<String> {
        if self.is_shuffled && self.order.indices().contains(&self.position) {
            let start = self.position + 1 + self.added_up_next().len();
            let tail = self.order.get(start..).unwrap_or_default();
            return tail
                .iter()
                .filter_map(|&i| self.tracks.get(i))
                .map(|s| s.id.clone())
                .collect();
        }
        Vec::new()
    }

    /// The songs still to come put in the order of `ids`, Smooth Shuffle's answer, which
    /// arrives a moment after the shuffle it reorders. Every one of them must be there, as
    /// many times as in the queue; anything else means the queue changed meanwhile, and
    /// nothing moves. True when it was applied.
    pub fn reorder_upcoming(&mut self, ids: &[String]) -> bool {
        if !self.is_shuffled || !self.order.indices().contains(&self.position) {
            return false;
        }
        let start = self.position + 1 + self.added_up_next().len();
        let upcoming = self.order.get(start..).unwrap_or_default();
        if ids.len() != upcoming.len() || upcoming.is_empty() {
            return false;
        }
        let mut waiting: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
        for &track_index in upcoming.iter().rev() {
            if let Some(song) = self.tracks.get(track_index) {
                waiting.entry(song.id.as_str()).or_default().push(track_index);
            }
        }
        let mut reordered: Vec<usize> = Vec::with_capacity(ids.len());
        for id in ids {
            match waiting.get_mut(id.as_str()).and_then(Vec::pop) {
                Some(track_index) => reordered.push(track_index),
                None => return false,
            }
        }
        self.order.truncate(start);
        self.order.extend(reordered);
        true
    }

    /// Back to the album's or playlist's own order from the track playing, with what was
    /// added to come next still straight after it. Rebuilt from the track order alone,
    /// those songs -- added last, so numbered last -- went to the very end.
    pub fn unshuffle(&mut self) {
        if !self.is_shuffled {
            return;
        }
        let current_track_index = self.order.get(self.position).copied().unwrap_or(0);
        let added = self.added_up_next();
        let added_set: std::collections::HashSet<usize> = added.iter().copied().collect();
        let mut rebuilt: Vec<usize> = (0..self.tracks.len()).filter(|i| !added_set.contains(i)).collect();
        let at = rebuilt.iter().position(|&i| i == current_track_index).unwrap_or(0);
        let insert_at = (at + 1).min(rebuilt.len());
        rebuilt.splice(insert_at..insert_at, added);
        self.order = rebuilt;
        self.position = at;
        self.is_shuffled = false;
    }

    /// `songs` with each recording once: a second copy of one -- the other library's,
    /// under another id (`Song::is_same_recording`) -- left out, and `index` moved with
    /// the song it pointed at, to the copy kept when it was the one left out. The same id
    /// twice is kept: a playlist that repeats a song means to.
    ///
    /// Lists can hold both copies: a starred song is starred in both libraries, a playlist
    /// or a smart one ("Recently Played") lists whichever copy was played, and playing one
    /// played the song twice, 50 minutes apart.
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

    /// Advances honouring the repeat mode. Returns false when the queue is done.
    pub fn advance(&mut self) -> bool {
        if self.order.is_empty() {
            return false;
        }
        match self.repeat_mode {
            RepeatMode::One => true, // same track; the player seeks to zero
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

    /// Where the player has got to when it moved on to `song_id` by itself: the first
    /// time the song comes up *after* the current track, wrapping round for repeat-all.
    ///
    /// Not simply its first place in the queue. A song in the queue twice -- a playlist
    /// that repeats one, or one added again with Play Next -- sent the position back to
    /// the earlier copy, and everything between the two played again.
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

    /// Plexamp's Play Next: straight after the current track, ahead of anything added
    /// before.
    ///
    /// The end of what was added before stays the place Add to Up Next goes next: these
    /// went in ahead of it, so it is still further down. Taking these as the last thing
    /// added put the next Add to Up Next ahead of the earlier additions.
    pub fn insert_next(&mut self, songs: Vec<Song>) {
        let pending = self
            .up_next_insertion_point()
            .map(|order_index| self.order[order_index]);
        self.insert(songs, self.position);
        if let Some(pending) = pending {
            self.last_added_track_index = Some(pending);
        }
    }

    /// Plexamp's Add to Up Next: after the last thing added, so a run of additions plays
    /// in the order it was made -- and straight after the current track when nothing
    /// added is still to come.
    pub fn add_to_up_next(&mut self, songs: Vec<Song>) {
        let at = self.up_next_insertion_point().unwrap_or(self.position);
        self.insert(songs, at);
    }

    /// Plexamp's Add to Queue: the very end. Deliberately not an "addition" for Add to
    /// Up Next's purposes -- that would push the next one to the end as well.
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
        // Put in ahead of the track playing -- a DJ's picks placed by a position the queue has
        // since moved past -- the playing track moved down with the rest: the position follows
        // it, or another song became the one playing.
        if at <= self.position && self.order.len() > new_indices.len() {
            self.position += new_indices.len();
        }
        self.last_added_track_index = new_indices.last().copied();
    }

    /// A Guest DJ's picks: placed where the DJ says, and not "additions" as far as Add to
    /// Up Next is concerned -- those are yours.
    pub fn insert_picks(&mut self, songs: Vec<Song>, after_order_index: usize) {
        let yours = self.last_added_track_index;
        self.insert(songs, after_order_index);
        self.last_added_track_index = yours;
    }

    /// Removes every upcoming occurrence of these songs -- a DJ's picks, when the DJ
    /// leaves. What already played, and what is playing, stay.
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

    /// Plexamp's Clear Play Queue: everything goes except the track playing, which plays on.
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

        // The track has to leave `tracks` as well, not just the running order.
        // `unshuffle()` rebuilds the order from `tracks`, so leaving it behind meant
        // every song removed from the queue came back the moment shuffle was switched
        // off. Found by a test, not by use.
        if track_index >= self.tracks.len() {
            return;
        }
        self.tracks.remove(track_index);
        // One fewer of the original songs, so what was added still starts where it did.
        if let Some(base) = self.base_count
            && track_index < base
        {
            self.base_count = Some(base - 1);
        }

        // Every remaining index above the removed one now points one slot too high.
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

    /// `destination` counts as SwiftUI's `onMove` does: the slot *before* the row is
    /// lifted out, so moving a row down one is `source + 2` and to the end is
    /// `order.count`. Both callers pass it that way -- the iPhone's drag and the Linux
    /// queue's Move Down -- and reading it as a slot *after* the lift put every row
    /// dragged down one place lower than where it was dropped.
    ///
    /// Whatever is playing stays playing: `position` follows its track if the move
    /// passes it, instead of pointing at whichever track lands in its slot.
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

fn arrange(mut indices: Vec<usize>, _tracks: &[Song], ordering: Ordering<'_>) -> Vec<usize> {
    match ordering {
        Some(ordering) => ordering(&indices, _tracks),
        None => {
            let mut rng = rand::rng();
            indices.shuffle(&mut rng);
            indices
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

/// A saved queue: the queue plus where we were in the current track. Also the format the
/// whole queue was once written in, as one file (Swift `QueueSnapshot`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub queue: PlaybackQueue,
    pub position_seconds: f64,
    pub saved_at: crate::dates::Date,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::song;

    pub(crate) fn songs(count: usize) -> Vec<Song> {
        (1..=count)
            .map(|index| song(&format!("s{}", index), &format!("Track {}", index)))
            .collect()
    }

    fn ids(queue: &PlaybackQueue) -> Vec<String> {
        queue.up_next().iter().map(|s| s.id.clone()).collect()
    }

    pub(crate) fn make(tracks: Vec<Song>, starting_at: usize, shuffled: bool, source: &str) -> PlaybackQueue {
        PlaybackQueue::make(tracks, starting_at, shuffled, source, RepeatMode::Off, None, None)
    }

    #[test]
    fn starts_at_the_requested_track() {
        let queue = make(songs(5), 2, false, "Album");
        assert_eq!(queue.current().unwrap().id, "s3");
        assert_eq!(queue.order, (0..5).collect::<Vec<_>>());
        assert!(!queue.is_shuffled);
    }

    /// The regression that shipped: `make(shuffled: true)` kept the current track pinned
    /// to position 0, so "Shuffle" always began with track 1 and only the tail was
    /// random. With enough tracks, always landing on the first one is not luck.
    #[test]
    fn shuffle_does_not_always_start_on_the_first_track() {
        let mut first_track_wins = 0;
        for _ in 0..80 {
            let queue = make(songs(20), 0, true, "Album");
            if queue.current().unwrap().id == "s1" {
                first_track_wins += 1;
            }
        }
        // Expected ~4 of 80 by chance; the bug produced exactly 80.
        assert!(first_track_wins < 25);
    }

    #[test]
    fn shuffle_is_a_permutation_so_nothing_is_lost_or_repeated() {
        let queue = make(songs(30), 0, true, "Album");
        assert_eq!(queue.order.len(), 30);
        let mut sorted = queue.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..30).collect::<Vec<_>>());
    }

    /// Unshuffling has to be exact, which is the whole reason the order is stored as a
    /// permutation rather than as a shuffled copy of the array.
    #[test]
    fn unshuffle_restores_original_order_and_keeps_the_current_track() {
        let mut queue = make(songs(12), 0, false, "Album");
        queue.shuffle(true, None);
        queue.position = 4;
        let playing = queue.current().unwrap().id.clone();

        queue.unshuffle();

        assert_eq!(queue.order, (0..12).collect::<Vec<_>>());
        assert!(!queue.is_shuffled);
        assert_eq!(queue.current().unwrap().id, playing);
    }

    #[test]
    fn toggle_shuffle_mid_playback_keeps_what_is_playing() {
        let mut queue = make(songs(15), 7, false, "Album");
        let playing = queue.current().unwrap().id.clone();
        queue.shuffle(true, None);
        assert_eq!(queue.current().unwrap().id, playing);
    }

    #[test]
    fn advance_stops_at_the_end_when_repeat_is_off() {
        let mut queue = make(songs(3), 2, false, "Album");
        queue.repeat_mode = RepeatMode::Off;
        assert!(!queue.advance());
    }

    #[test]
    fn advance_wraps_when_repeat_is_all() {
        let mut queue = make(songs(3), 2, false, "Album");
        queue.repeat_mode = RepeatMode::All;
        assert!(queue.advance());
        assert_eq!(queue.current().unwrap().id, "s1");
    }

    #[test]
    fn advance_stays_put_when_repeat_is_one() {
        let mut queue = make(songs(3), 1, false, "Album");
        queue.repeat_mode = RepeatMode::One;
        assert!(queue.advance());
        assert_eq!(queue.current().unwrap().id, "s2");
    }

    #[test]
    fn rewind_stops_at_the_start() {
        let mut queue = make(songs(3), 0, false, "Album");
        queue.repeat_mode = RepeatMode::Off;
        assert!(!queue.rewind());
    }

    #[test]
    fn insert_next_puts_songs_immediately_after_the_current_track() {
        let mut queue = make(songs(4), 0, false, "Album");
        queue.insert_next(vec![song("new", "New")]);
        assert!(queue.advance());
        assert_eq!(queue.current().unwrap().id, "new");
    }

    #[test]
    fn removing_the_current_track_leaves_a_valid_position() {
        let mut queue = make(songs(3), 1, false, "Album");
        queue.remove_at_order_index(1);
        assert_eq!(queue.tracks.len(), 2);
        assert_eq!(queue.order.len(), 2);
        // Whatever it points at, it must not be out of bounds.
        assert!(queue.current().is_some());
    }

    /// The bug this test was written for: `remove` dropped the song from the running
    /// order but not from `tracks`, and `unshuffle` rebuilds the order from `tracks` --
    /// so everything removed came back the moment shuffle was turned off.
    /// The queue's Earlier list can remove a track that already played; what is playing,
    /// and what comes next, must not change.
    #[test]
    fn removing_an_earlier_track_keeps_the_current_one() {
        let mut queue = make(songs(5), 3, false, "Album");
        queue.remove_at_order_index(1);
        assert_eq!(queue.current().unwrap().id, "s4");
        let earlier: Vec<String> = queue.earlier().iter().map(|s| s.id.clone()).collect();
        assert_eq!(earlier, ["s1", "s3"]);
        assert_eq!(ids(&queue), ["s5"]);
    }

    /// The player moving on by itself is followed to the *next* copy of a song that is
    /// in the queue twice, not back to the first one -- which replayed everything between.
    #[test]
    fn following_a_song_in_the_queue_twice_goes_forward() {
        let tracks = vec![song("a", "A"), song("b", "B"), song("c", "C"), song("b", "B")];
        let mut queue = make(tracks, 2, false, "Playlist");
        assert_eq!(queue.order_index_following("b"), Some(3));

        // Repeat-all wrapping round from the last track to the first.
        queue.jump(3);
        assert_eq!(queue.order_index_following("a"), Some(0));
        // Not in the queue at all.
        assert_eq!(queue.order_index_following("zzz"), None);
    }

    #[test]
    fn removed_tracks_do_not_come_back_when_shuffle_is_turned_off() {
        let mut queue = make(songs(6), 0, true, "Album");
        let doomed = queue.tracks[queue.order[3]].id.clone();

        queue.remove_at_order_index(3);
        assert_eq!(queue.order.len(), 5);

        queue.unshuffle();

        assert_eq!(queue.order.len(), 5);
        assert_eq!(queue.tracks.len(), 5);
        assert!(!queue.tracks.iter().any(|s| s.id == doomed));
        // And the order must still be a valid permutation of what is left.
        let mut sorted = queue.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..5).collect::<Vec<_>>());
    }

    #[test]
    fn removing_several_tracks_keeps_the_order_consistent() {
        let mut queue = make(songs(8), 0, false, "Album");
        queue.remove_at_order_index(6);
        queue.remove_at_order_index(2);
        queue.remove_at_order_index(0);

        assert_eq!(queue.tracks.len(), 5);
        let mut sorted = queue.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..5).collect::<Vec<_>>());
        assert!(queue.current().is_some());
    }

    /// The bug this was written for: `move` read its destination as a slot after the row
    /// was lifted out, while the iPhone's drag (SwiftUI `onMove`) and the Linux queue's
    /// Move Down both pass the slot before -- so a row moved down one went down two.
    #[test]
    fn moving_a_row_down_one_lands_one_lower() {
        let mut queue = make(songs(5), 0, false, "Album");
        // Up next is s2 s3 s4 s5; s2 is order index 1. Down one, as onMove gives it.
        queue.move_in_queue(1, 3);
        assert_eq!(ids(&queue), ["s3", "s2", "s4", "s5"]);
        assert_eq!(queue.current().unwrap().id, "s1");
    }

    #[test]
    fn moving_a_row_up_and_to_the_ends() {
        let mut queue = make(songs(5), 0, false, "Album");
        queue.move_in_queue(4, 1);
        assert_eq!(ids(&queue), ["s5", "s2", "s3", "s4"]);

        // To the very end: `order.count`, as onMove gives a drop past the last row.
        queue.move_in_queue(1, queue.order.len());
        assert_eq!(ids(&queue), ["s2", "s3", "s4", "s5"]);

        // Dropped where it already is, either side of itself: nothing moves.
        queue.move_in_queue(2, 2);
        queue.move_in_queue(2, 3);
        assert_eq!(ids(&queue), ["s2", "s3", "s4", "s5"]);
    }

    /// A move past the track playing must not change what is playing.
    #[test]
    fn moving_past_the_current_track_keeps_it_current() {
        let mut queue = make(songs(5), 2, false, "Album");
        // s5 moved to the top, ahead of s3, which is playing.
        queue.move_in_queue(4, 0);
        assert_eq!(queue.current().unwrap().id, "s3");
        assert_eq!(ids(&queue), ["s4"]);

        // And the playing track itself, moved to the end, is still the one playing.
        queue.move_in_queue(queue.position, queue.order.len());
        assert_eq!(queue.current().unwrap().id, "s3");
        assert_eq!(queue.position, queue.order.len() - 1);
    }

    #[test]
    fn empty_queue_is_safe_to_operate_on() {
        let mut queue = PlaybackQueue::default();
        assert!(queue.current().is_none());
        assert!(!queue.advance());
        assert!(!queue.rewind());
        queue.shuffle(true, None);
        queue.unshuffle();
        assert!(queue.is_empty());
    }

    /// Multi-disc albums must play disc 1 through disc 2, not interleave by track number.
    #[test]
    fn album_order_sorts_discs_before_tracks() {
        let mut second = song("b", "Disc 2 Track 1");
        second.disc_number = Some(2);
        second.track = Some(1);
        let mut first = song("a", "Disc 1 Track 9");
        first.disc_number = Some(1);
        first.track = Some(9);

        assert!(first.album_order() < second.album_order());
    }

    #[test]
    fn snapshot_round_trips_through_json() {
        let mut queue = make(songs(6), 3, true, "Glass Harbor");
        queue.repeat_mode = RepeatMode::All;

        let snapshot = QueueSnapshot {
            queue,
            position_seconds: 42.5,
            saved_at: crate::dates::Date::now(),
        };
        let text = serde_json::to_string(&snapshot).unwrap();
        let restored: QueueSnapshot = serde_json::from_str(&text).unwrap();

        assert_eq!(restored.queue.order, snapshot.queue.order);
        assert_eq!(restored.queue.position, snapshot.queue.position);
        assert_eq!(restored.queue.repeat_mode, RepeatMode::All);
        assert_eq!(restored.queue.source_description, "Glass Harbor");
        assert_eq!(restored.position_seconds, 42.5);
    }

    // MARK: - Plexamp's three insert points

    #[test]
    fn add_to_up_next_follows_the_last_addition_so_additions_keep_their_order() {
        let mut queue = make(songs(3), 0, false, "Album");
        assert!(!queue.can_add_to_up_next());

        queue.insert_next(vec![song("a", "A")]);
        assert!(queue.can_add_to_up_next());
        queue.add_to_up_next(vec![song("b", "B")]);
        queue.add_to_up_next(vec![song("c", "C")]);
        assert_eq!(ids(&queue), ["a", "b", "c", "s2", "s3"]);

        // Play Next still jumps ahead of all of them.
        queue.insert_next(vec![song("d", "D")]);
        assert_eq!(ids(&queue), ["d", "a", "b", "c", "s2", "s3"]);
    }

    #[test]
    fn add_to_queue_goes_to_the_end_and_is_not_an_addition() {
        let mut queue = make(songs(3), 0, false, "Album");
        queue.append(vec![song("z", "Z")]);
        assert_eq!(ids(&queue), ["s2", "s3", "z"]);
        assert!(!queue.can_add_to_up_next());
    }

    #[test]
    fn once_the_last_addition_has_played_up_next_is_after_the_current_track_again() {
        let mut queue = make(songs(3), 0, false, "Album");
        queue.insert_next(vec![song("a", "A")]);
        let _ = queue.advance(); // a
        let _ = queue.advance(); // s2
        assert!(!queue.can_add_to_up_next());
        queue.add_to_up_next(vec![song("b", "B")]);
        assert_eq!(ids(&queue), ["b", "s3"]);
    }

    #[test]
    fn removing_the_last_addition_forgets_it() {
        let mut queue = make(songs(3), 0, false, "Album");
        queue.insert_next(vec![song("a", "A")]);
        queue.remove_at_order_index(1);
        assert!(!queue.can_add_to_up_next());

        // Removing a track stored before it shifts its index, not its identity.
        queue.insert_next(vec![song("b", "B")]);
        queue.remove_at_order_index(0);
        assert_eq!(queue.current().unwrap().id, "b");
        assert!(queue.can_add_to_up_next());
        queue.add_to_up_next(vec![song("c", "C")]);
        assert_eq!(ids(&queue), ["c", "s2", "s3"]);
    }

    #[test]
    fn earlier_is_what_already_played_oldest_first() {
        let mut queue = make(songs(4), 2, false, "Album");
        let earlier: Vec<String> = queue.earlier().iter().map(|s| s.id.clone()).collect();
        assert_eq!(earlier, ["s1", "s2"]);
        queue.jump(0);
        assert!(queue.earlier().is_empty());
    }

    #[test]
    fn clearing_keeps_only_the_track_playing() {
        let mut queue = make(songs(5), 2, true, "Album");
        let playing = queue.current().unwrap().id.clone();
        queue.clear_all_but_current();
        assert_eq!(queue.current().unwrap().id, playing);
        assert!(queue.up_next().is_empty());
        assert!(queue.earlier().is_empty());
        assert!(!queue.is_shuffled);
    }

    #[test]
    fn a_queue_saved_before_additions_were_tracked_still_decodes() {
        let queue = make(songs(2), 0, false, "Album");
        let mut object = serde_json::to_value(&queue).unwrap();
        object.as_object_mut().unwrap().remove("lastAddedTrackIndex");
        let text = serde_json::to_string(&object).unwrap();
        let decoded: PlaybackQueue = serde_json::from_str(&text).unwrap();
        assert!(decoded.last_added_track_index.is_none());
        assert_eq!(decoded.current().unwrap().id, "s1");
    }

    #[test]
    fn a_djs_picks_are_not_additions_and_leave_with_it() {
        let mut queue = make(songs(3), 0, false, "Album");
        queue.insert_picks(vec![song("dj", "DJ")], 0);
        assert_eq!(ids(&queue), ["dj", "s2", "s3"]);
        assert!(!queue.can_add_to_up_next());

        let mut doomed = std::collections::HashSet::new();
        doomed.insert("dj".to_string());
        doomed.insert("s1".to_string());
        queue.remove_upcoming(&doomed);
        // The current track is never removed, even if it was a pick.
        assert_eq!(queue.current().unwrap().id, "s1");
        assert_eq!(ids(&queue), ["s2", "s3"]);
    }

    // MARK: - Smooth Shuffle's answer

    #[test]
    fn smooth_shuffles_answer_reorders_what_is_to_come() {
        let mut queue = make(songs(6), 0, true, "Mix");
        let current = queue.current().unwrap().id.clone();
        let upcoming = queue.upcoming_shuffled_ids();
        assert_eq!(upcoming.len(), 5);
        let wanted: Vec<String> = upcoming.iter().rev().cloned().collect();
        let applied1 = queue.reorder_upcoming(&wanted);
        assert!(applied1);
        assert_eq!(queue.current().unwrap().id, current);
        assert_eq!(queue.upcoming_shuffled_ids(), wanted);
        let mut sorted = queue.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..6).collect::<Vec<_>>());
    }

    #[test]
    fn an_answer_for_a_different_queue_changes_nothing() {
        let mut queue = make(songs(4), 0, true, "Mix");
        let before = queue.order.clone();
        let applied2 = queue.reorder_upcoming(&["s1".to_string(), "s2".to_string()]);
        assert!(!applied2);
        let upcoming = queue.upcoming_shuffled_ids();
        let mut wrong: Vec<String> = upcoming[..upcoming.len() - 1].to_vec();
        wrong.push("s99".to_string());
        let applied3 = queue.reorder_upcoming(&wrong);
        assert!(!applied3);
        assert_eq!(queue.order, before);
    }

    #[test]
    fn a_song_in_the_queue_twice_keeps_both_places() {
        let mut tracks = songs(3);
        tracks.push(song("s1", "Track 1"));
        let mut queue = make(tracks, 1, true, "Playlist");
        let upcoming = queue.upcoming_shuffled_ids();
        let wanted: Vec<String> = upcoming.iter().rev().cloned().collect();
        let applied4 = queue.reorder_upcoming(&wanted);
        assert!(applied4);
        assert_eq!(queue.order.len(), 4);
        let mut sorted = queue.order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..4).collect::<Vec<_>>());
    }

    #[test]
    fn not_shuffled_has_nothing_to_reorder() {
        let mut queue = make(songs(4), 0, false, "Album");
        assert!(queue.upcoming_shuffled_ids().is_empty());
        let applied5 = queue.reorder_upcoming(&["s2".to_string(), "s3".to_string(), "s4".to_string()]);
        assert!(!applied5);
    }
}

/// Up Next as Plexamp has it (Tests/MusicLogicTests/UpNextTests.swift): what you add
/// plays before the rest of the queue -- Play Next at the front of what you added, Add
/// to Up Next at its end -- and shuffling, or turning shuffle off, never scatters it.
/// Add to Queue is the very end.
#[cfg(test)]
mod up_next_tests {
    use super::tests::{make, songs};
    use super::*;
    fn song(id: &str) -> Song {
        crate::models::song(id, id)
    }

    fn up_next(queue: &PlaybackQueue) -> Vec<String> {
        queue.up_next().iter().map(|s| s.id.clone()).collect()
    }

    #[test]
    fn picks_put_in_ahead_of_the_track_playing_leave_it_playing() {
        let mut queue = make(songs(4), 2, false, "Album");
        queue.insert_picks(vec![song("P1"), song("P2")], 0);
        assert_eq!(queue.current().map(|s| s.id.as_str()), Some("s3"));
        assert_eq!(up_next(&queue), ["s4"]);
    }

    #[test]
    fn play_next_goes_first_and_add_to_up_next_after_everything_added() {
        let mut queue = make(songs(4), 0, false, "Album");
        queue.insert_next(vec![song("A")]);
        queue.insert_next(vec![song("B")]);
        assert_eq!(up_next(&queue), ["B", "A", "s2", "s3", "s4"]);

        // After the last of what was added -- A, further down -- not after B, the most
        // recent, which put C ahead of A.
        queue.add_to_up_next(vec![song("C")]);
        queue.add_to_up_next(vec![song("D")]);
        assert_eq!(up_next(&queue), ["B", "A", "C", "D", "s2", "s3", "s4"]);
    }

    #[test]
    fn add_to_queue_is_the_very_end() {
        let mut queue = make(songs(3), 0, false, "Album");
        queue.insert_next(vec![song("A")]);
        queue.append(vec![song("Z")]);
        assert_eq!(up_next(&queue), ["A", "s2", "s3", "Z"]);
    }

    #[test]
    fn turning_shuffle_off_keeps_what_was_added_next() {
        let mut queue = make(songs(6), 0, true, "Album");
        queue.insert_next(vec![song("A")]);
        queue.add_to_up_next(vec![song("B")]);
        queue.append(vec![song("Z")]);
        let playing = queue.current().unwrap().id.clone();

        queue.unshuffle();

        assert_eq!(queue.current().unwrap().id, playing);
        let ids = up_next(&queue);
        // What was added still comes next, in its order; Add to Queue is still last.
        assert_eq!(&ids[..2], ["A", "B"]);
        assert_eq!(ids.last().unwrap(), "Z");
        // And the album is back in its own order around them.
        let mut album: Vec<String> = ids.iter().filter(|id| id.starts_with('s')).cloned().collect();
        album.sort_by_key(|id| id[1..].parse::<u32>().unwrap());
        assert_eq!(
            ids.iter().filter(|id| id.starts_with('s')).cloned().collect::<Vec<_>>(),
            album
        );
    }

    #[test]
    fn turning_shuffle_on_keeps_what_was_added_next() {
        for _ in 0..20 {
            let mut queue = make(songs(10), 2, false, "Album");
            queue.insert_next(vec![song("A")]);
            queue.add_to_up_next(vec![song("B")]);

            queue.shuffle(true, None);

            assert_eq!(queue.current().unwrap().id, "s3");
            assert_eq!(&up_next(&queue)[..2], ["A", "B"]);
            let mut sorted = queue.order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..queue.tracks.len()).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_song_played_again_from_earlier_comes_next_and_keeps_the_current_track() {
        let mut queue = make(songs(5), 3, false, "Album");
        // s2, already played, to straight after s4 -- the queue's Play Next on Earlier.
        queue.move_in_queue(1, queue.position + 1);
        assert_eq!(queue.current().unwrap().id, "s4");
        assert_eq!(up_next(&queue), ["s2", "s5"]);
        let earlier: Vec<String> = queue.earlier().iter().map(|s| s.id.clone()).collect();
        assert_eq!(earlier, ["s1", "s3"]);
    }

    #[test]
    fn removing_an_album_track_keeps_additions_tracked_across_shuffle() {
        let mut queue = make(songs(5), 0, false, "Album");
        queue.insert_next(vec![song("A")]);
        queue.remove_at_order_index(3); // s3
        queue.shuffle(true, None);
        assert_eq!(up_next(&queue).first().unwrap(), "A");
        queue.unshuffle();
        assert_eq!(up_next(&queue), ["A", "s2", "s4", "s5"]);
    }

    #[test]
    fn clearing_then_adding_starts_a_fresh_up_next() {
        let mut queue = make(songs(4), 1, false, "Album");
        queue.insert_next(vec![song("A")]);
        queue.clear_all_but_current();
        assert!(queue.up_next().is_empty());
        assert!(!queue.can_add_to_up_next());
        queue.insert_next(vec![song("B")]);
        queue.add_to_up_next(vec![song("C")]);
        assert_eq!(up_next(&queue), ["B", "C"]);
    }

    /// A saved queue keeps knowing what was added.
    #[test]
    fn what_was_added_survives_being_saved() {
        let mut queue = make(songs(4), 0, true, "Album");
        queue.insert_next(vec![song("A")]);
        let text = serde_json::to_string(&queue).unwrap();
        let decoded: PlaybackQueue = serde_json::from_str(&text).unwrap();
        let mut restored = decoded;
        restored.unshuffle();
        assert_eq!(up_next(&restored).first().unwrap(), "A");
    }
}

/// Random runs of every queue operation, checked after each step: nothing lost, nothing
/// doubled, the position and the last addition always pointing at real entries, and the
/// track playing kept by everything but what moves the playhead or removes it.
#[cfg(test)]
mod invariant_tests {
    use super::tests::{make, songs};
    use super::*;
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    use std::collections::{HashMap, HashSet};

    fn counts(queue: &PlaybackQueue) -> HashMap<String, usize> {
        let mut counted = HashMap::new();
        for &index in &queue.order {
            *counted.entry(queue.tracks[index].id.clone()).or_insert(0) += 1;
        }
        counted
    }

    fn check(queue: &PlaybackQueue, expected: &HashMap<String, usize>, step: &str) {
        let mut sorted = queue.order.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            (0..queue.tracks.len()).collect::<Vec<_>>(),
            "{step}: order is a permutation of tracks"
        );
        if queue.order.is_empty() {
            assert_eq!(queue.position, 0, "{step}: an empty queue sits at 0");
        } else {
            assert!(queue.position < queue.order.len(), "{step}: the position is an entry");
        }
        if let Some(last) = queue.last_added_track_index {
            assert!(last < queue.tracks.len(), "{step}: the last addition is a track");
        }
        if let Some(base) = queue.base_count {
            assert!(base <= queue.tracks.len(), "{step}: the starting songs are tracks");
        }
        assert_eq!(&counts(queue), expected, "{step}: every song as many times as put in");
    }

    #[test]
    fn random_runs_keep_the_queue_whole() {
        for seed in 0..2_000u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut queue = make(songs(rng.random_range(0..8)), 0, rng.random_bool(0.3), "Test");
            let mut expected = counts(&queue);
            let mut next_id = 0;
            for _ in 0..60 {
                let before = queue.current().map(|s| s.id.clone());
                let mut new_songs = |rng: &mut StdRng, queue: &PlaybackQueue| -> Vec<Song> {
                    (0..rng.random_range(1..4))
                        .map(|_| {
                            if !queue.tracks.is_empty() && rng.random_bool(0.2) {
                                queue.tracks[rng.random_range(0..queue.tracks.len())].clone()
                            } else {
                                next_id += 1;
                                crate::models::song(&format!("n{next_id}"), &format!("New {next_id}"))
                            }
                        })
                        .collect()
                };
                let len = queue.order.len();
                let op = rng.random_range(0..13);
                let keeps_current = match op {
                    0 => {
                        let added = new_songs(&mut rng, &queue);
                        added
                            .iter()
                            .for_each(|s| *expected.entry(s.id.clone()).or_insert(0) += 1);
                        queue.insert_next(added);
                        true
                    }
                    1 => {
                        let added = new_songs(&mut rng, &queue);
                        added
                            .iter()
                            .for_each(|s| *expected.entry(s.id.clone()).or_insert(0) += 1);
                        queue.add_to_up_next(added);
                        true
                    }
                    2 => {
                        let added = new_songs(&mut rng, &queue);
                        added
                            .iter()
                            .for_each(|s| *expected.entry(s.id.clone()).or_insert(0) += 1);
                        queue.append(added);
                        true
                    }
                    3 => {
                        let added = new_songs(&mut rng, &queue);
                        added
                            .iter()
                            .for_each(|s| *expected.entry(s.id.clone()).or_insert(0) += 1);
                        let after = if len == 0 { 0 } else { rng.random_range(0..len) };
                        queue.insert_picks(added, after);
                        true
                    }
                    4 if len > 0 => {
                        let index = rng.random_range(0..len);
                        let id = queue.tracks[queue.order[index]].id.clone();
                        let count = expected.get_mut(&id).unwrap();
                        *count -= 1;
                        if *count == 0 {
                            expected.remove(&id);
                        }
                        let removes_current = index == queue.position;
                        queue.remove_at_order_index(index);
                        !removes_current
                    }
                    5 if len > 0 => {
                        queue.move_in_queue(rng.random_range(0..len), rng.random_range(0..=len));
                        true
                    }
                    6 if len > 0 => {
                        queue.jump(rng.random_range(0..len));
                        false
                    }
                    7 => {
                        queue.advance();
                        false
                    }
                    8 => {
                        queue.rewind();
                        false
                    }
                    9 => {
                        queue.shuffle(true, None);
                        true
                    }
                    10 => {
                        queue.unshuffle();
                        true
                    }
                    11 if len > 0 => {
                        let id = queue.tracks[queue.order[rng.random_range(0..len)]].id.clone();
                        let upcoming = queue.order[queue.position + 1..]
                            .iter()
                            .filter(|&&t| queue.tracks[t].id == id)
                            .count();
                        let count = expected.get_mut(&id).unwrap();
                        *count -= upcoming;
                        if *count == 0 {
                            expected.remove(&id);
                        }
                        queue.remove_upcoming(&HashSet::from([id]));
                        true
                    }
                    12 => {
                        queue.clear_all_but_current();
                        expected = counts(&queue);
                        true
                    }
                    _ => true,
                };
                let step = format!("seed {seed}, op {op}");
                check(&queue, &expected, &step);
                // An empty queue's first song becomes current when songs arrive.
                if keeps_current && before.is_some() {
                    assert_eq!(
                        queue.current().map(|s| s.id.clone()),
                        before,
                        "{step}: the track playing stays"
                    );
                }
            }
        }
    }
}
