use std::time::Duration;

use axum::body::BodyDataStream;
use futures_util::StreamExt;
use tower::ServiceExt;

use super::*;
use crate::keys::scopes;
use crate::subsonic::tests::{Asked, library_server};
use crate::{routes, testing};

pub struct Fixture {
    pub api: Arc<Api>,
    pub admin: String,
    pub reader: String,
    pub library: Asked,
    folder: tempfile::TempDir,
}

fn song(id: &str, title: &str) -> Value {
    json!({"id": id, "title": title, "artist": "Test Artist", "album": "Album A", "albumId": "a1", "duration": 200})
}

fn library_answer(line: &str) -> (u16, Value) {
    let songs = json!([song("s1", "Song A"), song("s2", "Song B")]);
    let method = line
        .split("/rest/")
        .nth(1)
        .and_then(|rest| rest.split('?').next())
        .unwrap_or("");
    let mut answer = match method {
        "getUser" => json!({"user": {"username": "listener", "adminRole": true}}),
        "search3" if line.contains("query=nothing") => json!({"searchResult3": {}}),
        "search3" => json!({"searchResult3": {"song": [songs[1]], "album": [{"id": "a1", "name": "Album A"}]}}),
        "getAlbum" => json!({"album": {"id": "a1", "name": "Album A", "song": songs}}),
        "getArtist" => json!({"artist": {"id": "ar1", "name": "Test Artist", "album": [{"id": "a1"}, {"id": "a1"}]}}),
        "getSong" => json!({"song": song("s1", "Song A")}),
        "getPlaylist" => json!({"playlist": {"id": "p1", "name": "Mix", "entry": songs}}),
        "stream" => return (206, json!("audio")),
        "getAlbumList2" => json!({"line": line}),
        _ => json!({"echo": method}),
    };
    answer["status"] = json!("ok");
    answer["version"] = json!("1.16.1");
    (200, json!({"subsonic-response": answer}))
}

pub fn fixture() -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    testing::library(folder.path());
    let (address, library) = library_server(library_answer);
    let mut config = testing::config(folder.path());
    config.library_url = address;
    let service = Arc::new(Service::open(config).unwrap());
    let api = Arc::new(Api::open(service).unwrap());
    api.subsonic.adopt(&json!({"u": "listener", "p": "pw"})).unwrap();
    library.lock().unwrap().clear();
    let key = |scope: &str| {
        let chosen = scopes([scope]).unwrap();
        api.keys.create(scope, chosen, "integration", None).unwrap().1
    };
    Fixture {
        admin: key("admin"),
        reader: key("read"),
        api: api.clone(),
        library,
        folder,
    }
}

impl Fixture {
    async fn response(&self, method: Method, address: &str, key: &str, body: Option<Value>) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(address)
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "application/json");
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let answered = routes::all(&self.api).oneshot(request.body(body).unwrap()).await;
        answered.unwrap()
    }

    pub async fn send(&self, method: Method, address: &str, key: &str, body: Value) -> (u16, Value) {
        let body = (!body.is_null()).then_some(body);
        let response = self.response(method, address, key, body).await;
        let status = response.status().as_u16();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    async fn get(&self, address: &str) -> (u16, Value) {
        self.send(Method::GET, address, &self.admin, Value::Null).await
    }

    async fn post(&self, address: &str, body: Value) -> (u16, Value) {
        self.send(Method::POST, address, &self.admin, body).await
    }

    async fn stream(&self, address: &str) -> BodyDataStream {
        let response = self.response(Method::GET, address, &self.admin, None).await;
        assert_eq!(response.status(), 200);
        response.into_body().into_data_stream()
    }

    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.library.lock().unwrap())
    }

    fn answer_as_a_device(&self, mut link: BodyDataStream, status: u16) -> tokio::task::JoinHandle<Value> {
        let hub = self.api.hub.clone();
        tokio::spawn(async move {
            loop {
                let text = piece(&mut link).await;
                if let Some(rpc) = text.strip_prefix("event: rpc\ndata: ") {
                    let rpc: Value = serde_json::from_str(rpc.trim()).unwrap();
                    hub.reply(rpc["rid"].as_str().unwrap(), (status, json!({"heard": rpc["path"]})));
                    return rpc;
                }
            }
        })
    }
}

async fn piece(stream: &mut BodyDataStream) -> String {
    let piece = tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
    String::from_utf8(piece.unwrap().unwrap().unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn a_key_reaches_what_its_scopes_allow() {
    let fixture = fixture();
    let status = |key: &'static str| {
        let fixture = &fixture;
        async move { fixture.send(Method::GET, "/v2/status", key, Value::Null).await.0 }
    };
    assert_eq!((status("").await, status("smk_nonsense").await), (401, 401));
    let (status, me) = fixture.send(Method::GET, "/v2/me", &fixture.reader, Value::Null).await;
    assert_eq!((status, &me["scopes"]), (200, &json!(["read"])));
    let like = json!({"id": "s1"});
    let (status, refused) = fixture
        .send(Method::POST, "/v2/likes", &fixture.reader, like.clone())
        .await;
    assert_eq!(status, 403);
    assert_eq!(
        refused["error"],
        "this key cannot do that: it needs the 'library' scope"
    );
    assert_eq!(refused["error"], refused["detail"]);
    assert_eq!(fixture.post("/v2/likes", like).await, (200, json!({"liked": true})));
    let by_address = format!("/v2/me?key={}", fixture.reader);
    assert_eq!(fixture.send(Method::GET, &by_address, "", Value::Null).await.0, 401);
    let (_, status) = fixture.get("/v2/status").await;
    assert_eq!(
        (&status["navidrome"]["signedIn"], &status["sonic"]["tracks"]),
        (&json!(true), &json!(0))
    );
}

#[tokio::test]
async fn keys_are_made_changed_and_revoked() {
    let fixture = fixture();
    let (_, made) = fixture
        .post("/v2/keys", json!({"name": "Test", "scopes": ["play"]}))
        .await;
    let (id, token) = (made["id"].as_str().unwrap(), made["key"].as_str().unwrap());
    assert_eq!(fixture.send(Method::GET, "/v2/me", token, Value::Null).await.0, 200);
    let path = format!("/v2/keys/{id}");
    let (_, changed) = fixture
        .send(Method::PATCH, &path, &fixture.admin, json!({"scopes": "get"}))
        .await;
    assert_eq!(changed["scopes"], json!(["read", "get"]));
    let revoke = || fixture.send(Method::DELETE, &path, &fixture.admin, Value::Null);
    assert_eq!((revoke().await.0, revoke().await.0), (200, 404));
    assert_eq!(fixture.send(Method::GET, "/v2/me", token, Value::Null).await.0, 401);
    assert_eq!(fixture.get("/v2/keys").await.1["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        fixture.get("/v2/keys?revoked=true").await.1["items"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        fixture
            .post("/v2/keys", json!({"name": "x", "scopes": ["fly"]}))
            .await
            .0,
        400
    );
    let (_, events) = fixture.get("/v2/events?types=key").await;
    let kinds: Vec<&str> = events["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["key.created", "key.revoked"]);
}

#[tokio::test]
async fn an_app_links_with_its_sign_in_and_its_old_key_is_retired() {
    let fixture = fixture();
    let link = json!({"device": "dev-a", "name": "Phone", "u": "listener", "p": "pw"});
    let (_, first) = fixture.send(Method::POST, "/v2/auth/app", "", link.clone()).await;
    assert_eq!(first["scopes"], json!(["read", "play", "library", "get", "admin"]));
    let (_, again) = fixture.send(Method::POST, "/v2/auth/app", "", link).await;
    let known = async |linked: &Value| {
        let key = linked["key"].as_str().unwrap();
        fixture.send(Method::GET, "/v2/me", key, Value::Null).await.0
    };
    assert_eq!((known(&first).await, known(&again).await), (401, 200));
    let nobody = json!({"device": "", "u": "listener", "p": "pw"});
    assert_eq!(fixture.send(Method::POST, "/v2/auth/app", "", nobody).await.0, 400);
}

#[tokio::test]
async fn the_library_is_asked_and_made_plain() {
    let fixture = fixture();
    let (_, found) = fixture.get("/v2/search?q=song+b&songs=3").await;
    assert_eq!(
        (&found["songs"][0]["id"], &found["artists"]),
        (&json!("s2"), &json!([]))
    );
    assert!(fixture.asked()[0].ends_with("&query=song+b&artistCount=5&albumCount=10&songCount=3"));
    fixture.get("/v2/albums?size=900&fromYear=1990").await;
    assert!(fixture.asked()[0].ends_with("&type=newest&size=500&offset=0&fromYear=1990"));
    let (_, artist) = fixture.get("/v2/artists/ar1").await;
    assert_eq!(
        (&artist["name"], &artist["topSongs"]),
        (&json!("Test Artist"), &json!([]))
    );
    let (status, wrong) = fixture.get("/v2/search").await;
    assert_eq!((status, &wrong["error"]), (422, &json!("q is needed")));
    assert_eq!(fixture.get("/v2/albums?size=big").await.0, 422);
    let (status, audio) = fixture.get("/v2/songs/s1/stream?format=raw").await;
    assert_eq!((status, audio), (206, json!("audio")));
    fixture.asked();
    let changes = json!({"add": ["s1", 2], "remove": [0], "public": false});
    let (_, playlist) = fixture
        .send(Method::PATCH, "/v2/playlists/p1", &fixture.admin, changes)
        .await;
    assert_eq!(playlist["name"], "Mix");
    let wanted = "&playlistId=p1&public=false&songIdToAdd=s1&songIdToAdd=2&songIndexToRemove=0";
    assert!(fixture.asked()[0].ends_with(wanted));
}

#[tokio::test]
async fn any_library_call_is_passed_through_by_its_scope() {
    let fixture = fixture();
    let ask = |address: &'static str, key: &str| {
        let (fixture, key) = (&fixture, key.to_string());
        async move { fixture.send(Method::GET, address, &key, Value::Null).await }
    };
    let (_, echo) = ask("/v2/subsonic/getArtists?u=someone&size=2&size=3", &fixture.reader).await;
    assert_eq!(echo, json!({"echo": "getArtists"}));
    let line = &fixture.asked()[0];
    assert!(line.contains("u=listener") && line.ends_with("&size=2&size=3") && !line.contains("someone"));
    assert_eq!(ask("/v2/subsonic/deletePlaylist?id=p", &fixture.reader).await.0, 403);
    assert_eq!(ask("/v2/subsonic/deletePlaylist?id=p", &fixture.admin).await.0, 200);
    fixture
        .post("/v2/subsonic/star?id=s1", json!({"id": ["s2", "s3"]}))
        .await;
    assert!(fixture.asked()[1].ends_with("&id=s2&id=s3"));
}

#[tokio::test]
async fn a_score_given_in_the_app_is_never_changed_through_the_api() {
    let fixture = fixture();
    let score = json!({"id": "e1", "kind": "score", "at": 1.0, "item": {"id": "s1"}, "score": 9});
    let score = serde_json::value::to_raw_value(&score).unwrap();
    fixture.api.service.opinions.add("phone", &[score]).unwrap();
    let rate = |id: &str| {
        fixture.send(
            Method::PUT,
            "/v2/ratings",
            &fixture.admin,
            json!({"id": id, "rating": 4}),
        )
    };
    assert_eq!(
        (rate("s1").await.0, rate("s2").await),
        (409, (200, json!({"rating": 4})))
    );
    assert_eq!(fixture.get("/v2/subsonic/setRating?id=s1&rating=1").await.0, 409);
    assert_eq!(fixture.asked().len(), 1);
    let nine = json!({"id": "s2", "rating": 9});
    assert_eq!(
        fixture.send(Method::PUT, "/v2/ratings", &fixture.admin, nine).await.0,
        400
    );
    let (status, refused) = fixture
        .post("/v2/sonic/opinions", json!({"device": "x", "events": []}))
        .await;
    assert_eq!(
        (status, &refused["error"]),
        (403, &json!("ratings and notes change only in the apps"))
    );
}

#[tokio::test]
async fn sonics_own_endpoints_are_reached_with_a_key() {
    let fixture = fixture();
    let (status, found) = fixture.get("/v2/sonic/taste?since=0&device=x").await;
    assert_eq!((status, &found["events"]), (200, &json!([])));
    let reader = async |method, address| fixture.send(method, address, &fixture.reader, Value::Null).await.0;
    assert_eq!(reader(Method::GET, "/v2/sonic/taste").await, 403);
    assert_eq!(reader(Method::GET, "/v2/sonic/tracks/none/similar").await, 404);
    assert_eq!(reader(Method::POST, "/v2/sonic/lyrics/save").await, 403);
    assert_eq!(reader(Method::POST, "/v2/sonic/lyrics/find").await, 403);
    assert_eq!(reader(Method::POST, "/v2/sonic/standing").await, 400);
}

#[tokio::test]
async fn a_device_is_commanded_and_relayed() {
    let fixture = fixture();
    let link = fixture
        .stream("/v2/link?device=dev-b&name=Desk&kind=linux&port=5")
        .await;
    let device = fixture.answer_as_a_device(link, 204);
    let state = json!({"song": song("s1", "Song A"), "isPlaying": true, "elapsed": 3, "duration": 200});
    let frames = json!([{"name": "hello", "data": "{}"}, {"name": "state", "data": state.to_string()}]);
    assert_eq!(
        fixture.post("/v2/link/frames?device=dev-b", frames.clone()).await.0,
        204
    );
    assert_eq!(fixture.post("/v2/link/frames?device=nobody", frames).await.0, 409);
    let (_, now) = fixture.get("/v2/now").await;
    assert_eq!(
        (&now["playing"], &now["device"]["song"]["title"]),
        (&json!(true), &json!("Song A"))
    );
    let mut events = fixture.stream("/v2/devices/dev-b/v1/events").await;
    assert!(piece(&mut events).await.starts_with("event: hello\n"));
    assert!(piece(&mut events).await.starts_with("event: state\n"));
    let (_, done) = fixture
        .post("/v2/control", json!({"action": "pause", "device": null}))
        .await;
    assert_eq!(done, json!({"device": "dev-b", "deviceName": "Desk", "done": true}));
    assert_eq!(device.await.unwrap()["command"], json!({"action": "pause"}));
    assert_eq!(
        fixture
            .post("/v2/control", json!({"action": "pause", "device": "car"}))
            .await
            .0,
        404
    );
    assert_eq!(fixture.post("/v2/link/reply", json!({"rid": "gone"})).await.0, 410);
}

#[tokio::test]
async fn what_a_device_refuses_or_answers_is_passed_on() {
    let fixture = fixture();
    let link = fixture.stream("/v2/link?device=dev-b&name=Desk").await;
    let device = fixture.answer_as_a_device(link, 409);
    let (status, refused) = fixture
        .post("/v2/devices/desk/command", json!({"action": "next"}))
        .await;
    assert_eq!((status, &refused["error"]), (409, &json!("Desk could not do that now")));
    device.await.unwrap();
    let (status, gone) = fixture.get("/v2/devices/dev-b/v1/queue").await;
    assert_eq!(
        (status, &gone["error"]),
        (504, &json!("Desk is not linked to the server now"))
    );
    let link = fixture.stream("/v2/link?device=dev-b").await;
    let device = fixture.answer_as_a_device(link, 200);
    let (status, queue) = fixture.post("/v2/devices/dev-b/v1/queue/move", json!({"to": 1})).await;
    assert_eq!((status, queue), (200, json!({"heard": "/v1/queue/move"})));
    let rpc = device.await.unwrap();
    assert_eq!((&rpc["method"], &rpc["body"]), (&json!("POST"), &json!({"to": 1})));
}

#[tokio::test]
async fn what_to_play_is_found_by_its_name() {
    let fixture = fixture();
    let played = async |body: Value| {
        let link = fixture.stream("/v2/link?device=dev-b&name=Desk").await;
        let device = fixture.answer_as_a_device(link, 200);
        let (status, done) = fixture.post("/v2/play", body).await;
        assert_eq!(status, 200, "{done}");
        (done, device.await.unwrap()["command"].clone())
    };
    let (done, command) = played(json!({"query": "Song B "})).await;
    assert_eq!(
        (&done["songs"], &done["source"], &done["first"]),
        (&json!(2), &json!("Album A"), &json!("Song A"))
    );
    assert_eq!((&command["index"], &command["shuffled"]), (&json!(1), &json!(false)));
    let (_, command) = played(json!({"query": "album a"})).await;
    assert_eq!((&command["index"], &command["source"]), (&json!(0), &json!("Album A")));
    let (done, command) = played(json!({"kind": "artist", "id": "ar1"})).await;
    assert_eq!((&done["songs"], &command["shuffled"]), (&json!(4), &json!(true)));
    let (done, _) = played(json!({"kind": "song", "id": "s1"})).await;
    assert_eq!((&done["songs"], &done["source"]), (&json!(1), &json!("Song A")));
    assert_eq!(fixture.post("/v2/play", json!({"query": "nothing"})).await.0, 404);
    assert_eq!(fixture.post("/v2/play", json!({"kind": "film"})).await.0, 400);
    assert_eq!(fixture.post("/v2/play", json!({})).await.0, 400);
}

#[tokio::test]
async fn an_event_stream_carries_on_from_an_id() {
    let fixture = fixture();
    let first = fixture.api.bus.emit("library.starred", json!({"id": "s1"}));
    fixture.api.bus.emit("library.unstarred", json!({"id": "s1"}));
    let address = format!("/v2/events/stream?since={}&types=library", first.id);
    let mut stream = fixture.stream(&address).await;
    assert!(piece(&mut stream).await.contains("event: library.unstarred"));
    fixture.api.bus.emit("queue.changed", json!({}));
    fixture.api.bus.emit("library.rated", json!({"id": "s1"}));
    assert!(piece(&mut stream).await.contains("event: library.rated"));
}

#[tokio::test]
async fn webhooks_are_added_and_listed_without_their_secrets() {
    let fixture = fixture();
    let (_, hook) = fixture
        .post("/v2/webhooks", json!({"url": "https://example.com/x"}))
        .await;
    assert!(hook["secret"].is_string());
    let path = format!("/v2/webhooks/{}", hook["id"].as_str().unwrap());
    let off = json!({"enabled": false});
    assert_eq!(
        fixture.send(Method::PATCH, &path, &fixture.admin, off).await.1["enabled"],
        false
    );
    let (_, hooks) = fixture.get("/v2/webhooks").await;
    assert!(hooks["items"][0].get("secret").is_none());
    let remove = || fixture.send(Method::DELETE, &path, &fixture.admin, Value::Null);
    assert_eq!((remove().await.0, remove().await.0), (200, 404));
}

#[tokio::test]
async fn the_history_is_counted_from_both_logs() {
    let fixture = fixture();
    let library = rusqlite::Connection::open(fixture.folder.path().join("library.db")).unwrap();
    library
        .execute_batch(
            "create table scrobbles (id integer primary key, media_file_id text, user_id text, submission_time int);
             insert into scrobbles values (1, 'a', 'u', 1790000000);",
        )
        .unwrap();
    let play =
        json!({"id": "e1", "kind": "play", "at": 1790000500.5, "title": "Song C", "artist": "Guest", "duration": 60});
    let play = serde_json::value::to_raw_value(&play).unwrap();
    fixture.api.service.plays.add("phone", &[play]).unwrap();
    let (_, history) = fixture.get("/v2/history?limit=1").await;
    assert_eq!(
        (&history["total"], &history["items"][0]["song"]["title"]),
        (&json!(2), &json!("Song C"))
    );
    let (_, stats) = fixture.get("/v2/stats?period=all&top=1").await;
    assert_eq!((&stats["plays"], &stats["period"]), (&json!(2), &json!("all")));
    assert_eq!(fixture.get("/v2/stats/about?artist=guest").await.1["plays"], 1);
    assert_eq!(fixture.get("/v2/stats/about").await.0, 400);
}

#[tokio::test]
async fn the_reference_lists_every_endpoint() {
    let fixture = fixture();
    let (_, document) = fixture.get("/openapi.json").await;
    let albums = &document["paths"]["/v2/albums"]["get"];
    assert_eq!(
        albums["parameters"][1]["schema"],
        json!({"type": "integer", "default": 20})
    );
    let subsonic = &document["paths"]["/v2/subsonic/{method}"]["post"];
    assert_eq!(subsonic["parameters"][0]["name"], "method");
    assert!(document["paths"].get("/v2/devices/{device}/v1/info").is_none());
    assert_eq!(
        fixture.get("/v2/nowhere").await,
        (404, json!({"error": "Not Found", "detail": "Not Found"}))
    );
    assert_eq!(
        fixture.send(Method::PUT, "/v2/me", &fixture.admin, Value::Null).await.0,
        405
    );
    assert_eq!(fixture.get("/v1/tags").await.0, 200);
}

#[tokio::test]
async fn an_app_sends_its_logs() {
    let fixture = fixture();
    let (status, kept) = fixture.post("/v1/logs", json!("a report")).await;
    assert_eq!(status, 201);
    let path = fixture
        .folder
        .path()
        .join("data/logs")
        .join(kept["name"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "\"a report\"");
    assert_eq!(fixture.post("/v1/logs/auto", json!("a line")).await.0, 201);
    assert_eq!(fixture.post("/v1/logs", Value::Null).await.0, 400);
    assert_eq!(fixture.post("/v1/logs", json!("x".repeat(1_000_001))).await.0, 413);
}
