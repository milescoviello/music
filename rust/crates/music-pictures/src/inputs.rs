use music_player::fft::Fft;
use music_player::spectrum;

use serde::Deserialize;

use crate::face::Now;

const ZERO_IS: f64 = 14.0;
const PART_AT_ZERO: f64 = 0.71;
const RISES_IN: f64 = 0.06;
const FALLS_IN: f64 = 0.28;
const STARTS_IN: f64 = 0.45;
const BARS_FALL_A_SECOND: f32 = 1.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Level,
    LevelLeft,
    LevelRight,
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
    levels: [f64; 2],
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
            levels: [0.0; 2],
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
        for (shown, heard) in self.levels.iter_mut().zip(now.levels) {
            let wanted = if now.is_playing { needle(heard) } else { 0.0 };
            let pace = if wanted > *shown { RISES_IN } else { FALLS_IN };
            *shown += (wanted - *shown) * (1.0 - (-seconds / pace).exp());
        }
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
        let heard = match &now.bands {
            Some(bands) if now.is_playing => bands.clone(),
            _ => self.bands_of(samples, now.sample_rate),
        };
        self.follow_bands(heard, seconds as f32);
    }

    fn bands_of(&mut self, samples: &[f32], sample_rate: f64) -> Vec<f32> {
        let mut heard = vec![0.0; spectrum::BAND_COUNT];
        if samples.len() >= spectrum::FFT_SIZE {
            let mut magnitudes = vec![0.0; spectrum::BIN_COUNT];
            self.fft.magnitudes(samples, &mut magnitudes);
            spectrum::bands(&magnitudes, sample_rate as i32, &mut heard);
        }
        heard
    }

    fn follow_bands(&mut self, heard: Vec<f32>, seconds: f32) {
        for (shown, heard) in self.bands.iter_mut().zip(heard) {
            let fallen = (*shown - BARS_FALL_A_SECOND * seconds).max(0.0);
            *shown = fallen.max(heard.clamp(0.0, 1.0));
        }
    }

    pub fn value(&self, input: Input) -> f64 {
        match input {
            Input::Level => self.levels[0].max(self.levels[1]),
            Input::LevelLeft => self.levels[0],
            Input::LevelRight => self.levels[1],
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

/// 0 VU is 14 dB below full scale, where loud records sit; the needle's own scale is by voltage.
fn needle(level: f32) -> f64 {
    let decibels = 20.0 * (level as f64).max(1e-6).log10();
    let volts = 10f64.powf((decibels + ZERO_IS) / 20.0);
    (volts * PART_AT_ZERO).clamp(0.0, 1.0)
}
