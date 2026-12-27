use std::time::{Duration, Instant};

use crate::sound_frame::SoundFrame;

/// 43 ms at 48 kHz. Twice that smeared a snare into a slow swell.
pub const CAPACITY: usize = 2048;
const AFAR_LASTS: Duration = Duration::from_millis(500);
const WATCHED_FOR: Duration = Duration::from_secs(2);

pub struct SampleBuffer {
    storage: Vec<f32>,
    write_index: usize,
    is_receiving: bool,
    pub sample_rate: f64,
    newest_media_time: f64,
    loudness: [f32; 2],
    afar: Option<(SoundFrame, Instant)>,
    watched_at: Option<Instant>,
}

const LOUDNESS_OVER: f64 = 0.05;

impl SampleBuffer {
    pub fn new() -> Self {
        Self {
            storage: vec![0.0; CAPACITY],
            write_index: 0,
            is_receiving: false,
            sample_rate: 48_000.0,
            newest_media_time: -1.0,
            loudness: [0.0; 2],
            afar: None,
            watched_at: None,
        }
    }

    pub fn write(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.is_receiving = true;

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

    pub fn write_stereo(&mut self, left: &[f32], right: &[f32]) {
        self.write(left);
        let part = 1.0 - (-(left.len() as f64) / (self.sample_rate * LOUDNESS_OVER)).exp();
        for (kept, samples) in self.loudness.iter_mut().zip([left, right]) {
            let square = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32;
            if square.is_finite() {
                *kept += (square - *kept) * part as f32;
            }
        }
    }

    /// Sound another device plays while this one shows it, in place of this one's own.
    pub fn hear_from_afar(&mut self, frame: SoundFrame) {
        self.afar = Some((frame, Instant::now()));
    }

    /// Whoever draws the sound calls this at every frame, which is how a frame from afar is known to be wanted.
    pub fn watch(&mut self) -> Option<SoundFrame> {
        self.watched_at = Some(Instant::now());
        let afar = self.afar.as_ref().filter(|(_, at)| at.elapsed() < AFAR_LASTS);
        afar.map(|(frame, _)| frame.clone())
    }

    pub fn is_watched(&self) -> bool {
        self.watched_at.is_some_and(|at| at.elapsed() < WATCHED_FOR)
    }

    pub fn levels(&self) -> [f32; 2] {
        self.loudness.map(f32::sqrt)
    }

    pub fn note(&mut self, media_time: f64, frames: usize) {
        self.newest_media_time = media_time + frames as f64 / self.sample_rate;
    }

    pub fn snapshot(&self, destination: &mut [f32]) {
        assert_eq!(destination.len(), CAPACITY);
        let start = self.write_index & (CAPACITY - 1);
        let tail = CAPACITY - start;
        destination[..tail].copy_from_slice(&self.storage[start..]);
        destination[tail..].copy_from_slice(&self.storage[..start]);
    }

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
        self.loudness = [0.0; 2];
    }
}

impl Default for SampleBuffer {
    fn default() -> Self {
        Self::new()
    }
}
