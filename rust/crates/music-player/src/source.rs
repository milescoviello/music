//! One track on its way to the speakers: a decoding thread filling a ring of samples, and
//! the render thread taking them out. (Swift on Linux: `TrackSource`.)
//!
//! The ring is what makes a stream play through a stall and what makes a gapless boundary
//! gapless: the next track has seconds decoded and waiting before the current one runs out.
//! Network and decoding happen on this track's own thread and never on the render thread,
//! which only copies -- and stretches and filters what it copied.
//!
//! Locked rather than lock-free; the lock is held for a copy on either side and never
//! across a read from the network or a decode, so it is never waited on for long.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use music_core::models::Song;

use crate::decode::{DecodeFailure, Decoder, SourceFormat};
use crate::dsp::DspChain;
use crate::log;
use crate::stretch::Stretcher;
use crate::track::MediaLocation;

static SERIALS: AtomicU64 = AtomicU64::new(1);

/// Frames of a short fade-in after a seek, so the jump is not a click.
const DECLICK_FRAMES: usize = 240;

struct Ring {
    left: Vec<f32>,
    right: Vec<f32>,
    capacity: usize,
    read_index: u64,
    write_index: u64,
    /// Bumped by a seek, so a chunk decoded before it is never written after it.
    generation: u64,
    decoder_at_end: bool,
    failed: bool,
    /// With `failed`: the server did not answer, rather than the bytes not decoding. Such
    /// a track is held where it ran dry instead of being skipped.
    unreachable: bool,
    failure: Option<String>,
    opened: bool,
    started: bool,
    cancelled: bool,
    pending_seek: Option<f64>,
    /// The track position at `base_index`, so a position is the base plus what was read.
    base_position: f64,
    base_index: u64,
    decoded_duration: Option<f64>,
    /// Set by a seek; the render thread drops its stretcher and fades the new audio in.
    restarted: bool,
    /// What the stretcher is holding, in seconds of the source, published by the render
    /// thread so a position can be read from any thread.
    stretch_latency: f64,
    opened_at: Option<Instant>,
    first_pull_at: Option<Instant>,
    /// What the file held, once opened, and whether it was the server's conversion that
    /// opened rather than the song's own bytes.
    format: Option<(SourceFormat, bool)>,
}

struct Shared {
    ring: Mutex<Ring>,
    changed: Condvar,
    cancelled: Arc<AtomicBool>,
}

/// What only the render thread touches.
struct Render {
    chain: Option<DspChain>,
    stretcher: Option<Stretcher>,
    declick: usize,
}

pub struct TrackSource {
    pub song: Song,
    pub location: MediaLocation,
    pub rate: u32,
    /// Tells this source from every other, another of the same song included: the same song
    /// queued twice in a row is two plays, and the output follows sources, not ids.
    pub serial: u64,
    pub made: Instant,
    shared: Arc<Shared>,
    render: Mutex<Render>,
}

impl TrackSource {
    pub fn new(song: Song, location: MediaLocation, rate: u32, chain: Option<DspChain>) -> Arc<Self> {
        let capacity = rate as usize * 12;
        let mut chain = chain;
        if let Some(c) = chain.as_mut() {
            c.prepare(rate as f64, 2);
        }
        Arc::new(TrackSource {
            song,
            location,
            rate,
            serial: SERIALS.fetch_add(1, Ordering::Relaxed),
            made: Instant::now(),
            shared: Arc::new(Shared {
                ring: Mutex::new(Ring {
                    left: vec![0.0; capacity],
                    right: vec![0.0; capacity],
                    capacity,
                    read_index: 0,
                    write_index: 0,
                    generation: 0,
                    decoder_at_end: false,
                    failed: false,
                    unreachable: false,
                    failure: None,
                    opened: false,
                    started: false,
                    cancelled: false,
                    pending_seek: None,
                    base_position: 0.0,
                    base_index: 0,
                    decoded_duration: None,
                    restarted: false,
                    stretch_latency: 0.0,
                    opened_at: None,
                    first_pull_at: None,
                    format: None,
                }),
                changed: Condvar::new(),
                cancelled: Arc::new(AtomicBool::new(false)),
            }),
            render: Mutex::new(Render {
                chain,
                stretcher: None,
                declick: 0,
            }),
        })
    }

    // MARK: - Control (any thread)

    /// Starts decoding. Idempotent; a source is made well before it is needed and started
    /// only when it is near, so a long queue is not a pile of open connections.
    pub fn start(&self) {
        {
            let mut ring = self.shared.ring.lock().unwrap();
            if ring.started || ring.cancelled {
                return;
            }
            ring.started = true;
        }
        let shared = self.shared.clone();
        let location = self.location.clone();
        let rate = self.rate;
        let title = self.song.title.clone();
        let _ = std::thread::Builder::new()
            .name(format!("decode {}", title.chars().take(20).collect::<String>()))
            .spawn(move || run(shared, location, rate, title));
    }

    pub fn is_started(&self) -> bool {
        self.shared.ring.lock().unwrap().started
    }

    /// Stops decoding for good. The thread finishes on its own.
    pub fn cancel(&self) {
        let mut ring = self.shared.ring.lock().unwrap();
        ring.cancelled = true;
        self.shared.cancelled.store(true, Ordering::Relaxed);
        self.shared.changed.notify_all();
    }

    /// Jumps to a time. Whatever was decoded is dropped, and the position reads as the
    /// target at once while the decoder catches up.
    pub fn seek(&self, seconds: f64) {
        let mut ring = self.shared.ring.lock().unwrap();
        let target = seconds.max(0.0);
        ring.generation += 1;
        ring.pending_seek = Some(target);
        ring.read_index = ring.write_index;
        ring.base_position = target;
        ring.base_index = ring.write_index;
        ring.decoder_at_end = false;
        ring.restarted = true;
        self.shared.changed.notify_all();
    }

    /// Seconds into the track of the next sample the render thread will take, less what the
    /// stretcher is still holding.
    pub fn position(&self) -> f64 {
        let ring = self.shared.ring.lock().unwrap();
        let raw = ring.base_position + (ring.read_index - ring.base_index) as f64 / self.rate as f64;
        (raw - ring.stretch_latency).max(ring.base_position)
    }

    /// The real length once the file is open; the server's until then.
    pub fn duration(&self) -> f64 {
        let ring = self.shared.ring.lock().unwrap();
        ring.decoded_duration.unwrap_or(self.song.duration.unwrap_or(0) as f64)
    }

    /// Whether the decoder has said how long the track is, for checks that must not run on
    /// the server's figure -- a beat-matched fade's.
    pub fn knows_duration(&self) -> bool {
        self.shared.ring.lock().unwrap().decoded_duration.is_some()
    }

    /// Open, with half a second waiting, or already finished.
    pub(crate) fn frames_decoded(&self) -> usize {
        let ring = self.shared.ring.lock().unwrap();
        (ring.write_index - ring.read_index) as usize
    }

    pub(crate) fn is_decoded_to_the_end(&self) -> bool {
        let ring = self.shared.ring.lock().unwrap();
        ring.failed || ring.decoder_at_end
    }

    pub fn is_ready(&self) -> bool {
        let ring = self.shared.ring.lock().unwrap();
        ring.failed
            || ring.decoder_at_end
            || (ring.opened && ring.write_index - ring.read_index >= (self.rate / 2) as u64)
    }

    pub fn is_opened(&self) -> bool {
        self.shared.ring.lock().unwrap().opened
    }

    pub fn buffered_seconds(&self) -> f64 {
        let ring = self.shared.ring.lock().unwrap();
        (ring.write_index - ring.read_index) as f64 / self.rate as f64
    }

    pub fn did_fail(&self) -> bool {
        self.shared.ring.lock().unwrap().failed
    }

    /// Failed for something other than the server's silence, and not for being let go:
    /// what the mixer joins past, and the controller says was skipped.
    pub fn could_not_open(&self) -> bool {
        let ring = self.shared.ring.lock().unwrap();
        ring.failed && !ring.unreachable && !ring.cancelled
    }

    /// Failed because the server did not answer: worth trying again, not skipping.
    pub fn is_unreachable(&self) -> bool {
        self.shared.ring.lock().unwrap().unreachable
    }

    pub fn failure(&self) -> Option<String> {
        self.shared.ring.lock().unwrap().failure.clone()
    }

    /// Made, opened and first heard, counted back from now: the log's line on a slow start.
    /// What the file held and whether the server's conversion played instead, once opened.
    pub fn format(&self) -> Option<(SourceFormat, bool)> {
        self.shared.ring.lock().unwrap().format.clone()
    }

    pub fn start_report(&self) -> String {
        let ring = self.shared.ring.lock().unwrap();
        let now = Instant::now();
        let ago = |t: Instant| format!("{:.2}s ago", now.duration_since(t).as_secs_f64());
        let mut parts = vec![format!("made {}", ago(self.made))];
        parts.push(
            ring.opened_at
                .map(|t| format!("opened {}", ago(t)))
                .unwrap_or_else(|| "not open yet".into()),
        );
        if let Some(t) = ring.first_pull_at {
            parts.push(format!("first heard {}", ago(t)));
        }
        format!("player: {}", parts.join(", "))
    }

    /// True once every sample has been taken: the decoder finished or failed, the ring is
    /// empty, and nothing is left inside the stretcher.
    pub fn is_exhausted(&self) -> bool {
        let drained = {
            let ring = self.shared.ring.lock().unwrap();
            (ring.decoder_at_end || ring.failed) && ring.read_index == ring.write_index && ring.pending_seek.is_none()
        };
        if !drained {
            return false;
        }
        match self.render.try_lock() {
            Ok(render) => render.stretcher.as_ref().is_none_or(|s| s.is_finished()),
            Err(_) => false,
        }
    }

    // MARK: - Render thread

    /// Up to `left.len()` processed frames at `tempo`, written over the two buffers. Fewer
    /// means the ring ran dry -- a stall, or the end.
    pub fn pull(&self, left: &mut [f32], right: &mut [f32], tempo: f64) -> usize {
        let count = left.len().min(right.len());
        let mut render = self.render.lock().unwrap();
        {
            let mut ring = self.shared.ring.lock().unwrap();
            if ring.restarted {
                ring.restarted = false;
                ring.stretch_latency = 0.0;
                render.stretcher = None;
                render.declick = DECLICK_FRAMES;
            }
            if ring.first_pull_at.is_none() && ring.write_index > ring.read_index {
                ring.first_pull_at = Some(Instant::now());
            }
        }
        if render.stretcher.is_none() && (tempo - 1.0).abs() > 0.0001 {
            render.stretcher = Some(Stretcher::new(self.rate));
        }

        let produced = if let Some(stretcher) = render.stretcher.as_mut() {
            let shared = &self.shared;
            let produced = stretcher.pull(
                &mut left[..count],
                &mut right[..count],
                tempo,
                |l, r| read_ring(shared, l, r),
                || {
                    let ring = shared.ring.lock().unwrap();
                    (ring.decoder_at_end || ring.failed)
                        && ring.read_index == ring.write_index
                        && ring.pending_seek.is_none()
                },
            );
            let latency = stretcher.latency_seconds(tempo);
            self.shared.ring.lock().unwrap().stretch_latency = latency;
            produced
        } else {
            read_ring(&self.shared, &mut left[..count], &mut right[..count])
        };

        if produced > 0 {
            if let Some(chain) = render.chain.as_mut() {
                let (l, r) = (&mut left[..produced], &mut right[..produced]);
                let mut channels: [&mut [f32]; 2] = [l, r];
                chain.process(&mut channels, produced);
            }
            if render.declick > 0 {
                let frames = render.declick.min(produced);
                for i in 0..frames {
                    let gain = (DECLICK_FRAMES - render.declick + i) as f32 / DECLICK_FRAMES as f32;
                    left[i] *= gain;
                    right[i] *= gain;
                }
                render.declick -= frames;
            }
        }
        produced
    }
}

impl Drop for TrackSource {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Copies up to `left.len()` frames out of the ring.
fn read_ring(shared: &Shared, left: &mut [f32], right: &mut [f32]) -> usize {
    let count = left.len();
    let mut ring = shared.ring.lock().unwrap();
    let mut copied = 0;
    while copied < count && ring.read_index < ring.write_index {
        let start = (ring.read_index % ring.capacity as u64) as usize;
        let run = (count - copied)
            .min((ring.write_index - ring.read_index) as usize)
            .min(ring.capacity - start);
        left[copied..copied + run].copy_from_slice(&ring.left[start..start + run]);
        right[copied..copied + run].copy_from_slice(&ring.right[start..start + run]);
        ring.read_index += run as u64;
        copied += run;
    }
    if copied > 0 {
        shared.changed.notify_all();
    }
    copied
}

// MARK: - Decoding thread

fn run(shared: Arc<Shared>, location: MediaLocation, rate: u32, title: String) {
    let Some((mut decoder, location)) = open(&shared, &location, rate, &title) else {
        return;
    };
    loop {
        let mut ring = shared.ring.lock().unwrap();
        if ring.cancelled {
            break;
        }
        if let Some(target) = ring.pending_seek.take() {
            let current = ring.generation;
            drop(ring);
            if !decoder.seek(target) {
                // Not seekable: opened again and decoded forward to the target, which is
                // slow but right.
                let Some((again, _)) = open(&shared, &location, rate, &title) else {
                    return;
                };
                decoder = again;
                decoder.skip_forward(target);
            }
            let mut ring = shared.ring.lock().unwrap();
            if current == ring.generation {
                ring.decoder_at_end = false;
            }
            continue;
        }
        // Full, or finished: wait for room, a seek, or the end.
        while !ring.cancelled
            && ring.pending_seek.is_none()
            && (ring.decoder_at_end || ring.capacity as u64 - (ring.write_index - ring.read_index) < 4096)
        {
            ring = shared.changed.wait(ring).unwrap();
        }
        if ring.cancelled || ring.pending_seek.is_some() {
            continue;
        }
        let current = ring.generation;
        drop(ring);

        let mut lost_server = false;
        let mut failed_reason = None;
        let chunk = match decoder.next_chunk() {
            Ok(Some(chunk)) => Some((chunk.left.to_vec(), chunk.right.to_vec())),
            Ok(None) => None,
            Err(failure) => {
                lost_server = failure.is_unreachable();
                if failure != DecodeFailure::Cancelled {
                    log::record("playback", &format!("{title}: read failed part way: {failure}"));
                    failed_reason = Some(failure.to_string());
                }
                None
            }
        };

        let mut ring = shared.ring.lock().unwrap();
        if current != ring.generation {
            continue;
        }
        if lost_server && !ring.cancelled {
            // What was decoded still plays; the track then waits where it ran dry.
            ring.failed = true;
            ring.unreachable = true;
            ring.failure = failed_reason.clone();
        } else if failed_reason.is_some() && !ring.cancelled {
            ring.failed = true;
            ring.failure = failed_reason;
        }
        let Some((left, right)) = chunk else {
            ring.decoder_at_end = true;
            shared.changed.notify_all();
            continue;
        };
        write(&shared, ring, &left, &right, current);
    }
}

/// Opens the track, and the location it opened from: its own bytes, or, when those will
/// not decode for what they hold, the server's conversion of it.
fn open(shared: &Arc<Shared>, location: &MediaLocation, rate: u32, title: &str) -> Option<(Decoder, MediaLocation)> {
    if shared.ring.lock().unwrap().cancelled {
        return None;
    }
    let failure = match Decoder::open(location, rate, shared.cancelled.clone()) {
        Ok(decoder) => return Some((opened(shared, decoder, false), location.clone())),
        Err(failure) => failure,
    };
    let Some(fallback) = location.fallback.as_deref().filter(|_| is_the_bytes(&failure)) else {
        failed(shared, failure, title);
        return None;
    };
    log::record(
        "playback",
        &format!("{title}: could not open: {failure}: playing the server's conversion instead"),
    );
    match Decoder::open(fallback, rate, shared.cancelled.clone()) {
        Ok(decoder) => Some((opened(shared, decoder, true), fallback.clone())),
        Err(DecodeFailure::Cancelled) => {
            failed(shared, DecodeFailure::Cancelled, title);
            None
        }
        Err(second) => {
            log::record(
                "playback",
                &format!("{title}: the server's conversion did not open either: {second}"),
            );
            // The song's own bytes are what failed; a conversion out of reach does not make
            // it a song worth waiting for.
            failed(shared, failure, title);
            None
        }
    }
}

/// A failure of what the bytes hold, which a conversion from the server's copy can get past.
fn is_the_bytes(failure: &DecodeFailure) -> bool {
    matches!(
        failure,
        DecodeFailure::Open(_) | DecodeFailure::NoAudio | DecodeFailure::Codec(_)
    )
}

fn opened(shared: &Shared, decoder: Decoder, converted: bool) -> Decoder {
    let mut ring = shared.ring.lock().unwrap();
    ring.decoded_duration = decoder.duration();
    ring.format = Some((decoder.source_format().clone(), converted));
    ring.opened = true;
    ring.opened_at = Some(Instant::now());
    shared.changed.notify_all();
    decoder
}

fn failed(shared: &Shared, failure: DecodeFailure, title: &str) {
    let mut ring = shared.ring.lock().unwrap();
    ring.failed = true;
    ring.unreachable = failure.is_unreachable();
    ring.decoder_at_end = true;
    let was_cancelled = ring.cancelled;
    if !was_cancelled && failure != DecodeFailure::Cancelled {
        ring.failure = Some(failure.to_string());
    }
    shared.changed.notify_all();
    drop(ring);
    if !was_cancelled && failure != DecodeFailure::Cancelled {
        log::record("playback", &format!("{title}: could not open: {failure}"));
    }
}

/// Copies a chunk in, waiting for room as the render thread drains the ring.
fn write(shared: &Shared, mut ring: std::sync::MutexGuard<'_, Ring>, left: &[f32], right: &[f32], current: u64) {
    let count = left.len();
    let mut offset = 0;
    while offset < count {
        while !ring.cancelled
            && current == ring.generation
            && ring.capacity as u64 == ring.write_index - ring.read_index
        {
            ring = shared.changed.wait(ring).unwrap();
        }
        if ring.cancelled || current != ring.generation {
            return;
        }
        let free = ring.capacity - (ring.write_index - ring.read_index) as usize;
        let start = (ring.write_index % ring.capacity as u64) as usize;
        let n = (count - offset).min(free).min(ring.capacity - start);
        ring.left[start..start + n].copy_from_slice(&left[offset..offset + n]);
        ring.right[start..start + n].copy_from_slice(&right[offset..offset + n]);
        ring.write_index += n as u64;
        offset += n;
    }
    shared.changed.notify_all();
}
