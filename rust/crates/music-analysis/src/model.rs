use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

use crate::mel::Bank;

pub const RATE: u32 = 16_000;
const FRAME: usize = 512;
const HOP: usize = 256;
const BANDS: usize = 96;
pub const PATCH: usize = 187;
pub const OUTPUTS: usize = 50;

pub const TAGS: [&str; OUTPUTS] = [
    "rock",
    "pop",
    "alternative",
    "indie",
    "electronic",
    "female vocalists",
    "dance",
    "00s",
    "alternative rock",
    "jazz",
    "beautiful",
    "metal",
    "chillout",
    "male vocalists",
    "classic rock",
    "soul",
    "indie rock",
    "Mellow",
    "electronica",
    "80s",
    "folk",
    "90s",
    "chill",
    "instrumental",
    "punk",
    "oldies",
    "blues",
    "hard rock",
    "ambient",
    "acoustic",
    "experimental",
    "female vocalist",
    "guitar",
    "Hip-Hop",
    "70s",
    "party",
    "country",
    "easy listening",
    "sexy",
    "catchy",
    "funk",
    "electro",
    "heavy metal",
    "Progressive rock",
    "60s",
    "rnb",
    "indie pop",
    "sad",
    "House",
    "happy",
];

#[cfg(feature = "model")]
mod network;
#[cfg(feature = "model")]
pub use network::Model;

#[cfg(not(feature = "model"))]
pub enum Model {}

#[cfg(not(feature = "model"))]
impl Model {
    pub fn predict(&self, _patch: &[[f32; BANDS]]) -> Result<[f32; OUTPUTS], String> {
        match *self {}
    }
}

pub struct Frontend {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    bank: Vec<Vec<(usize, f32)>>,
    pending: Vec<f32>,
    input: Vec<f32>,
    spectrum: Vec<realfft::num_complex::Complex<f32>>,
    scratch: Vec<realfft::num_complex::Complex<f32>>,
    samples: u64,
    pub frames: Vec<[f32; BANDS]>,
}

const BANK: Bank = Bank {
    bands: BANDS,
    rate: RATE,
    fft: FRAME,
    low_hz: 0.0,
    high_hz: 8000.0,
    unit_area: true,
};

impl Default for Frontend {
    fn default() -> Self {
        Self::new()
    }
}

impl Frontend {
    pub fn new() -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
        let window = (0..FRAME)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FRAME - 1) as f32).cos())
            .collect();
        let pending = vec![0.0; FRAME / 2];
        Frontend {
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            bank: BANK.weights(),
            pending,
            samples: 0,
            frames: Vec::new(),
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.samples += samples.len() as u64;
        self.pending.extend_from_slice(samples);
        let mut start = 0;
        while self.pending.len() - start >= FRAME {
            self.frame(start);
            start += HOP;
        }
        self.pending.drain(..start);
    }

    fn frame(&mut self, start: usize) {
        for i in 0..FRAME {
            self.input[i] = self.pending[start + i] * self.window[i];
        }
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .is_err()
        {
            return;
        }
        let mut out = [0.0f32; BANDS];
        for (b, band) in self.bank.iter().enumerate() {
            let energy: f32 = band.iter().map(|(k, w)| self.spectrum[*k].norm_sqr() * w).sum();
            out[b] = (1.0 + 10_000.0 * energy).log10();
        }
        self.frames.push(out);
    }

    pub fn patches(&self) -> impl Iterator<Item = &[[f32; BANDS]]> {
        self.frames.as_chunks::<PATCH>().0.iter().map(|patch| &patch[..])
    }
}

pub fn run(model: &Model, frontend: &Frontend) -> Result<Vec<[f32; OUTPUTS]>, String> {
    frontend.patches().map(|patch| model.predict(patch)).collect()
}

pub fn average(predictions: &[[f32; OUTPUTS]]) -> Option<Vec<f32>> {
    if predictions.is_empty() {
        return None;
    }
    let mut sum = vec![0.0f64; OUTPUTS];
    for p in predictions {
        for (s, v) in sum.iter_mut().zip(p) {
            *s += *v as f64;
        }
    }
    Some(sum.iter().map(|s| (s / predictions.len() as f64) as f32).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_every_256_samples_and_patches_are_187_frames() {
        let mut frontend = Frontend::new();
        let seconds = 7.0;
        let signal: Vec<f32> = (0..(RATE as f64 * seconds) as usize)
            .map(|i| (i as f32 * 0.05).sin() * 0.3)
            .collect();
        for chunk in signal.chunks(1000) {
            frontend.push(chunk);
        }
        let expected = (signal.len() + FRAME / 2 - FRAME) / HOP + 1;
        assert_eq!(frontend.frames.len(), expected);
        assert_eq!(frontend.patches().count(), expected / PATCH);
    }
}
