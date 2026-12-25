use std::sync::mpsc;

use rusqlite::Connection;

use super::*;
use crate::fetch::Failed;

fn plays(rows: &[(&str, i64)]) -> Plays {
    rows.iter().map(|(name, plays)| (name.to_string(), *plays)).collect()
}

#[test]
fn listenbrainz_keeps_this_year_and_the_last() {
    assert_eq!(span_for(2026, 2026), Some("this_year"));
    assert_eq!(span_for(2025, 2026), Some("year"));
    assert_eq!(span_for(2023, 2026), None);
    assert_eq!(span_for(2027, 2026), None);
}

#[test]
fn the_closest_taste_is_the_one_in_the_same_proportions() {
    let me = shares(&plays(&[("Northwind Choir", 50), ("Mira Vale", 30), ("Volt Hour", 20)]));
    let close = shares(&plays(&[
        ("Northwind Choir", 500),
        ("Mira Vale", 280),
        ("Volt Hour", 220),
    ]));
    let far = shares(&plays(&[("Northwind Choir", 10), ("Somebody Else", 990)]));
    assert!(cosine(&me, &close) > 0.95);
    assert!(cosine(&me, &far) < 0.2);
}

#[test]
fn a_looping_player_or_a_script_is_not_a_listener() {
    let many = |plays: i64| -> Plays { (0..30).map(|n| (format!("Artist {n}"), plays)).collect() };
    let mut looping = many(100);
    looping.push(("One".into(), 9000));
    assert!(is_one_person(&many(100), 30));
    assert!(!is_one_person(&looping, 31));
    assert!(!is_one_person(&many(3000), 30));
    assert!(!is_one_person(&many(100), 5));
}

#[test]
fn one_artist_listed_twice_is_one_row() {
    assert_eq!(
        merged(plays(&[("Mira Vale", 5), ("Volt Hour", 7), ("mira vale", 4)])),
        plays(&[("Mira Vale", 9), ("Volt Hour", 7)])
    );
}

#[test]
fn two_fans_of_one_artist_are_told_apart() {
    assert_eq!(
        fans(&["Mira Vale", "Volt Hour", "Mira Vale", "Mira Vale"]),
        [
            "The Mira Vale fan",
            "The Volt Hour fan",
            "The other Mira Vale fan",
            "Mira Vale fan 3"
        ]
    );
}

#[test]
fn the_busiest_day_is_the_favourite() {
    let activity = json!({"Monday": [{"hour": 1, "listen_count": 10}],
        "Friday": [{"hour": 2, "listen_count": 9}, {"hour": 3, "listen_count": 1}]});
    assert_eq!(favourite_weekday(&activity), Some("Monday"));
    assert_eq!(
        favourite_weekday(&json!({"Friday": [{"listen_count": 2}]})),
        Some("Friday")
    );
    assert_eq!(favourite_weekday(&json!({})), None);
}

struct Fixture {
    _folder: tempfile::TempDir,
    twins: Arc<Twins>,
    calls: Arc<Mutex<Vec<String>>>,
    waiting: mpsc::Receiver<Box<dyn FnOnce() + Send>>,
    year: i32,
}

fn listeners(names: &[&str]) -> Value {
    let listeners: Vec<Value> = names
        .iter()
        .map(|name| json!({"user_name": name, "listen_count": 500}))
        .collect();
    json!({"payload": {"total_user_count": 100, "total_listen_count": 10_000, "listeners": listeners}})
}

fn artists(rows: &[(&str, i64)]) -> Value {
    let filler = (0..25).map(|n| json!({"artist_name": format!("Filler {n}"), "listen_count": 10}));
    let artists: Vec<Value> = rows
        .iter()
        .map(|(name, plays)| json!({"artist_name": name, "listen_count": plays}))
        .chain(filler)
        .collect();
    json!({"payload": {"artists": artists, "total_artist_count": 40}})
}

fn answered(url: &str) -> Result<Value, Failed> {
    let path = url.strip_prefix(API).unwrap().split('?').next().unwrap();
    Ok(match path {
        "/stats/artist/mb-north/listeners" => listeners(&["twin_listener", "loop_player"]),
        "/stats/artist/mb-mira/listeners" => listeners(&["twin_listener", "other_listener"]),
        "/stats/artist/mb-volt/listeners" => listeners(&["other_listener"]),
        "/stats/user/twin%5Flistener/artists" => {
            artists(&[("Northwind Choir", 520), ("Mira Vale", 300), ("Volt Hour", 180)])
        }
        "/stats/user/other%5Flistener/artists" => artists(&[("Somebody Else", 170), ("Mira Vale", 100)]),
        "/stats/user/loop%5Fplayer/artists" => artists(&[("Northwind Choir", 90_000)]),
        "/stats/user/twin%5Flistener/recordings" => json!({"payload": {"recordings": [
            {"artist_name": "Northwind Choir", "track_name": "Driftwood"},
            {"artist_name": "Volt Hour", "track_name": "Low Tide"},
            {"artist_name": "Mira Vale", "track_name": "Paper Lanterns"}]}}),
        "/stats/user/twin%5Flistener/daily-activity" => {
            json!({"payload": {"daily_activity": {"Sunday": [{"hour": 0, "listen_count": 3}]}}})
        }
        "/user/twin%5Flistener/listen-count" => json!({"payload": {"count": 12345}}),
        _ => {
            return Err(Failed {
                status: Some(404),
                message: "no".into(),
            });
        }
    })
}

fn fixture() -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    let library = folder.path().join("library.db");
    Connection::open(&library)
        .unwrap()
        .execute_batch(
            "create table artist (name text, mbz_artist_id text);
            create table media_file (id text, title text, artist text, album_id text, mbz_recording_id text, missing int);
            create table annotation (user_id text, item_id text, item_type text, play_count int);
            insert into artist values ('Northwind Choir', 'mb-north'), ('Mira Vale', 'mb-mira'), ('Volt Hour', 'mb-volt');
            insert into media_file values ('song-played', 'Driftwood', 'Northwind Choir', 'al-1', '', 0);
            insert into media_file values ('song-new', 'Low Tide', 'Volt Hour', 'al-2', '', 0);
            insert into annotation values ('u', 'song-played', 'media_file', 4);",
        )
        .unwrap();
    let calls: Arc<Mutex<Vec<String>>> = Arc::default();
    let asked = calls.clone();
    let fetch: Fetch = Arc::new(move |url| {
        asked.lock().unwrap().push(url.to_string());
        answered(url)
    });
    let standing = Arc::new(Standing::new(folder.path(), library.clone(), fetch.clone()));
    let mut twins = Twins::new(folder.path(), library, standing, fetch);
    let (later, waiting) = mpsc::channel();
    twins.between_calls = Duration::ZERO;
    twins.later = Box::new(move |work| later.send(work).unwrap());
    Fixture {
        _folder: folder,
        twins: Arc::new(twins),
        calls,
        waiting,
        year: Local::now().year(),
    }
}

fn mine() -> Plays {
    plays(&[("Northwind Choir", 50), ("Mira Vale", 30), ("Volt Hour", 20)])
}

#[test]
fn the_twin_comes_with_a_party_and_a_song_never_played() {
    let fixture = fixture();
    let answer = fixture.twins.answer(fixture.year, &mine());
    let twin = &answer["twin"];
    assert_eq!(
        (&answer["range"], &twin["alias"]),
        (&json!("this_year"), &json!("The Northwind Choir fan"))
    );
    assert!(twin["similarity"].as_f64().unwrap() > 0.9);
    assert!(!answer.to_string().contains("twin_listener"));
    assert_eq!(
        twin["gift"],
        json!({"title": "Low Tide", "artist": "Volt Hour", "songID": "song-new", "coverArt": "al-al-2",
            "inLibrary": true})
    );
    assert_eq!((&twin["weekday"], &twin["allTime"]), (&json!("Sunday"), &json!(12345)));
    assert_eq!(twin["shared"][0], json!({"name": "Northwind Choir", "listens": 520}));
    let party: Vec<&Value> = answer["party"]
        .as_array()
        .unwrap()
        .iter()
        .map(|guest| &guest["alias"])
        .collect();
    assert_eq!(party, ["The Northwind Choir fan", "The Somebody Else fan"]);
    let calls = fixture.calls.lock().unwrap();
    assert!(
        calls
            .iter()
            .filter(|url| url.contains("/stats/"))
            .all(|url| url.contains("range=this_year"))
    );
}

#[test]
fn a_kept_answer_comes_at_once_and_is_redone_behind_it() {
    let fixture = fixture();
    let first = fixture.twins.answer(fixture.year, &mine());
    let asked = fixture.calls.lock().unwrap().len();
    assert_eq!(fixture.twins.answer(fixture.year, &mine()), first);
    assert!(fixture.waiting.try_recv().is_err());

    let moved = plays(&[("Mira Vale", 50), ("Northwind Choir", 30), ("Volt Hour", 20)]);
    assert_eq!(fixture.twins.answer(fixture.year, &moved), first);
    assert_eq!(fixture.twins.answer(fixture.year, &moved), first);
    assert_eq!(fixture.calls.lock().unwrap().len(), asked);
    fixture.waiting.try_recv().unwrap()();
    assert!(fixture.waiting.try_recv().is_err());

    assert_ne!(fixture.twins.answer(fixture.year, &moved), first);
    assert!(fixture.waiting.try_recv().is_err());
}

#[test]
fn a_year_listenbrainz_has_dropped_has_no_twin() {
    let fixture = fixture();
    let none = json!({"range": null, "twin": null, "party": []});
    assert_eq!(fixture.twins.answer(2019, &mine()), none);
    assert_eq!(fixture.twins.answer(fixture.year, &[])["twin"], Value::Null);
}
