use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::testing;

const WORKER: &str = r#"#!/usr/bin/env python3
import base64, json, struct, sys
mode = sys.argv[1]
if mode == "duplicates":
    ids = [json.loads(line)["id"] for line in sys.stdin]
    print(json.dumps({"groups": [ids]}))
    sys.exit()
if mode == "detail":
    print('{"bands":3}')
    sys.exit()
b64 = lambda data: base64.b64encode(data).decode()
for line in sys.stdin:
    job = json.loads(line)
    if mode == "serve":
        if job["id"] == "b" and len(sys.argv) > 3 and sys.argv[3] != "1":
            sys.exit(3)
        vector = [0.1] * 50
        vector[0 if job["id"] == "a" else 1] = 0.9
        print(json.dumps({"id": job["id"], "vector": b64(struct.pack("<50f", *vector)),
            "levels": b64(struct.pack("<4e", -40, -12.5, -9, -10)), "loudness": -9.514, "lra": 4.2, "duration": 200.6,
            "bpm": 120.004, "beat_confidence": 3.12345, "beats": b64(struct.pack("<2f", 0.5, 1.0)), "key": "A",
            "scale": "minor", "key_strength": 0.71234,
            "analysis": {"sections": [{"start": 0.0}, {"start": 12.34567}], "vocals": {"instrumental": True, "share": 0.2},
                "fingerprint": {"rate": 43, "data": b64(bytes(2048))}, "loudness": {"integrated": -9.514}}}), flush=True)
    elif mode == "end-beats":
        beats = {"beats": [0.5, 1.0], "downbeats": [0.5]}
        print(json.dumps({"id": job["id"], "endBeats": {"start": beats, "end": beats}}))
    elif mode == "bandwidth":
        print(json.dumps({"id": job["id"], "bandwidth": {"reach": {"kind": "full"}}}))
"#;

struct Fixture {
    _folder: tempfile::TempDir,
    service: Arc<Service>,
}

fn fixture(token: &str) -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    testing::library(folder.path());
    testing::script(&folder.path().join("worker"), WORKER);
    std::fs::write(folder.path().join("network.onnx"), b"").unwrap();
    let mut config = testing::config(folder.path());
    config.token = token.into();
    std::fs::create_dir_all(&config.data).unwrap();
    std::fs::write(config.model(), b"").unwrap();
    let service = Arc::new(Service::open(config).unwrap());
    Fixture {
        _folder: folder,
        service,
    }
}

async fn send(fixture: &Fixture, method: Method, address: &str, body: Option<Value>) -> (StatusCode, Value) {
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let request = Request::builder().method(method).uri(address).body(body).unwrap();
    let response = router(fixture.service.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn get(fixture: &Fixture, address: &str) -> (StatusCode, Value) {
    send(fixture, Method::GET, address, None).await
}

fn analysed() -> Fixture {
    let fixture = fixture("");
    fixture.service.pass().unwrap();
    fixture
}

#[tokio::test]
async fn a_library_is_analysed_even_when_a_file_takes_the_worker_down() {
    let fixture = analysed();
    let (_, status) = get(&fixture, "/v1/status").await;
    assert_eq!(
        (
            &status["tracks"],
            &status["analysed"],
            &status["failed"],
            &status["indexed"]
        ),
        (&json!(2), &json!(2), &json!(0), &json!(2))
    );
    assert_eq!(status["alsoAt"], json!(["198.51.100.4"]));
    let (_, same) = get(&fixture, "/v1/tracks/duplicates").await;
    assert_eq!(
        same["groups"][0][1],
        json!({"id": "b", "title": "Song B", "artist": "Guest"})
    );
}

#[tokio::test]
async fn a_rhythm_has_the_beats_and_where_sections_start() {
    let fixture = analysed();
    let (status, rhythm) = get(&fixture, "/v1/tracks/a/rhythm").await;
    assert_eq!(status, 200);
    assert_eq!(
        rhythm,
        json!({"id": "a", "sectionStarts": [12.346], "startBeats": [0.5, 1.0], "endBeats": [0.5, 1.0],
               "startDownbeats": [0.5], "endDownbeats": [0.5], "bpm": 120.0, "confidence": 3.123, "beats": [0.5, 1.0],
               "key": "A", "scale": "minor", "keyStrength": 0.712, "duration": 200.6, "loudness": -9.514})
    );
    assert_eq!(get(&fixture, "/v1/tracks/nope/rhythm").await.0, 404);
}

#[tokio::test]
async fn an_analysis_comes_with_what_the_library_around_it_says() {
    let fixture = analysed();
    let (_, document) = get(&fixture, "/v1/tracks/a/analysis?detail=1").await;
    assert_eq!(document["loudness"], json!({"integrated": -9.514}));
    assert_eq!(document["spectrogram"], json!({"bands": 3}));
    assert_eq!(document["library"]["loudnessAverage"], json!(-9.51));
    assert_eq!(
        document["library"]["copies"],
        json!([{"id": "b", "title": "Song B", "artist": "Guest", "album": "Album A", "format": "MP3"}])
    );
    assert!(document.get("bandwidth").is_none());
    fixture.service.fill_in().unwrap();
    let (_, document) = get(&fixture, "/v1/tracks/a/analysis").await;
    assert_eq!(document["bandwidth"], json!({"reach": {"kind": "full"}}));
    assert!(document.get("spectrogram").is_none());
    let (_, levels) = get(&fixture, "/v1/tracks/a/levels?points=2").await;
    assert_eq!(levels, json!({"id": "a", "hop": 0.1, "levels": [-26.2, -9.5]}));
}

#[tokio::test]
async fn what_sounds_alike_is_answered() {
    let fixture = analysed();
    let (_, near) = get(&fixture, "/v1/tracks/a/similar?limit=5").await;
    assert_eq!(near["items"][0]["id"], "b");
    let (_, alike) = get(&fixture, "/v1/tracks/a/alike").await;
    assert_eq!(
        alike["items"][0]["why"],
        json!(["a similar sound", "the same tempo", "the same key"])
    );
    assert_eq!(get(&fixture, "/v1/tracks/nope/similar").await.0, 404);
    let (_, tagged) = get(&fixture, "/v1/tags/ROCK/tracks?limit=1").await;
    assert_eq!(tagged["items"][0]["id"], "a");
    let asked = Some(json!({"ids": ["b", "a", "new"], "start": "a", "seed": 4}));
    let (_, smooth) = send(&fixture, Method::POST, "/v1/smooth", asked).await;
    assert_eq!((&smooth["ids"][0], &smooth["known"]), (&json!("a"), &json!(2)));
}

#[tokio::test]
async fn a_batch_is_answered_and_a_bad_one_refused() {
    let fixture = analysed();
    let ask = |body: Value| send(&fixture, Method::POST, "/v1/tracks/analysis", Some(body));
    let (status, found) = ask(json!({"ids": ["a", "b", "nope"]})).await;
    assert_eq!(status, 200);
    assert_eq!(found["items"][0]["instrumental"], true);
    assert_eq!(found["items"][2]["bpm"], Value::Null);
    assert_eq!(found["duplicates"][0]["ids"], json!(["a", "b"]));
    assert_eq!(ask(json!({"ids": []})).await.0, 400);
    assert_eq!(ask(json!([1])).await.0, 400);
    let too_much = json!({"ids": ["a".repeat(70_000)]});
    assert_eq!(ask(too_much).await.0, 413);
}

#[tokio::test]
async fn a_token_is_needed_when_there_is_one_and_not_to_ask_if_it_is_up() {
    let fixture = fixture("synthetic");
    assert_eq!(get(&fixture, "/v1/status").await.0, 401);
    assert_eq!(get(&fixture, "/healthz").await, (StatusCode::OK, json!({"ok": true})));
    let request = Request::builder()
        .uri("/v1/status")
        .header("X-Sonic-Token", "synthetic")
        .body(Body::empty())
        .unwrap();
    let response = router(fixture.service.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(get(&fixture, "/v1/nothing").await.0, 401);
}

#[test]
fn the_libraries_tracks_are_read_with_their_plays_and_places() {
    let fixture = analysed();
    let songs = fixture.service.songs();
    let song = songs.get("a").unwrap();
    assert!(song.path.ends_with("/music/first/a.flac"));
    assert_eq!(
        (song.plays, song.fingerprint.as_str()),
        (5, "audio:flac:44100:16:2:200.500")
    );
    assert_eq!(songs.get("b").unwrap().album_artist_id, "ar2");
    assert_eq!(songs.iter().count(), 2);
    let located = crate::library::locate(&fixture.service.config, "b").unwrap().unwrap();
    assert_eq!((located.title.as_str(), located.duration), ("Song B", 100.0));
    assert!(
        crate::library::locate(&fixture.service.config, "gone")
            .unwrap()
            .is_none()
    );
}
