//! BS.1770 loudness of the stereo signal at its own rate: the seek bar's levels (momentary
//! loudness every 100 ms), the integrated loudness and range, and the peaks.
//!
//! The levels keep the form the store has always had: floored at -40, one reading for the
//! silence before the music, then reading `i` the 400 ms ending at (i + 1) tenths of a
//! second, as many as the track has whole tenths of a second. (Matched against the stored
//! levels of real tracks: this alignment, and no other, agrees with them.)

use ebur128::{EbuR128, Mode};

use crate::document::Loudness;

pub const LEVEL_FLOOR: f32 = -40.0;
const WINDOW_BLOCKS: usize = 4;

pub struct Meter {
    meter: Option<EbuR128>,
    rate: u32,
    fed: u64,
    /// Momentary loudness after each 100 ms, the window ending there.
    readings: Vec<f32>,
    square_sum: f64,
    samples: u64,
}

impl Meter {
    pub fn new(rate: u32) -> Self {
        let mode = Mode::M | Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::SAMPLE_PEAK;
        Meter {
            meter: EbuR128::new(2, rate, mode).ok(),
            rate,
            fed: 0,
            readings: Vec::new(),
            square_sum: 0.0,
            samples: 0,
        }
    }

    fn boundary(&self, block: u64) -> u64 {
        (block * self.rate as u64).div_ceil(10)
    }

    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        for (l, r) in left.iter().zip(right) {
            self.square_sum += (*l as f64) * (*l as f64) + (*r as f64) * (*r as f64);
        }
        self.samples += 2 * left.len() as u64;
        self.feed(left, right);
    }

    fn feed(&mut self, left: &[f32], right: &[f32]) {
        let mut start = 0;
        while start < left.len() {
            let next = self.boundary(self.readings.len() as u64 + 1);
            let take = ((next - self.fed) as usize).min(left.len() - start);
            if let Some(meter) = self.meter.as_mut() {
                let _ = meter.add_frames_planar_f32(&[&left[start..start + take], &right[start..start + take]]);
            }
            self.fed += take as u64;
            start += take;
            if self.fed == next {
                let reading = self
                    .meter
                    .as_ref()
                    .and_then(|m| m.loudness_momentary().ok())
                    .filter(|v| v.is_finite())
                    .map(|v| (v as f32).max(LEVEL_FLOOR))
                    .unwrap_or(LEVEL_FLOOR);
                self.readings.push(reading);
            }
        }
    }

    /// The levels and the whole track's loudness. The meter is run on past the end over
    /// silence, as the last windows reach beyond it.
    pub fn finish(mut self, duration: f64) -> (Vec<f32>, Loudness) {
        let tail = vec![0.0f32; self.rate as usize * WINDOW_BLOCKS / 10 + 1];
        self.feed(&tail, &tail);
        let count = ((duration / 0.1) + 1e-6).floor().max(1.0) as usize;
        let mut levels = Vec::with_capacity(count);
        levels.push(LEVEL_FLOOR);
        levels.extend(self.readings.iter().skip(1).copied());
        levels.resize(count, LEVEL_FLOOR);
        let meter = self.meter.as_ref();
        let finite = |v: Option<f64>| v.filter(|v| v.is_finite());
        let decibels = |v: f64| if v > 0.0 { Some(20.0 * v.log10()) } else { None };
        let true_peak = meter.and_then(|m| {
            let peak = (0..2).filter_map(|c| m.true_peak(c).ok()).fold(0.0f64, f64::max);
            decibels(peak)
        });
        let sample_peak = meter.and_then(|m| {
            let peak = (0..2).filter_map(|c| m.sample_peak(c).ok()).fold(0.0f64, f64::max);
            decibels(peak)
        });
        let rms = (self.samples > 0)
            .then(|| (self.square_sum / self.samples as f64).sqrt())
            .and_then(decibels);
        let loudness = Loudness {
            integrated: finite(meter.and_then(|m| m.loudness_global().ok())),
            range: finite(meter.and_then(|m| m.loudness_range().ok())),
            true_peak,
            sample_peak,
            rms,
        };
        (levels, loudness)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, seconds: f64, amplitude: f32) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        (0..n)
            .map(|i| amplitude * (2.0 * std::f32::consts::PI * 997.0 * i as f32 / rate as f32).sin())
            .collect()
    }

    #[test]
    fn a_full_scale_tone_reads_its_textbook_loudness_at_every_rate() {
        // A 997 Hz sine at -20 dBFS on both channels reads about -20 LUFS... plus the
        // stereo sum: two channels each at -23.01 LUFS read -20 LUFS together.
        for rate in [44_100, 48_000, 96_000] {
            let signal = tone(rate, 6.0, 0.1);
            let mut meter = Meter::new(rate);
            meter.push(&signal, &signal);
            let (levels, loudness) = meter.finish(6.0);
            let integrated = loudness.integrated.unwrap();
            assert!((integrated - -20.0).abs() < 0.3, "{rate}: {integrated}");
            assert_eq!(levels.len(), 60);
            assert_eq!(levels[0], LEVEL_FLOOR);
            assert!((levels[30] - integrated as f32).abs() < 0.5, "{rate}: {}", levels[30]);
            let peak = loudness.true_peak.unwrap();
            assert!((peak - -20.0).abs() < 0.5, "{rate}: {peak}");
        }
    }

    #[test]
    fn silence_reads_the_floor_and_no_loudness() {
        let quiet = vec![0.0f32; 48_000 * 2];
        let mut meter = Meter::new(48_000);
        meter.push(&quiet, &quiet);
        let (levels, loudness) = meter.finish(2.0);
        assert!(levels.iter().all(|l| *l == LEVEL_FLOOR));
        assert_eq!(loudness.integrated, None);
    }
}
