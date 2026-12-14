//! Times opening tracks over HTTP: `cargo run --example stream_probe -- URL...`.
//! Each URL is opened and decoded to its first chunk, one after another over the shared
//! connection pool, then seeked once. For checking against a real server by hand.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use music_player::decode::Decoder;
use music_player::track::MediaLocation;

fn main() {
    for url in std::env::args().skip(1) {
        let location = MediaLocation {
            url: url.clone(),
            mime_type: None,
            is_local: false,
            fallback: None,
        };
        let t = Instant::now();
        let mut d = match Decoder::open(&location, 48_000, Arc::new(AtomicBool::new(false))) {
            Ok(d) => d,
            Err(e) => {
                println!("open failed after {:?}: {e}", t.elapsed());
                continue;
            }
        };
        let opened = t.elapsed();
        let first = d.next_chunk().ok().flatten().map(|c| c.len()).unwrap_or(0);
        let sound = t.elapsed();
        let t2 = Instant::now();
        let ok = d.seek(d.duration().unwrap_or(10.0) * 0.6);
        let after = d.next_chunk().ok().flatten().map(|c| c.len()).unwrap_or(0);
        println!(
            "open {:>6.1} ms, first {first} frames at {:>6.1} ms, duration {:?}, seek {ok} -> {after} frames in {:>6.1} ms",
            opened.as_secs_f64() * 1e3,
            sound.as_secs_f64() * 1e3,
            d.duration().map(|s| s.round()),
            t2.elapsed().as_secs_f64() * 1e3
        );
    }
}
