//! Plays files through the system output: `cargo run --example play -- FILE...`.
//! Prints the player's events and the heard position; stops after `PLAY_SECONDS` (8).
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_player::dsp::DspChain;
use music_player::output::{AudioOutput, Fade, PlayerEvent, Policy};
use music_player::queue_output::QueueOutput;
use music_player::track::MediaLocation;

struct Files;

impl Policy for Files {
    fn locate(&self, song: &Song) -> Option<MediaLocation> {
        let is_local = !song.id.starts_with("http");
        Some(MediaLocation {
            url: song.id.clone(),
            mime_type: None,
            is_local,
            fallback: None,
        })
    }
    fn make_chain(&self, _song: &Song) -> Option<DspChain> {
        None
    }
    fn transition(&self, _from: &Song, _to: &Song) -> Option<Fade> {
        None
    }
}

fn main() {
    let songs: Vec<Song> = std::env::args()
        .skip(1)
        .map(|p| Song {
            id: p.clone(),
            title: p,
            ..Default::default()
        })
        .collect();
    let seconds: u64 = std::env::var("PLAY_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    let backend = music_player::backend::system();
    println!("output at {} Hz", backend.rate());
    let (tx, rx) = channel();
    let mut output = QueueOutput::new(backend, Arc::new(Files), tx);
    let t = Instant::now();
    output.load(&songs, 0.0);
    output.play();
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        if let Ok(event) = rx.recv_timeout(Duration::from_millis(500)) {
            match event {
                PlayerEvent::Tick(elapsed, moving) => {
                    if (elapsed * 4.0).round() as i64 % 4 == 0 {
                        println!(
                            "{:>6.2}s  heard {elapsed:.2}s moving={moving}",
                            t.elapsed().as_secs_f64()
                        );
                    }
                }
                other => println!("{:>6.2}s  {other:?}", t.elapsed().as_secs_f64()),
            }
        }
    }
    output.stop();
}
