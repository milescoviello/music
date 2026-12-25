use axum::body::Body;
use futures_util::StreamExt;

use super::*;

struct Fixture {
    folder: tempfile::TempDir,
    bus: Arc<Bus>,
    hub: Arc<Hub>,
}

fn fixture() -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    let bus = Arc::new(Bus::open(folder.path()));
    let hub = Arc::new(Hub::open(folder.path(), bus.clone()));
    for id in ["phone", "desk"] {
        let known = Known {
            id: id.into(),
            name: id.into(),
            ..Known::default()
        };
        let device = Device {
            known,
            ..Device::default()
        };
        hub.state().devices.insert(id.into(), device);
    }
    Fixture { folder, bus, hub }
}

fn frame(name: &str, data: &Value) -> Vec<Frame> {
    vec![Frame {
        name: name.into(),
        data: data.to_string(),
    }]
}

impl Fixture {
    fn told(&self) -> Vec<(String, Value)> {
        let events = self.bus.since(0, &[], 100);
        events
            .iter()
            .map(|event| (event.kind.clone(), event.data.clone()))
            .collect()
    }

    fn kinds(&self) -> Vec<String> {
        self.told().into_iter().map(|(kind, _)| kind).collect()
    }

    fn state(&self, device: &str, is_playing: bool, elapsed: f64) {
        let state = json!({"song": {"id": "s1", "title": "T"}, "isPlaying": is_playing, "elapsed": elapsed, "speed": 1,
                           "duration": 300});
        assert!(self.hub.take(device, frame("state", &state)));
    }

    fn change(&self, device: &str, change: impl Fn(&mut Device)) {
        change(self.hub.state().devices.get_mut(device).unwrap());
    }

    fn linked(&self, id: &str, name: &str) -> axum::body::BodyDataStream {
        let told = Known {
            id: id.into(),
            name: name.into(),
            kind: "linux".into(),
            ..Known::default()
        };
        body(self.hub.link(told))
    }
}

fn body(response: axum::response::Response) -> axum::body::BodyDataStream {
    let body: Body = response.into_body();
    body.into_data_stream()
}

async fn heard(stream: &mut axum::body::BodyDataStream) -> (String, Value) {
    let text = timeout(Duration::from_secs(5), stream.next()).await.unwrap();
    let text = String::from_utf8(text.unwrap().unwrap().to_vec()).unwrap();
    let (event, data) = text.split_once('\n').unwrap();
    let data = data.trim().strip_prefix("data: ").unwrap();
    (event.replace("event: ", ""), serde_json::from_str(data).unwrap())
}

#[test]
fn a_move_is_told_once_the_old_device_pauses() {
    let fixture = fixture();
    fixture.state("desk", true, 180.0);
    fixture.state("phone", true, 181.0);
    fixture.state("desk", false, 182.0);
    let moved: Vec<Value> = fixture
        .told()
        .into_iter()
        .filter_map(|(kind, data)| (kind == "playback.moved").then_some(data))
        .collect();
    assert_eq!(moved.len(), 1);
    assert_eq!(
        (&moved[0]["fromName"], &moved[0]["deviceName"]),
        (&json!("desk"), &json!("phone"))
    );
}

#[test]
fn music_picked_up_where_it_was_paused_is_a_move_too() {
    let fixture = fixture();
    fixture.state("desk", true, 10.0);
    fixture.state("desk", false, 20.0);
    fixture.state("phone", true, 20.0);
    assert_eq!(
        fixture.kinds(),
        [
            "playback.started",
            "playback.paused",
            "playback.moved",
            "playback.started"
        ]
    );
    assert_eq!(fixture.told()[2].1["fromName"], "desk");
}

#[test]
fn buffering_is_not_a_seek() {
    let fixture = fixture();
    fixture.state("desk", true, 0.0);
    fixture.change("desk", |device| device.played_since -= 60.0);
    let opening = json!({"song": {"id": "s1"}, "isPlaying": true, "isBuffering": true, "elapsed": 0, "speed": 1});
    fixture.hub.take("desk", frame("state", &opening));
    fixture.change("desk", |device| device.state_at -= 20.0);
    fixture.state("desk", true, 0.5);
    assert!(!fixture.kinds().contains(&"playback.seeked".into()));
    fixture.change("desk", |device| device.state_at -= 1.0);
    fixture.state("desk", true, 120.0);
    let (kind, data) = fixture.told().pop().unwrap();
    assert_eq!((kind.as_str(), &data["from"]), ("playback.seeked", &json!(1.5)));
}

#[test]
fn a_queue_that_ends_is_stopped_and_a_song_resumed() {
    let fixture = fixture();
    fixture.state("desk", true, 0.0);
    fixture.state("desk", false, 1.0);
    fixture.change("desk", |device| device.state_at -= 60.0);
    fixture.state("desk", true, 1.0);
    fixture
        .hub
        .take("desk", frame("state", &json!({"song": null, "isPlaying": false})));
    assert_eq!(
        fixture.kinds(),
        [
            "playback.started",
            "playback.paused",
            "playback.resumed",
            "playback.stopped"
        ]
    );
    assert!(!fixture.hub.take("nobody", Vec::new()));
}

#[test]
fn the_last_now_moves_on_with_the_clock() {
    let fixture = fixture();
    let now = json!({"id": "desk", "state": {"isPlaying": true, "elapsed": 100.0, "speed": 1}});
    fixture.hub.take("desk", frame("now", &now));
    fixture.change("desk", |device| device.now_at -= 30.0);
    let elapsed = fixture.hub.last_now("desk").unwrap()["state"]["elapsed"]
        .as_f64()
        .unwrap();
    assert!((elapsed - 130.0).abs() < 1.0, "{elapsed}");
    assert!(fixture.hub.last_now("phone").is_none());
}

#[test]
fn music_plays_where_it_is_playing_else_where_it_last_did() {
    let fixture = fixture();
    fixture.change("phone", |device| device.known.played_at = Some(50.0));
    assert_eq!(fixture.hub.find(None).unwrap().id, "phone");
    fixture.change("desk", |device| device.is_linked = true);
    assert_eq!(fixture.hub.find(Some("")).unwrap().id, "desk");
    fixture.change("phone", |device| device.is_linked = true);
    fixture.state("desk", true, 3.0);
    assert_eq!(fixture.hub.active().unwrap().known.id, "desk");
    assert_eq!(fixture.hub.find(Some("PHO")).unwrap().id, "phone");
    assert!(fixture.hub.find(Some("car")).is_none());
}

#[tokio::test]
async fn a_linked_device_is_asked_and_heard() {
    let fixture = fixture();
    let mut link = fixture.linked("desk", "Desk");
    let (event, greeting) = heard(&mut link).await;
    assert_eq!(
        (event.as_str(), &greeting["devices"][0]["name"]),
        ("linked", &json!("Desk"))
    );
    let hub = fixture.hub.clone();
    let asked = tokio::spawn(async move {
        let command = json!({"command": {"action": "pause"}});
        hub.ask("desk", "command", PATIENCE, command).await
    });
    let (event, rpc) = heard(&mut link).await;
    assert_eq!((event.as_str(), &rpc["op"]), ("rpc", &json!("command")));
    assert_eq!(rpc["command"], json!({"action": "pause"}));
    let rid = rpc["rid"].as_str().unwrap();
    assert!(fixture.hub.reply(rid, (204, Value::Null)));
    assert!(!fixture.hub.reply(rid, (204, Value::Null)));
    assert_eq!(asked.await.unwrap(), Ok((204, Value::Null)));
    drop(link);
    assert_eq!(fixture.kinds(), ["device.online", "device.offline"]);
    let refused = fixture.hub.ask("desk", "command", PATIENCE, json!({})).await;
    assert_eq!(refused.unwrap_err(), "Desk is not linked to the server now");
}

#[tokio::test]
async fn a_second_link_takes_the_place_of_the_first() {
    let fixture = fixture();
    let mut first = fixture.linked("desk", "Desk");
    heard(&mut first).await;
    let mut second = fixture.linked("desk", "");
    heard(&mut second).await;
    assert!(first.next().await.is_none());
    drop(first);
    assert!(fixture.hub.listing()[0]["online"] == true);
    assert_eq!(fixture.hub.known("desk").unwrap().name, "Desk");
}

#[tokio::test]
async fn a_followed_devices_frames_come_at_once_until_it_goes() {
    let fixture = fixture();
    let link = fixture.linked("desk", "Desk");
    fixture.hub.take("desk", frame("hello", &json!({"id": "desk"})));
    fixture.state("desk", true, 3.0);
    let mut events = body(fixture.hub.follow("desk", Followed::Events).unwrap());
    assert_eq!(heard(&mut events).await.0, "hello");
    assert_eq!(heard(&mut events).await.1["elapsed"], 3.0);
    fixture.state("desk", true, 77.0);
    assert_eq!(heard(&mut events).await.1["elapsed"], 77.0);
    drop(link);
    assert!(events.next().await.is_none());
    assert!(fixture.hub.follow("car", Followed::Now).is_none());
}

#[tokio::test]
async fn the_newest_session_reaches_everyone_and_is_kept() {
    let fixture = fixture();
    let mut desk = fixture.linked("desk", "Desk");
    heard(&mut desk).await;
    let session = |counter: i64, count: i64| json!({"version": {"counter": counter, "device": "phone"}, "listID": "l", "count": count, "source": "Album A"});
    fixture.hub.take("phone", frame("session", &session(2, 3)));
    fixture.hub.take("phone", frame("session", &session(1, 9)));
    fixture.hub.take("phone", frame("session", &session(3, 3)));
    let mut followed = body(fixture.hub.follow_session());
    assert_eq!(heard(&mut followed).await.1["version"]["counter"], 3);
    assert_eq!(heard(&mut desk).await, ("session".into(), session(2, 3)));
    assert_eq!(heard(&mut desk).await, ("session".into(), session(3, 3)));
    let changed: Vec<String> = fixture.kinds();
    assert_eq!(changed, ["device.online", "queue.changed"]);
    let again = Hub::open(fixture.folder.path(), fixture.bus.clone());
    let kept: Value = serde_json::from_str(again.session().unwrap().get()).unwrap();
    assert_eq!(kept, session(3, 3));
    assert_eq!(again.known("desk").unwrap().kind, "linux");
}
