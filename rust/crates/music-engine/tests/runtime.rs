//! The whole chain, in real time: engine thread -> controller -> the player's QueueOutput ->
//! mixer -> the silent output -> ticks -> controller -> snapshots.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_engine::context::AppContext;
use music_engine::controller::{PlaybackController, PlaybackPolicy};
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::runtime::{self, Engine, EngineHandle};
use music_player::backend::{Backend, null::NullBackend};
use music_player::queue_output::QueueOutput;

fn wav(path: &Path, seconds: f64, level: f32) {
    let rate = 48_000u32;
    let frames = (rate as f64 * seconds) as usize;
    let v = (level * 32767.0) as i16;
    let mut data = Vec::with_capacity(frames * 4);
    for _ in 0..frames {
        data.extend_from_slice(&v.to_le_bytes());
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut f = std::fs::File::create(path).unwrap();
    for chunk in [&b"RIFF"[..], &(36 + data.len() as u32).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &2u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 4).to_le_bytes(), &4u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &(data.len() as u32).to_le_bytes(), &data] {
        f.write_all(chunk).unwrap();
    }
}

/// An app whose downloads are files in one folder, named by song id.
struct Folder(PathBuf);

impl AppContext for Folder {
    fn download_path(&self, song: &Song) -> Option<String> {
        let p = self.0.join(format!("{}.wav", song.id));
        p.exists().then(|| p.to_string_lossy().into_owned())
    }
}

fn song(id: &str, seconds: i64) -> Song {
    Song { id: id.into(), title: format!("Test {id}"), duration: Some(seconds), ..Default::default() }
}

fn wait_for(handle: &EngineHandle, what: &str, ok: impl Fn(&runtime::PlaybackSnapshot) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ok(&handle.snapshot()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}: {:?}", handle.snapshot());
}

#[test]
fn plays_skips_and_moves_on_by_itself() {
    let dir = std::env::temp_dir().join(format!("engine-runtime-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    wav(&dir.join("a.wav"), 1.0, 0.2);
    wav(&dir.join("b.wav"), 30.0, 0.4);
    wav(&dir.join("c.wav"), 30.0, 0.6);
    let app: Arc<dyn AppContext> = Arc::new(Folder(dir.clone()));
    let backend: Arc<dyn Backend> = Arc::new(NullBackend::new(48_000));
    let (events_tx, events_rx) = std::sync::mpsc::channel();
    let (bridge_tx, bridge_rx) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        for e in events_rx {
            if bridge_tx.send(e).is_err() {
                return;
            }
        }
    });
    let policy = PlaybackPolicy::new(app.clone());
    let output = QueueOutput::new(backend, policy.clone(), events_tx);
    let store_dir = dir.join("state");
    let handle = runtime::start(bridge_rx, move |jobs| {
        Engine::new(PlaybackController::new(Box::new(output), app, policy, PlaybackQueueStore::new(&store_dir, None), jobs))
    });

    handle.send(|e| e.playback.play_songs(vec![song("a", 1), song("b", 30), song("c", 30)], 0, "Test", false, 0.0, None));
    wait_for(&handle, "a playing", |s| s.is_playing && s.current.as_ref().is_some_and(|c| c.id == "a"));
    // a is one second long: the player moves on to b by itself, gaplessly.
    wait_for(&handle, "b by itself", |s| s.current.as_ref().is_some_and(|c| c.id == "b") && s.elapsed > 0.2);
    // Next: c, and its time moves.
    handle.send(|e| e.playback.next());
    wait_for(&handle, "c after next", |s| s.current.as_ref().is_some_and(|c| c.id == "c") && s.elapsed > 0.2 && s.is_playing);
    handle.send(|e| e.playback.pause());
    wait_for(&handle, "paused", |s| !s.is_playing);
    let at = handle.snapshot().elapsed;
    std::thread::sleep(Duration::from_millis(400));
    assert!((handle.snapshot().elapsed - at).abs() < 0.3, "paused time stands still");
    handle.quit();
}
