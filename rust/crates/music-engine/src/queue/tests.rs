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

#[test]
fn shuffle_does_not_always_start_on_the_first_track() {
    let mut first_track_wins = 0;
    for _ in 0..80 {
        let queue = make(songs(20), 0, true, "Album");
        if queue.current().unwrap().id == "s1" {
            first_track_wins += 1;
        }
    }
    // About 4 of 80 by chance.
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
    assert!(queue.current().is_some());
}

#[test]
fn removing_an_earlier_track_keeps_the_current_one() {
    let mut queue = make(songs(5), 3, false, "Album");
    queue.remove_at_order_index(1);
    assert_eq!(queue.current().unwrap().id, "s4");
    let earlier: Vec<String> = queue.earlier().iter().map(|s| s.id.clone()).collect();
    assert_eq!(earlier, ["s1", "s3"]);
    assert_eq!(ids(&queue), ["s5"]);
}

#[test]
fn following_a_song_in_the_queue_twice_goes_forward() {
    let tracks = vec![song("a", "A"), song("b", "B"), song("c", "C"), song("b", "B")];
    let mut queue = make(tracks, 2, false, "Playlist");
    assert_eq!(queue.order_index_following("b"), Some(3));

    queue.jump(3);
    assert_eq!(queue.order_index_following("a"), Some(0));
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

#[test]
fn moving_a_row_down_one_lands_one_lower() {
    let mut queue = make(songs(5), 0, false, "Album");
    queue.move_in_queue(1, 3);
    assert_eq!(ids(&queue), ["s3", "s2", "s4", "s5"]);
    assert_eq!(queue.current().unwrap().id, "s1");
}

#[test]
fn moving_a_row_up_and_to_the_ends() {
    let mut queue = make(songs(5), 0, false, "Album");
    queue.move_in_queue(4, 1);
    assert_eq!(ids(&queue), ["s5", "s2", "s3", "s4"]);

    queue.move_in_queue(1, queue.order.len());
    assert_eq!(ids(&queue), ["s2", "s3", "s4", "s5"]);

    queue.move_in_queue(2, 2);
    queue.move_in_queue(2, 3);
    assert_eq!(ids(&queue), ["s2", "s3", "s4", "s5"]);
}

#[test]
fn moving_past_the_current_track_keeps_it_current() {
    let mut queue = make(songs(5), 2, false, "Album");
    queue.move_in_queue(4, 0);
    assert_eq!(queue.current().unwrap().id, "s3");
    assert_eq!(ids(&queue), ["s4"]);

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

#[test]
fn add_to_up_next_follows_the_last_addition_so_additions_keep_their_order() {
    let mut queue = make(songs(3), 0, false, "Album");
    assert!(!queue.can_add_to_up_next());

    queue.insert_next(vec![song("a", "A")]);
    assert!(queue.can_add_to_up_next());
    queue.add_to_up_next(vec![song("b", "B")]);
    queue.add_to_up_next(vec![song("c", "C")]);
    assert_eq!(ids(&queue), ["a", "b", "c", "s2", "s3"]);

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
    assert_eq!(queue.current().unwrap().id, "s1");
    assert_eq!(ids(&queue), ["s2", "s3"]);
}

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
