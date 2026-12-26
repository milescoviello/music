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
    assert_eq!(&ids[..2], ["A", "B"]);
    assert_eq!(ids.last().unwrap(), "Z");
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
