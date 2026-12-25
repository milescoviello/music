use super::*;

fn client() -> SonicClient {
    SonicClient::new(Configuration::beside("http://192.0.2.10:4533").unwrap())
}

#[test]
fn the_service_is_found_beside_the_music_server() {
    let found = Configuration::beside("https://192.0.2.10:4533/navidrome/?x=1").unwrap();
    assert_eq!(found.base_url.as_str(), "https://192.0.2.10:8650/");
    assert_eq!(found.token, None);
    assert!(Configuration::beside("not an address").is_none());
}

#[test]
fn paths_and_queries_are_the_services_contract() {
    let c = client();
    assert_eq!(
        c.url("v1/tracks/abc/levels", &[("points".into(), "128".into())])
            .unwrap()
            .as_str(),
        "http://192.0.2.10:8650/v1/tracks/abc/levels?points=128"
    );
    assert_eq!(
        c.url(
            "v1/path",
            &[
                ("to".into(), "b".into()),
                ("from".into(), "a".into()),
                ("steps".into(), "10".into())
            ]
        )
        .unwrap()
        .as_str(),
        "http://192.0.2.10:8650/v1/path?from=a&steps=10&to=b"
    );
}

#[test]
fn responses_decode() {
    let levels: Levels = serde_json::from_str(r#"{"id":"s","hop":0.1,"levels":[-39.9,-12.5]}"#).unwrap();
    assert_eq!(levels.levels, [-39.9, -12.5]);
    let status: Status =
        serde_json::from_str(r#"{"tracks":10,"analysed":4,"analysing":true,"model":"musicnn","version":1}"#).unwrap();
    assert_eq!(status.analysed, 4);

    let rhythm: Rhythm = serde_json::from_str(
        r#"{"id":"s","bpm":88.77,"confidence":1.434,"beats":[0.65,1.3,1.95],"key":"A","scale":"major","keyStrength":0.81,"duration":193.5,"loudness":-16.65}"#,
    )
    .unwrap();
    assert_eq!(rhythm.beats.len(), 3);
    assert_eq!(rhythm.key.as_deref(), Some("A"));
    assert_eq!((rhythm.start_beats, rhythm.end_beats), (None, None));
    let ends: Rhythm = serde_json::from_str(r#"{"id":"s","beats":[],"startBeats":[0.4,0.9],"endBeats":[]}"#).unwrap();
    assert_eq!((ends.start_beats, ends.end_beats), (Some(vec![0.4, 0.9]), Some(vec![])));
    let none: Rhythm = serde_json::from_str(
        r#"{"id":"s","bpm":null,"confidence":null,"beats":[],"key":null,"scale":null,"keyStrength":null,"duration":10,"loudness":null}"#,
    )
    .unwrap();
    assert!(none.bpm.is_none());
}

#[test]
fn radar_and_shows_decode() {
    let radar: Radar = serde_json::from_str(
        r#"{"items":[{"id":"r1","artist":"A","title":"T","type":"EP","date":"2026-12-10","upcoming":true,"coverPath":"v1/radar/covers/r1"}],"updated":1.0,"refreshing":false}"#,
    )
    .unwrap();
    assert_eq!(radar.items.len(), 1);
    assert!(radar.items[0].upcoming);
    assert_eq!(radar.items[0].cover_path.as_deref(), Some("v1/radar/covers/r1"));
    #[derive(serde::Deserialize)]
    struct ShowList {
        items: Vec<Show>,
    }
    let shows: ShowList = serde_json::from_str(
        r#"{"items":[{"id":"s1","artist":"A","name":"Concert","date":"2026-12-05","time":"20:00:00","venue":"V","city":"C","url":"https://tix","image":null}]}"#,
    )
    .unwrap();
    assert_eq!(shows.items.len(), 1);
    assert_eq!(shows.items[0].time.as_deref(), Some("20:00:00"));
    assert!(shows.items[0].image.is_none());
}

#[test]
fn duplicates_decode() {
    #[derive(serde::Deserialize)]
    struct DuplicateList {
        items: Vec<DuplicateAlbum>,
    }
    let list: DuplicateList = serde_json::from_str(
        r#"{"items":[{"name":"Salt Year","artist":"Glass Harbor","alike":true,"copies":[
            {"albumId":"al1","name":"Salt Year","artist":"Glass Harbor","library":"music","tracks":10,"format":"FLAC","size":300000000,"plays":2,"year":2024,"folder":"Salt Year","lossless":true},
            {"albumId":"al2","name":"Salt Year","artist":"Glass Harbor","library":"my_music","tracks":10,"format":"MP3","size":90000000,"plays":0,"folder":"Salt Year","lossless":false}]}]}"#,
    )
    .unwrap();
    assert_eq!(list.items.len(), 1);
    let pair = &list.items[0];
    assert!(pair.alike);
    assert_eq!(pair.copies.len(), 2);
    assert_eq!(pair.copies[0].album_id, "al1");
    assert_eq!(pair.copies[1].year, None);
    assert_eq!(pair.id(), "al1+al2");
}

#[test]
fn a_reply_with_nan_is_not_readable() {
    // An older server wrote NaN as a bare word, which is not JSON.
    let reply = r#"{"id":"a","hop":0.1,"levels":[NaN,-9.0]}"#;
    assert!(serde_json::from_str::<Levels>(reply).is_err());
}

#[test]
fn a_plus_in_a_query_stays_a_plus() {
    // A bare "+" in a query is a space to the service, as it is to Navidrome.
    let c = client();
    assert_eq!(
        c.url(
            "v1/lyrics/search",
            &[("q".into(), "salt + cedar".into()), ("limit".into(), "5".into())]
        )
        .unwrap()
        .as_str(),
        "http://192.0.2.10:8650/v1/lyrics/search?limit=5&q=salt%20%2B%20cedar"
    );
}

#[test]
fn tags_with_spaces_still_make_a_path() {
    let c = client();
    assert_eq!(
        c.url("v1/tags/female vocalists/tracks", &[("limit".into(), "5".into())])
            .unwrap()
            .as_str(),
        "http://192.0.2.10:8650/v1/tags/female%20vocalists/tracks?limit=5"
    );
}

#[test]
fn only_a_failure_of_the_whole_service_stops_the_asking() {
    assert!(
        SonicError {
            kind: SonicErrorKind::Transport("no route".into())
        }
        .is_service_wide()
    );
    assert!(SonicError::status(503).is_service_wide());
    assert!(SonicError::status(401).is_service_wide());
    assert!(
        SonicError {
            kind: SonicErrorKind::BadURL
        }
        .is_service_wide()
    );
    assert!(
        !SonicError {
            kind: SonicErrorKind::Refused("no".into())
        }
        .is_service_wide()
    );
    assert!(!SonicError::status(400).is_service_wide());
    assert!(
        !SonicError {
            kind: SonicErrorKind::NotFound
        }
        .is_service_wide()
    );
}

#[tokio::test]
async fn only_a_request_that_reached_nothing_is_reported() {
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = socket.read(&mut [0; 4096]).unwrap();
        let answer = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        socket.write_all(answer.as_bytes()).unwrap();
    });
    let route = Arc::new(ServerRoute::new(Arc::new(crate::server_route::MemoryStore::default())));
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    route.set_on_unanswered(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let configuration = Configuration {
        base_url: Url::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
        token: None,
    };
    let client = SonicClient::with_route(configuration, Some(route));
    assert!(client.rhythm("s1").await.unwrap().is_none());
    assert_eq!(told.load(Ordering::SeqCst), 0);
    served.join().unwrap();
    assert!(client.rhythm("s1").await.is_err());
    assert_eq!(told.load(Ordering::SeqCst), 1);
}
