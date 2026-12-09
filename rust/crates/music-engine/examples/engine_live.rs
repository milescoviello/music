//! The real app path, end to end: the hub (settings, credentials, downloads, cache) and the
//! engine playing through the system output. For checking by hand on a test copy:
//! `XDG_DATA_HOME=... XDG_CONFIG_HOME=... MUSIC_TEST_COPY=1 PULSE_SINK=rustport cargo run --example engine_live -- SONG_ID...`
use std::sync::Arc;
use std::time::{Duration, Instant};

use music_engine::app::{App, EngineContext};
use music_engine::context::AppContext;
use music_engine::controller::{PlaybackController, PlaybackPolicy};
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::runtime::{self, Engine};
use music_player::queue_output::QueueOutput;

fn main() {
    let app = App::new();
    println!("phase {:?}, test copy {}", app.phase(), app.is_test_copy());
    let ids: Vec<String> = std::env::args().skip(1).collect();
    let songs: Vec<_> = ids
        .iter()
        .filter_map(|id| {
            let client = app.client.read().unwrap().clone_for_tasks();
            let id = id.clone();
            app.runtime.block_on(async move { client.song(&id).await.ok() })
        })
        .collect();
    println!("{} songs fetched", songs.len());
    let context: Arc<dyn AppContext> = Arc::new(EngineContext(app.clone()));
    for s in &songs {
        println!(
            "  {}: download {}, cached {}",
            s.id,
            context.download_path(s).is_some(),
            context.any_cached_file(&s.id).is_some()
        );
    }
    let backend = music_player::backend::system();
    let (events_tx, events_rx) = std::sync::mpsc::channel();
    let (bridge_tx, bridge_rx) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        for e in events_rx {
            if bridge_tx.send(e).is_err() {
                return;
            }
        }
    });
    let policy = PlaybackPolicy::new(context.clone());
    let output = QueueOutput::new(backend, policy.clone(), events_tx);
    let store = PlaybackQueueStore::new(std::env::temp_dir().join("engine-live-queue"), None);
    let handle = runtime::start(bridge_rx, move |jobs| {
        Engine::new(PlaybackController::new(Box::new(output), context, policy, store, jobs))
    });
    let started = Instant::now();
    let list = songs.clone();
    handle.send(move |e| e.playback.play_songs(list, 0, "Live check", false, 0.0, None));
    let mut last = String::new();
    let seconds: u64 = std::env::var("PLAY_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(14);
    while started.elapsed() < Duration::from_secs(seconds) {
        let s = handle.snapshot();
        let line = format!(
            "{} playing={} buffering={} at {:.1}/{:.0}",
            s.current.as_ref().map(|c| c.id.as_str()).unwrap_or("-"),
            s.is_playing,
            s.is_buffering,
            s.elapsed,
            s.duration
        );
        if line != last {
            println!("{:>5.2}s  {line}", started.elapsed().as_secs_f64());
            last = line;
        }
        if started.elapsed() > Duration::from_secs(6)
            && s.current.as_ref().map(|c| c.id.clone()) == ids.first().cloned()
        {
            handle.send(|e| e.playback.next());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    handle.quit();
    std::thread::sleep(Duration::from_millis(300));
    for line in app.diagnostics.recent().iter().take(14).rev() {
        println!("log: [{}] {}", line.area, line.message);
    }
}
