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
