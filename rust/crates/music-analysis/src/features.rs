//! The short-time Fourier transform every musical feature reads, on a 22.05 kHz mono
//! signal: 2048-sample Hann frames every 512 samples (43 a second). Per frame it keeps the
//! onset strength (overall and in the bass), the RMS, the spectral centroid, a chroma at a
//! third of a semitone, timbre coefficients, and the spectrogram's bands, which are
//! averaged down to four columns a second as they come.

use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

pub const RATE: u32 = 22_050;
pub const FFT: usize = 2048;
pub const HOP: usize = 512;
pub const FRAME_RATE: f64 = RATE as f64 / HOP as f64;

pub const FINE: usize = 36;
pub const TIMBRE: usize = 13;
pub const IMAGE_BANDS: usize = 48;
pub const IMAGE_RATE: f64 = 4.0;
pub const IMAGE_LOW: f32 = 40.0;
pub const IMAGE_HIGH: f32 = 11_000.0;

const ONSET_BANDS: usize = 64;
const TIMBRE_BANDS: usize = 40;
const BASS_BANDS: usize = 8;
const PRINT_BANDS: usize = 33;
/// Two minutes of sub-fingerprints, from the first frame with sound in it.
pub const PRINT_FRAMES: usize = (120.0 * FRAME_RATE) as usize;
/// RMS below this is silence: -50 dBFS.
pub const SILENCE: f32 = 0.003_162;
const CHROMA_LOW: f32 = 110.0;
const CHROMA_HIGH: f32 = 5_000.0;
const PEAKS: usize = 60;

/// What the frames found, in frame order.
pub struct Frames {
    pub flux: Vec<f32>,
    pub bass_flux: Vec<f32>,
    pub rms: Vec<f32>,
    pub centroid: Vec<f32>,
    pub fine_chroma: Vec<[f32; FINE]>,
    pub timbre: Vec<[f32; TIMBRE]>,
    /// Power per image band, one column every quarter second.
    pub image: Vec<[f32; IMAGE_BANDS]>,
    /// Haitsma-Kalker sub-fingerprints, one a frame, from the first frame with sound.
    pub print: Vec<u32>,
    /// The frame the fingerprint starts at.
    pub print_start: usize,
    /// Spectral peaks' distance from equal temperament (A = 440 Hz), weighted, in cents
    /// from -50 to 49.
    pub tuning: [f64; 100],
}

impl Default for Frames {
    fn default() -> Self {
        Frames {
            flux: Vec::new(),
            bass_flux: Vec::new(),
            rms: Vec::new(),
            centroid: Vec::new(),
            fine_chroma: Vec::new(),
            timbre: Vec::new(),
            image: Vec::new(),
            print: Vec::new(),
            print_start: 0,
            tuning: [0.0; 100],
        }
    }
}

pub struct Analyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    pending: Vec<f32>,
    input: Vec<f32>,
    spectrum: Vec<realfft::num_complex::Complex<f32>>,
    scratch: Vec<realfft::num_complex::Complex<f32>>,
    power: Vec<f32>,
    onset_bank: Vec<Vec<(usize, f32)>>,
    timbre_bank: Vec<Vec<(usize, f32)>>,
    image_bank: Vec<Vec<(usize, f32)>>,
    print_bank: Vec<Vec<(usize, f32)>>,
    last_print: Option<Vec<f32>>,
    last_onset: Option<Vec<f32>>,
    column: [f32; IMAGE_BANDS],
    column_frames: usize,
    frames: Frames,
}

fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10f32.powf(mel / 2595.0) - 1.0)
}

fn bin_hz(bin: usize) -> f32 {
    bin as f32 * RATE as f32 / FFT as f32
}

/// Triangular bands between `edges` (Hz), each a list of (bin, weight).
fn triangles(edges: &[f32]) -> Vec<Vec<(usize, f32)>> {
    let bins = FFT / 2 + 1;
    (0..edges.len() - 2)
        .map(|b| {
            let (lo, mid, hi) = (edges[b], edges[b + 1], edges[b + 2]);
            let mut weights: Vec<(usize, f32)> = (0..bins)
                .filter_map(|k| {
                    let f = bin_hz(k);
                    let w = if f > lo && f <= mid {
                        (f - lo) / (mid - lo)
                    } else if f > mid && f < hi {
                        (hi - f) / (hi - mid)
                    } else {
                        0.0
                    };
                    (w > 0.0).then_some((k, w))
                })
                .collect();
            // A band narrower than a bin still reads the bin at its centre.
            if weights.is_empty() {
                let k = ((mid / bin_hz(1)).round() as usize).min(bins - 1);
                weights.push((k, 1.0));
            }
            weights
        })
        .collect()
}

fn mel_edges(count: usize, low: f32, high: f32) -> Vec<f32> {
    let (a, b) = (hz_to_mel(low), hz_to_mel(high));
    (0..count + 2)
        .map(|i| mel_to_hz(a + (b - a) * i as f32 / (count + 1) as f32))
        .collect()
}

fn log_edges(count: usize, low: f32, high: f32) -> Vec<f32> {
    let ratio = (high / low).ln();
    (0..count + 2)
        .map(|i| low * (ratio * i as f32 / (count + 1) as f32).exp())
        .collect()
}

fn apply(bank: &[Vec<(usize, f32)>], power: &[f32]) -> Vec<f32> {
    bank.iter()
        .map(|band| band.iter().map(|(k, w)| power[*k] * w).sum())
        .collect()
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
        let window = (0..FFT)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FFT as f32).cos())
            .collect();
        let spectrum = fft.make_output_vec();
        let scratch = fft.make_scratch_vec();
        Analyzer {
            input: fft.make_input_vec(),
            fft,
            window,
            pending: Vec::with_capacity(FFT * 2),
            spectrum,
            scratch,
            power: vec![0.0; FFT / 2 + 1],
            onset_bank: triangles(&mel_edges(ONSET_BANDS, 30.0, 11_000.0)),
            timbre_bank: triangles(&mel_edges(TIMBRE_BANDS, 30.0, 8_000.0)),
            image_bank: triangles(&log_edges(IMAGE_BANDS, IMAGE_LOW, IMAGE_HIGH)),
            print_bank: triangles(&log_edges(PRINT_BANDS, 300.0, 2000.0)),
            last_print: None,
            last_onset: None,
            column: [0.0; IMAGE_BANDS],
            column_frames: 0,
            frames: Frames::default(),
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= FFT {
            self.frame();
            self.pending.drain(..HOP);
        }
    }

    /// The last partial frames, padded with silence, and everything found.
    pub fn finish(mut self) -> Frames {
        if !self.pending.is_empty() {
            let keep = self.pending.len();
            self.pending.resize(keep + FFT, 0.0);
            let mut done = 0;
            while done < keep {
                self.frame();
                self.pending.drain(..HOP);
                done += HOP;
            }
        }
        if self.column_frames > 0 {
            self.close_column();
        }
        self.frames
    }

    fn frame(&mut self) {
        let mut square = 0.0f32;
        for i in 0..FFT {
            let x = self.pending[i];
            square += x * x;
            self.input[i] = x * self.window[i];
        }
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .is_err()
        {
            return;
        }
        let mut weighted = 0.0f32;
        let mut total = 0.0f32;
        for (k, c) in self.spectrum.iter().enumerate() {
            let p = c.norm_sqr();
            self.power[k] = p;
            let m = p.sqrt();
            weighted += m * bin_hz(k);
            total += m;
        }
        self.frames.rms.push((square / FFT as f32).sqrt());
        self.frames
            .centroid
            .push(if total > 0.0 { weighted / total } else { 0.0 });
        self.onsets();
        self.timbre();
        self.chroma();
        self.image();
        self.print();
    }

    /// Bit m of a frame: whether the energy difference between bands m and m + 1 grew
    /// since the frame before.
    fn print(&mut self) {
        let frame = self.frames.rms.len() - 1;
        if self.last_print.is_none() && self.frames.rms[frame] < SILENCE {
            return;
        }
        if self.frames.print.len() >= PRINT_FRAMES {
            return;
        }
        let energies = apply(&self.print_bank, &self.power);
        if let Some(last) = &self.last_print {
            let mut word = 0u32;
            for m in 0..PRINT_BANDS - 1 {
                let now = energies[m] - energies[m + 1];
                let before = last[m] - last[m + 1];
                if now - before > 0.0 {
                    word |= 1 << m;
                }
            }
            self.frames.print.push(word);
        } else {
            self.frames.print_start = frame;
        }
        self.last_print = Some(energies);
    }

    fn onsets(&mut self) {
        let bands: Vec<f32> = apply(&self.onset_bank, &self.power)
            .into_iter()
            .map(|p| 10.0 * (p + 1e-10).log10())
            .collect();
        let (flux, bass) = match &self.last_onset {
            Some(last) => {
                let rise = |b: usize| (bands[b] - last[b]).max(0.0);
                let all = (0..bands.len()).map(rise).sum::<f32>() / bands.len() as f32;
                let low = (0..BASS_BANDS).map(rise).sum::<f32>() / BASS_BANDS as f32;
                (all, low)
            }
            None => (0.0, 0.0),
        };
        self.frames.flux.push(flux);
        self.frames.bass_flux.push(bass);
        self.last_onset = Some(bands);
    }

    fn timbre(&mut self) {
        let logs: Vec<f32> = apply(&self.timbre_bank, &self.power)
            .into_iter()
            .map(|p| (p + 1e-10).ln())
            .collect();
        let n = logs.len() as f32;
        let mut coefficients = [0.0f32; TIMBRE];
        for (c, out) in coefficients.iter_mut().enumerate() {
            *out = logs
                .iter()
                .enumerate()
                .map(|(b, v)| v * (std::f32::consts::PI * c as f32 * (b as f32 + 0.5) / n).cos())
                .sum();
        }
        self.frames.timbre.push(coefficients);
    }

    /// Spectral peaks between 110 Hz and 5 kHz, at their interpolated frequencies, into a
    /// chroma of 36 bins a third of a semitone wide, and their distance from equal
    /// temperament into the tuning histogram.
    fn chroma(&mut self) {
        let mags: Vec<f32> = self.power.iter().map(|p| p.sqrt()).collect();
        let lo = (CHROMA_LOW / bin_hz(1)).floor() as usize;
        let hi = ((CHROMA_HIGH / bin_hz(1)).ceil() as usize).min(mags.len() - 2);
        let loudest = mags[lo..=hi].iter().cloned().fold(0.0f32, f32::max);
        let mut fine = [0.0f32; FINE];
        if loudest <= 0.0 {
            self.frames.fine_chroma.push(fine);
            return;
        }
        let threshold = loudest * 1e-3;
        let mut peaks: Vec<(f32, f32)> = (lo.max(1)..=hi)
            .filter(|&k| mags[k] > threshold && mags[k] > mags[k - 1] && mags[k] >= mags[k + 1])
            .map(|k| {
                let (a, b, c) = (mags[k - 1].ln(), mags[k].ln(), mags[k + 1].ln());
                let denominator = a - 2.0 * b + c;
                let offset = if denominator.abs() > 1e-12 {
                    0.5 * (a - c) / denominator
                } else {
                    0.0
                };
                (bin_hz(1) * (k as f32 + offset), mags[k])
            })
            .collect();
        peaks.sort_by(|a, b| b.1.total_cmp(&a.1));
        peaks.truncate(PEAKS);
        for (hz, magnitude) in peaks {
            let pitch = 12.0 * (hz / 440.0).log2() + 69.0;
            let cents = 100.0 * (pitch - pitch.round());
            let slot = ((cents + 50.0).floor() as usize).min(99);
            self.frames.tuning[slot] += magnitude as f64;
            let bin = ((pitch * 3.0).round() as i64).rem_euclid(FINE as i64) as usize;
            fine[bin] += magnitude;
        }
        self.frames.fine_chroma.push(fine);
    }

    fn image(&mut self) {
        for (b, band) in self.image_bank.iter().enumerate() {
            self.column[b] += band.iter().map(|(k, w)| self.power[*k] * w).sum::<f32>();
        }
        self.column_frames += 1;
        let frames_per_column = FRAME_RATE / IMAGE_RATE;
        let expected = ((self.frames.image.len() + 1) as f64 * frames_per_column).round() as usize;
        if self.frames.rms.len() >= expected {
            self.close_column();
        }
    }

    fn close_column(&mut self) {
        let n = self.column_frames.max(1) as f32;
        let mut column = [0.0f32; IMAGE_BANDS];
        for b in 0..IMAGE_BANDS {
            column[b] = self.column[b] / n;
        }
        self.frames.image.push(column);
        self.column = [0.0; IMAGE_BANDS];
        self.column_frames = 0;
    }
}

/// The tuning, in cents from A = 440 Hz: the circular mean of the peaks' distances.
pub fn tuning(histogram: &[f64; 100]) -> Option<f32> {
    let (mut x, mut y, mut total) = (0.0f64, 0.0f64, 0.0f64);
    for (slot, weight) in histogram.iter().enumerate() {
        let angle = 2.0 * std::f64::consts::PI * (slot as f64 - 50.0 + 0.5) / 100.0;
        x += weight * angle.cos();
        y += weight * angle.sin();
        total += weight;
    }
    (total > 0.0).then(|| (100.0 * y.atan2(x) / (2.0 * std::f64::consts::PI)) as f32)
}

/// The 36-bin chroma folded to 12 pitch classes (C = 0), centred where the tuning puts
/// each semitone.
pub fn fold(fine: &[f32; FINE], tuning_cents: f32) -> [f32; 12] {
    let shift = (tuning_cents / (100.0 / 3.0)).round() as i64;
    let mut out = [0.0f32; 12];
    for (class, value) in out.iter_mut().enumerate() {
        // Pitch class 0 is C; the fine bins count from MIDI note 0, which is a C too.
        let centre = 3 * class as i64 + shift;
        *value = (-1..=1)
            .map(|d| fine[(centre + d).rem_euclid(FINE as i64) as usize])
            .sum();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, seconds: f32) -> Vec<f32> {
        let n = (RATE as f32 * seconds) as usize;
        (0..n)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin())
            .collect()
    }

    #[test]
    fn a_tone_lands_on_its_pitch_class_and_its_tuning() {
        // A4 at 440 Hz, and the same note 20 cents sharp.
        for (hz, cents) in [(440.0f32, 0.0f32), (440.0 * 2f32.powf(20.0 / 1200.0), 20.0)] {
            let mut analyzer = Analyzer::new();
            analyzer.push(&sine(hz, 2.0));
            let frames = analyzer.finish();
            let tuning = tuning(&frames.tuning).unwrap();
            assert!((tuning - cents).abs() < 4.0, "{hz}: {tuning}");
            let mut chroma = [0.0f32; 12];
            for fine in &frames.fine_chroma {
                for (c, v) in fold(fine, tuning).iter().enumerate() {
                    chroma[c] += v;
                }
            }
            let best = (0..12).max_by(|a, b| chroma[*a].total_cmp(&chroma[*b])).unwrap();
            assert_eq!(best, 9, "A is pitch class 9");
        }
    }

    #[test]
    fn frames_and_columns_keep_time() {
        let mut analyzer = Analyzer::new();
        analyzer.push(&sine(1000.0, 10.0));
        let frames = analyzer.finish();
        assert!(
            (frames.rms.len() as f64 - 10.0 * FRAME_RATE).abs() < 3.0,
            "{}",
            frames.rms.len()
        );
        assert!(
            (frames.image.len() as f64 - 40.0).abs() <= 1.0,
            "{}",
            frames.image.len()
        );
        let centroid = frames.centroid[100];
        assert!((centroid - 1000.0).abs() < 150.0, "{centroid}");
    }
}
