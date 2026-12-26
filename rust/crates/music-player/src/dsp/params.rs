//! Everything the audio thread needs to know about the user's settings, as one value,
//! and the one place settings cross from the main thread to the audio thread.
//! (Swift: `DSPParameters`, `DSPSettingsStore`.)

use parking_lot::Mutex;

use super::enhance::Enhancement;
use super::equalizer::BAND_COUNT;
use super::leveling;

/// A plain value with no references in it, so copying it out of the lock is a memcpy.
/// The first [`BAND_COUNT`] lanes of `bands` are the ten equaliser bands.
#[derive(Debug, Clone, PartialEq)]
pub struct DspParameters {
    pub loudness_leveling: bool,
    pub preamp: f64,
    pub limiter: bool,
    pub equalizer: bool,
    /// Decibels; the first ten lanes are used.
    pub bands: [f32; 16],
    /// Applied with the EQ, so a preset that boosts everything can be pulled back down.
    pub equalizer_preamp: f32,
    pub enhancement: Enhancement,
    /// Bumped on every change, so a processor can tell "new settings" from "same settings
    /// read again" with one integer compare.
    pub generation: u64,
}

impl Default for DspParameters {
    fn default() -> Self {
        Self {
            loudness_leveling: true,
            preamp: leveling::DEFAULT_PREAMP,
            limiter: true,
            equalizer: false,
            bands: [0.0; 16],
            equalizer_preamp: 0.0,
            enhancement: Enhancement::default(),
            generation: 0,
        }
    }
}

impl DspParameters {
    pub fn is_equalizer_flat(&self) -> bool {
        if !self.equalizer {
            return true;
        }
        for index in 0..BAND_COUNT {
            if self.bands[index].abs() > 0.001 {
                return false;
            }
        }
        self.equalizer_preamp.abs() < 0.001
    }
}

/// The one place settings cross from the main thread to the audio thread.
///
/// A `Mutex`, read with `try_lock`: the audio thread never blocks on it. If the main
/// thread happens to be mid-write, that buffer of audio is processed with the previous
/// settings and the next one picks the new ones up, five milliseconds later.
#[derive(Default)]
pub struct DspStore {
    state: Mutex<DspParameters>,
}

impl DspStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&self, change: impl FnOnce(&mut DspParameters)) {
        let mut parameters = self.state.lock();
        change(&mut parameters);
        parameters.generation = parameters.generation.wrapping_add(1);
    }

    pub fn current(&self) -> DspParameters {
        self.state.lock().clone()
    }

    /// Real-time safe. `None` when the lock is held by a writer.
    pub fn read_if_available(&self) -> Option<DspParameters> {
        self.state.try_lock().map(|p| p.clone())
    }
}
