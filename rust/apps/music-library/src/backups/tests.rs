use super::*;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn library() -> (tempfile::TempDir, Library, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(&dir.path().join("library.db")).unwrap();
    library
        .write(|t| {
            t.execute_batch(
                "create table media_file (id text primary key, title text, artist text, album text, path text,
                                          duration real, size integer);
                 create table playlist (id text primary key, name text, comment text, duration real, song_count integer,
                                        public bool, created_at text, updated_at text, path text, sync bool, size integer,
                                        owner_id text, rules text, evaluated_at text);
                 create table playlist_tracks (id integer, playlist_id text, media_file_id text);
                 insert into media_file values ('a', 'Song A', 'Test Artist', 'Album', '/music/a.flac', 200, 1),
                                               ('b', 'Song B', 'Test Artist', 'Album', '/music/b.flac', 180, 1),
                                               ('c', 'Song C', 'Test Artist', 'Album', '/music/c.flac', 160, 1);
                 insert into playlist (id, name, comment, public, owner_id, rules) values
                     ('mix', 'Mix', 'for tests', 0, 'u1', null), ('other', 'Other', '', 0, 'u1', ''),
                     ('smart', 'Smart', '', 0, 'u1', '{\"all\":[]}');",
            )?;
            playlists::keep_when_added(t)?;
            playlists::replace_tracks(t, "mix", &["c".into(), "a".into(), "b".into()], 1_000.0, false)?;
            playlists::replace_tracks(t, "other", &["b".into()], 1_000.0, false)?;
            playlists::replace_tracks(t, "smart", &["a".into()], 1_000.0, true)
        })
        .unwrap();
    let folder = dir.path().join("backups");
    (dir, library, folder)
}

fn songs_of(library: &Library, playlist: &str) -> Vec<String> {
    songs_by(library, playlist, "id")
}

fn songs_by(library: &Library, playlist: &str, column: &str) -> Vec<String> {
    let connection = library.read().unwrap();
    let mut query = connection
        .prepare(&format!(
            "select media_file_id from playlist_tracks where playlist_id = ?1 order by {column}"
        ))
        .unwrap();
    let songs = query.query_map([playlist], |row| row.get(0)).unwrap();
    songs.collect::<Result<_, _>>().unwrap()
}

#[test]
fn a_copy_is_due_once_a_night_whenever_the_server_started() {
    let folder = tempfile::tempdir().unwrap();
    assert!(is_due(folder.path(), at("2026-06-10T12:00:00Z")), "none made yet");
    std::fs::write(folder.path().join("library-20260609T235900Z.db"), "").unwrap();
    assert!(
        !is_due(folder.path(), at("2026-06-10T06:59:00Z")),
        "before 03:00 in New York"
    );
    assert!(is_due(folder.path(), at("2026-06-10T07:00:00Z")));
    assert!(
        is_due(folder.path(), at("2026-06-12T20:00:00Z")),
        "missed while it was off"
    );
    std::fs::write(folder.path().join("library-20260610T070003Z.db"), "").unwrap();
    assert!(!is_due(folder.path(), at("2026-06-11T06:59:00Z")));
    assert!(is_due(folder.path(), at("2026-06-11T07:00:00Z")));
    std::fs::write(folder.path().join("library-20261215T080000Z.db"), "").unwrap();
    assert!(
        !is_due(folder.path(), at("2026-12-16T07:59:00Z")),
        "an hour later in winter"
    );
    assert!(is_due(folder.path(), at("2026-12-16T08:00:00Z")));
}

#[test]
fn the_playlists_are_saved_beside_the_library_and_the_oldest_go() {
    let (_dir, library, folder) = library();
    for day in 1..=(KEPT + 2) {
        make(&library, &folder, &format!("202601{day:02}T080000Z")).unwrap();
    }
    for (prefix, suffix) in [("library-", ".db"), ("playlists-", ".json")] {
        let kept = dated(&folder, prefix, suffix).unwrap();
        assert_eq!((kept.len(), kept[0].0.as_str()), (KEPT, "20260103T080000Z"));
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2 * KEPT);
}

#[test]
fn one_playlist_is_put_back_and_the_others_are_left() {
    let (_dir, library, folder) = library();
    let file = save_playlists(&library, &folder, PLAYLISTS, "20260101T080000Z").unwrap();
    library
        .write(|t| {
            t.execute("update playlist set name = 'Renamed' where id = 'mix'", [])?;
            playlists::replace_tracks(t, "mix", &["b".into()], 2_000.0, false)?;
            playlists::replace_tracks(t, "other", &["c".into()], 2_000.0, false)?;
            t.execute("update media_file set id = 'a2' where id = 'a'", [])?;
            t.execute("delete from media_file where id = 'b'", [])
        })
        .unwrap();

    let restored = restore(&library, &folder, &file, "Mix", 3_000.0).unwrap();
    assert_eq!((restored.name.as_str(), restored.songs), ("Mix", 2));
    assert_eq!(restored.gone, ["Test Artist - Song B"]);
    assert_eq!(
        songs_of(&library, "mix"),
        ["c", "a2"],
        "a song with a new id is found by its file"
    );
    assert_eq!(songs_of(&library, "other"), ["c"]);
    assert_eq!(
        dated(&folder, PLAYLISTS, ".json").unwrap().len(),
        1,
        "no nightly file was touched"
    );
    let before: Saved = serde_json::from_slice(&std::fs::read(&restored.as_it_was).unwrap()).unwrap();
    assert!(
        before.playlists.iter().any(|p| p.name == "Renamed"),
        "kept as it was before"
    );
}

#[test]
fn a_deleted_playlist_comes_back_and_an_unknown_one_is_refused() {
    let (_dir, library, folder) = library();
    library
        .write(|t| {
            playlists::replace_tracks(t, "mix", &["b".into()], 1_500.0, false)?;
            playlists::replace_tracks(t, "mix", &["c".into(), "a".into(), "b".into()], 1_600.0, false)
        })
        .unwrap();
    let file = save_playlists(&library, &folder, PLAYLISTS, "20260101T080000Z").unwrap();
    library
        .write(|t| t.execute_batch("delete from playlist_tracks; delete from playlist"))
        .unwrap();
    assert_eq!(restore(&library, &folder, &file, "mix", 3_000.0).unwrap().songs, 3);
    assert_eq!(
        songs_by(&library, "mix", "added_at"),
        ["b", "c", "a"],
        "and when each was added"
    );
    assert_eq!(songs_of(&library, "mix"), ["c", "a", "b"]);
    restore(&library, &folder, &file, "Smart", 3_000.0).unwrap();
    let rules: String = library
        .read()
        .unwrap()
        .query_row("select rules from playlist where id = 'smart'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rules, "{\"all\":[]}");
    assert!(restore(&library, &folder, &file, "None", 3_000.0).is_err());
}
