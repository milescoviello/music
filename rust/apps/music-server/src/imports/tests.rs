use std::io::Write;

use rusqlite::{Connection, params};
use serde_json::json;
use zip::write::SimpleFileOptions;

use super::*;
use crate::names::Aliases;

const ACTIVITY: &str = "Apple Music Activity/Apple Music Play Activity.csv";

const APPLE: &str = "\
Album Name,Song Name,Artist Name,Event Start Timestamp,Event End Timestamp,Play Duration Milliseconds,Media Duration In Milliseconds,Event Type
Glass Harbor,Low Tide,The Lanterns,2023-06-01T10:00:00.000Z,2023-06-01T10:03:21.000Z,201000,201600,PLAY_END
Glass Harbor,Low Tide,The Lanterns,2023-06-01T10:05:00.000Z,2023-06-01T10:05:10.000Z,10000,201600,PLAY_END
";

type Copy<'a> = (&'a str, &'a str, &'a str, &'a str);

fn aliases() -> Aliases {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("aliases.json");
    std::fs::write(&path, r#"{"Other Name": "Test Artist"}"#).unwrap();
    Aliases::read(&path).unwrap()
}

fn with_songs<'a>(aliases: &'a Aliases, songs: &[Copy]) -> Library<'a> {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(
            "create table media_file (id text, title text, artist text, album text, album_id text,
                album_artist_id text, artist_id text, duration real, tags text)",
        )
        .unwrap();
    for (id, title, artist, album) in songs {
        let (duration, tags) = match *id {
            "s1" => (201.6, r#"{"genre": [{"id": "g", "value": "Dream Pop"}]}"#),
            _ => (180.0, "{}"),
        };
        connection
            .execute(
                "insert into media_file values (?, ?, ?, ?, ?, 'ar', 'ar', ?, ?)",
                params![id, title, artist, album, format!("a-{id}"), duration, tags],
            )
            .unwrap();
    }
    Library::read(&connection, aliases).unwrap()
}

fn library(aliases: &Aliases) -> Library<'_> {
    with_songs(
        aliases,
        &[
            ("s1", "Low Tide", "The Lanterns", "Glass Harbor"),
            ("s2", "Paper Moons (Remastered)", "Juniper Vale", "Night Bus"),
        ],
    )
}

struct Read {
    upload: Upload,
    events: Vec<Event>,
    matched: usize,
}

fn read_text(name: &str, text: impl Into<Vec<u8>>) -> Read {
    let aliases = aliases();
    let upload = read(name, text.into()).unwrap();
    let (events, matched) = upload.events(&library(&aliases));
    Read {
        upload,
        events,
        matched,
    }
}

impl Read {
    fn songs(&self) -> Vec<(&str, i64)> {
        self.events
            .iter()
            .map(|event| (event.song_id.as_str(), event.duration))
            .collect()
    }

    fn count(&self, name: &str) -> usize {
        self.upload.counts[name]
    }
}

fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        archive.start_file(*name, SimpleFileOptions::default()).unwrap();
        archive.write_all(data).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn watched(header: &str, title: &str, channel: &str, at: &str) -> Value {
    json!({"header": header, "title": title, "titleUrl": "https://www.youtube.com/watch?v=x",
        "subtitles": [{"name": channel}], "time": at})
}

#[test]
fn youtube_keeps_music_only_and_matches_the_library() {
    let history = json!([
        watched("YouTube Music", "Watched Low Tide", "The Lanterns - Topic", "2024-03-01T20:15:00.000Z"),
        watched("YouTube", "Watched Paper Moons", "Juniper Vale - Topic", "2024-03-02T08:00:00Z"),
        watched("YouTube", "Watched How to fix a bike", "Bike Channel", "2024-03-02T09:00:00Z"),
        {"header": "YouTube Music", "title": "Watched https://www.youtube.com/watch?v=x", "time": "2024-03-03T09:00:00Z"},
        watched("YouTube Music", "Watched Unknown Song", "Somebody", "2024-03-04T09:00:00Z"),
    ]);
    let read = read_text("watch-history.json", history.to_string());
    assert_eq!((read.upload.source, read.matched), ("youtube", 2));
    assert_eq!(
        (read.count("read"), read.count("notMusic"), read.count("tooShort")),
        (5, 1, 0)
    );
    assert_eq!(read.songs(), [("s1", 201), ("s2", 180), ("", 215)]);
    let first = serde_json::to_value(&read.events[0]).unwrap();
    assert_eq!(
        first,
        json!({"id": "7EA608FE-F182-5DFB-B6FA-D6F89AF2468D", "kind": "play", "at": 1709324100.0, "songID": "s1",
            "title": "Low Tide", "artist": "The Lanterns", "album": "Glass Harbor", "genre": "Dream Pop",
            "duration": 201, "albumID": "a-s1", "artistID": "ar", "coverArt": "al-a-s1", "source": "youtube"})
    );
    assert_eq!(read.events[2].artist, "Somebody");
}

fn cell(header: &str, body: &str, details: &str) -> String {
    format!(
        r#"<div class="outer-cell mdl-cell"><div class="mdl-grid"><div class="header-cell"><p class="mdl-typography--title">{header}<br></p></div><div class="content-cell mdl-typography--body-1">{body}</div><div class="content-cell mdl-typography--caption"><b>Products:</b><br>&emsp;YouTube<br>{details}</div></div></div>"#
    )
}

#[test]
fn takeouts_page_reads_as_its_json_does() {
    let link =
        |id: &str, title: &str| format!(r#"Watched&nbsp;<a href="https://www.youtube.com/watch?v={id}">{title}</a>"#);
    let channel = |name: &str| format!(r#"<a href="https://www.youtube.com/channel/x">{name}</a>"#);
    let entry = |header: &str, title: &str, by: &str, at: &str| {
        cell(
            header,
            &format!("{}<br>{}<br>{at}<br>", link("a", title), channel(by)),
            "",
        )
    };
    let page = [
        entry(
            "YouTube Music",
            "Low Tide",
            "The Lanterns - Topic",
            "Mar 1, 2024, 3:15:00 PM EST",
        ),
        entry(
            "YouTube",
            "Juniper Vale - Paper Moons (Official Video)",
            "Night Bus Records",
            "Mar 2, 2024, 8:00:00\u{202f}AM EST",
        ),
        entry(
            "YouTube",
            "Paper Moons, but every note is a cat",
            "Cat Covers",
            "Mar 2, 2024, 9:00:00 AM EST",
        ),
        entry("YouTube", "Ωμέγα &amp; more", "Δέλτα", "Mar 3, 2024, 9:00:00 AM EST"),
        cell(
            "YouTube",
            &format!(
                "{}<br>Watched at 1:23 AM<br>Mar 4, 2024, 9:00:00 AM EST<br>",
                link("e", "Buy a thing")
            ),
            "<b>Details:</b><br>&emsp;From Google Ads<br>",
        ),
    ]
    .concat();
    let read = read_text(
        "Takeout/history/watch-history.html",
        format!("<html><body>{page}</body></html>"),
    );
    assert_eq!(
        (read.upload.source, read.count("read"), read.count("notMusic")),
        ("youtube", 5, 1)
    );
    let titles: Vec<&str> = read.upload.plays.iter().map(|play| play.title.as_str()).collect();
    assert_eq!((titles[0], titles[3]), ("Low Tide", "Ωμέγα & more"));
    let began: Vec<f64> = read.events.iter().map(|event| event.at).collect();
    assert_eq!(began, [1709324100.0, 1709384400.0]);
    assert_eq!((read.songs(), read.matched), (vec![("s1", 201), ("s2", 180)], 2));
}

#[test]
fn a_youtube_play_ran_until_the_next_one_and_a_skip_is_none() {
    let entry = |title: &str, artist: &str, at: &str| {
        watched(
            "YouTube Music",
            &format!("Watched {title}"),
            &format!("{artist} - Topic"),
            at,
        )
    };
    let newest_first = json!([
        entry("Unknown Song", "Somebody", "2024-03-01T20:20:00Z"),
        entry("Paper Moons", "Juniper Vale", "2024-03-01T20:18:30Z"),
        entry("Low Tide", "The Lanterns", "2024-03-01T20:18:20Z"),
        entry("Low Tide", "The Lanterns", "2024-03-01T20:10:00Z"),
        entry("Paper Moons", "Juniper Vale", "2024-03-01T20:10:00Z"),
    ]);
    let read = read_text("watch-history.json", newest_first.to_string());
    assert_eq!(read.count("tooShort"), 2);
    assert_eq!(read.songs(), [("", 215), ("s2", 90), ("s1", 201)]);
}

#[test]
fn a_video_played_in_youtube_music_is_read_like_a_music_video() {
    let title = "Watched Juniper Vale - Paper Moons (Official Video)";
    let history = json!([watched(
        "YouTube Music",
        title,
        "JuniperValeVEVO",
        "2024-03-01T20:00:00Z"
    )]);
    assert_eq!(
        read_text("watch-history.json", history.to_string()).songs(),
        [("s2", 180)]
    );
}

#[test]
fn a_remix_or_a_live_take_is_not_the_song_played() {
    let aliases = aliases();
    let library = with_songs(
        &aliases,
        &[
            ("r1", "Paper Moons (Club remix)", "Test Artist", "Remixed"),
            ("g1", "Paper Moons", "Other Name", "First Album"),
            ("r2", "Low Light (Night remix)", "Test Artist", "Remixed"),
            (
                "l1",
                "Harbour Song (live at the Town Hall, 4/22/1982)",
                "Iron Meadow",
                "Live Rules",
            ),
            ("p1", "Harbour Song", "Iron Meadow", "Harbour Song"),
            (
                "m1",
                "Field Lines (mono single)",
                "Paper Gulls",
                "The Singles Collection",
            ),
            ("m2", "Field Lines", "Paper Gulls", "Second Album"),
            (
                "c1",
                "Have You Seen the Tide? (mono single)",
                "Paper Gulls",
                "The Singles Collection",
            ),
            ("d1", "Low Tide", "The Lanterns", "Best Of"),
            ("d2", "Low Tide", "The Lanterns", "Glass Harbor"),
        ],
    );
    for (artist, title, album, expected) in [
        ("Test Artist", "Paper Moons", Some("First Album"), Some("g1")),
        ("Test Artist", "Paper Moons", None, Some("g1")),
        ("Test Artist", "Low Light", Some("First Album"), None),
        ("Test Artist", "Paper Moons (Club remix)", None, Some("r1")),
        ("Iron Meadow", "Harbour Song", None, Some("p1")),
        ("Iron Meadow", "Harbour Song (Live)", None, Some("l1")),
        ("Paper Gulls", "Field Lines", None, Some("m2")),
        ("Paper Gulls", "Have You Seen the Tide?", None, Some("c1")),
        ("The Lanterns", "Low Tide", Some("Glass Harbor"), Some("d2")),
        ("The Lanterns", "Low Tide", None, Some("d1")),
        ("Lantern Club", "Low Tide", Some("Best Of"), Some("d1")),
        ("Δέλτα", "Ωμέγα", None, None),
    ] {
        let found = library.find(artist, title, album).map(|song| song.id.as_str());
        assert_eq!(found, expected, "{artist}: {title}");
    }
}

#[test]
fn apple_music_counts_listens_and_drops_short_ones() {
    let read = read_text("Apple Music Play Activity.csv", APPLE);
    assert_eq!((read.upload.source, read.count("tooShort")), ("apple", 1));
    assert_eq!(read.songs(), [("s1", 201)]);
}

#[test]
fn a_day_of_a_track_is_so_many_plays() {
    let daily = "Country,Track Identifier,Date Played,Hours,Play Duration Milliseconds,Play Count,Track Description\n\
        US,1,20230702,\"21, 22\",400000,2,The Lanterns - Low Tide\n";
    let read = read_text("Apple Music - Play History Daily Tracks.csv", daily);
    assert_eq!(read.songs(), [("s1", 200), ("s1", 200)]);
    assert_eq!(
        read.events.iter().map(|event| event.at).collect::<Vec<_>>(),
        [1688331600.0, 1688335440.0]
    );
}

#[test]
fn a_play_with_no_artist_takes_it_from_the_rest_of_apples_export() {
    let activity = "\
Song Name,Album Name,Container Artist Name,Event Type,Event Start Timestamp,Event End Timestamp,Play Duration Milliseconds,Media Duration In Milliseconds,Start Position In Milliseconds,End Position In Milliseconds
Low Tide,Glass Harbor,,PLAY_START,2023-06-01T10:00:00.000Z,,0,201600,0,0
Low Tide,Glass Harbor,,PLAY_END,2023-06-01T10:00:00.000Z,2023-06-01T10:01:00.000Z,60000,201600,0,60000
Low Tide,Glass Harbor,,LYRIC_DISPLAY,2023-06-01T10:00:05.000Z,2023-06-01T10:00:55.000Z,50000,201600,0,0
Low Tide,Glass Harbor,,PLAY_END,2023-06-01T10:20:00.000Z,2023-06-01T10:22:21.000Z,141000,201600,60500,201600
Paper Moons (Remastered),Night Bus,,PLAY_END,2023-06-02T08:00:00.000Z,2023-06-02T08:00:20.000Z,20000,180000,0,20000
Paper Moons (Remastered),Night Bus,,PLAY_END,2023-06-02T08:05:00.000Z,2023-06-02T08:05:20.000Z,20000,180000,20000,40000
Paper Moons (Remastered),Night Bus,,PLAY_END,2023-06-03T09:00:00.000Z,2023-06-03T09:03:00.000Z,180000,180000,0,180000
Elsewhere,Somewhere,,PLAY_END,2023-06-04T09:00:00.000Z,2023-06-04T09:03:00.000Z,180000,180000,0,180000
";
    let daily = "Country,Track Identifier,Date Played,Hours,Play Duration Milliseconds,Play Count,Track Description\n\
        US,1,20230601,\"9, 10\",201000,1,The Lanterns - Low Tide\n\
        US,2,20230601,10,100000,1,Somebody Else - Low Tide\n";
    let songs = json!([
        {"Title": "Paper Moons (Remastered)", "Artist": "Juniper Vale", "Album": "Night Bus", "Album Artist": "Juniper Vale"},
        {"Title": "Low Tide", "Artist": "The Lanterns", "Album": "Glass Harbor"}])
    .to_string();
    let songs = zipped(&[("Apple Music Library Tracks.json", songs.as_bytes())]);
    let export = zipped(&[
        (ACTIVITY, activity.as_bytes()),
        (
            "Apple Music Activity/Apple Music - Play History Daily Tracks.csv",
            daily.as_bytes(),
        ),
        ("Apple Music Activity/Apple Music Library Tracks.json.zip", &songs),
    ]);
    let read = read_text("Apple_Media_Services.zip", export);
    let heard: Vec<(&str, &str, Option<i64>)> = read
        .upload
        .plays
        .iter()
        .map(|play| (play.artist.as_str(), play.title.as_str(), play.seconds))
        .collect();
    assert_eq!(
        heard,
        [
            ("The Lanterns", "Low Tide", Some(201)),
            ("Juniper Vale", "Paper Moons (Remastered)", Some(40)),
            ("Juniper Vale", "Paper Moons (Remastered)", Some(180)),
            ("Unknown Artist", "Elsewhere", Some(180)),
        ]
    );
    assert_eq!(
        read.upload.counts,
        BTreeMap::from([
            ("read", 8),
            ("notPlays", 2),
            ("joined", 2),
            ("tooShort", 0),
            ("noArtist", 1)
        ])
    );
    assert_eq!(read.matched, 3);
}

#[test]
fn a_song_dragged_along_is_one_listen_never_longer_than_the_song() {
    let activity = "\
Song Name,Album Name,Artist Name,Event Type,Event Start Timestamp,Event End Timestamp,Play Duration Milliseconds,Media Duration In Milliseconds,Start Position In Milliseconds,End Position In Milliseconds,End Reason Type
Low Tide,Glass Harbor,The Lanterns,PLAY_END,2023-06-01T10:00:00.000Z,2023-06-01T10:01:00.000Z,60000,201600,0,60000,SCRUB_BEGIN
Low Tide,Glass Harbor,The Lanterns,PLAY_END,2023-06-01T10:01:02.000Z,2023-06-01T10:02:02.000Z,60000,201600,120000,180000,NATURAL_END_OF_TRACK
Low Tide,Glass Harbor,The Lanterns,PLAY_END,2023-06-02T03:00:00.000Z,2023-06-02T23:00:00.000Z,72000000,201600,0,50000,OTHER
";
    let read = read_text("Apple Music Play Activity.csv", activity);
    assert_eq!(
        (read.songs(), read.count("joined")),
        (vec![("s1", 120), ("s1", 201)], 1)
    );
}

#[test]
fn a_history_is_found_inside_nested_zips() {
    let inner = zipped(&[(ACTIVITY, APPLE.as_bytes())]);
    let outer = zipped(&[
        ("Apple_Media_Services.zip", &inner),
        ("Other/notes.txt", b"nothing here"),
    ]);
    assert_eq!(read_text("export.zip", outer).songs(), [("s1", 201)]);
}

#[test]
fn spotifys_extended_and_basic_histories_are_read() {
    let extended = json!([
        {"ts": "2022-05-01T20:03:21Z", "ms_played": 201000, "master_metadata_track_name": "Low Tide",
            "master_metadata_album_artist_name": "The Lanterns", "master_metadata_album_album_name": "Glass Harbor"},
        {"ts": "2022-05-01T20:04:00Z", "ms_played": 5000, "master_metadata_track_name": "Low Tide",
            "master_metadata_album_artist_name": "The Lanterns"},
        {"ts": "2022-05-02T08:00:00Z", "ms_played": 1800000, "episode_name": "A podcast"},
    ]);
    let read = read_text("Streaming_History_Audio_2022.json", extended.to_string());
    assert_eq!(
        (read.upload.source, read.count("read"), read.count("tooShort")),
        ("spotify", 3, 1)
    );
    assert_eq!((read.songs(), read.events[0].at), (vec![("s1", 201)], 1651435200.0));
    let basic = json!([{"endTime": "2021-03-04 10:05", "artistName": "Juniper Vale", "trackName": "Paper Moons",
        "msPlayed": 180000}]);
    let read = read_text("StreamingHistory_music_0.json", basic.to_string());
    assert_eq!((read.songs(), read.matched), (vec![("s2", 180)], 1));
}

#[test]
fn anything_else_is_refused() {
    assert!(matches!(
        read("notes.txt", b"just some text".to_vec()),
        Err(Failed::Unknown(_))
    ));
    assert!(matches!(
        read("watch-history.json", b"[{".to_vec()),
        Err(Failed::Broken(_))
    ));
    assert!(matches!(
        read("export.zip", b"PK\x03\x04 not a zip".to_vec()),
        Err(Failed::Broken(_))
    ));
}
