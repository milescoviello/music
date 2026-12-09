//! The signal processing behind Loudness Leveling, the equaliser, the limiter and Sweet
//! Fades — Plexamp's audio chain, rebuilt. (Swift: `DSP.swift`.)
//!
//! None of this can be heard from CI, so every number here is pinned by a test.

pub mod biquad;
pub mod chain;
pub mod decibels;
pub mod equalizer;
pub mod leveling;
pub mod meter;
pub mod params;
pub mod sweet_fades;

pub use biquad::Biquad;
pub use chain::DspChain;
pub use equalizer::{BAND_COUNT, FREQUENCIES, LABELS, resample};
pub use leveling::{gain as leveling_gain, loudness as leveling_loudness};
pub use meter::{LoudnessRamp, MomentaryLoudness, integrated as integrated_loudness, momentary};
pub use params::{DspParameters, DspStore};
pub use sweet_fades::{is_album_continuation, overlap as sweet_fades_overlap};
