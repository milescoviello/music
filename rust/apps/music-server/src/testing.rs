use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use rusqlite::Connection;

use crate::config::Config;
use crate::library::Track;

pub fn track(id: &str) -> Track {
    Track {
        id: id.into(),
        path: format!("/music/{id}.flac"),
        album_id: "album".into(),
        album_artist_id: "artist".into(),
        track_artist_id: "artist".into(),
        title: id.into(),
        artist: "Test Artist".into(),
        album: "Test Album".into(),
        album_artist: "Test Artist".into(),
        duration: 200.0,
        year: 2020,
        plays: 0,
        fingerprint: "audio:flac:44100:16:2:200.000".into(),
    }
}

pub fn config(folder: &Path) -> Config {
    Config {
        library_db: folder.join("library.db"),
        path_map: vec![("/music".into(), folder.join("music").display().to_string())],
        data: folder.join("data"),
        host: "127.0.0.1".into(),
        port: 0,
        token: String::new(),
        also_at: vec!["198.51.100.4".into()],
        ticketmaster_key: String::new(),
        shows_place: String::new(),
        shows_radius: 60,
        library_url: "http://127.0.0.1:1".into(),
        grab_url: "http://127.0.0.1:1".into(),
        video_tool: folder.join("yt-dlp"),
        ollama: "http://127.0.0.1:1".into(),
        translate_model: String::new(),
        workers: 2,
        analyser: folder.join("worker"),
        beat_network: folder.join("network.onnx"),
        japanese_dictionary: folder.join("unidic"),
        resync_hours: 6.0,
    }
}

pub fn library(folder: &Path) -> Connection {
    let connection = Connection::open(folder.join("library.db")).unwrap();
    connection
        .execute_batch(
            "create table library (id integer, name text, path text);
             create table media_file (id text, library_id integer, path text, album_id text, album_artist_id text,
                 artist_id text, title text, artist text, album text, album_artist text, duration real, year integer,
                 suffix text, sample_rate integer, bit_depth integer, channels integer, missing integer);
             create table annotation (item_id text, item_type text, play_count integer);
             insert into library values (1, 'Music', '/music/first/');
             insert into media_file values
                 ('a', 1, 'a.flac', 'al1', 'ar1', 'ar1', 'Song A', 'Test Artist', 'Album A', 'Test Artist', 200.5, 2020,
                  'FLAC', 44100, 16, 2, 0),
                 ('b', 1, 'b.mp3', 'al1', null, 'ar2', 'Song B', 'Guest', 'Album A', 'Test Artist', 100, null,
                  'mp3', 44100, null, 2, 0),
                 ('gone', 1, 'c.mp3', 'al2', 'ar1', 'ar1', 'Song C', 'Test Artist', 'Album B', null, 90, 1999,
                  'mp3', 44100, null, 2, 1);
             insert into annotation values ('a', 'media_file', 3), ('a', 'media_file', 2), ('al1', 'album', 9);",
        )
        .unwrap();
    connection
}

pub fn script(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
