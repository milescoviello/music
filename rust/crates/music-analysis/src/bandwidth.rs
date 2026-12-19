//! How far up a recording's spectrum reaches, and whether it stops at the kind of shelf a
//! lossy encoder leaves: for the signal path, on a lossless file that was lossy before, or a
//! high-resolution one made from a CD-rate master.
//!
//! The mono mix is read in windows of `SIZE` samples (Hann), at most `WINDOWS` of them
//! spread over the track, quiet ones skipped, and their powers averaged per bin, then per
//! `BAND_HZ` band. From the top down, the first band that drops `SHELF_DB` or more within
//! two bands, while still within `CONTENT_DB` of the track's midrange, and with nothing
//! above the drop coming back, is where the content stops. An encoder's low-pass makes such
//! a shelf; a recording's own treble falls away gradually, and a converter's anti-alias
//! filter makes one only just under half the rate.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use music_player::decode::Decoder;
use music_player::track::MediaLocation;
use realfft::RealFftPlanner;
use serde::{Deserialize, Serialize};

use crate::pass::Failure;

const SIZE: usize = 8192;
const WINDOWS: usize = 400;
const BAND_HZ: f32 = 250.0;
const SHELF_DB: f32 = 25.0;
const CONTENT_DB: f32 = 70.0;
/// A window this quiet (RMS) says nothing about the spectrum.
const QUIET: f32 = 1e-4;
/// A shelf this high or lower, and `CONVERTER_HZ` or more under half the rate, is a lossy
/// encoder's (MP3 at 320 kbit/s cuts at 20 to 20.5 kHz); a converter's anti-alias filter
/// cuts closer to half the rate.
const LOSSY_UP_TO_HZ: f32 = 21_000.0;
const CONVERTER_HZ: f32 = 1_500.0;
/// A high-resolution file whose content stops by here was made at 44.1 or 48 kHz.
const CD_RATE_BY_HZ: f32 = 24_500.0;

/// Where a recording's spectrum stops.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Reach {
    /// Up to half the sample rate, or falling away there as a recording does.
    Full,
    /// Cut at a shelf at 21 kHz or below, well under half the rate: probably from a lossy
    /// file.
    LossySource { cutoff_hz: f32 },
    /// A high-resolution file with nothing above a CD rate's half: probably made from one.
    Upsampled { cutoff_hz: f32 },
}

/// A file's reach, decoded at its own rate. `None` when it is too quiet throughout to say.
pub fn reach_of(location: &MediaLocation) -> Result<Option<Reach>, Failure> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let probe = Decoder::open(location, 44_100, cancelled.clone()).map_err(|e| Failure::Unreadable(e.to_string()))?;
    let (rate, seconds) = (probe.source_rate(), probe.duration());
    drop(probe);
    let mut decoder = Decoder::open(location, rate, cancelled).map_err(|e| Failure::Unreadable(e.to_string()))?;
    let total = seconds.map(|s| (s * rate as f64) as usize);
    let mut spectrum = Spectrum::new(rate, total);
    while let Some(chunk) = decoder.next_chunk().map_err(|e| Failure::Unreadable(e.to_string()))? {
        spectrum.push(chunk.left, chunk.right);
    }
    Ok(spectrum.reach())
}

/// Samples in hand, as for the tests.
pub fn reach_of_samples(left: &[f32], right: &[f32], rate: u32) -> Option<Reach> {
    let mut spectrum = Spectrum::new(rate, Some(left.len()));
    for (l, r) in left.chunks(4096).zip(right.chunks(4096)) {
        spectrum.push(l, r);
    }
    spectrum.reach()
}

struct Spectrum {
    rate: u32,
    /// Samples between the starts of two windows read.
    hop: usize,
    window: Vec<f32>,
    /// The mono mix since the last window read.
    pending: Vec<f32>,
    /// Samples to pass over before the next window starts.
    skip: usize,
    powers: Vec<f64>,
    read: usize,
    fft: Arc<dyn realfft::RealToComplex<f32>>,
}

impl Spectrum {
    fn new(rate: u32, total: Option<usize>) -> Self {
        let hop = total.map_or(SIZE, |t| (t / WINDOWS).max(SIZE / 2));
        let window = (0..SIZE)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / SIZE as f32).cos())
            .collect();
        Self {
            rate,
            hop,
            window,
            pending: Vec::with_capacity(SIZE),
            skip: 0,
            powers: vec![0.0; SIZE / 2 + 1],
            read: 0,
            fft: RealFftPlanner::<f32>::new().plan_fft_forward(SIZE),
        }
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        for (l, r) in left.iter().zip(right) {
            if self.skip > 0 {
                self.skip -= 1;
                continue;
            }
            self.pending.push((l + r) * 0.5);
            if self.pending.len() == SIZE {
                self.read_window();
                self.pending.clear();
                self.skip = self.hop.saturating_sub(SIZE);
            }
        }
    }

    fn read_window(&mut self) {
        let rms = (self.pending.iter().map(|s| s * s).sum::<f32>() / SIZE as f32).sqrt();
        if rms < QUIET {
            return;
        }
        let mut input: Vec<f32> = self.pending.iter().zip(&self.window).map(|(s, w)| s * w).collect();
        let mut output = self.fft.make_output_vec();
        if self.fft.process(&mut input, &mut output).is_err() {
            return;
        }
        for (power, bin) in self.powers.iter_mut().zip(&output) {
            *power += bin.norm_sqr() as f64;
        }
        self.read += 1;
    }

    fn reach(&self) -> Option<Reach> {
        if self.read == 0 {
            return None;
        }
        let nyquist = self.rate as f32 / 2.0;
        let bin_hz = self.rate as f32 / SIZE as f32;
        let bands = (nyquist / BAND_HZ) as usize;
        let level: Vec<f32> = (0..bands)
            .map(|band| {
                let (from, to) = (
                    (band as f32 * BAND_HZ / bin_hz) as usize,
                    (((band + 1) as f32 * BAND_HZ / bin_hz) as usize).min(self.powers.len()),
                );
                let mean = self.powers[from..to.max(from + 1)].iter().sum::<f64>() / (to.max(from + 1) - from) as f64;
                (10.0 * (mean / self.read as f64 + 1e-30).log10()) as f32
            })
            .collect();
        let midrange = |hz: f32| (hz / BAND_HZ) as usize;
        let reference = level[midrange(1_000.0)..midrange(8_000.0).min(bands)]
            .iter()
            .copied()
            .fold(f32::MIN, f32::max);
        let cutoff = (0..bands.saturating_sub(2)).rev().find(|&band| {
            let edge = level[band];
            edge >= reference - CONTENT_DB
                && edge - level[band + 2] >= SHELF_DB
                && level[band + 2..].iter().all(|&above| above <= edge - SHELF_DB)
        });
        let Some(band) = cutoff else {
            return Some(Reach::Full);
        };
        // Within the edge band and the next, the last bin still near the edge band's level.
        let near = level[band] - SHELF_DB / 2.0;
        let (from, to) = (
            (band as f32 * BAND_HZ / bin_hz) as usize,
            (((band + 2) as f32 * BAND_HZ / bin_hz) as usize).min(self.powers.len()),
        );
        let last = (from..to)
            .rev()
            .find(|&bin| 10.0 * (self.powers[bin] / self.read as f64 + 1e-30).log10() >= near as f64)
            .unwrap_or(from);
        let cutoff_hz = (last as f32 * bin_hz).round();
        Some(if cutoff_hz <= LOSSY_UP_TO_HZ && cutoff_hz <= nyquist - CONVERTER_HZ {
            Reach::LossySource { cutoff_hz }
        } else if nyquist > CD_RATE_BY_HZ && cutoff_hz <= CD_RATE_BY_HZ {
            Reach::Upsampled { cutoff_hz }
        } else {
            Reach::Full
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use realfft::num_complex::Complex;

    /// `seconds` of noise at `rate`, its power falling 3 dB an octave (as music's does on
    /// average), with nothing above `cutoff` Hz.
    fn noise(rate: u32, seconds: usize, cutoff: f32) -> Vec<f32> {
        let length = rate as usize * seconds;
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f32 / (1u64 << 53) as f32
        };
        let fft = RealFftPlanner::<f32>::new().plan_fft_inverse(length);
        let mut spectrum = fft.make_input_vec();
        let bin_hz = rate as f32 / length as f32;
        for (bin, value) in spectrum.iter_mut().enumerate().skip(1) {
            let hz = bin as f32 * bin_hz;
            if hz > cutoff || bin == length / 2 {
                continue;
            }
            let phase = random() * 2.0 * std::f32::consts::PI;
            *value = Complex::from_polar(1.0 / hz.max(20.0).sqrt(), phase);
        }
        let mut samples = fft.make_output_vec();
        fft.process(&mut spectrum, &mut samples).unwrap();
        let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        samples.iter().map(|s| s / peak * 0.5).collect()
    }

    fn reach(rate: u32, cutoff: f32) -> Option<Reach> {
        let samples = noise(rate, 8, cutoff);
        reach_of_samples(&samples, &samples, rate)
    }

    #[test]
    fn a_full_band_recording_reaches_the_top() {
        assert_eq!(reach(44_100, f32::MAX), Some(Reach::Full));
    }

    #[test]
    fn a_cut_at_sixteen_kilohertz_is_a_lossy_source() {
        let Some(Reach::LossySource { cutoff_hz }) = reach(44_100, 16_000.0) else {
            panic!("not found as lossy: {:?}", reach(44_100, 16_000.0));
        };
        assert!((15_750.0..=16_250.0).contains(&cutoff_hz), "{cutoff_hz}");
    }

    #[test]
    fn a_cut_at_nineteen_and_a_half_is_a_lossy_source_too() {
        assert!(matches!(
            reach(44_100, 19_500.0),
            Some(Reach::LossySource { cutoff_hz }) if (19_250.0..=19_750.0).contains(&cutoff_hz)
        ));
    }

    #[test]
    fn a_cut_at_twenty_and_a_half_at_48_kilohertz_is_a_lossy_source() {
        let found = reach(48_000, 20_500.0);
        assert!(matches!(found, Some(Reach::LossySource { .. })), "{found:?}");
    }

    #[test]
    fn a_converters_cut_just_under_half_the_rate_is_not() {
        assert_eq!(reach(44_100, 21_000.0), Some(Reach::Full));
    }

    #[test]
    fn high_resolution_with_nothing_above_cd_rate_was_upsampled() {
        assert!(matches!(reach(96_000, 22_000.0), Some(Reach::Upsampled { .. })));
        assert_eq!(reach(96_000, f32::MAX), Some(Reach::Full));
    }

    #[test]
    fn silence_says_nothing() {
        let silence = vec![0.0f32; 44_100 * 4];
        assert_eq!(reach_of_samples(&silence, &silence, 44_100), None);
    }
}
