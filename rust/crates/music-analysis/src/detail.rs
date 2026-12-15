//! The spectrogram in detail, for the players' timelines: read from the file at its own
//! rate, 192 bands evenly spaced in pitch from 30 Hz to 16 kHz (or just under half a lower
//! rate), 24 columns a second, each level a byte over the 90 dB under the track's loudest.
//! The one pass keeps a coarse picture in the document; this is made when a player asks.
//!
//! Each band is read at the shortest of three windows (about 23 ms, 93 ms and 370 ms at
//! 44.1 kHz) whose bins are no wider than the band: the bass, a few hertz a band, from the
//! long one; the treble, where hits are brief, from the short one, averaged over several
//! frames across the column so nothing between two columns is missed. Power is per hertz
//! of each window, so the three meet without a step, and a band takes the spectrum's
//! straight-line interpolation between bins over its width, so a band narrower than a bin
//! still has its own level.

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
/// The short window, in seconds; the others are four and sixteen times as long.
const SHORT_SECONDS: f64 = 0.0232;
const FLOOR: f32 = 1e-20;

/// One window length and the bands it reads.
struct Resolution {
    size: usize,
    /// Frames averaged into a column, spread evenly across it.
    frames: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// One over the window's sum of squares: power per hertz, the same at every length.
    scale: f32,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    power: Vec<f32>,
    /// Each band read here, and its bins' weights.
    bands: Vec<(usize, Vec<(usize, f32)>)>,
}

impl Resolution {
    fn new(size: usize, column_hop: f64) -> Resolution {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        let window: Vec<f32> = (0..size)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
            .collect();
        let scale = 1.0 / window.iter().map(|w| w * w).sum::<f32>();
        Resolution {
            size,
            frames: ((column_hop / (size as f64 / 4.0)).round() as usize).max(1),
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            fft_scratch: fft.make_scratch_vec(),
            power: vec![0.0; size / 2 + 1],
            fft,
            window,
            scale,
            bands: Vec::new(),
        }
    }
}

pub struct Detail {
    rate: u32,
    columns_per_second: f64,
    high_hz: f32,
    resolutions: Vec<Resolution>,
    /// Half the longest window.
    half_longest: usize,
    /// Silence before the signal, so every frame of the first column starts inside it.
    padding: usize,
    /// The padded signal from index `dropped` on.
    held: Vec<f32>,
    dropped: usize,
    samples: usize,
    mono: Vec<f32>,
    decibels: Vec<f32>,
}

impl Detail {
    /// For a signal at `rate`, about `seconds` long when that is known.
    pub fn new(rate: u32, seconds: Option<f64>) -> Detail {
        let high_hz = HIGH_HZ.min(rate as f32 * 0.48);
        let columns_per_second = match seconds {
            // A little under the most, for a file that runs past the length it gives.
            Some(s) if s * COLUMNS_PER_SECOND > MOST_COLUMNS as f64 => MOST_COLUMNS as f64 * 0.95 / s,
            _ => COLUMNS_PER_SECOND,
        };
        let column_hop = rate as f64 / columns_per_second;
        let short = 1usize << (rate as f64 * SHORT_SECONDS).log2().round().max(6.0) as u32;
        let mut resolutions: Vec<Resolution> = [short, short * 4, short * 16]
            .into_iter()
            .map(|size| Resolution::new(size, column_hop))
            .collect();
        for (band, (low, high)) in band_edges(high_hz).into_iter().enumerate() {
            let chosen = resolutions
                .iter()
                .position(|r| rate as f32 / r.size as f32 <= high - low)
                .unwrap_or(resolutions.len() - 1);
            let r = &mut resolutions[chosen];
            r.bands
                .push((band, weights(low, high, rate as f32 / r.size as f32, r.size / 2)));
        }
        let half_longest = short * 8;
        let padding = half_longest + column_hop.ceil() as usize;
        Detail {
            rate,
            columns_per_second,
            high_hz,
            resolutions,
            half_longest,
            padding,
            held: vec![0.0; padding],
            dropped: 0,
            samples: 0,
            mono: Vec::new(),
            decibels: Vec::new(),
        }
    }

    fn column_hop(&self) -> f64 {
        self.rate as f64 / self.columns_per_second
    }

    fn columns(&self) -> usize {
        self.decibels.len() / BANDS
    }

    /// The padded index where frame `frame` of `frames` in column `column` starts, for a
    /// window of `size`: the frames are spread evenly over the column's span.
    fn frame_start(&self, column: usize, frame: usize, frames: usize, size: usize) -> usize {
        let hop = self.column_hop();
        let centre = (column as f64 + (frame as f64 + 0.5) / frames as f64 - 0.5) * hop;
        (self.padding as f64 + centre).round() as usize - size / 2
    }

    pub fn push_stereo(&mut self, left: &[f32], right: &[f32]) {
        let mut mono = std::mem::take(&mut self.mono);
        mono.clear();
        mono.extend(left.iter().zip(right).map(|(l, r)| (l + r) * 0.5));
        self.push(&mono);
        self.mono = mono;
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
        let hop = self.column_hop();
        loop {
            let column = self.columns();
            if column >= MOST_COLUMNS {
                return;
            }
            // The column's span ends here; its frames reach half the longest window past it.
            let end = self.padding as f64 + (column as f64 + 0.5) * hop;
            if end.ceil() as usize + self.half_longest > self.dropped + self.held.len() {
                return;
            }
            self.column(column);
            let next = (end.floor() as usize - self.half_longest).clamp(self.dropped, self.dropped + self.held.len());
            self.held.drain(..next - self.dropped);
            self.dropped = next;
        }
    }

    fn column(&mut self, column: usize) {
        let mut row = [FLOOR; BANDS];
        for r in 0..self.resolutions.len() {
            let (size, frames) = (self.resolutions[r].size, self.resolutions[r].frames);
            let starts: Vec<usize> = (0..frames)
                .map(|f| self.frame_start(column, f, frames, size) - self.dropped)
                .collect();
            let resolution = &mut self.resolutions[r];
            resolution.power.iter_mut().for_each(|p| *p = 0.0);
            let share = resolution.scale / frames as f32;
            for start in starts {
                for i in 0..size {
                    resolution.input[i] = self.held[start + i] * resolution.window[i];
                }
                if resolution
                    .fft
                    .process_with_scratch(
                        &mut resolution.input,
                        &mut resolution.spectrum,
                        &mut resolution.fft_scratch,
                    )
                    .is_err()
                {
                    continue;
                }
                for (p, c) in resolution.power.iter_mut().zip(&resolution.spectrum) {
                    *p += c.norm_sqr() * share;
                }
            }
            for (band, weights) in &resolution.bands {
                row[*band] += weights.iter().map(|(bin, w)| resolution.power[*bin] * w).sum::<f32>();
            }
        }
        self.decibels.extend(row.iter().map(|p| 10.0 * p.log10()));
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
        let silence = self.padding + self.half_longest;
        while self.columns() < due {
            self.held.extend(std::iter::repeat_n(0.0, silence));
            self.columns_ready();
        }
        self.decibels.truncate(due * BANDS);
        let ceiling = self.decibels.iter().copied().fold(f32::MIN, f32::max);
        if !ceiling.is_finite() || ceiling <= 10.0 * (FLOOR * 2.0).log10() {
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

/// Each band's edges, halfway in pitch to its neighbours' centres, which are evenly spaced
/// in pitch from `LOW_HZ` to `high_hz`.
fn band_edges(high_hz: f32) -> Vec<(f32, f32)> {
    let step = (high_hz / LOW_HZ).powf(1.0 / (BANDS - 1) as f32);
    (0..BANDS)
        .map(|b| {
            let centre = LOW_HZ * step.powi(b as i32);
            (centre / step.sqrt(), centre * step.sqrt())
        })
        .collect()
}

/// The bins' weights for the mean, from `low` to `high` Hz, of the straight lines between
/// the bins' powers (`bin_hz` apart, the last at `last`): a wide band's is close to its
/// bins' mean, a narrow one's the level between the two bins around it.
fn weights(low: f32, high: f32, bin_hz: f32, last: usize) -> Vec<(usize, f32)> {
    let (from, to) = ((low / bin_hz).min(last as f32), (high / bin_hz).min(last as f32));
    let mut weights: Vec<(usize, f32)> = Vec::new();
    let mut add = |bin: usize, weight: f32| match weights.iter_mut().find(|(b, _)| *b == bin) {
        Some((_, w)) => *w += weight,
        None => weights.push((bin, weight)),
    };
    let mut bin = from.floor() as usize;
    while (bin as f32) < to && bin < last {
        let (a, b) = ((from - bin as f32).max(0.0), (to - bin as f32).min(1.0));
        if b > a {
            let rising = (b * b - a * a) / 2.0;
            add(bin, b - a - rising);
            add(bin + 1, rising);
        }
        bin += 1;
    }
    let total: f32 = weights.iter().map(|(_, w)| w).sum();
    if total > 0.0 {
        weights.iter_mut().for_each(|(_, w)| *w /= total);
    }
    weights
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

    fn row(cells: &[u8], column: usize) -> &[u8] {
        &cells[column * BANDS..(column + 1) * BANDS]
    }

    fn loudest_band(cells: &[u8], column: usize) -> usize {
        let row = row(cells, column);
        (0..BANDS).max_by_key(|b| row[*b]).unwrap()
    }

    #[test]
    fn a_tone_lights_its_own_band_from_the_bass_to_the_treble() {
        let tones = [
            (41.2, 44_100),
            (98.0, 48_000),
            (440.0, 48_000),
            (6_000.0, 44_100),
            (14_000.0, 96_000),
        ];
        for (hertz, rate) in tones {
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
    fn two_bass_notes_a_tone_apart_stay_apart() {
        let rate = 44_100;
        let (low, high) = (tone(98.0, 2.0, rate), tone(110.0, 2.0, rate));
        let signal: Vec<f32> = low.iter().zip(&high).map(|(a, b)| a + b).collect();
        let picture = detail_samples(&signal, &signal, rate).unwrap();
        let cells = picture.cells();
        let row = row(&cells, cells.len() / BANDS / 2);
        let (a, b) = (band_of(98.0, picture.high_hz), band_of(110.0, picture.high_hz));
        let between = row[(a + 1)..b].iter().copied().min().unwrap();
        assert!(
            row[a] > between + 12 && row[b] > between + 12,
            "{:?}",
            &row[a - 2..=b + 2]
        );
    }

    #[test]
    fn noise_meets_itself_where_the_windows_change() {
        let rate = 44_100;
        let mut seed = 7u64;
        let noise: Vec<f32> = (0..rate as usize * 4)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
            })
            .collect();
        let picture = detail_samples(&noise, &noise, rate).unwrap();
        let cells = picture.cells();
        let columns = cells.len() / BANDS;
        let level = |bands: std::ops::Range<usize>| {
            let count = (bands.len() * (columns - 20)) as f32;
            bands
                .flat_map(|b| (10..columns - 10).map(move |c| c * BANDS + b))
                .map(|i| cells[i] as f32)
                .sum::<f32>()
                / count
        };
        let detail = Detail::new(rate, Some(4.0));
        for pair in detail.resolutions.windows(2) {
            let (below, above) = (pair[1].bands.last().unwrap().0, pair[0].bands.first().unwrap().0);
            assert_eq!(below + 1, above);
            let step = level(above..above + 4) - level(below - 3..below + 1);
            assert!(step.abs() < 4.0, "bands {below} to {above}: {step}");
        }
    }

    #[test]
    fn the_picture_has_24_columns_a_second_and_fewer_for_a_long_track() {
        let rate = 44_100;
        let signal = tone(220.0, 3.5, rate);
        let picture = detail_samples(&signal, &signal, rate).unwrap();
        assert_eq!(picture.rate, 24.0);
        assert_eq!(picture.cells().len(), 84 * BANDS);
        let long = Detail::new(rate, Some(3.0 * 3600.0));
        assert_eq!(long.columns_per_second, MOST_COLUMNS as f64 * 0.95 / (3.0 * 3600.0));
        let quiet = vec![0.0; 3 * rate as usize];
        let mut tone_at_last = tone(220.0, 1.0, rate);
        tone_at_last.splice(0..0, quiet);
        let mut long = Detail::new(rate, Some(3.0 * 3600.0));
        long.push(&tone_at_last);
        assert!(long.finish().is_ok());
    }

    #[test]
    fn a_change_shows_in_the_column_it_happens_in() {
        let rate = 44_100;
        let mut signal = tone(800.0, 1.0, rate);
        signal.extend(tone(3_000.0, 1.0, rate));
        let picture = detail_samples(&signal, &signal, rate).unwrap();
        let cells = picture.cells();
        assert_eq!(loudest_band(&cells, 21), band_of(800.0, picture.high_hz));
        assert_eq!(loudest_band(&cells, 26), band_of(3_000.0, picture.high_hz));
    }

    #[test]
    fn a_short_hit_between_two_columns_is_not_missed() {
        let rate = 44_100;
        let mut signal = vec![0.0f32; rate as usize];
        let at = (11.5 * rate as f64 / 24.0) as usize;
        for (i, s) in signal[at..at + 220].iter_mut().enumerate() {
            *s = 0.5 * (2.0 * std::f32::consts::PI * 8_000.0 * i as f32 / rate as f32).sin();
        }
        signal[rate as usize / 10] = 1e-3;
        let picture = detail_samples(&signal, &signal, rate).unwrap();
        let cells = picture.cells();
        let band = band_of(8_000.0, picture.high_hz);
        assert!(cells[11 * BANDS + band].max(cells[12 * BANDS + band]) > 200);
    }

    #[test]
    fn silence_has_no_picture() {
        let quiet = vec![0.0; 44_100];
        assert_eq!(detail_samples(&quiet, &quiet, 44_100).unwrap_err(), Failure::Empty);
    }
}
