//! The spectrogram in detail, for the players' timelines: read from the file at its own
//! rate, 192 bands evenly spaced in pitch from 30 Hz to 16 kHz (or just under half a lower
//! rate), 24 columns a second, each level a byte over the 90 dB under the track's loudest.
//! The one pass keeps a coarse picture in the document; this is made when a player asks.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use music_player::decode::Decoder;
use music_player::track::MediaLocation;
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::document::{self, Spectrogram};
use crate::pass::Failure;

pub const BANDS: usize = 192;
pub const LOW_HZ: f32 = 30.0;
pub const HIGH_HZ: f32 = 16_000.0;
pub const COLUMNS_PER_SECOND: f64 = 24.0;
/// A longer track gets fewer columns a second, so no picture holds more than these.
pub const MOST_COLUMNS: usize = 24 * 60 * 30;
const RANGE_DB: f32 = 90.0;
/// About 90 ms of signal a column: the bass's bands are a few hertz apart.
const WINDOW_SECONDS: f64 = 0.09;

/// Where a band reads the spectrum: the mean of the bins inside it, or, for a band
/// narrower than one bin, the level between the two bins around its centre.
enum Reading {
    Bins(usize, usize),
    Between(usize, f32),
}

pub struct Detail {
    rate: u32,
    columns_per_second: f64,
    high_hz: f32,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<f32>,
    fft_scratch: Vec<Complex<f32>>,
    power: Vec<f32>,
    readings: Vec<Reading>,
    /// The signal with half a window of silence before it, from sample `dropped` on.
    held: Vec<f32>,
    dropped: usize,
    samples: usize,
    decibels: Vec<f32>,
}

impl Detail {
    /// For a signal at `rate`, about `seconds` long when that is known.
    pub fn new(rate: u32, seconds: Option<f64>) -> Detail {
        let size = ((rate as f64 * WINDOW_SECONDS) as usize).next_power_of_two();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        let window = (0..size)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
            .collect();
        let high_hz = HIGH_HZ.min(rate as f32 * 0.48);
        let columns_per_second = match seconds {
            // A little under the most, for a file that runs past the length it gives.
            Some(s) if s * COLUMNS_PER_SECOND > MOST_COLUMNS as f64 => MOST_COLUMNS as f64 * 0.95 / s,
            _ => COLUMNS_PER_SECOND,
        };
        Detail {
            rate,
            columns_per_second,
            high_hz,
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            fft_scratch: fft.make_scratch_vec(),
            scratch: Vec::new(),
            power: vec![0.0; size / 2 + 1],
            readings: readings(size, rate, high_hz),
            fft,
            window,
            held: vec![0.0; size / 2],
            dropped: 0,
            samples: 0,
            decibels: Vec::new(),
        }
    }

    fn size(&self) -> usize {
        self.window.len()
    }

    /// The first sample of column `n`'s window, counted in `held`'s padded signal.
    fn column_start(&self, n: usize) -> usize {
        (n as f64 * self.rate as f64 / self.columns_per_second).round() as usize
    }

    fn columns(&self) -> usize {
        self.decibels.len() / BANDS
    }

    pub fn push_stereo(&mut self, left: &[f32], right: &[f32]) {
        let mut mono = std::mem::take(&mut self.scratch);
        mono.clear();
        mono.extend(left.iter().zip(right).map(|(l, r)| (l + r) * 0.5));
        self.push(&mono);
        self.scratch = mono;
    }

    pub fn push(&mut self, mono: &[f32]) {
        self.samples += mono.len();
        if self.columns() >= MOST_COLUMNS {
            return;
        }
        self.held.extend_from_slice(mono);
        self.columns_ready();
    }

    fn columns_ready(&mut self) {
        loop {
            let column = self.columns();
            if column >= MOST_COLUMNS {
                return;
            }
            let start = self.column_start(column);
            if start + self.size() > self.dropped + self.held.len() {
                return;
            }
            self.column(start - self.dropped);
            let next = self.column_start(column + 1).min(self.dropped + self.held.len());
            self.held.drain(..next - self.dropped);
            self.dropped = next;
        }
    }

    fn column(&mut self, at: usize) {
        let size = self.size();
        for i in 0..size {
            self.input[i] = self.held[at + i] * self.window[i];
        }
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.fft_scratch)
            .is_err()
        {
            self.decibels.extend(std::iter::repeat_n(f32::NEG_INFINITY, BANDS));
            return;
        }
        for (p, c) in self.power.iter_mut().zip(&self.spectrum) {
            *p = c.norm_sqr();
        }
        for reading in &self.readings {
            let power = match *reading {
                Reading::Bins(from, to) => self.power[from..to].iter().sum::<f32>() / (to - from) as f32,
                Reading::Between(bin, fraction) => self.power[bin] * (1.0 - fraction) + self.power[bin + 1] * fraction,
            };
            self.decibels.push(10.0 * (power + 1e-12).log10());
        }
    }

    /// The columns still due, over silence after the end, and the picture.
    pub fn finish(mut self) -> Result<Spectrogram, Failure> {
        if self.samples == 0 {
            return Err(Failure::Empty);
        }
        let due = ((self.samples as f64 * self.columns_per_second / self.rate as f64).ceil() as usize).max(1);
        if due > MOST_COLUMNS {
            return Err(Failure::TooLong);
        }
        let silence = self.size();
        while self.columns() < due {
            self.held.extend(std::iter::repeat_n(0.0, silence));
            self.columns_ready();
        }
        self.decibels.truncate(due * BANDS);
        let ceiling = self.decibels.iter().copied().fold(f32::MIN, f32::max);
        if !ceiling.is_finite() || ceiling <= 10.0 * 1e-12f32.log10() {
            return Err(Failure::Empty);
        }
        let floor = ceiling - RANGE_DB;
        let cells: Vec<u8> = self
            .decibels
            .iter()
            .map(|d| (((d - floor) / RANGE_DB).clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        Ok(Spectrogram {
            bands: BANDS as u16,
            rate: self.columns_per_second as f32,
            low_hz: LOW_HZ,
            high_hz: self.high_hz,
            floor_db: floor,
            ceiling_db: ceiling,
            data: document::encode(&cells),
        })
    }
}

/// Each band's centre, evenly spaced in pitch, and where it reads an FFT of `size` points.
fn readings(size: usize, rate: u32, high_hz: f32) -> Vec<Reading> {
    let bin_hz = rate as f32 / size as f32;
    let step = (high_hz / LOW_HZ).powf(1.0 / (BANDS - 1) as f32);
    let last_bin = size / 2;
    (0..BANDS)
        .map(|b| {
            let centre = LOW_HZ * step.powi(b as i32);
            let (low, high) = (centre / step.sqrt(), centre * step.sqrt());
            let from = (low / bin_hz).ceil() as usize;
            let to = ((high / bin_hz).ceil() as usize).min(last_bin + 1);
            if to > from {
                Reading::Bins(from, to)
            } else {
                let at = (centre / bin_hz).min(last_bin as f32 - 1.0);
                Reading::Between(at.floor() as usize, at.fract())
            }
        })
        .collect()
}

/// A file's detailed spectrogram, decoded at its own rate.
pub fn detail_file(path: &Path) -> Result<Spectrogram, Failure> {
    let location = MediaLocation {
        url: path.to_string_lossy().into_owned(),
        mime_type: None,
        is_local: true,
        fallback: None,
    };
    let cancelled = Arc::new(AtomicBool::new(false));
    let probe = Decoder::open(&location, 44_100, cancelled.clone()).map_err(|e| Failure::Unreadable(e.to_string()))?;
    let (rate, seconds) = (probe.source_rate(), probe.duration());
    drop(probe);
    if seconds.is_some_and(|s| s > crate::MAX_SECONDS) {
        return Err(Failure::TooLong);
    }
    let mut decoder = Decoder::open(&location, rate, cancelled).map_err(|e| Failure::Unreadable(e.to_string()))?;
    let mut detail = Detail::new(rate, seconds);
    while let Some(chunk) = decoder.next_chunk().map_err(|e| Failure::Unreadable(e.to_string()))? {
        detail.push_stereo(chunk.left, chunk.right);
    }
    detail.finish()
}

/// Samples already in hand: the tests, and a file read through `ffmpeg`.
pub fn detail_samples(left: &[f32], right: &[f32], rate: u32) -> Result<Spectrogram, Failure> {
    let mut detail = Detail::new(rate, Some(left.len() as f64 / rate as f64));
    for (l, r) in left.chunks(4096).zip(right.chunks(4096)) {
        detail.push_stereo(l, r);
    }
    detail.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f32, seconds: f32, rate: u32) -> Vec<f32> {
        (0..(seconds * rate as f32) as usize)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * hertz * i as f32 / rate as f32).sin())
            .collect()
    }

    fn band_of(hertz: f32, high_hz: f32) -> usize {
        let step = (high_hz / LOW_HZ).ln() / (BANDS - 1) as f32;
        ((hertz / LOW_HZ).ln() / step).round() as usize
    }

    fn loudest_band(cells: &[u8], column: usize) -> usize {
        let row = &cells[column * BANDS..(column + 1) * BANDS];
        (0..BANDS).max_by_key(|b| row[*b]).unwrap()
    }

    #[test]
    fn a_tone_lights_its_own_band_from_the_bass_to_the_treble() {
        for (hertz, rate) in [(41.2, 44_100), (440.0, 48_000), (6_000.0, 44_100), (14_000.0, 96_000)] {
            let signal = tone(hertz, 2.0, rate);
            let picture = detail_samples(&signal, &signal, rate).unwrap();
            let cells = picture.cells();
            let middle = cells.len() / BANDS / 2;
            let found = loudest_band(&cells, middle) as i32;
            let expected = band_of(hertz, picture.high_hz) as i32;
            assert!(
                (found - expected).abs() <= 1,
                "{hertz} Hz at {rate}: band {found}, not {expected}"
            );
        }
    }

    #[test]
    fn the_picture_has_24_columns_a_second_and_fewer_for_a_long_track() {
        let rate = 44_100;
        let signal = tone(220.0, 3.5, rate);
        let picture = detail_samples(&signal, &signal, rate).unwrap();
        assert_eq!(picture.rate, 24.0);
        assert_eq!(picture.cells().len(), 84 * BANDS);
        let long = Detail::new(rate, Some(3600.0));
        assert_eq!(long.columns_per_second, MOST_COLUMNS as f64 * 0.95 / 3600.0);
    }

    #[test]
    fn a_change_shows_in_the_column_it_happens_in() {
        let rate = 44_100;
        let mut signal = tone(200.0, 1.0, rate);
        signal.extend(tone(3_000.0, 1.0, rate));
        let picture = detail_samples(&signal, &signal, rate).unwrap();
        let cells = picture.cells();
        assert_eq!(loudest_band(&cells, 21), band_of(200.0, picture.high_hz));
        assert_eq!(loudest_band(&cells, 27), band_of(3_000.0, picture.high_hz));
    }

    #[test]
    fn silence_has_no_picture() {
        let quiet = vec![0.0; 44_100];
        assert_eq!(detail_samples(&quiet, &quiet, 44_100).unwrap_err(), Failure::Empty);
    }
}
