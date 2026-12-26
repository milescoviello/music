//! The real-time thread calls this: it never allocates and never waits.

use std::sync::Arc;

use music_core::models::ReplayGain;

use super::biquad::Biquad;
use super::equalizer::{BAND_COUNT, BANDWIDTH_OCTAVES, FREQUENCIES};
use super::leveling;
use super::params::{DspParameters, DspStore};

pub const MAXIMUM_CHANNELS: usize = 8;

/// Headroom for the inter-sample peaks a DAC reconstructs between samples.
pub const LIMITER_CEILING: f32 = 0.891;

pub struct DspChain {
    replay_gain: Option<ReplayGain>,
    settings: Arc<DspStore>,

    sample_rate: f64,
    channel_count: usize,

    parameters: DspParameters,
    applied_generation: u64,

    current_gain: f32,
    target_gain: f32,
    has_started: bool,

    coefficients: [Biquad; BAND_COUNT],
    active_bands: usize,
    state: Vec<f32>,
    limiter_active: bool,
    limiter: Limiter,
}

impl DspChain {
    pub fn new(replay_gain: Option<ReplayGain>, settings: Arc<DspStore>) -> Self {
        Self {
            replay_gain,
            settings,
            sample_rate: 44_100.0,
            channel_count: 2,
            parameters: DspParameters::default(),
            applied_generation: u64::MAX,
            current_gain: 1.0,
            target_gain: 1.0,
            has_started: false,
            coefficients: [Biquad::IDENTITY; BAND_COUNT],
            active_bands: 0,
            state: vec![0.0; MAXIMUM_CHANNELS * BAND_COUNT * 2],
            limiter_active: false,
            limiter: Limiter::new(44_100.0),
        }
    }

    pub fn prepare(&mut self, sample_rate: f64, channels: usize) {
        self.sample_rate = if sample_rate > 0.0 { sample_rate } else { 44_100.0 };
        self.channel_count = channels.clamp(1, MAXIMUM_CHANNELS);
        self.state.iter_mut().for_each(|s| *s = 0.0);
        self.limiter = Limiter::new(self.sample_rate);
        self.applied_generation = u64::MAX;
        self.refresh(true);
    }

    fn refresh(&mut self, force: bool) {
        let latest = if force {
            Some(self.settings.current())
        } else {
            self.settings.read_if_available()
        };
        let Some(latest) = latest else { return };
        if latest.generation == self.applied_generation {
            return;
        }

        let gain_db = leveling::gain(
            self.replay_gain.as_ref(),
            latest.loudness_leveling,
            latest.preamp,
            latest.limiter,
        )
        .unwrap_or(0.0);
        let eq_preamp = if latest.is_equalizer_flat() {
            0.0
        } else {
            latest.equalizer_preamp as f64
        };
        let target_gain = super::decibels::linear((gain_db + eq_preamp) as f32);
        // Only alongside what pushes a signal towards full scale.
        let limiter_active = latest.limiter && (latest.loudness_leveling || !latest.is_equalizer_flat());

        let mut coefficients = [Biquad::IDENTITY; BAND_COUNT];
        let mut active_bands = 0;
        if !latest.is_equalizer_flat() {
            for index in 0..BAND_COUNT {
                let filter = Biquad::peaking(
                    FREQUENCIES[index],
                    latest.bands[index] as f64,
                    BANDWIDTH_OCTAVES,
                    self.sample_rate,
                );
                if !filter.is_identity() {
                    coefficients[active_bands] = filter;
                    active_bands += 1;
                }
            }
        }

        self.applied_generation = latest.generation;
        self.parameters = latest;
        self.target_gain = target_gain;
        if !self.has_started {
            self.current_gain = target_gain;
        }
        self.limiter_active = limiter_active;
        self.coefficients = coefficients;
        self.active_bands = active_bands;
    }

    pub fn process(&mut self, channels: &mut [&mut [f32]], frames: usize) {
        if frames == 0 || channels.is_empty() {
            return;
        }
        self.refresh(false);
        let count = channels.len().min(MAXIMUM_CHANNELS);

        let start = self.current_gain;
        let end = self.target_gain;
        if (start - end).abs() > 0.0001 || (end - 1.0).abs() > 0.0001 {
            let step = (end - start) / frames as f32;
            for channel in channels.iter_mut().take(count) {
                let mut gain = start;
                for frame in 0..frames {
                    gain += step;
                    channel[frame] *= gain;
                }
            }
        }
        self.current_gain = end;
        self.has_started = true;

        if self.active_bands > 0 {
            for (channel, samples) in channels.iter_mut().enumerate().take(count) {
                self.filter_bands(channel, samples, frames);
            }
        }

        if self.limiter_active {
            self.limit(channels, count, frames);
        }
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize, frames: usize) {
        if frames == 0 || channels == 0 {
            return;
        }
        self.refresh(false);
        let count = channels.min(MAXIMUM_CHANNELS);

        let start = self.current_gain;
        let end = self.target_gain;
        let step = (end - start) / frames as f32;
        if (start - end).abs() > 0.0001 || (end - 1.0).abs() > 0.0001 {
            let mut gain = start;
            for frame in 0..frames {
                gain += step;
                for channel in 0..channels {
                    samples[frame * channels + channel] *= gain;
                }
            }
        }
        self.current_gain = end;
        self.has_started = true;

        if self.active_bands > 0 {
            for channel in 0..count {
                for band in 0..self.active_bands {
                    let c = self.coefficients[band];
                    let z = &mut self.state[(channel * BAND_COUNT + band) * 2..][..2];
                    let (mut z1, mut z2) = (z[0], z[1]);
                    for frame in 0..frames {
                        let index = frame * channels + channel;
                        let x = samples[index];
                        let y = c.b0 * x + z1;
                        z1 = c.b1 * x - c.a1 * y + z2;
                        z2 = c.b2 * x - c.a2 * y;
                        samples[index] = y;
                    }
                    z[0] = settled(z1);
                    z[1] = settled(z2);
                }
            }
        }

        if self.limiter_active {
            for frame in 0..frames {
                let mut peak = 0.0f32;
                for channel in 0..channels {
                    peak = peak.max(samples[frame * channels + channel].abs());
                }
                let gain = self.limiter.gain_for(peak);
                if gain < 1.0 {
                    for channel in 0..channels {
                        samples[frame * channels + channel] *= gain;
                    }
                }
            }
        }
    }

    fn filter_bands(&mut self, channel: usize, samples: &mut [f32], frames: usize) {
        for band in 0..self.active_bands {
            let c = self.coefficients[band];
            let z = &mut self.state[(channel * BAND_COUNT + band) * 2..][..2];
            let (mut z1, mut z2) = (z[0], z[1]);
            for frame in 0..frames {
                let x = samples[frame];
                let y = c.b0 * x + z1;
                z1 = c.b1 * x - c.a1 * y + z2;
                z2 = c.b2 * x - c.a2 * y;
                samples[frame] = y;
            }
            z[0] = settled(z1);
            z[1] = settled(z2);
        }
    }

    fn limit(&mut self, channels: &mut [&mut [f32]], count: usize, frames: usize) {
        for frame in 0..frames {
            let mut peak = 0.0f32;
            for channel in channels.iter().take(count) {
                peak = peak.max(channel[frame].abs());
            }
            let gain = self.limiter.gain_for(peak);
            if gain < 1.0 {
                for channel in channels.iter_mut().take(count) {
                    channel[frame] *= gain;
                }
            }
        }
    }
}

fn settled(value: f32) -> f32 {
    if value.is_finite() && value.abs() >= 1e-20 {
        value
    } else {
        0.0
    }
}

pub struct Limiter {
    gain: f32,
    /// About 60 ms to recover: fast enough not to duck a whole bar, slow enough not to pump on every kick.
    release: f32,
}

impl Limiter {
    pub fn new(sample_rate: f64) -> Limiter {
        Limiter {
            gain: 1.0,
            release: (-1.0 / (0.06 * sample_rate)).exp() as f32,
        }
    }

    fn gain_for(&mut self, peak: f32) -> f32 {
        self.gain = 1.0 - (1.0 - self.gain) * self.release;
        if peak * self.gain > LIMITER_CEILING {
            self.gain = LIMITER_CEILING / peak;
        }
        self.gain
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let gain = self.gain_for(l.abs().max(r.abs()));
            *l *= gain;
            *r *= gain;
        }
    }
}
