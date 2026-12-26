use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Instant;

use super::*;

const RATE: u32 = 48_000;

#[derive(Default)]
struct Speaker {
    clock: AtomicI64,
    blocks: Mutex<Vec<(i64, Vec<f32>)>>,
    flushed_until: Mutex<Vec<i64>>,
}

impl Speaker {
    fn hear(&self, seconds: f64) {
        self.clock.fetch_add((seconds * RATE as f64) as i64, Ordering::SeqCst);
    }

    fn sent(&self) -> f64 {
        let blocks = self.blocks.lock().unwrap();
        blocks.last().map_or(0, |(first, block)| first + block.len() as i64 / 2) as f64 / RATE as f64
    }
}

impl AheadSink for Speaker {
    fn wants_more(&self) -> bool {
        true
    }
    fn enqueue(&self, interleaved: &[f32], first_frame: i64, _rate: u32) {
        self.blocks.lock().unwrap().push((first_frame, interleaved.to_vec()));
    }
    fn set_playing(&self, _playing: bool) {}
    fn set_gain(&self, _gain: f32) {}
    fn flush_until(&self, next_frame: i64, _rate: u32) {
        self.blocks.lock().unwrap().clear();
        self.flushed_until.lock().unwrap().push(next_frame);
        self.clock.store(next_frame, Ordering::SeqCst);
    }
    fn heard_frame(&self, _rate: u32) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }
}

fn counting() -> RenderFn {
    let mut frame = 0i64;
    Box::new(move |out, frames| {
        for pair in out[..frames * 2].chunks_mut(2) {
            pair.fill((frame as f64 / RATE as f64) as f32);
            frame += 1;
        }
    })
}

fn playing(is_ready: impl Fn() -> bool + Send + 'static) -> (Arc<Speaker>, AheadOutput) {
    let speaker = Arc::new(Speaker::default());
    let output = AheadOutput::new(RATE);
    output.set_sink(speaker.clone());
    output.set_render(counting());
    output.set_can_make(Box::new(move |_| is_ready()));
    output.set_playing(true);
    (speaker, output)
}

fn soon(done: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while !done() {
        if began.elapsed() > Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

#[test]
fn it_keeps_ten_seconds_ahead_and_no_more() {
    let (speaker, output) = playing(|| true);
    assert!(soon(|| speaker.sent() >= SECONDS_AHEAD));
    std::thread::sleep(BETWEEN_LOOKS * 3);
    assert!(speaker.sent() < SECONDS_AHEAD + 0.1);
    assert!((output.latency() - speaker.sent()).abs() < 1e-6);
    speaker.hear(4.0);
    assert!(soon(|| speaker.sent() >= SECONDS_AHEAD + 4.0));
    let blocks = speaker.blocks.lock().unwrap();
    for pair in blocks.windows(2) {
        assert_eq!(pair[1].0, pair[0].0 + BLOCK as i64);
    }
}

#[test]
fn a_song_still_being_fetched_leaves_no_silence_while_enough_waits() {
    let ready = Arc::new(AtomicBool::new(true));
    let asked = ready.clone();
    let (speaker, _output) = playing(move || asked.load(Ordering::SeqCst));
    assert!(soon(|| speaker.sent() >= SECONDS_AHEAD));
    ready.store(false, Ordering::SeqCst);
    let sent = speaker.sent();
    speaker.hear(5.0);
    std::thread::sleep(BETWEEN_LOOKS * 4);
    assert_eq!(speaker.sent(), sent);
    speaker.hear(sent - 5.0);
    assert!(soon(|| speaker.sent() > sent));
    std::thread::sleep(BETWEEN_LOOKS * 4);
    assert!(speaker.sent() < sent + LEAST_LEFT + 0.02);
}

#[test]
fn a_start_waits_for_the_song_rather_than_opening_with_silence() {
    let ready = Arc::new(AtomicBool::new(false));
    let asked = ready.clone();
    let (speaker, _output) = playing(move || asked.load(Ordering::SeqCst));
    std::thread::sleep(BETWEEN_LOOKS * 4);
    assert_eq!(speaker.sent(), 0.0);
    ready.store(true, Ordering::SeqCst);
    assert!(soon(|| speaker.sent() >= SECONDS_AHEAD));
}

#[test]
fn a_skip_drops_what_waits() {
    let (speaker, output) = playing(|| true);
    assert!(soon(|| speaker.sent() >= SECONDS_AHEAD));
    output.set_playing(false);
    output.with_rendering_held(true, &mut || {});
    assert_eq!(output.latency(), 0.0);
    assert!(speaker.blocks.lock().unwrap().is_empty());
    output.set_playing(true);
    assert!(soon(|| !speaker.blocks.lock().unwrap().is_empty()));
    let first = speaker.blocks.lock().unwrap()[0].0;
    assert_eq!(speaker.flushed_until.lock().unwrap().last(), Some(&first));
}

#[test]
fn the_visualiser_shows_what_is_heard() {
    let (speaker, output) = playing(|| true);
    let spectrum = Arc::new(Mutex::new(SampleBuffer::new()));
    output.set_playing(false);
    output.with_rendering_held(true, &mut || {});
    output.set_render(counting());
    output.set_spectrum(Some(spectrum.clone()));
    output.set_playing(true);
    let newest = || {
        let mut samples = vec![0.0; crate::sample_buffer::CAPACITY];
        spectrum.lock().unwrap().snapshot(&mut samples);
        samples[samples.len() - 1]
    };
    assert!(soon(|| output.latency() >= SECONDS_AHEAD));
    assert_eq!(newest(), 0.0);
    speaker.hear(3.0);
    assert!(soon(|| (newest() - 3.0).abs() < 0.001), "{}", newest());
}
