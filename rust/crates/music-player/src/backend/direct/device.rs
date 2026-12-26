use alsa::card;
use alsa::ctl::{Ctl, DeviceIter};
use alsa::mixer::{MilliBel, Mixer, Selem};
use alsa::{Direction, Round};

use crate::backend::OutputDevice;

pub fn list() -> Vec<OutputDevice> {
    let mut found = Vec::new();
    for card in card::Iter::new().flatten() {
        let Ok(control) = Ctl::from_card(&card, false) else {
            continue;
        };
        let Ok(info) = control.card_info() else { continue };
        let (Ok(id), Ok(card_name)) = (info.get_id(), card.get_name()) else {
            continue;
        };
        for number in DeviceIter::new(&control) {
            let Ok(pcm) = control.pcm_info(number as u32, 0, Direction::Playback) else {
                continue;
            };
            let name = pcm.get_name().unwrap_or_default();
            found.push(OutputDevice {
                id: format!("hw:CARD={id},DEV={number}"),
                name: if name.is_empty() || name == card_name {
                    card_name.clone()
                } else {
                    format!("{card_name}, {name}")
                },
            });
        }
    }
    found
}

pub fn card_index(device: &str) -> Option<i32> {
    let id = device.strip_prefix("hw:CARD=")?.split(',').next()?;
    card::Iter::new().flatten().map(|c| c.get_index()).find(|index| {
        Ctl::new(&format!("hw:{index}"), false)
            .and_then(|control| control.card_info())
            .is_ok_and(|info| info.get_id() == Ok(id))
    })
}

const CONTROLS: [&str; 6] = ["PCM", "Master", "Headphone", "Headset", "Speaker", "Digital"];

pub struct Volume {
    mixer: Mixer,
    control: String,
}

impl Volume {
    pub fn of_card(index: i32) -> Option<Volume> {
        let mixer = Mixer::new(&format!("hw:{index}"), false).ok()?;
        let named: Vec<String> = mixer
            .iter()
            .filter_map(Selem::new)
            .filter(|s| s.has_playback_volume())
            .filter_map(|s| s.get_id().get_name().ok().map(String::from))
            .collect();
        let control = CONTROLS
            .iter()
            .find(|wanted| named.iter().any(|n| n == *wanted))
            .map(|n| n.to_string())
            .or_else(|| named.first().cloned())?;
        Some(Volume { mixer, control })
    }

    fn with<T>(&self, body: impl FnOnce(&Selem) -> T) -> Option<T> {
        let _ = self.mixer.handle_events();
        self.mixer
            .iter()
            .filter_map(Selem::new)
            .find(|s| s.get_id().get_name() == Ok(self.control.as_str()))
            .map(|s| body(&s))
    }

    pub fn set(&self, level: f64) {
        self.with(|control| {
            let (low, high) = control.get_playback_db_range();
            if high.0 > low.0 {
                let wanted = decibels(level).clamp(low.0 as f64 / 100.0, high.0 as f64 / 100.0);
                let _ = control.set_playback_db_all(MilliBel((wanted * 100.0) as i64), Round::Floor);
            } else {
                let (low, high) = control.get_playback_volume_range();
                let _ = control.set_playback_volume_all(low + ((high - low) as f64 * level).round() as i64);
            }
        });
    }
}

/// The desktop's own curve, so its volume slider means the same loudness either way.
fn decibels(level: f64) -> f64 {
    60.0 * level.max(1e-3).log10()
}

pub fn gain(level: f64) -> f32 {
    if level <= 0.0 {
        0.0
    } else {
        level.min(1.0).powi(3) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_is_the_desktops() {
        assert_eq!((gain(1.0), gain(0.0)), (1.0, 0.0));
        assert!((20.0 * (gain(0.5) as f64).log10() - decibels(0.5)).abs() < 1e-4);
        assert!((decibels(0.5) + 18.06).abs() < 0.01);
    }

    #[test]
    fn a_plugin_of_the_configuration_has_no_card() {
        assert_eq!(card_index("null"), None);
    }
}
