use super::*;

fn song(id: &str, album: Option<&str>, artist: &str) -> Song {
    Song {
        id: id.into(),
        title: format!("Song {id}"),
        album_id: album.map(Into::into),
        artist: Some(artist.into()),
        ..Default::default()
    }
}

fn queue(songs: Vec<Song>) -> PlaybackQueue {
    let order = (0..songs.len()).collect();
    PlaybackQueue {
        tracks: songs,
        order,
        ..Default::default()
    }
}

#[test]
fn an_album_ending_offers_its_neighbour() {
    let q = queue(vec![song("1", Some("a"), "X"), song("2", Some("a"), "X")]);
    assert!(rules::ends_with_album(&q));
    let choices = rules::choices(true, AutoplayChoice::NextAlbum);
    assert_eq!(choices[1], AutoplayChoice::NextAlbum);
    assert_eq!(
        rules::choices(true, AutoplayChoice::PreviousAlbum)[1],
        AutoplayChoice::PreviousAlbum
    );
    assert_eq!(
        rules::default_choice(false, AutoplayChoice::NextAlbum),
        AutoplayChoice::SimilarArtists
    );
    let mixed = queue(vec![song("1", Some("a"), "X"), song("2", Some("b"), "X")]);
    assert!(!rules::ends_with_album(&mixed));
    assert_eq!(rules::queue_key(&mixed), "1-2");
}

#[test]
fn selection_falls_back_without_stopping() {
    use AutoplayChoice::*;
    assert_eq!(
        rules::selection(NextAlbum, &[Silence, SimilarArtists]),
        Some(SimilarArtists)
    );
    assert_eq!(
        rules::selection(PlaylistRadio, &[Silence, TrackRadio, Decade]),
        Some(TrackRadio)
    );
    assert_eq!(rules::attempts(Some(Silence), &[Silence, Decade]), vec![]);
    assert_eq!(
        rules::attempts(Some(Decade), &[Silence, TrackRadio, Decade]),
        vec![Decade, TrackRadio, LibraryRadio]
    );
    assert_eq!(AutoplayChoice::from_raw(7), Some(SimilarArtists));
    assert_eq!(AutoplayChoice::from_raw(100), Some(PlaylistRadio));
    assert_eq!(rules::decade_start(1994), 1990);
}

#[test]
fn fresh_holds_back_recent_and_skips_queued() {
    let songs = vec![
        song("1", None, "A"),
        song("2", None, "B"),
        song("3", None, "C"),
        song("4", None, "D"),
    ];
    let queued = HashSet::from(["1".to_string()]);
    let recent = HashSet::from([song_identity(&songs[1])]);
    let picked = rules::fresh(&songs, &queued, &HashSet::new(), &recent, Some(&HashSet::new()), 3);
    assert_eq!(
        picked.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["3", "4", "2"]
    );
    let avoided = HashSet::from([song_identity(&songs[2])]);
    let picked = rules::fresh(&songs, &queued, &avoided, &HashSet::new(), None, 10);
    assert_eq!(picked.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["2", "4"]);
}

#[test]
fn neighbours_go_by_year_then_name() {
    let album = |id: &str, name: &str, year: i64| Album {
        id: id.into(),
        name: name.into(),
        year: Some(year),
        ..Default::default()
    };
    let albums = vec![
        album("c", "Third", 2010),
        album("a", "First", 2001),
        album("b", "second", 2001),
    ];
    assert_eq!(
        rules::neighbour("a", &albums, AutoplayChoice::NextAlbum).map(|a| a.id),
        Some("b".into())
    );
    assert_eq!(rules::neighbour("c", &albums, AutoplayChoice::NextAlbum), None);
    assert_eq!(rules::neighbour("a", &albums, AutoplayChoice::PreviousAlbum), None);
    assert_eq!(
        rules::neighbour("c", &albums, AutoplayChoice::PreviousAlbum).map(|a| a.id),
        Some("b".into())
    );
}

#[test]
fn playlist_radio_draws_from_the_queue_as_started() {
    let mut q = queue(vec![
        song("1", Some("a"), "A"),
        song("2", Some("b"), "B"),
        song("3", Some("c"), "C"),
        song("4", Some("d"), "D"),
        song("5", Some("e"), "E"),
    ]);
    q.base_count = Some(4);
    let pool = playlist_radio::pool(&q).unwrap();
    assert_eq!(pool.len(), 4);
    let seeds = playlist_radio::seeds(&pool, 5, &mut rand::rng());
    assert_eq!(
        seeds.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["4", "3", "2", "1"]
    );
    let seeds = playlist_radio::seeds(&pool, 2, &mut rand::rng());
    assert_eq!(seeds.len(), 2);
    assert!(seeds[0].id > seeds[1].id, "most recent first");
    let one_album = queue((1..=5).map(|i| song(&i.to_string(), Some("a"), "A")).collect());
    assert!(playlist_radio::pool(&one_album).is_none());
    let radios = vec![
        vec![song("x", None, "X"), song("y", None, "Y")],
        vec![song("z", None, "Z"), song("x", None, "X")],
    ];
    let mixed = playlist_radio::interleave(&radios, 10);
    assert_eq!(mixed.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["x", "z", "y"]);
}

#[test]
fn offline_picks_go_nearest_first() {
    let last = song("0", None, "A");
    let here = vec![song("1", None, "B"), song("2", None, "A"), song("3", None, "C")];
    let picked = offline_picks(
        &here,
        Some(&last),
        &HashSet::new(),
        &HashSet::new(),
        10,
        &mut rand::rng(),
    );
    assert_eq!(picked[0].id, "2");
    assert_eq!(picked.len(), 3);
}

#[test]
fn memory_forgets_after_two_weeks() {
    let mut memory = AutoplayMemory::default();
    memory.note(&[song("1", None, "A")], 1000.0);
    assert_eq!(memory.recent(1000.0).len(), 1);
    assert!(memory.recent(1000.0 + AutoplayMemory::SPAN + 1.0).is_empty());
    let settings = Settings::memory();
    memory.save(&settings);
    assert_eq!(AutoplayMemory::load(&settings), memory);
}
