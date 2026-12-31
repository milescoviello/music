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
    for chunk in [
        &b"RIFF"[..],
        &(36 + data.len() as u32).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &2u16.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * 4).to_le_bytes(),
        &4u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &(data.len() as u32).to_le_bytes(),
        &data,
    ] {
        f.write_all(chunk).unwrap();
    }
}

struct Folder(PathBuf);

impl AppContext for Folder {
    fn download_path(&self, song: &Song) -> Option<String> {
        let p = self.0.join(format!("{}.wav", song.id));
        p.exists().then(|| p.to_string_lossy().into_owned())
    }
}

fn song(id: &str, seconds: i64) -> Song {
    Song {
        id: id.into(),
        title: format!("Test {id}"),
        duration: Some(seconds),
        ..Default::default()
    }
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

fn engine_playing_from(dir: &Path) -> EngineHandle {
    let app: Arc<dyn AppContext> = Arc::new(Folder(dir.to_path_buf()));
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
    runtime::start(bridge_rx, move |jobs| {
        Engine::new(PlaybackController::new(
            Box::new(output),
            app,
            policy,
            PlaybackQueueStore::new(&store_dir, None),
            jobs,
        ))
    })
}

#[test]
fn a_listener_can_add_another_from_inside_its_own_call() {
    let dir = std::env::temp_dir().join(format!("engine-runtime-listeners-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    wav(&dir.join("a.wav"), 30.0, 0.2);
    let handle = engine_playing_from(&dir);
    let (added, heard) = std::sync::mpsc::channel();
    let adding = handle.clone();
    let once = std::sync::atomic::AtomicBool::new(false);
    handle.subscribe(move |snapshot| {
        if snapshot.is_playing && !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let added = added.clone();
            adding.subscribe(move |_| _ = added.send(()));
        }
    });
    handle.send(|e| e.playback.play_songs(vec![song("a", 30)], 0, "Test", false, 0.0, None));
    for _ in 0..2 {
        heard
            .recv_timeout(Duration::from_secs(5))
            .expect("the engine's thread waited for its own lock");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn plays_skips_and_moves_on_by_itself() {
    let dir = std::env::temp_dir().join(format!("engine-runtime-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    wav(&dir.join("a.wav"), 1.0, 0.2);
    wav(&dir.join("b.wav"), 30.0, 0.4);
    wav(&dir.join("c.wav"), 30.0, 0.6);
    let handle = engine_playing_from(&dir);

    handle.send(|e| {
        e.playback.play_songs(
            vec![song("a", 1), song("b", 30), song("c", 30)],
            0,
            "Test",
            false,
            0.0,
            None,
        )
    });
    wait_for(&handle, "a playing", |s| {
        s.is_playing && s.current.as_ref().is_some_and(|c| c.id == "a")
    });
    wait_for(&handle, "b by itself", |s| {
        s.current.as_ref().is_some_and(|c| c.id == "b") && s.elapsed > 0.2
    });
    handle.send(|e| e.playback.next());
    wait_for(&handle, "c after next", |s| {
        s.current.as_ref().is_some_and(|c| c.id == "c") && s.elapsed > 0.2 && s.is_playing
    });
    handle.send(|e| e.playback.pause());
    wait_for(&handle, "paused", |s| !s.is_playing);
    let at = handle.snapshot().elapsed;
    std::thread::sleep(Duration::from_millis(400));
    assert!((handle.snapshot().elapsed - at).abs() < 0.3, "paused time stands still");
    handle.quit();
}

struct VideoFolder {
    dir: PathBuf,
    follows: std::sync::Mutex<Vec<(Option<String>, f64, bool, bool)>>,
}

impl AppContext for VideoFolder {
    fn download_path(&self, song: &Song) -> Option<String> {
        let p = self.dir.join(format!("{}.wav", song.id));
        p.exists().then(|| p.to_string_lossy().into_owned())
    }

    fn video_mode(&self) -> bool {
        true
    }

    fn video_follow(&self, song: Option<Song>, at: f64, playing: bool, changed: bool) {
        self.follows
            .lock()
            .unwrap()
            .push((song.map(|s| s.id), at, playing, changed));
    }
}

#[test]
fn with_video_chosen_a_new_song_waits_silent_for_the_video_side() {
    let dir = std::env::temp_dir().join(format!("engine-runtime-video-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    wav(&dir.join("v1.wav"), 30.0, 0.3);
    wav(&dir.join("v2.wav"), 30.0, 0.3);
    let video = Arc::new(VideoFolder {
        dir: dir.clone(),
        follows: Default::default(),
    });
    let app: Arc<dyn AppContext> = video.clone();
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
        Engine::new(PlaybackController::new(
            Box::new(output),
            app,
            policy,
            PlaybackQueueStore::new(&store_dir, None),
            jobs,
        ))
    });

    handle.send(|e| {
        e.playback
            .play_songs(vec![song("v1", 30), song("v2", 30)], 0, "Test", false, 0.0, None)
    });
    wait_for(&handle, "v1 held, as playing", |s| {
        s.is_playing && s.current.as_ref().is_some_and(|c| c.id == "v1")
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        handle.snapshot().elapsed < 0.05,
        "the track is not heard while its video is found"
    );
    assert_eq!(
        video.follows.lock().unwrap().first().cloned(),
        Some((Some("v1".to_string()), 0.0, true, true))
    );
    handle.send(|e| e.playback.end_video(Some(0.0), true));
    wait_for(&handle, "v1 heard", |s| s.is_playing && s.elapsed > 0.2);
    handle.send(|e| e.playback.next());
    wait_for(&handle, "v2 held", |s| s.current.as_ref().is_some_and(|c| c.id == "v2"));
    std::thread::sleep(Duration::from_millis(400));
    assert!(handle.snapshot().elapsed < 0.05, "v2's track waits too");
    assert!(
        video
            .follows
            .lock()
            .unwrap()
            .iter()
            .any(|f| f.0.as_deref() == Some("v2") && f.1 < 0.05 && f.3)
    );
    handle.send(|e| {
        e.playback
            .play_songs(vec![song("v1", 30), song("v2", 30)], 0, "Test", false, 12.0, None)
    });
    wait_for(&handle, "v1 held again", |s| {
        s.current.as_ref().is_some_and(|c| c.id == "v1")
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        video.follows.lock().unwrap().last().cloned(),
        Some((Some("v1".to_string()), 12.0, true, true))
    );
    handle.quit();
}
