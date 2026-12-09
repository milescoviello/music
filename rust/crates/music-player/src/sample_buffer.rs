//! A fixed ring buffer that the audio thread can write into safely. (Swift:
//! `AudioSampleBuffer`.)
//!
//! The constraints here are not stylistic. The producer — the mixer's render callback —
//! runs on a **real-time audio thread**, where allocating, locking, or hopping causes
//! dropouts or worse. So:
//!
//! - the storage is allocated once, up front, and never grows
//! - `write` does one copy and one integer update, nothing else
//! - there is no lock anywhere, in either direction
//!
//! The consequence is that a `snapshot` taken while a write is in flight can contain a
//! seam — a few samples from the previous revolution of the ring. For a spectrum display
//! that is invisible, and it is the right trade: a torn frame of a visualiser costs
//! nothing, whereas blocking the audio thread costs the music.
//!
//! `unsafe impl Send` states that deliberately, rather than pretending the races away
//! with a lock that must not exist.

/// A power of two, because the FFT needs one and this way no copy has to resize.
///
/// 2048 rather than 4096: at 48 kHz that is a 43 ms window instead of 85 ms, and the
/// longer one visibly smeared transients — a snare arrived as a slow swell. Frequency
/// resolution suffers, but for 32 log-spaced bars there is resolution to spare.
pub const CAPACITY: usize = 2048;

pub struct SampleBuffer {
    storage: Vec<f32>,
    /// Monotonic write cursor. Wraps by masking, so no modulo on the audio thread.
    write_index: usize,
    /// Set by the producer, read by the UI to tell "silent" from "not running".
    is_receiving: bool,
    /// Written once by the producer before rendering starts.
    ///
    /// The analyser used to assume 44.1 kHz. The hardware usually runs at 48, and this
    /// library has 96 kHz files, so every band was mapped to the wrong frequency — the
    /// bars were showing the wrong part of the spectrum, consistently, by up to an
    /// octave.
    pub sample_rate: f64,
    /// The song position, in seconds, of the newest sample written, or -1 before any.
    /// The car shows each spectrum at the moment its audio is heard there, which it can
    /// only do knowing where in the song the samples came from. One store on the audio
    /// thread, read on the main thread: a torn read costs one frame of a display.
    newest_media_time: f64,
}

// The producer writes, the UI reads; a torn read is one frame of a display, and the
// whole point is that neither side ever waits.
unsafe impl Send for SampleBuffer {}
unsafe impl Sync for SampleBuffer {}

impl SampleBuffer {
    pub fn new() -> Self {
        Self {
            storage: vec![0.0; CAPACITY],
            write_index: 0,
            is_receiving: false,
            sample_rate: 48_000.0,
            newest_media_time: -1.0,
        }
    }

    /// Called from the audio thread. Mono or one channel of many — a single channel is
    /// plenty for a spectrum, and summing channels here would cost time on the wrong
    /// thread.
    pub fn write(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.is_receiving = true;

        // Only the newest `capacity` samples can survive, so drop any excess rather than
        // wrapping over ourselves twice.
        let usable = samples.len().min(CAPACITY);
        let source = &samples[samples.len() - usable..];

        let start = self.write_index & (CAPACITY - 1);
        let first_chunk = usable.min(CAPACITY - start);

        self.storage[start..start + first_chunk].copy_from_slice(&source[..first_chunk]);
        if first_chunk < usable {
            self.storage[..usable - first_chunk].copy_from_slice(&source[first_chunk..]);
        }

        self.write_index = self.write_index.wrapping_add(usable);
    }

    /// Called from the audio thread, after `write`: the song position of the first of the
    /// `frames` frames just written.
    pub fn note(&mut self, media_time: f64, frames: usize) {
        self.newest_media_time = media_time + frames as f64 / self.sample_rate;
    }

    /// Called from the UI thread. Copies the whole ring, oldest first.
    pub fn snapshot(&self, destination: &mut [f32]) {
        assert_eq!(destination.len(), CAPACITY);
        let start = self.write_index & (CAPACITY - 1);
        let tail = CAPACITY - start;
        destination[..tail].copy_from_slice(&self.storage[start..]);
        destination[tail..].copy_from_slice(&self.storage[..start]);
    }

    /// Marks the producer as gone, so the display can settle to flat rather than freezing
    /// on the last frame it saw.
    pub fn mark_stopped(&mut self) {
        self.is_receiving = false;
    }

    pub fn is_receiving(&self) -> bool {
        self.is_receiving
    }

    pub fn newest_media_time(&self) -> f64 {
        self.newest_media_time
    }

    pub fn clear(&mut self) {
        self.storage.iter_mut().for_each(|s| *s = 0.0);
        self.write_index = 0;
        self.is_receiving = false;
        self.newest_media_time = -1.0;
    }
}

impl Default for SampleBuffer {
    fn default() -> Self {
        Self::new()
    }
}
