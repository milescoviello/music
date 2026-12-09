//! Where the sound is going, as the platform reports it, and each output's own
//! equaliser. (Swift: `OutputDevice`, `EqualizerCurve`, `EqualizerProfiles`.)

use std::collections::BTreeMap;

use crate::dsp::equalizer::BAND_COUNT;

/// A pair of headphones, the phone's speaker, a car, a desktop's sound card. `id` is
/// what the platform keeps for it (a Bluetooth port's UID, a sound server's sink name),
/// `name` what it is called.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
}

/// What the equaliser is set to: one output's own, while it is the one playing.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqualizerCurve {
    pub is_on: bool,
    pub bands: Vec<f32>,
    pub preamp: f32,
    pub preset_name: String,
}

impl EqualizerCurve {
    pub fn off() -> Self {
        Self {
            is_on: false,
            bands: vec![0.0; BAND_COUNT],
            preamp: 0.0,
            preset_name: "Flat".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub name: String,
    pub curve: EqualizerCurve,
}

/// Each output's own equaliser, switched to as the sound moves (his ask, 12-01): a curve
/// made for one pair of headphones stacked on another's own bass made them boom.
///
/// The first output met keeps what was set before there were profiles, so a curve made
/// for the headphones in use stays with them; every other output starts with the
/// equaliser off, and from then on each keeps whatever is set while it plays.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profiles {
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
}

impl Profiles {
    /// Leaving `old` with `current` set, for `new`: `current` is kept as `old`'s, and
    /// what `new` plays with comes back, with whether `new` was met for the first time.
    pub fn switching(
        &mut self,
        old: Option<&OutputDevice>,
        current: &EqualizerCurve,
        new: &OutputDevice,
    ) -> (EqualizerCurve, bool) {
        if let Some(old) = old {
            self.entries.insert(
                old.id.clone(),
                Entry {
                    name: old.name.clone(),
                    curve: current.clone(),
                },
            );
        }
        if let Some(mut known) = self.entries.get(&new.id).cloned() {
            if known.curve.bands.len() == BAND_COUNT {
                known.name = new.name.clone();
                self.entries.insert(new.id.clone(), known.clone());
                return (known.curve, false);
            }
        }
        let curve = if self.entries.is_empty() {
            current.clone()
        } else {
            EqualizerCurve::off()
        };
        self.entries.insert(
            new.id.clone(),
            Entry {
                name: new.name.clone(),
                curve: curve.clone(),
            },
        );
        (curve, true)
    }

    pub fn remember(&mut self, curve: &EqualizerCurve, device: &OutputDevice) {
        self.entries.insert(
            device.id.clone(),
            Entry {
                name: device.name.clone(),
                curve: curve.clone(),
            },
        );
    }

    /// Every output with a curve of its own, by name.
    pub fn all(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self.entries.values().cloned().collect();
        entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        entries
    }
}
