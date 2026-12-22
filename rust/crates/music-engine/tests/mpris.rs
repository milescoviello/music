#![cfg(feature = "mpris")]
//! The bus is `dbus-run-session`'s own -- nothing here touches a session bus, and the
//! songs are invented ("Track a", "Track b"), so the test proves the whole path:
//! engine snapshot -> published state -> D-Bus property -> media key -> engine job.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use music_core::models::Song;
use music_engine::context::no_app;
use music_engine::controller::{PlaybackController, PlaybackPolicy};
use music_engine::mpris::{BUS_NAME, Mpris, OBJECT_PATH};
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::runtime;
use music_player::output::{AudioOutput, PlayerEvent, Unopened};
use music_player::sample_buffer::SampleBuffer;

#[derive(Default)]
struct Fake {
    elapsed: f64,
    duration: f64,
    plays: usize,
    pauses: usize,
    seeks: Vec<f64>,
}

struct FakeOutput(Arc<Mutex<Fake>>);

impl AudioOutput for FakeOutput {
    fn elapsed(&self) -> f64 {
        self.0.lock().unwrap().elapsed
    }
    fn duration(&self) -> f64 {
        self.0.lock().unwrap().duration
    }
    fn is_buffering(&self) -> bool {
        false
    }
    fn holds_current(&self) -> bool {
        false
    }
    fn unopened(&self) -> Option<Unopened> {
        None
    }
    fn set_volume(&mut self, _volume: f32) {}
    fn set_rate(&mut self, _rate: f32) {}
    fn load(&mut self, _window: &[Song], start_at: f64) {
        let mut f = self.0.lock().unwrap();
        f.elapsed = start_at;
    }
    fn update_upcoming(&mut self, _songs: &[Song]) {}
    fn refresh_transitions(&mut self) {}
    fn source_changed(&mut self, _song_id: &str) {}
    fn play(&mut self) {
        self.0.lock().unwrap().plays += 1;
    }
    fn pause(&mut self) {
        self.0.lock().unwrap().pauses += 1;
    }
    fn seek(&mut self, seconds: f64) {
        let mut f = self.0.lock().unwrap();
        f.seeks.push(seconds);
        f.elapsed = seconds;
    }
    fn stop(&mut self) {
        self.0.lock().unwrap().pauses += 1;
    }
    fn replace_players(&mut self) {}
    fn set_spectrum_sink(&mut self, _sink: Option<Arc<Mutex<SampleBuffer>>>) {}
}

fn songs(ids: &[&str]) -> Vec<Song> {
    ids.iter()
        .map(|id| Song {
            id: id.to_string(),
            title: format!("Track {id}"),
            artist: Some(format!("Artist {id}")),
            duration: Some(200),
            ..Default::default()
        })
        .collect()
}

struct PrivateBus {
    address: String,
    child: std::process::Child,
    dir: PathBuf,
}

impl PrivateBus {
    fn start(tag: &str) -> PrivateBus {
        let dir = std::env::temp_dir().join(format!("mpris-bus-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let address_file = dir.join("address");
        let script = format!("echo $DBUS_SESSION_BUS_ADDRESS > {} && read _", address_file.display());
        let mut child = Command::new("dbus-run-session")
            .arg("--")
            .arg("sh")
            .arg("-c")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..200 {
            if let Ok(address) = std::fs::read_to_string(&address_file) {
                let address = address.trim().to_string();
                if !address.is_empty() {
                    return PrivateBus { address, child, dir };
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(child.stdin.take());
        let _ = child.wait();
        panic!("the private bus never wrote its address");
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Rig {
    bus: PrivateBus,
    engine: runtime::EngineHandle,
    paths: music_core::paths::Paths,
    volumes: Arc<Mutex<Vec<f64>>>,
    raises: Arc<Mutex<usize>>,
    quits: Arc<Mutex<usize>>,
    _dir: PathBuf,
}

fn rig(tag: &str) -> Rig {
    let bus = PrivateBus::start(tag);
    let dir = std::env::temp_dir().join(format!("mpris-rig-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let paths = music_core::paths::Paths::new(Some(dir.join("data")), Some(dir.join("cache")));
    let (_events_tx, events_rx) = std::sync::mpsc::channel::<PlayerEvent>();
    let (bridge_tx, bridge_rx) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        for e in events_rx {
            if bridge_tx.send(e).is_err() {
                return;
            }
        }
    });
    let store = PlaybackQueueStore::new(&paths.root, Some(paths.queue.clone()));
    let engine = runtime::start(bridge_rx, |jobs| {
        let app = no_app();
        let mut controller = PlaybackController::new(
            Box::new(FakeOutput(Arc::new(Mutex::new(Fake::default())))),
            app.clone(),
            PlaybackPolicy::new(app),
            store,
            jobs,
        );
        controller.restore();
        runtime::Engine::new(controller)
    });
    Rig {
        bus,
        engine,
        paths,
        volumes: Arc::new(Mutex::new(Vec::new())),
        raises: Arc::new(Mutex::new(0)),
        quits: Arc::new(Mutex::new(0)),
        _dir: dir,
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self._dir);
    }
}

fn mpris(rig: &Rig) -> Mpris {
    let volumes = rig.volumes.clone();
    let raises = rig.raises.clone();
    let quits = rig.quits.clone();
    Mpris::start_on(
        &tokio::runtime::Handle::current(),
        rig.engine.clone(),
        &rig.paths,
        Arc::new(move |level| volumes.lock().unwrap().push(level)),
        Arc::new(move || *raises.lock().unwrap() += 1),
        Arc::new(move || *quits.lock().unwrap() += 1),
        Some(rig.bus.address.clone()),
    )
}

const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

async fn get<T: TryFrom<zbus::OwnedVariant>>(client: &zbus::Connection, name: &str) -> Option<T> {
    let reply = client
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(PLAYER, name),
        )
        .await
        .ok()?;
    let variant: zbus::OwnedVariant = reply.body().deserialize().ok()?;
    T::try_from(variant).ok()
}

async fn await_property<T: TryFrom<zbus::OwnedVariant> + PartialEq + std::fmt::Debug>(
    client: &zbus::Connection,
    name: &str,
    want: T,
) {
    for _ in 0..200 {
        if let Some(value) = get::<T>(client, name).await
            && value == want
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("{name} never became {want:?}");
}

async fn call(client: &zbus::Connection, method: &str) {
    client
        .call_method(Some(BUS_NAME), OBJECT_PATH, Some(PLAYER), method, &())
        .await
        .unwrap_or_else(|e| panic!("{method} failed: {e}"));
}

async fn metadata_titles(client: &zbus::Connection) -> Vec<String> {
    let Some(entries) = get::<HashMap<String, zbus::OwnedVariant>>(client, "Metadata").await else {
        return Vec::new();
    };
    let mut titles = Vec::new();
    if let Some(title) = entries.get("xesam:title")
        && let Ok(title) = String::try_from(title.clone())
    {
        titles.push(title);
    }
    titles
}

#[tokio::test]
async fn the_desktop_controls_follow_playback() {
    let rig = rig("controls");
    let _mpris = mpris(&rig);
    let client = zbus::connection::Builder::address(rig.bus.address.as_str())
        .build()
        .await
        .unwrap();

    rig.engine.send(|e| {
        e.playback
            .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None)
    });

    await_property(&client, "PlaybackStatus", "Playing".to_string()).await;
    assert_eq!(metadata_titles(&client).await, vec!["Track a".to_string()]);

    call(&client, "PlayPause").await;
    await_property(&client, "PlaybackStatus", "Paused".to_string()).await;

    call(&client, "PlayPause").await;
    await_property(&client, "PlaybackStatus", "Playing".to_string()).await;

    call(&client, "Next").await;
    for _ in 0..200 {
        if metadata_titles(&client).await == vec!["Track b".to_string()] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(metadata_titles(&client).await, vec!["Track b".to_string()]);

    let before: i64 = get(&client, "Position").await.unwrap();
    client
        .call_method(Some(BUS_NAME), OBJECT_PATH, Some(PLAYER), "Seek", &30_000_000i64)
        .await
        .unwrap();
    let mut moved = false;
    for _ in 0..200 {
        let after: i64 = get(&client, "Position").await.unwrap_or(i64::MIN);
        if (after - before).abs() > 20_000_000 {
            moved = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(moved, "the seek never moved the position");

    let min: f64 = get(&client, "MinimumRate").await.unwrap();
    let max: f64 = get(&client, "MaximumRate").await.unwrap();
    assert_eq!((min, max), (0.5, 2.0));
}

#[tokio::test]
async fn the_volume_and_the_track_id_answer_to_the_desktop() {
    let rig = rig("volume");
    let _mpris = mpris(&rig);
    let client = zbus::connection::Builder::address(rig.bus.address.as_str())
        .build()
        .await
        .unwrap();

    rig.engine
        .send(|e| e.playback.play_songs(songs(&["a"]), 0, "test", false, 0.0, None));
    await_property(&client, "PlaybackStatus", "Playing".to_string()).await;

    client
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(PLAYER, "Volume", zbus::as_variant::Serialize(&0.25f64)),
        )
        .await
        .unwrap();
    for _ in 0..200 {
        if rig.volumes.lock().unwrap().last() == Some(&0.25) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(rig.volumes.lock().unwrap().last(), Some(&0.25));
    await_property(&client, "Volume", 0.25f64).await;

    let before: i64 = get(&client, "Position").await.unwrap();
    let stale = zbus::OwnedObjectPath::try_from("/com/milescoviello/Music/track/tZZZ").unwrap();
    client
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(PLAYER),
            "SetPosition",
            &(stale, 10_000_000i64),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let after: i64 = get(&client, "Position").await.unwrap_or(i64::MIN);
    assert!(
        (after - before).abs() < 5_000_000,
        "a stale track id moved the position"
    );
}

#[tokio::test]
async fn a_seek_is_announced() {
    let rig = rig("seeked");
    let _mpris = mpris(&rig);
    let client = zbus::connection::Builder::address(rig.bus.address.as_str())
        .build()
        .await
        .unwrap();
    let mut stream = zbus::MessageStream::for_match_rule(
        "interface='org.mpris.MediaPlayer2.Player',member='Seeked'",
        &client,
        None,
    )
    .await
    .unwrap();

    rig.engine
        .send(|e| e.playback.play_songs(songs(&["a"]), 0, "test", false, 0.0, None));
    await_property(&client, "PlaybackStatus", "Playing".to_string()).await;

    client
        .call_method(Some(BUS_NAME), OBJECT_PATH, Some(PLAYER), "Seek", &30_000_000i64)
        .await
        .unwrap();
    use futures::TryStreamExt;
    let mut announced = false;
    for _ in 0..40 {
        match tokio::time::timeout(Duration::from_millis(100), stream.try_next()).await {
            Ok(Ok(Some(message))) => {
                let microseconds: i64 = message.body().deserialize().unwrap();
                assert!(
                    microseconds > 25_000_000 && microseconds < 40_000_000,
                    "Seeked said {microseconds}"
                );
                announced = true;
                break;
            }
            Err(_) => continue,
            Ok(Ok(None)) | Ok(Err(_)) => break,
        }
    }
    assert!(announced, "no Seeked for a half-minute jump");
}
