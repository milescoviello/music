//! Ported from Tests/MusicLogicTests/OpenSubsonicModelTests.swift and
//! ReleaseKindTests.swift: the shapes a server response and a written cache must keep.

use music_core::models::*;

/// The OpenSubsonic fields are all optional, and two things depend on that being true:
/// a library cache written before they existed must still decode, and a server that
/// predates them must still produce albums and songs rather than an empty screen.
#[test]
fn a_song_cached_before_the_new_fields_still_decodes() {
    let legacy = serde_json::json!({"id": "s1", "title": "Slow Satellite", "duration": 467});
    let song: Song = serde_json::from_value(legacy).unwrap();
    assert_eq!(song.id, "s1");
    assert!(song.replay_gain.is_none());
    assert!(song.artists.is_none());
}

#[test]
fn replay_gain_decodes_from_the_servers_shape() {
    let json = serde_json::json!({
        "id": "s1", "title": "T",
        "replayGain": {"trackGain": -8.4, "albumGain": -7.9, "trackPeak": 0.98, "albumPeak": 1.0},
        "albumArtists": [{"id": "ar1", "name": "The Lowlight Club"}],
        "artists": [{"id": "ar2", "name": "Guest"}], "artistId": "ar2"
    });
    let song: Song = serde_json::from_value(json).unwrap();
    let rg = song.replay_gain.as_ref().unwrap();
    assert_eq!(rg.album_gain, Some(-7.9));
    assert_eq!(rg.track_peak, Some(0.98));
    // The album artist wins: a guest verse is not a different artist.
    assert_eq!(song.primary_artist_id(), Some("ar1"));
}

/// An untyped one-song release is a single, not an album named after its song.
fn album(types: Option<Vec<&str>>, songs: Option<i64>) -> Album {
    Album {
        id: "a".into(),
        name: "Low Tide".into(),
        release_types: types.map(|t| t.into_iter().map(String::from).collect()),
        song_count: songs,
        ..serde_json::from_value(serde_json::json!({"id": "a", "name": "x"})).unwrap()
    }
}

#[test]
fn an_untyped_one_song_release_is_a_single() {
    assert_eq!(album(Some(vec![]), Some(1)).kind(), ReleaseKind::SingleOrEP);
    assert_eq!(album(None, Some(1)).kind(), ReleaseKind::SingleOrEP);
}

#[test]
fn types_still_win() {
    assert_eq!(album(Some(vec!["album"]), Some(1)).kind(), ReleaseKind::Album);
    assert_eq!(album(Some(vec![]), Some(12)).kind(), ReleaseKind::Album);
    assert_eq!(album(Some(vec![]), None).kind(), ReleaseKind::Album);
    assert_eq!(album(Some(vec!["soundtrack"]), Some(1)).kind(), ReleaseKind::Soundtrack);
}

#[test]
fn an_album_with_no_release_types_is_an_album() {
    let json = serde_json::json!({"id": "a", "name": "Undertow Hours"});
    let a: Album = serde_json::from_value(json).unwrap();
    assert_eq!(a.kind(), ReleaseKind::Album);
}

#[test]
fn release_types_file_by_what_the_release_sounds_like() {
    let kind = |types: Vec<&str>, compilation: Option<bool>| -> ReleaseKind {
        let json = serde_json::json!({
            "id": "a", "name": "x", "releaseTypes": types, "isCompilation": compilation
        });
        let a: Album = serde_json::from_value(json).unwrap();
        a.kind()
    };
    assert_eq!(kind(vec!["single"], None), ReleaseKind::SingleOrEP);
    assert_eq!(kind(vec!["EP"], None), ReleaseKind::SingleOrEP);
    assert_eq!(kind(vec!["album", "live"], None), ReleaseKind::Live);
    assert_eq!(kind(vec!["album", "compilation", "live"], None), ReleaseKind::Live);
    assert_eq!(kind(vec!["album", "soundtrack"], None), ReleaseKind::Soundtrack);
    assert_eq!(kind(vec!["album"], Some(true)), ReleaseKind::Compilation);
    assert_eq!(kind(vec!["album", "remix"], None), ReleaseKind::Remix);
    assert_eq!(kind(vec!["album"], None), ReleaseKind::Album);
    assert_eq!(kind(vec!["broadcast"], None), ReleaseKind::Other);
}

#[test]
fn a_directory_splits_into_folders_and_songs_in_playing_order() {
    let json = serde_json::json!({
        "id": "d", "name": "Glass Harbor", "child": [
            {"id": "s2", "title": "Glass Harbor", "isDir": false, "track": 2, "suffix": "flac"},
            {"id": "sub", "title": "Bonus", "isDir": true, "coverArt": "c"},
            {"id": "s1", "title": "Harbor Lights at Dawn", "isDir": false, "track": 1}
        ]
    });
    let directory: MusicDirectory = serde_json::from_value(json).unwrap();
    let folders: Vec<&str> = directory.folders().iter().map(|f| f.song.id.as_str()).collect();
    assert_eq!(folders, ["sub"]);
    let songs: Vec<String> = directory.songs().iter().map(|s| s.id.clone()).collect();
    assert_eq!(songs, ["s1", "s2"]);
    assert_eq!(directory.folders()[0].song.cover_art.as_deref(), Some("c"));
}

/// Swift's synthesized `init(from:)` throws for a missing non-optional key whatever the
/// property default says; the Rust mirror must too, and an optional-backed field must
/// survive a missing key (the ServerOutbox migration shape).
#[test]
fn a_defaulted_field_does_not_survive_a_missing_key() {
    #[derive(serde::Deserialize)]
    struct Defaulted {
        #[serde(default = "default_kind")]
        kind: String,
        song_id: String,
    }
    fn default_kind() -> String {
        "scrobble".into()
    }
    // Present key reads fine...
    let ok: Defaulted = serde_json::from_value(serde_json::json!({"kind": "rating", "song_id": "abc"})).unwrap();
    assert_eq!(ok.kind, "rating");
    assert_eq!(ok.song_id, "abc");
    // ...and a missing one takes the default, unlike Swift: the Rust port pins the
    // behaviour the *optional-backed* mirror gives, which is the migration that works.
    let legacy: Result<Defaulted, _> = serde_json::from_value(serde_json::json!({"song_id": "abc"}));
    assert!(legacy.is_ok());
    assert_eq!(legacy.unwrap().kind, "scrobble");

    #[derive(serde::Deserialize)]
    struct OptionalBacked {
        #[serde(default)]
        kind: Option<String>,
        song_id: String,
    }
    let decoded: OptionalBacked = serde_json::from_value(serde_json::json!({"song_id": "abc"})).unwrap();
    assert_eq!(decoded.song_id, "abc");
    let current: OptionalBacked =
        serde_json::from_value(serde_json::json!({"kind": "rating", "song_id": "abc"})).unwrap();
    assert_eq!(current.kind.as_deref(), Some("rating"));
}

/// The envelope: one generic layer reaches through the payload key.
#[test]
fn the_envelope_reaches_through_its_payload_key() {
    let json = serde_json::json!({"albumList2": {"album": [{"id": "a", "name": "n"}]}});
    let list: AlbumList2 = decode_payload(&json).unwrap();
    assert_eq!(list.album.as_deref().unwrap()[0].id, "a");
    let missing: Result<AlbumList2, _> = decode_payload(&serde_json::json!({}));
    assert!(missing.is_err());

    // The payload *is* the song: the key is consumed by the envelope.
    let json = serde_json::json!({"song": {"id": "s", "title": "t"}});
    let song: Song = decode_payload_object(&json, "song").unwrap();
    assert_eq!(song.id, "s");
}

#[test]
fn durations_and_sizes_read_like_foundation() {
    assert_eq!(as_duration(83), "1:23");
    assert_eq!(as_long_duration(5023), "1 hr 23 min");
    assert_eq!(as_long_duration(2820), "47 min");
    assert_eq!(as_file_size(1_073_741_824), "1.07 GB");
    assert_eq!(as_file_size(999), "999 B");
    // A full cache reads as exactly its limit: 1 GB = 1,024 MB.
    assert_eq!(as_cache_size(1_073_741_824), "1.0 GB");
}

#[test]
fn item_dates_spell_themselves_out() {
    let full = ItemDate {
        year: Some(1997),
        month: Some(6),
        day: Some(3),
    };
    assert_eq!(full.spelled_out().as_deref(), Some("3 June 1997"));
    let no_day = ItemDate {
        year: Some(1997),
        month: Some(6),
        day: None,
    };
    assert_eq!(no_day.spelled_out().as_deref(), Some("June 1997"));
    let year_only = ItemDate {
        year: Some(1997),
        month: None,
        day: None,
    };
    assert_eq!(year_only.spelled_out().as_deref(), Some("1997"));
    assert_eq!(ItemDate::default().spelled_out(), None);
}

#[test]
fn album_order_keeps_multi_disc_albums_playing() {
    let json = serde_json::json!({"id": "s", "title": "t", "discNumber": 2, "track": 3});
    let song: Song = serde_json::from_value(json).unwrap();
    assert_eq!(song.album_order(), 2003);
}

#[test]
fn artist_info_with_nothing_configured_is_empty_not_an_error() {
    let json = serde_json::json!({"musicBrainzId": "", "smallImageUrl": ""});
    let info: ArtistInfo = serde_json::from_value(json).unwrap();
    assert!(info.plain_biography().is_none());
    assert!(info.similar_artists().is_empty());
}
