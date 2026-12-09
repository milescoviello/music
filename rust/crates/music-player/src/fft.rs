//! The FFT every visualiser reads: BASS's `BASS_DATA_FFT512 | BASS_DATA_FFT_REMOVEDC` --
//! the newest 512 samples, the mean taken out, a Hann window, and 256 magnitudes scaled
//! so a full-scale sine reads about 0.5. (Swift: `VisualizerFFT`.)
//!
//! One radix-2 pass, no dependency: the window, the twiddles and the bit reversal are
//! built once and reused, so the visualiser's frame never allocates.

use crate::spectrum::FFT_SIZE;

pub struct Fft {
    window: Vec<f32>,
    real: Vec<f32>,
    imaginary: Vec<f32>,
    cosines: Vec<f32>,
    sines: Vec<f32>,
    reversed: Vec<usize>,
}

impl Default for Fft {
    fn default() -> Self {
        Self::new()
    }
}

impl Fft {
    pub fn new() -> Self {
        let size = FFT_SIZE;
        let bits = (size as f64).log2() as usize;
        Fft {
            window: (0..size)
                .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
                .collect(),
            real: vec![0.0; size],
            imaginary: vec![0.0; size],
            cosines: (0..size / 2)
                .map(|i| (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
                .collect(),
            sines: (0..size / 2)
                .map(|i| -(2.0 * std::f32::consts::PI * i as f32 / size as f32).sin())
                .collect(),
            reversed: (0..size)
                .map(|index| {
                    let mut value = 0;
                    for bit in 0..bits {
                        if index & (1 << bit) != 0 {
                            value |= 1 << (bits - 1 - bit);
                        }
                    }
                    value
                })
                .collect(),
        }
    }

    /// `samples` is the whole ring, oldest first; the last 512 are used. `output` must be
    /// [`FFT_SIZE`]/2 long.
    pub fn magnitudes(&mut self, samples: &[f32], output: &mut [f32]) {
        let size = FFT_SIZE;
        if samples.len() < size || output.len() != size / 2 {
            return;
        }
        let base = samples.len() - size;
        let mean = samples[base..].iter().sum::<f32>() / size as f32;
        for index in 0..size {
            self.real[self.reversed[index]] = (samples[base + index] - mean) * self.window[index];
            self.imaginary[self.reversed[index]] = 0.0;
        }
        let mut length = 2;
        while length <= size {
            let stride = size / length;
            for start in (0..size).step_by(length) {
                for offset in 0..length / 2 {
                    let wr = self.cosines[offset * stride];
                    let wi = self.sines[offset * stride];
                    let even = start + offset;
                    let odd = even + length / 2;
                    let tr = self.real[odd] * wr - self.imaginary[odd] * wi;
                    let ti = self.real[odd] * wi + self.imaginary[odd] * wr;
                    self.real[odd] = self.real[even] - tr;
                    self.imaginary[odd] = self.imaginary[even] - ti;
                    self.real[even] += tr;
                    self.imaginary[even] += ti;
                }
            }
            length *= 2;
        }
        let scale = 2.0 / size as f32;
        for bin in 0..size / 2 {
            output[bin] = (self.real[bin] * self.real[bin] + self.imaginary[bin] * self.imaginary[bin]).sqrt() * scale;
        }
        output[0] = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full-scale sine at `hertz` reads its energy in the bin nearest it, and nowhere
    /// else: the check that the window, the twiddles and the reversal all agree.
    #[test]
    fn a_sine_lands_in_its_bin() {
        let sample_rate = 48_000.0f32;
        // Exactly bin 10: 10 * 48000 / 512.
        let hertz = 937.5f32;
        let mut samples = vec![0.0f32; FFT_SIZE];
        for (index, sample) in samples.iter_mut().enumerate() {
            *sample = (2.0 * std::f32::consts::PI * hertz * index as f32 / sample_rate).sin();
        }
        let mut fft = Fft::new();
        let mut magnitudes = vec![0.0f32; FFT_SIZE / 2];
        fft.magnitudes(&samples, &mut magnitudes);
        let bin = (hertz * FFT_SIZE as f32 / sample_rate).round() as usize;
        let peak = magnitudes
            .iter()
            .enumerate()
            .map(|(bin, value)| (*value, bin))
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
            .unwrap();
        assert_eq!(peak.1, bin, "the energy landed in bin {}", peak.1);
        assert!(peak.0 > 0.4, "a full-scale sine should read near 0.5, read {}", peak.0);
        // The Hann window's main lobe: the sine reads 0.25 / 0.5 / 0.25 across its three
        // bins and nothing beyond -- the shape every visualiser is drawn from.
        let left = magnitudes[bin.saturating_sub(1)];
        let right = magnitudes[(bin + 1).min(magnitudes.len() - 1)];
        assert!(
            left < 0.3 && right < 0.3,
            "the main lobe's shoulders read {left} / {right}"
        );
        assert!(
            peak.0 > (left.max(right)) * 1.8,
            "the peak should dominate its shoulders"
        );
    }

    /// Silence reads silence.
    #[test]
    fn silence_reads_zero() {
        let samples = vec![0.0f32; FFT_SIZE];
        let mut fft = Fft::new();
        let mut magnitudes = vec![1.0f32; FFT_SIZE / 2];
        fft.magnitudes(&samples, &mut magnitudes);
        assert!(magnitudes.iter().all(|value| *value < 1e-6));
    }
}
