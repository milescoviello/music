use std::collections::HashMap;

use music_core::models::Playlist;
use music_core::settings::Settings;
use serde::{Deserialize, Serialize};

pub const KEY: &str = "playlists.engineLibraryAnswers";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Answer {
    changed: Option<String>,
    songs: Option<i64>,
    holds: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaylistHolding {
    library: Option<String>,
    answers: HashMap<String, Answer>,
}

impl PlaylistHolding {
    pub fn saved(settings: &Settings) -> PlaylistHolding {
        settings.json(KEY).unwrap_or_default()
    }

    pub fn save(&self, settings: &Settings) {
        settings.set_json(KEY, self);
    }

    pub fn holds(&self, playlist: &Playlist, library: &str) -> Option<bool> {
        if self.library.as_deref() != Some(library) {
            return None;
        }
        let known = self.answers.get(&playlist.id)?;
        (known.changed == playlist.changed && known.songs == playlist.song_count).then_some(known.holds)
    }

    pub fn record(&mut self, holds: bool, playlist: &Playlist, library: &str) {
        if self.library.as_deref() != Some(library) {
            self.library = Some(library.to_string());
            self.answers.clear();
        }
        self.answers.insert(
            playlist.id.clone(),
            Answer {
                changed: playlist.changed.clone(),
                songs: playlist.song_count,
                holds,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist(id: &str, songs: i64, changed: &str) -> Playlist {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "Mix A", "songCount": songs, "changed": changed
        }))
        .unwrap()
    }

    #[test]
    fn an_answer_stands_until_the_playlist_or_the_library_changes() {
        let mut holding = PlaylistHolding::default();
        let mix = playlist("p1", 2, "t1");
        assert_eq!(holding.holds(&mix, "library-a"), None);
        holding.record(true, &mix, "library-a");
        assert_eq!(holding.holds(&mix, "library-a"), Some(true));
        assert_eq!(holding.holds(&playlist("p1", 3, "t1"), "library-a"), None);
        assert_eq!(holding.holds(&playlist("p1", 2, "t2"), "library-a"), None);
        assert_eq!(holding.holds(&mix, "library-b"), None);
    }

    #[test]
    fn answers_are_kept_between_launches() {
        let settings = Settings::memory();
        let mut holding = PlaylistHolding::default();
        let mix = playlist("p1", 2, "t1");
        holding.record(false, &mix, "library-a");
        holding.save(&settings);
        assert_eq!(PlaylistHolding::saved(&settings).holds(&mix, "library-a"), Some(false));
    }
}
