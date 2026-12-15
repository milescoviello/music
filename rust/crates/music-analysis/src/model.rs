//! MusiCNN (Essentia's msd-musicnn-1, the network Plex's sonic vectors come from) on the
//! 16 kHz mono signal: its 50 tag probabilities per three-second patch, averaged into the
//! similarity vector, and per patch for where the voice is.
//!
//! The frontend is Essentia's `TensorflowInputMusiCNN`: 512-sample frames every 256
//! samples, a Hann window, the power spectrum, 96 Slaney mel bands up to 8 kHz each
//! normalised to unit area, and log10(1 + 10000 x). Patches are 187 frames end to end; the
//! last partial one is dropped. The network runs through tract from Essentia's ONNX export.

use std::path::Path;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};
use tract_onnx::prelude::*;

pub const RATE: u32 = 16_000;
const FRAME: usize = 512;
const HOP: usize = 256;
const BANDS: usize = 96;
pub const PATCH: usize = 187;
pub const OUTPUTS: usize = 50;

/// The network's 50 outputs, in order: Last.fm tags from the Million Song Dataset.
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

/// The loaded network, shared by every analysis on the machine.
pub struct Model {
    plan: Arc<TypedRunnableModel>,
}

impl Model {
    /// Loads Essentia's ONNX export (`msd-musicnn-1.onnx`).
    pub fn load(path: &Path) -> Result<Model, String> {
        let failed = |e: TractError| format!("the model at {} did not load: {e}", path.display());
        let mut model = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.with_input_fact(0, f32::fact([1, PATCH, BANDS]).into()))
            .map_err(failed)?;
        model.select_outputs_by_name(["model/Sigmoid"]).map_err(failed)?;
        let plan = model.into_optimized().and_then(|m| m.into_runnable()).map_err(failed)?;
        Ok(Model { plan })
    }

    /// The 50 outputs for one patch of 187 frames of 96 bands.
    pub fn predict(&self, patch: &[[f32; BANDS]]) -> Result<[f32; OUTPUTS], String> {
        let flat: Vec<f32> = patch.iter().flat_map(|f| f.iter().copied()).collect();
        let input = tract_ndarray::Array3::from_shape_vec((1, PATCH, BANDS), flat)
            .map_err(|e| e.to_string())?
            .into_tensor();
        let outputs = self.plan.run(tvec!(input.into())).map_err(|e| e.to_string())?;
        let values = outputs[0].to_plain_array_view::<f32>().map_err(|e| e.to_string())?;
        if values.len() < OUTPUTS {
            return Err(format!("the model gave {} outputs, not {OUTPUTS}", values.len()));
        }
        let mut out = [0.0f32; OUTPUTS];
        for (o, v) in out.iter_mut().zip(values.iter()) {
            *o = *v;
        }
        Ok(out)
    }
}

/// The mel frontend, fed the 16 kHz signal as it comes.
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

/// Slaney's mel scale: linear to 1 kHz, logarithmic above.
fn slaney_mel(hz: f64) -> f64 {
    let (min_log_hz, linear_step) = (1000.0, 200.0 / 3.0);
    if hz < min_log_hz {
        hz / linear_step
    } else {
        min_log_hz / linear_step + (hz / min_log_hz).ln() / (6.4f64.ln() / 27.0)
    }
}

fn slaney_hz(mel: f64) -> f64 {
    let (min_log_hz, linear_step) = (1000.0, 200.0 / 3.0);
    let min_log_mel = min_log_hz / linear_step;
    if mel < min_log_mel {
        mel * linear_step
    } else {
        min_log_hz * ((mel - min_log_mel) * (6.4f64.ln() / 27.0)).exp()
    }
}

/// 96 triangles evenly spaced on the Slaney scale from 0 to 8 kHz, linear in Hz, each
/// scaled by 2 / its width so its area is one.
fn mel_bank() -> Vec<Vec<(usize, f32)>> {
    let bins = FRAME / 2 + 1;
    let (lo, hi) = (slaney_mel(0.0), slaney_mel(8000.0));
    let edges: Vec<f64> = (0..BANDS + 2)
        .map(|i| slaney_hz(lo + (hi - lo) * i as f64 / (BANDS + 1) as f64))
        .collect();
    (0..BANDS)
        .map(|b| {
            let (left, centre, right) = (edges[b], edges[b + 1], edges[b + 2]);
            let scale = 2.0 / (right - left);
            (0..bins)
                .filter_map(|k| {
                    let f = k as f64 * RATE as f64 / FRAME as f64;
                    let w = if f > left && f <= centre {
                        (f - left) / (centre - left)
                    } else if f > centre && f < right {
                        (right - f) / (right - centre)
                    } else {
                        0.0
                    };
                    (w > 0.0).then_some((k, (w * scale) as f32))
                })
                .collect()
        })
        .collect()
}

impl Default for Frontend {
    fn default() -> Self {
        Self::new()
    }
}

impl Frontend {
    /// The first frame is centred on the first sample, half a frame of silence before it.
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
            bank: mel_bank(),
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

    /// Back-to-back patches of 187 frames; the last partial one dropped.
    pub fn patches(&self) -> impl Iterator<Item = &[[f32; BANDS]]> {
        self.frames.as_chunks::<PATCH>().0.iter().map(|patch| &patch[..])
    }
}

/// The network on every patch: its outputs per patch, or why it could not run.
pub fn run(model: &Model, frontend: &Frontend) -> Result<Vec<[f32; OUTPUTS]>, String> {
    frontend.patches().map(|patch| model.predict(patch)).collect()
}

/// The patches' outputs averaged: the similarity vector.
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
    fn every_mel_band_has_unit_area_and_the_scale_is_slaneys() {
        assert!((slaney_hz(slaney_mel(3000.0)) - 3000.0).abs() < 1e-6);
        assert!((slaney_mel(1000.0) - 15.0).abs() < 1e-9);
        let bank = mel_bank();
        assert_eq!(bank.len(), BANDS);
        // Area in Hz: the weights times the bin width, about one where the band spans bins.
        let bin = RATE as f32 / FRAME as f32;
        let area: f32 = bank[60].iter().map(|(_, w)| w * bin).sum();
        assert!((area - 1.0).abs() < 0.1, "{area}");
    }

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
