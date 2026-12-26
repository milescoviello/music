use std::collections::{HashMap, HashSet};

use super::{Indices, PlaybackQueue};

/// Songs still to come that DJ Flow has yet to put in order, and the one they follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unflowed {
    pub after: String,
    pub ids: Vec<String>,
}

impl PlaybackQueue {
    /// What was added by hand stays where it was put. A station's songs are all added after it
    /// begins, so there only the ones put straight after the current track are the listener's.
    fn flowing(&self) -> Vec<usize> {
        if !self.order.indices().contains(&self.position) {
            return Vec::new();
        }
        let first = self.position + 1 + self.added_up_next().len();
        let base = self.base_count.unwrap_or(self.tracks.len());
        (first..self.order.len())
            .filter(|&place| self.station.is_some() || self.order[place] < base)
            .collect()
    }

    fn id_at(&self, place: usize) -> Option<&str> {
        self.tracks.get(*self.order.get(place)?).map(|s| s.id.as_str())
    }

    pub fn flowing_ids(&self) -> HashSet<String> {
        self.flowing()
            .into_iter()
            .filter_map(|place| self.id_at(place))
            .map(String::from)
            .collect()
    }

    pub fn unflowed(&self, flowed: &HashSet<String>) -> Option<Unflowed> {
        let places = self.flowing();
        let new = places
            .iter()
            .position(|&place| self.id_at(place).is_some_and(|id| !flowed.contains(id)))?;
        Some(Unflowed {
            after: self.id_at(places[new] - 1)?.to_string(),
            ids: places[new..]
                .iter()
                .filter_map(|&place| self.id_at(place))
                .map(String::from)
                .collect(),
        })
    }

    pub fn flow(&mut self, ids: &[String]) -> bool {
        let places = self.flowing();
        let Some(from) = places.len().checked_sub(ids.len()) else {
            return false;
        };
        let places = &places[from..];
        let mut waiting: HashMap<&str, Vec<usize>> = HashMap::new();
        for &place in places.iter().rev() {
            if let Some(id) = self.id_at(place) {
                waiting.entry(id).or_default().push(self.order[place]);
            }
        }
        let tracks: Option<Vec<usize>> = ids
            .iter()
            .map(|id| waiting.get_mut(id.as_str()).and_then(Vec::pop))
            .collect();
        let Some(tracks) = tracks else { return false };
        for (&place, track) in places.iter().zip(tracks) {
            self.order[place] = track;
        }
        true
    }

    pub fn unflow(&mut self) -> bool {
        if self.is_shuffled || self.station.is_some() {
            return false;
        }
        let places = self.flowing();
        let mut tracks: Vec<usize> = places.iter().map(|&place| self.order[place]).collect();
        tracks.sort_unstable();
        let mut moved = false;
        for (place, track) in places.into_iter().zip(tracks) {
            moved |= std::mem::replace(&mut self.order[place], track) != track;
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{make, songs};
    use super::*;
    use crate::models::song;

    fn list(ids: &str) -> Vec<String> {
        ids.split(' ').map(String::from).collect()
    }

    fn up_next(queue: &PlaybackQueue) -> Vec<String> {
        queue.up_next().into_iter().map(|s| s.id).collect()
    }

    #[test]
    fn what_was_added_by_hand_stays_where_it_was_put() {
        let mut queue = make(songs(5), 0, false, "Album");
        queue.insert_next(vec![song("next", "Next")]);
        queue.append(vec![song("last", "Last")]);
        queue.move_in_queue(6, 4);
        assert_eq!(up_next(&queue), list("next s2 s3 last s4 s5"));
        let asked = queue.unflowed(&HashSet::new()).unwrap();
        assert_eq!((asked.after.as_str(), asked.ids), ("next", list("s2 s3 s4 s5")));
        assert!(queue.flow(&list("s5 s4 s3 s2")));
        assert_eq!(up_next(&queue), list("next s5 s4 last s3 s2"));
    }

    #[test]
    fn only_songs_that_came_since_are_put_in_order() {
        let mut queue = make(songs(3), 0, false, "Radio");
        queue.station = Some(crate::stations::Station::Library);
        let flowed = queue.flowing_ids();
        assert_eq!(queue.unflowed(&flowed), None);
        queue.append(vec![song("a", "A"), song("b", "B")]);
        let asked = queue.unflowed(&flowed).unwrap();
        assert_eq!((asked.after.as_str(), asked.ids), ("s3", list("a b")));
        assert!(queue.flow(&list("b a")));
        assert_eq!(up_next(&queue), list("s2 s3 b a"));
    }

    #[test]
    fn an_answer_for_another_queue_changes_nothing() {
        let mut queue = make(songs(4), 0, false, "Album");
        for wrong in ["s2 s3 s9", "s2 s2 s3", "s1 s2 s3 s4 s5"] {
            assert!(!queue.flow(&list(wrong)));
        }
        assert_eq!(up_next(&queue), list("s2 s3 s4"));
    }

    #[test]
    fn a_list_goes_back_to_its_own_order_when_the_dj_leaves() {
        let mut queue = make(songs(4), 0, false, "Album");
        queue.append(vec![song("last", "Last")]);
        queue.flow(&list("s4 s2 s3"));
        assert!(queue.unflow());
        assert_eq!(up_next(&queue), list("s2 s3 s4 last"));
        assert!(!queue.unflow());

        let mut shuffled = make(songs(4), 0, true, "Album");
        let before = shuffled.order.clone();
        assert!(!shuffled.unflow());
        assert_eq!(shuffled.order, before);
    }
}
