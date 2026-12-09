//! One track's processing: gain, then EQ, then limiter. (Swift: `DSPChain`.)
//!
//! One instance per playing track, owned by its source, because the gain is per track
//! and filter state belongs to one continuous signal.
//!
//! Two rules for everything the real-time thread calls: it never allocates and it never
//! waits. Storage is allocated once; parameters arrive through `read_if_available` —
//! which gives up rather than blocks — and the maths is plain arithmetic.

use std::sync::Arc;

use music_core::models::ReplayGain;

use super::biquad::Biquad;
use super::equalizer::{BAND_COUNT, BANDWIDTH_OCTAVES, FREQUENCIES};
use super::leveling;
use super::params::{DspParameters, DspStore};

/// The widest buffer the chain will filter: two channels is all the player ever feeds
/// it, and the tap on the phone saw up to eight.
pub const MAXIMUM_CHANNELS: usize = 8;

/// −1 dBFS: headroom for the inter-sample peaks a DAC reconstructs between samples.
pub const LIMITER_CEILING: f32 = 0.891;

pub struct DspChain {
    replay_gain: Option<ReplayGain>,
    settings: Arc<DspStore>,

    sample_rate: f64,
    channel_count: usize,

    parameters: DspParameters,
    applied_generation: u64,

    /// The gain the current buffer ends at, and the one it is ramping towards. Ramped
    /// rather than stepped, because a sudden 6 dB jump mid-song is a click.
    current_gain: f32,
    target_gain: f32,
    has_started: bool,

    coefficients: [Biquad; BAND_COUNT],
    active_bands: usize,
    /// Two delay elements per band per channel, transposed direct form II.
    state: Vec<f32>,
    limiter_active: bool,
    limiter_gain: f32,
    /// About 60 ms to recover from a peak. Fast enough not to duck a whole bar, slow
    /// enough not to pump on every kick drum.
    limiter_release: f32,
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
            limiter_gain: 1.0,
            limiter_release: 1.0,
        }
    }

    /// Called before the first buffer, and again whenever the format changes. Resets the
    /// filters, since their memory belongs to a signal that has gone.
    pub fn prepare(&mut self, sample_rate: f64, channels: usize) {
        self.sample_rate = if sample_rate > 0.0 { sample_rate } else { 44_100.0 };
        self.channel_count = channels.clamp(1, MAXIMUM_CHANNELS);
        self.state.iter_mut().for_each(|s| *s = 0.0);
        self.limiter_release = (-1.0 / (0.06 * self.sample_rate)).exp() as f32;
        self.applied_generation = u64::MAX;
        self.refresh(true);
    }

    /// Picks up new settings if the lock is free. Recomputing ten biquads is a few dozen
    /// trig calls — microseconds — so doing it here, on change only, is fine.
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
        // Plexamp only offers the limiter alongside leveling, since leveling is what
        // pushes a signal towards full scale; an EQ boost does too, so it counts.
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

    /// Processes non-interleaved channels in place. Real-time safe.
    pub fn process(&mut self, channels: &mut [&mut [f32]], frames: usize) {
        if frames == 0 || channels.is_empty() {
            return;
        }
        self.refresh(false);
        let count = channels.len().min(MAXIMUM_CHANNELS);

        // Gain, ramped linearly across this buffer when it changed.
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

    /// Processes one interleaved buffer in place, for the rare decoder that delivers one.
    /// Real-time safe: filters each channel by striding rather than copying out.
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
                    z[0] = z1;
                    z[1] = z2;
                }
            }
        }

        if self.limiter_active {
            let mut gain = self.limiter_gain;
            for frame in 0..frames {
                let mut peak = 0.0f32;
                for channel in 0..channels {
                    peak = peak.max(samples[frame * channels + channel].abs());
                }
                gain = limiter_step(peak, gain, self.limiter_release);
                if gain < 1.0 {
                    for channel in 0..channels {
                        samples[frame * channels + channel] *= gain;
                    }
                }
            }
            self.limiter_gain = gain;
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
            // Denormals are slow on some cores and inaudible on all of them.
            z[0] = if z1.abs() < 1e-20 { 0.0 } else { z1 };
            z[1] = if z2.abs() < 1e-20 { 0.0 } else { z2 };
        }
    }

    /// Instant attack, smooth release: no sample ever leaves above the ceiling, and the
    /// gain recovers over ~60 ms instead of snapping back.
    fn limit(&mut self, channels: &mut [&mut [f32]], count: usize, frames: usize) {
        let mut gain = self.limiter_gain;
        for frame in 0..frames {
            let mut peak = 0.0f32;
            for channel in channels.iter().take(count) {
                peak = peak.max(channel[frame].abs());
            }
            gain = limiter_step(peak, gain, self.limiter_release);
            if gain < 1.0 {
                for channel in channels.iter_mut().take(count) {
                    channel[frame] *= gain;
                }
            }
        }
        self.limiter_gain = gain;
    }
}

/// Release towards unity... but never let this sample out over the ceiling.
fn limiter_step(peak: f32, gain: f32, release: f32) -> f32 {
    let mut next = 1.0 - (1.0 - gain) * release;
    if peak * next > LIMITER_CEILING {
        next = LIMITER_CEILING / peak;
    }
    next
}
