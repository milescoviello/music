use super::*;

/// The songs Autoplay added, and when, for two weeks: what `rules::fresh` holds back. By
/// recording, so the other library's copy of a song is the same song.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoplayMemory {
    /// Recording identity to when Autoplay last added it, seconds since 1970.
    pub added: HashMap<String, f64>,
}

impl AutoplayMemory {
    pub const SPAN: f64 = 14.0 * 86_400.0;

    pub fn note(&mut self, songs: &[Song], now: f64) {
        for song in songs {
            self.added.insert(song_identity(song), now);
        }
        self.forget(now);
    }

    pub fn recent(&self, now: f64) -> HashSet<String> {
        let since = now - Self::SPAN;
        self.added
            .iter()
            .filter(|(_, at)| **at >= since)
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub fn forget(&mut self, now: f64) {
        let since = now - Self::SPAN;
        self.added.retain(|_, at| *at >= since);
    }

    pub(super) fn load(settings: &Settings) -> AutoplayMemory {
        let mut added = HashMap::new();
        if let Some(Value::Dictionary(dict)) = settings.value(keys::MEMORY) {
            for (key, value) in dict {
                let at = value.as_real().or_else(|| value.as_signed_integer().map(|i| i as f64));
                if let Some(at) = at {
                    added.insert(key, at);
                }
            }
        }
        AutoplayMemory { added }
    }

    pub(super) fn save(&self, settings: &Settings) {
        let dict: music_core::settings::Dictionary =
            self.added.iter().map(|(k, v)| (k.clone(), Value::Real(*v))).collect();
        settings.set(keys::MEMORY, Value::Dictionary(dict));
    }
}
