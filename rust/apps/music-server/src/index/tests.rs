use super::*;

fn vector(hot: &[(usize, f32)]) -> Vec<u8> {
    let mut values = [0.01f32; DIMENSIONS];
    for (at, value) in hot {
        values[*at] = *value;
    }
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn row(id: &str, album: &str, artist: &str, title: &str, vector: Vec<u8>) -> IndexRow {
    IndexRow {
        id: id.into(),
        album_id: album.into(),
        artist_id: artist.into(),
        track_artist_id: artist.into(),
        title: title.into(),
        artist: artist.into(),
        plays: 0,
        vector,
    }
}

fn index() -> Index {
    Index::new(vec![
        row("rock1", "A", "x", "Song One", vector(&[(0, 0.9), (1, 0.1)])),
        row("rock2", "A", "x", "Song Two", vector(&[(0, 0.85), (1, 0.15)])),
        row("rock3", "B", "y", "Other Rock", vector(&[(0, 0.8), (1, 0.2)])),
        row("rock1live", "C", "x", "Song One (Live)", vector(&[(0, 0.9), (1, 0.1)])),
        row("jazz1", "D", "z", "Blue", vector(&[(9, 0.9)])),
        row("jazz2", "D", "z", "Green", vector(&[(9, 0.8), (0, 0.1)])),
        row("mid", "E", "w", "Between", vector(&[(0, 0.6), (9, 0.6)])),
    ])
}

fn ids(hits: Option<Vec<Hit>>) -> Vec<String> {
    hits.expect("a known track").into_iter().map(|hit| hit.id).collect()
}

#[test]
fn nearest_first_never_itself_or_another_version() {
    let near = ids(index().similar("rock1", 3, false, None));
    assert_eq!(near[0], "rock2");
    assert!(!near.contains(&"rock1".into()) && !near.contains(&"rock1live".into()));
}

#[test]
fn an_artist_or_a_distance_can_be_left_out() {
    let index = index();
    let others = ids(index.similar("rock1", 2, true, None));
    assert_eq!(others[0], "rock3");
    assert!(others.iter().all(|id| index.artist_of(id) != Some("x")));
    let close = index.similar("rock1", 10, false, Some(0.05)).unwrap();
    assert!(!close.is_empty() && close.iter().all(|hit| hit.distance <= 0.05 && hit.id != "jazz1"));
}

#[test]
fn unknown_is_none_not_empty() {
    assert!(index().similar("nope", 5, false, None).is_none());
    assert!(index().path("rock1", "nope", 5).is_none());
    assert!(index().radio(&["nope".into()], &[], 5).is_none());
}

#[test]
fn a_path_goes_from_one_sound_to_the_other() {
    let index = index();
    let way = ids(index.path("rock1", "jazz1", 3));
    assert!(way.contains(&"mid".into()) && !way.contains(&"rock1".into()) && !way.contains(&"jazz1".into()));
    assert!(
        way.windows(2)
            .all(|pair| index.artist_of(&pair[0]) != index.artist_of(&pair[1]))
    );
}

#[test]
fn a_radio_leaves_out_its_seeds_and_what_is_queued() {
    let heard = ids(index().radio(&["rock1".into()], &["rock2".into()], 5));
    assert!(
        ["rock1", "rock2", "rock1live"]
            .iter()
            .all(|id| !heard.contains(&id.to_string()))
    );
}

#[test]
fn albums_and_artists_have_neighbours() {
    let albums = ids(index().similar_albums("A", 20, true));
    assert_eq!(albums[0], "B");
    assert!(!albums.contains(&"A".into()) && !albums.contains(&"C".into()));
    assert_eq!(ids(index().similar_artists("x", 20))[0], "y");
}

#[test]
fn tags_name_the_strongest_outputs() {
    assert_eq!(index().tags("jazz1", 1).unwrap()[0].tag, TAGS[9]);
    assert_eq!(ids(index().tagged("JAZZ", 1)), ["jazz1"]);
    assert!(index().tagged("no such tag", 1).is_none());
}

#[test]
fn stored_readings_with_one_that_is_no_number_are_no_answer() {
    let stored = |values: &[f32]| -> Vec<u8> { values.iter().flat_map(|v| f16::from_f32(*v).to_le_bytes()).collect() };
    assert_eq!(
        stored_levels(&stored(&[-40.0, -12.5, -9.0])),
        Some(vec![-40.0, -12.5, -9.0])
    );
    assert_eq!(stored_levels(&stored(&[-40.0, f32::NAN, -9.0])), None);
    assert_eq!(stored_levels(&stored(&[-40.0, f32::INFINITY])), None);
}

#[test]
fn bucketing_matches_the_app() {
    let readings = [-40.0, -40.0, -20.0, -10.0, -30.0, -30.0, -30.0, -10.0];
    assert_eq!(bucket_levels(&readings, 4), [-40.0, -15.0, -30.0, -20.0]);
    assert_eq!(bucket_levels(&readings, 0), readings.map(f64::from));
    assert_eq!(bucket_levels(&readings[..3], 128), [-40.0, -40.0, -20.0]);
    let rising: Vec<f32> = (0..10).map(|i| i as f32 - 40.0).collect();
    assert_eq!(bucket_levels(&rising, 3), [-39.0, -36.0, -32.5]);
}

#[test]
fn titles_lose_their_last_bracket() {
    assert_eq!(clean_title("Song (Live) [2011 Remaster]"), "song (live)");
    assert_eq!(clean_title("(Intro)"), "(intro)");
}
