//! Named equaliser curves. (Swift: `AudioSettings.Preset`.)

use crate::dsp::equalizer::BAND_COUNT;

/// A saved curve: its name, its ten gains, and — for the ones saved here — the preamp
/// that came with it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Preset {
    pub name: String,
    pub gains: Vec<f32>,
    /// A saved curve's own preamp; `None` for the built-in ones and those saved before
    /// presets kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preamp: Option<f32>,
}

pub const CUSTOM: &str = "Custom";

pub fn flat() -> Preset {
    Preset {
        name: "Flat".to_string(),
        gains: vec![0.0; BAND_COUNT],
        preamp: None,
    }
}

/// Gentle on purpose. Heavy-handed presets clip on loud masters; the limiter catches
/// that, but a curve that never needs it sounds better.
pub fn built_in() -> Vec<Preset> {
    vec![
        flat(),
        Preset {
            name: "Bass Boost".into(),
            gains: vec![6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            preamp: None,
        },
        Preset {
            name: "Bass Reduce".into(),
            gains: vec![-5.0, -4.0, -3.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            preamp: None,
        },
        Preset {
            name: "Treble Boost".into(),
            gains: vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0],
            preamp: None,
        },
        Preset {
            name: "Vocal".into(),
            gains: vec![-2.0, -2.0, -1.0, 0.0, 2.0, 3.0, 4.0, 3.0, 1.0, 0.0],
            preamp: None,
        },
        Preset {
            name: "Loudness".into(),
            gains: vec![5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0],
            preamp: None,
        },
        Preset {
            name: "Warm".into(),
            gains: vec![3.0, 3.0, 2.0, 1.0, 0.0, 0.0, -1.0, -2.0, -3.0, -3.0],
            preamp: None,
        },
        Preset {
            name: "Late Night".into(),
            gains: vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 2.0, 1.0, 0.0, -1.0],
            preamp: None,
        },
    ]
}

/// The first preset whose curve is these gains, to within a tenth of a decibel.
pub fn find<'a>(gains: &[f32], presets: &'a [Preset]) -> Option<&'a Preset> {
    presets.iter().find(|preset| {
        preset.gains.len() == gains.len() && preset.gains.iter().zip(gains).all(|(a, b)| (a - b).abs() < 0.01)
    })
}
