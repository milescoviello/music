use super::*;

/// One entry in the shape the Swift app wrote, every song key the real catalog has.
const SWIFT_ENTRY: &str = r#"{"version":1,"pending":{},"entries":{"s1":{"song":{"id":"s1","title":"Song A","album":"Test Album","albumId":"al1","artist":"Test Artist","artistId":"ar1","artists":[{"id":"ar1","name":"Test Artist"}],"albumArtists":[{"id":"ar1","name":"Test Artist"}],"displayArtist":"Test Artist","coverArt":"al-al1","duration":201,"track":3,"discNumber":1,"year":2001,"genre":"Rock","genres":[{"name":"Rock"}],"moods":["calm"],"size":24000000,"suffix":"flac","contentType":"audio/flac","bitRate":955,"bitDepth":16,"samplingRate":44100,"channelCount":2,"playCount":12,"played":"2026-12-01T10:00:00Z","created":"2025-01-02T03:04:05Z","bpm":120,"comment":"x","replayGain":{"trackGain":-6.5,"albumGain":-6.1,"trackPeak":0.99,"albumPeak":1.0}},"filename":"s1.flac","byteCount":24000000,"addedAt":816970760.0867941,"groupID":"pl1","groupName":"A Playlist","qualityRaw":"original","memberships_":[{"id":"pl1","name":"A Playlist"},{"id":""}]}}}"#;

#[test]
fn a_finished_replacement_deletes_the_copy_it_replaces() {
    let root = std::env::temp_dir().join(format!("catalog-replace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::new(Some(root.clone()), Some(root.join("caches")));
    std::fs::create_dir_all(&paths.media).unwrap();
    let entry = |filename: &str| Entry {
        song: Song {
            id: "s1".into(),
            title: "Song A".into(),
            suffix: Some("opus".into()),
            ..Default::default()
        },
        filename: filename.into(),
        byte_count: 3,
        added_at: SwiftDate::now(),
        group_id: None,
        group_name: None,
        quality_raw: Some("original".into()),
        memberships_stored: None,
    };
    let mut store = DownloadCatalogStore::new(paths.clone());
    std::fs::write(paths.media.join("s1.opus"), b"old").unwrap();
    store.mark_pending(vec![entry("s1.opus")]);
    store.complete("s1", 3);
    std::fs::write(paths.media.join("s1.mp3"), b"new").unwrap();
    store.mark_pending(vec![entry("s1.mp3")]);
    store.complete("s1", 3);
    assert!(!paths.media.join("s1.opus").exists());
    assert_eq!(store.local_path("s1"), Some(paths.media.join("s1.mp3")));
    // The same name fetched again is the same file: it stays.
    store.mark_pending(vec![entry("s1.mp3")]);
    store.complete("s1", 3);
    assert!(paths.media.join("s1.mp3").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_swift_catalog_round_trips_every_key() {
    let catalog: DownloadCatalog = serde_json::from_str(SWIFT_ENTRY).unwrap();
    let again = serde_json::to_value(&catalog).unwrap();
    let original: serde_json::Value = serde_json::from_str(SWIFT_ENTRY).unwrap();
    let song_keys = |v: &serde_json::Value| -> Vec<String> {
        let mut k: Vec<String> = v["entries"]["s1"]["song"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        k.sort();
        k
    };
    assert_eq!(song_keys(&again), song_keys(&original), "every song key survives");
    assert_eq!(again["entries"]["s1"]["addedAt"], original["entries"]["s1"]["addedAt"]);
    assert_eq!(
        again["entries"]["s1"]["memberships_"],
        original["entries"]["s1"]["memberships_"]
    );
    let entry = &catalog.entries["s1"];
    assert!(entry.is_member_of("pl1"));
    assert!(entry.is_member_of("al1"), "on its own as part of its album");
}

#[test]
fn leaving_one_playlist_keeps_songs_another_still_has() {
    let mut catalog: DownloadCatalog = serde_json::from_str(SWIFT_ENTRY).unwrap();
    let (gone, _) = catalog.leave("pl1", None);
    assert!(gone.is_empty(), "still downloaded on its own");
    let (gone, _) = catalog.leave("al1", None);
    assert_eq!(gone.len(), 1);
    assert!(catalog.entries.is_empty());
}

#[test]
fn collection_progress_counts_what_is_here() {
    let catalog: DownloadCatalog = serde_json::from_str(SWIFT_ENTRY).unwrap();
    let ids = vec!["s1".to_string(), "s2".to_string()];
    let mut progress = HashMap::new();
    progress.insert("s2".to_string(), 0.5);
    assert_eq!(
        catalog.collection_state(&ids, "pl1", &progress, false),
        CollectionState::Working(0.75)
    );
    assert_eq!(
        catalog.collection_state(&ids[..1], "pl1", &HashMap::new(), false),
        CollectionState::Complete
    );
}
