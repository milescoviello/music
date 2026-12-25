use super::*;

fn play(at: f64, song: &str, source: &str) -> Play {
    Play {
        at,
        song_id: Some(song.into()),
        title: format!("Title {song}"),
        artist: "Test Artist".into(),
        album: "Album A".into(),
        album_id: Some("a".into()),
        artist_id: Some("r".into()),
        duration: 200,
        source: source.into(),
    }
}

fn times(plays: &[Play]) -> Vec<f64> {
    plays.iter().map(|play| play.at).collect()
}

#[test]
fn the_same_start_twice_is_one_play_and_the_servers() {
    let devices = [1000.0, 1050.0, 2000.0].map(|at| play(at, "s1", "phone"));
    let plays = merged(devices.into(), vec![play(1010.0, "s1", "server")]);
    assert_eq!(times(&plays), [1010.0, 2000.0]);
    assert_eq!(plays[0].source, "server");
}

#[test]
fn a_log_played_back_in_a_burst_is_left_out() {
    let mut plays: Vec<Play> = (0..25)
        .map(|n| play(60_000.0 + n as f64, &format!("x{n}"), "phone"))
        .collect();
    plays.push(play(10.0, "s1", "phone"));
    assert_eq!(times(&merged(plays, Vec::new())), [10.0]);
}

#[test]
fn round_numbers_are_told_as_they_are_crossed() {
    let after: Vec<Play> = (0..100).map(|n| play(n as f64 * 300.0, "s1", "phone")).collect();
    let found = milestones(&Aliases::default(), &after[..99], &after);
    assert_eq!(
        found,
        [
            json!({"kind": "artist", "name": "Test Artist", "plays": 100}),
            json!({"kind": "song", "title": "Title s1", "artist": "Test Artist", "plays": 100}),
        ]
    );
    let mut long = after.clone();
    long[99].duration = 260 * 3600;
    assert!(milestones(&Aliases::default(), &after, &long).contains(&json!({"kind": "hours", "hours": 250})));
}

#[test]
fn a_period_is_days_on_the_wall_clock() {
    let now = ZONE.with_ymd_and_hms(2026, 3, 10, 9, 30, 0).unwrap();
    let hours = |name: &str| {
        let period = period(name, None, None, now).unwrap();
        (period.to - period.from) / 3600.0
    };
    assert_eq!((hours("today"), hours("yesterday")), (9.5, 24.0));
    assert_eq!(hours("week"), 7.0 * 24.0 - 1.0);
    assert_eq!(hours("last-year"), 365.0 * 24.0);
    assert_eq!(period("today", None, None, now).unwrap().from, 1773115200.0);
    let into_the_gap = ZONE.with_ymd_and_hms(2026, 3, 15, 2, 30, 0).unwrap();
    let week = period("week", None, None, into_the_gap).unwrap();
    assert_eq!((week.to - week.from) / 3600.0, 7.0 * 24.0 - 1.0);
    let dates = period("week", Some("2026-01-02"), Some("2026-01-03"), now).unwrap();
    assert_eq!(
        (dates.to - dates.from, dates.label.as_str()),
        (172_800.0, "2026-01-02 to 2026-01-03")
    );
    assert_eq!(dates.from, 1767330000.0);
    let open = period("", None, Some("2026-01-03"), now).unwrap();
    assert_eq!(
        (open.from, open.label.as_str()),
        (946702800.0, "the start to 2026-01-03")
    );
    assert_eq!(period("decade", None, None, now).unwrap_err().status, 400);
    assert_eq!(period("", Some("soon"), None, now).unwrap_err().status, 400);
}

fn history() -> Vec<Play> {
    let mut plays = vec![
        play(1767340800.0, "s1", "phone"),
        play(1767350800.0, "s2", "phone"),
        play(1798700000.0, "s1", "server"),
    ];
    plays.push(Play {
        artist: "Guest & Co".into(),
        artist_id: None,
        album: "Album B".into(),
        album_id: None,
        song_id: None,
        ..play(1798800000.0, "s3", "phone")
    });
    plays
}

#[test]
fn a_period_is_counted_with_its_most_played() {
    let stats = stats(&Aliases::default(), &history(), 0.0, 1798750000.0, 1);
    assert_eq!(
        stats,
        json!({"from": 0.0, "to": 1798750000.0, "plays": 3, "minutes": 10, "hours": 0.2, "days": 2, "artists": 1,
            "songs": 2, "topArtists": [{"name": "Test Artist", "plays": 3, "minutes": 10}],
            "topAlbums": [{"name": "Album A", "artist": "Test Artist", "plays": 3}],
            "topSongs": [{"id": "s1", "title": "Title s1", "artist": "Test Artist", "album": "Album A", "plays": 2}]})
    );
}

#[test]
fn one_artist_album_or_song_is_told_across_the_years() {
    let aliases = Aliases::default();
    let artist = about(&aliases, &history(), &About::Artist("test artist")).unwrap();
    assert_eq!((&artist["plays"], &artist["rank"]), (&json!(3), &json!(1)));
    assert_eq!(artist["byYear"], json!({"2026": 3}));
    assert_eq!(artist["topSongs"][0], json!({"title": "Title s1", "plays": 2}));
    assert_eq!(about(&aliases, &history(), &About::Artist("r")).unwrap()["plays"], 3);
    let guest = about(&aliases, &history(), &About::Artist("guest&co")).unwrap();
    assert_eq!(
        (&guest["rank"], &guest["first"]["song"]["id"]),
        (&json!(2), &Value::Null)
    );
    let song = about(&aliases, &history(), &About::Song("s1")).unwrap();
    assert_eq!(
        (&song["plays"], &song["rank"], &song["topSongs"]),
        (&json!(2), &Value::Null, &Value::Null)
    );
    assert_eq!(
        about(&aliases, &history(), &About::Album("Album C")).unwrap(),
        json!({"plays": 0})
    );
    assert_eq!(about(&aliases, &history(), &About::Album("!")).unwrap_err().status, 400);
}
