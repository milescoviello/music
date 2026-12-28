use super::*;
use crate::testing::track;

fn store() -> (tempfile::TempDir, Store) {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("sonic.db")).unwrap();
    (folder, store)
}

fn analysed(levels: &[f32]) -> Analysed {
    Analysed {
        vector: Some(vec![0; 200]),
        levels: Some(
            levels
                .iter()
                .flat_map(|v| half::f16::from_f32(*v).to_le_bytes())
                .collect(),
        ),
        heard: Some(1.0),
        bpm: Some(120.0),
        document: Some(vec![1]),
        ..Analysed::default()
    }
}

fn waiting(store: &Store) -> Vec<String> {
    store.pending().unwrap().into_iter().map(|job| job.id).collect()
}

#[test]
fn a_song_is_read_while_a_long_read_or_write_goes_on() {
    let (_folder, store) = store();
    store.sync(&[track("one")]).unwrap();
    store.save("one", &analysed(&[-9.0])).unwrap();
    let store = std::sync::Arc::new(store);
    let busy = store.lock();
    busy.execute_batch("begin immediate; update tracks set plays = 9")
        .unwrap();
    let (answered, answer) = std::sync::mpsc::channel();
    let asking = store.clone();
    std::thread::spawn(move || {
        let rhythm = asking.rhythm("one").unwrap().unwrap();
        let levels = asking.levels("one").unwrap().unwrap();
        answered
            .send((rhythm.bpm, levels.len(), asking.counts().unwrap()))
            .unwrap();
    });
    let (bpm, levels, counts) = answer
        .recv_timeout(Duration::from_secs(5))
        .expect("the song waited for the long one");
    assert_eq!((bpm, levels), (Some(120.0), 2));
    assert_eq!((counts.tracks, counts.analysed, counts.failed), (1, 1, 0));
    busy.execute_batch("commit").unwrap();
}

#[test]
fn the_counts_and_the_average_never_walk_the_table() {
    let (_folder, store) = store();
    for query in [COUNTS, LOUDNESS_AVERAGE] {
        let plan: String = store
            .quick()
            .query_row(&format!("explain query plan {query}"), [], |row| row.get(3))
            .unwrap();
        assert!(plan.contains("COVERING INDEX tracks_state"), "{plan}");
    }
}

#[test]
fn a_library_is_taken_in_and_only_new_audio_is_analysed_again() {
    let (_folder, store) = store();
    let (one, two) = (track("one"), track("two"));
    let synced = |tracks: &[Track]| store.sync(tracks).unwrap();
    assert_eq!(synced(&[one.clone(), two.clone()]).added, 2);
    store.save("one", &analysed(&[-9.0])).unwrap();
    store.set_end_beats(&[("one".into(), "{}".into())]).unwrap();
    assert_eq!(synced(&[one.clone(), two.clone()]), Synced::default());

    let retagged = Track {
        title: "Another Title".into(),
        plays: 7,
        ..one.clone()
    };
    assert_eq!(synced(&[retagged, two.clone()]).changed, 0);
    assert_eq!(waiting(&store), ["two"]);

    let replaced = Track {
        fingerprint: "audio:flac:96000:24:2:1.000".into(),
        ..one
    };
    assert_eq!(
        synced(&[replaced]),
        Synced {
            added: 0,
            changed: 1,
            removed: 1
        }
    );
    assert_eq!(waiting(&store), ["one"]);
    assert_eq!(store.rhythm("one").unwrap().map(|_| ()), None);
}

#[test]
fn a_fingerprint_from_before_they_described_the_audio_is_only_replaced() {
    let (_folder, store) = store();
    let old = Track {
        fingerprint: "12345:2026-10-01".into(),
        ..track("one")
    };
    store.sync(&[old]).unwrap();
    store.save("one", &analysed(&[-9.0])).unwrap();
    assert_eq!(store.sync(&[track("one")]).unwrap().changed, 0);
    assert!(waiting(&store).is_empty());
}

#[test]
fn only_unreadable_levels_are_queued_again_and_the_rest_is_served_meanwhile() {
    let (_folder, store) = store();
    store
        .sync(&[track("clean"), track("broken"), track("waiting")])
        .unwrap();
    store.save("clean", &analysed(&[-40.0, -9.0])).unwrap();
    store.save("broken", &analysed(&[-40.0, f32::NAN])).unwrap();
    assert_eq!(waiting(&store), ["waiting"]);
    assert_eq!(store.requeue_unreadable_levels().unwrap(), 1);
    let mut again = waiting(&store);
    again.sort();
    assert_eq!(again, ["broken", "waiting"]);
    assert!(store.rhythm("broken").unwrap().is_some());
    assert_eq!(store.counts().unwrap().analysed, 2);
}

#[test]
fn an_error_waits_for_the_file_to_change() {
    let (_folder, store) = store();
    store.sync(&[track("one")]).unwrap();
    store.save_error("one", "no audio in it").unwrap();
    assert!(waiting(&store).is_empty());
    assert_eq!(store.counts().unwrap().failed, 1);
}

#[test]
fn the_most_played_go_first_for_the_beats_at_their_ends() {
    let (_folder, store) = store();
    let played = |id: &str, plays: i64| Track { plays, ..track(id) };
    store
        .sync(&[played("rare", 1), played("loved", 90), played("waiting", 99)])
        .unwrap();
    store.save("rare", &analysed(&[-9.0])).unwrap();
    store.save("loved", &analysed(&[-9.0])).unwrap();
    let missing = |store: &Store| -> Vec<String> {
        let tracks = store.end_beats_missing(10).unwrap();
        tracks.into_iter().map(|(id, _)| id).collect()
    };
    assert_eq!(missing(&store), ["loved", "rare"]);
    store
        .set_end_beats(&[("loved".into(), r#"{"error":"no"}"#.into())])
        .unwrap();
    assert_eq!(missing(&store), ["rare"]);
}

#[test]
fn copies_of_one_recording_are_told_of_each_other() {
    let (_folder, store) = store();
    store.sync(&[track("a"), track("b"), track("c")]).unwrap();
    store
        .set_same_recordings(&[vec!["a".into(), "b".into()], vec!["c".into(), "gone".into()]])
        .unwrap();
    let copies: Vec<String> = store.copies("a").unwrap().into_iter().map(|copy| copy.id).collect();
    assert_eq!(copies, ["b"]);
    assert_eq!(store.same_recordings().unwrap().len(), 1);
}
