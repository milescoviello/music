use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::super::private_server::{PrivateServer, within};
use super::*;

/// At this rate the prebuffer is more than one memory-pool block, so writing only the first
/// block of a request never starts the stream; at 44.1 kHz a null sink starts either way.
const SERVER_RATE: usize = 96_000;

fn asks_for_more(rendered: &AtomicUsize, limit: Duration) -> bool {
    let before = rendered.load(Ordering::Relaxed);
    within(limit, || {
        rendered.load(Ordering::Relaxed) > before + SERVER_RATE * 3 / 5
    })
}

#[test]
fn a_real_server_plays_and_plays_again_after_it_restarts() {
    if !PrivateServer::is_installed() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("music-pulse-{}", std::process::id()));
    let server = PrivateServer::start(&dir, SERVER_RATE);
    let backend = PulseBackend::connect_to(Some(server.address())).expect("a connection");
    assert_eq!(backend.rate() as usize, SERVER_RATE);
    let rendered = Arc::new(AtomicUsize::new(0));
    let counted = rendered.clone();
    backend.set_render(Box::new(move |samples, frames| {
        samples.fill(0.0);
        counted.fetch_add(frames, Ordering::Relaxed);
    }));
    backend.set_playing(true);
    assert!(
        asks_for_more(&rendered, Duration::from_secs(5)),
        "the stream never played"
    );

    drop(server);
    assert!(
        !asks_for_more(&rendered, Duration::from_secs(1)),
        "nothing should ask once the server is gone"
    );
    let server = PrivateServer::start(&dir, SERVER_RATE);
    backend.restart();
    assert!(
        asks_for_more(&rendered, Duration::from_secs(5)),
        "the stream did not play after the restart"
    );

    backend.restart();
    assert!(
        asks_for_more(&rendered, Duration::from_secs(5)),
        "a restart on a live server lost the stream"
    );
    backend.set_playing(false);
    drop(server);
}

#[test]
fn a_request_bigger_than_one_block_is_written_in_full() {
    let request = (44_100.0 * BUFFER_SECONDS) as usize * FRAME_BYTES;
    let mut blocks = Vec::new();
    fill_request(request, |remaining| {
        let granted = remaining.min(65_536) / FRAME_BYTES * FRAME_BYTES;
        blocks.push(granted);
        granted
    });
    assert_eq!(blocks, [65_536, request - 65_536]);
}

#[test]
fn a_refused_block_ends_the_request() {
    let mut asked = 0;
    fill_request(80_000, |_| {
        asked += 1;
        0
    });
    assert_eq!(asked, 1);
}
