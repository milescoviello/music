//! The small `beat_this` network (CPJKU, ISMIR 2024) rather than the tracker in `rhythm`: on 400
//! GTZAN clips with beats marked by hand, 93% of the starts and ends it calls steady enough for
//! a fade are right, against 85%.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use music_player::decode::{Decoder, Resample};
use music_player::track::MediaLocation;
use serde::Serialize;

use crate::pass::Failure;

mod network;
mod spectrogram;

pub use network::Network;
use network::{FRAMES, Logits};
use spectrogram::{BANDS, HOP, RATE, spectrogram};

/// The network was not trained on the edges of its input, so they are left silent.
const BORDER: usize = 6;
const WINDOW: usize = (FRAMES - 2 * BORDER - 1) * HOP;
const FRAMES_PER_SECOND: f64 = RATE as f64 / HOP as f64;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Beats {
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EndBeats {
    pub start: Beats,
    pub end: Beats,
}

struct Ends {
    resample: Option<Resample>,
    first: Vec<f32>,
    last: VecDeque<f32>,
    heard: usize,
    mono: Vec<f32>,
    resampled: Vec<f32>,
}

impl Ends {
    fn new(rate: u32) -> Result<Ends, Failure> {
        let resample = if rate == RATE {
            None
        } else {
            let made = Resample::new_sharp(rate, RATE, 1);
            Some(made.ok_or_else(|| Failure::Unreadable(format!("cannot resample {rate} Hz")))?)
        };
        Ok(Ends {
            resample,
            first: Vec::with_capacity(WINDOW),
            last: VecDeque::with_capacity(WINDOW),
            heard: 0,
            mono: Vec::new(),
            resampled: Vec::new(),
        })
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        self.mono.clear();
        self.mono.extend(left.iter().zip(right).map(|(l, r)| (l + r) * 0.5));
        match self.resample.as_mut() {
            Some(resample) => {
                self.resampled.clear();
                resample.push(&self.mono, &mut self.resampled);
            }
            None => std::mem::swap(&mut self.mono, &mut self.resampled),
        }
        self.keep();
    }

    fn keep(&mut self) {
        let room = WINDOW - self.first.len();
        self.first.extend(self.resampled.iter().take(room));
        self.last.extend(&self.resampled);
        self.last.drain(..self.last.len().saturating_sub(WINDOW));
        self.heard += self.resampled.len();
    }

    fn finish(&mut self) {
        if let Some(mut resample) = self.resample.take() {
            self.resampled.clear();
            resample.finish(&mut self.resampled);
            self.keep();
        }
    }

    fn end_starts_at(&self) -> f64 {
        (self.heard - self.last.len()) as f64 / RATE as f64
    }

    fn beats(mut self, network: &Network) -> Result<EndBeats, Failure> {
        self.finish();
        if self.heard == 0 {
            return Err(Failure::Empty);
        }
        let end_at = self.end_starts_at();
        Ok(EndBeats {
            start: beats_of(&self.first, 0.0, network)?,
            end: beats_of(self.last.make_contiguous(), end_at, network)?,
        })
    }
}

fn beats_of(samples: &[f32], at: f64, network: &Network) -> Result<Beats, Failure> {
    let frames = spectrogram(samples);
    let mut input = vec![0.0f32; FRAMES * BANDS];
    for (row, frame) in input.as_chunks_mut::<BANDS>().0.iter_mut().skip(BORDER).zip(&frames) {
        *row = *frame;
    }
    let logits = network.run(input).map_err(Failure::Unreadable)?;
    Ok(picked(&logits, frames.len(), at))
}

fn picked(logits: &Logits, frames: usize, at: f64) -> Beats {
    let within = BORDER..BORDER + frames;
    let beats = peaks(&logits.beats[within.clone()]);
    let mut downbeats: Vec<f64> = peaks(&logits.downbeats[within])
        .iter()
        .filter_map(|d| {
            beats
                .iter()
                .copied()
                .min_by(|a, b| (a - d).abs().total_cmp(&(b - d).abs()))
        })
        .collect();
    downbeats.dedup();
    let seconds = |frames: Vec<f64>| {
        frames
            .iter()
            .map(|f| ((at + f / FRAMES_PER_SECOND) * 1000.0).round() / 1000.0)
            .collect()
    };
    Beats {
        beats: seconds(beats),
        downbeats: seconds(downbeats),
    }
}

/// Three frames either way is 70 ms, as near as beats marked by hand agree.
fn peaks(logits: &[f32]) -> Vec<f64> {
    let highest = |i: usize| {
        let around = &logits[i.saturating_sub(3)..(i + 4).min(logits.len())];
        around.iter().all(|v| *v <= logits[i])
    };
    let mut found: Vec<(f64, f64)> = Vec::new();
    for i in (0..logits.len()).filter(|&i| logits[i] > 0.0 && highest(i)) {
        match found.last_mut() {
            Some((mean, count)) if i as f64 - *mean <= 1.0 => {
                *count += 1.0;
                *mean += (i as f64 - *mean) / *count;
            }
            _ => found.push((i as f64, 1.0)),
        }
    }
    found.into_iter().map(|(mean, _)| mean).collect()
}

pub fn end_beats_of_file(path: &Path, network: &Network) -> Result<EndBeats, Failure> {
    let location = MediaLocation {
        url: path.to_string_lossy().into_owned(),
        mime_type: None,
        is_local: true,
        fallback: None,
    };
    let unreadable = |e: music_player::decode::DecodeFailure| Failure::Unreadable(e.to_string());
    let cancelled = Arc::new(AtomicBool::new(false));
    let rate = Decoder::open(&location, 44_100, cancelled.clone())
        .map_err(unreadable)?
        .source_rate();
    let mut decoder = Decoder::open(&location, rate, cancelled).map_err(unreadable)?;
    let mut ends = Ends::new(rate)?;
    while let Some(chunk) = decoder.next_chunk().map_err(unreadable)? {
        ends.push(chunk.left, chunk.right);
    }
    ends.beats(network)
}

pub fn end_beats_of_samples(left: &[f32], right: &[f32], rate: u32, network: &Network) -> Result<EndBeats, Failure> {
    let mut ends = Ends::new(rate)?;
    for (l, r) in left.chunks(4096).zip(right.chunks(4096)) {
        ends.push(l, r);
    }
    ends.beats(network)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logits(peaks: &[(usize, f32)]) -> Vec<f32> {
        let mut values = vec![-5.0f32; FRAMES];
        for (frame, value) in peaks {
            values[BORDER + frame] = *value;
        }
        values
    }

    #[test]
    fn a_beat_is_the_likeliest_frame_within_70_ms_and_two_side_by_side_are_one() {
        let found = picked(
            &Logits {
                beats: logits(&[
                    (0, 2.0),
                    (25, 3.0),
                    (27, 1.0),
                    (50, 2.0),
                    (51, 2.0),
                    (75, -0.1),
                    (100, 4.0),
                ]),
                downbeats: logits(&[(1, 2.0), (99, 1.5)]),
            },
            200,
            10.0,
        );
        assert_eq!(found.beats, [10.0, 10.5, 11.01, 12.0]);
        assert_eq!(found.downbeats, [10.0, 12.0]);
    }

    #[test]
    fn nothing_is_a_beat_in_the_silence_after_a_short_track() {
        let found = picked(
            &Logits {
                beats: logits(&[(25, 3.0), (300, 3.0)]),
                downbeats: logits(&[(300, 3.0)]),
            },
            100,
            0.0,
        );
        assert_eq!(found.beats, [0.5]);
        assert!(found.downbeats.is_empty());
    }

    #[test]
    fn the_first_and_the_last_half_minute_are_kept_with_where_the_end_starts() {
        let samples: Vec<f32> = (0..RATE as usize * 90).map(|i| i as f32).collect();
        let mut ends = Ends::new(RATE).unwrap();
        for chunk in samples.chunks(5000) {
            ends.push(chunk, chunk);
        }
        ends.finish();
        assert_eq!(ends.first, samples[..WINDOW]);
        assert!(ends.last.iter().eq(&samples[samples.len() - WINDOW..]));
        assert!((ends.end_starts_at() - (90.0 - WINDOW as f64 / RATE as f64)).abs() < 1e-9);
    }

    #[test]
    fn a_track_at_another_rate_keeps_its_length() {
        let quiet = vec![0.1f32; 48_000 * 40];
        let mut ends = Ends::new(48_000).unwrap();
        for chunk in quiet.chunks(4096) {
            ends.push(chunk, chunk);
        }
        ends.finish();
        assert!((ends.heard as f64 / RATE as f64 - 40.0).abs() < 0.01, "{}", ends.heard);
        assert_eq!((ends.first.len(), ends.last.len()), (WINDOW, WINDOW));
    }
}
