use rand::seq::SliceRandom;

use super::{Indices, Ordering, PlaybackQueue};
use crate::models::Song;

impl PlaybackQueue {
    /// With `keeping_current`, what was added to come next stays next: shuffled in with the rest, songs
    /// chosen to play next were scattered across the whole queue.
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

    /// The answer arrives a moment after the shuffle it reorders: with any song missing or extra, the
    /// queue changed meanwhile and nothing moves.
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

    /// What was added comes last in `tracks`, so an order rebuilt from it alone sends those to the end.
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
