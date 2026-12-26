use music_player::fft::Fft;
use music_player::spectrum;

use serde::Deserialize;

use crate::face::Now;

const QUIETEST: f64 = -36.0;
const LEVEL_WINDOW: usize = 1_024;
const RISES_IN: f64 = 0.06;
const FALLS_IN: f64 = 0.28;
const STARTS_IN: f64 = 0.45;
const BARS_FALL_A_SECOND: f32 = 1.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Level,
    Position,
    Elapsed,
    Turned,
    Playing,
    Volume,
}

/// What a finger holds, in place of what the player says.
#[derive(Debug, Clone, Copy, Default)]
pub struct Held {
    pub position: Option<f64>,
    pub volume: Option<f64>,
}

pub struct Inputs {
    level: f64,
    position: f64,
    elapsed: f64,
    turned: f64,
    playing: f64,
    volume: f64,
    bands: Vec<f32>,
    fft: Fft,
}

impl Default for Inputs {
    fn default() -> Self {
        Inputs {
            level: 0.0,
            position: 0.0,
            elapsed: 0.0,
            turned: 0.0,
            playing: 0.0,
            volume: 0.0,
            bands: vec![0.0; spectrum::BAND_COUNT],
            fft: Fft::new(),
        }
    }
}

impl Inputs {
    pub fn follow(&mut self, now: &Now, held: Held, seconds: f64) {
        let seconds = seconds.clamp(0.0, 1.0);
        let samples: &[f32] = if now.is_playing { &now.samples } else { &[] };
        let wanted = loudness(samples);
        let pace = if wanted > self.level { RISES_IN } else { FALLS_IN };
        self.level += (wanted - self.level) * (1.0 - (-seconds / pace).exp());
        let step = seconds / STARTS_IN;
        self.playing = if now.is_playing {
            (self.playing + step).min(1.0)
        } else {
            (self.playing - step).max(0.0)
        };
        self.turned += self.playing * seconds;
        self.position = held.position.unwrap_or(now.position());
        self.elapsed = held.position.map_or(now.elapsed, |position| position * now.duration);
        self.volume = held.volume.unwrap_or(now.volume);
        self.follow_spectrum(samples, now.sample_rate, seconds as f32);
    }

    fn follow_spectrum(&mut self, samples: &[f32], sample_rate: f64, seconds: f32) {
        let mut heard = vec![0.0; spectrum::BAND_COUNT];
        if samples.len() >= spectrum::FFT_SIZE {
            let mut magnitudes = vec![0.0; spectrum::BIN_COUNT];
            self.fft.magnitudes(samples, &mut magnitudes);
            spectrum::bands(&magnitudes, sample_rate as i32, &mut heard);
        }
        for (shown, heard) in self.bands.iter_mut().zip(heard) {
            let fallen = (*shown - BARS_FALL_A_SECOND * seconds).max(0.0);
            *shown = fallen.max(heard.clamp(0.0, 1.0));
        }
    }

    pub fn value(&self, input: Input) -> f64 {
        match input {
            Input::Level => self.level,
            Input::Position => self.position,
            Input::Elapsed => self.elapsed,
            Input::Turned => self.turned,
            Input::Playing => self.playing,
            Input::Volume => self.volume,
        }
    }

    pub fn bars(&self, count: usize) -> Vec<f32> {
        (0..count)
            .map(|bar| {
                let from = bar * self.bands.len() / count;
                let to = ((bar + 1) * self.bands.len() / count).max(from + 1);
                self.bands[from..to].iter().fold(0.0f32, |most, band| most.max(*band))
            })
            .collect()
    }
}

fn loudness(samples: &[f32]) -> f64 {
    let newest = &samples[samples.len().saturating_sub(LEVEL_WINDOW)..];
    if newest.is_empty() {
        return 0.0;
    }
    let power = newest.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / newest.len() as f64;
    ((10.0 * power.max(1e-12).log10() - QUIETEST) / -QUIETEST).clamp(0.0, 1.0)
}
