//! What was put on lately -- albums, playlists, artists, stations -- for Jump Back In.
//! (Swift: `PlayOrigin`, `RecentPlays`, `RecentPlaysStore`.)
//!
//! Kept in the settings under `recentPlays`, as Swift's Codable wrote it (checked against the
//! stored data, 12-07): `{"origins":[{"playlist":{"id":..,"name":..,"coverArt":..}}, ...,
//! {"station":{"_0":<station>,"coverArt":..}}]}`.

use serde::{Deserialize, Serialize};

use music_core::models::{Playlist, Song};
use music_core::settings::Settings;

use crate::stations::Station;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayOrigin {
    Album {
        id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artist: Option<String>,
        #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
        cover_art: Option<String>,
    },
    Playlist {
        id: String,
        name: String,
        #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
        cover_art: Option<String>,
    },
    Artist {
        id: String,
        name: String,
        #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
        cover_art: Option<String>,
    },
    Station {
        #[serde(rename = "_0")]
        station: Station,
        #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
        cover_art: Option<String>,
    },
}

impl PlayOrigin {
    pub fn id(&self) -> String {
        match self {
            PlayOrigin::Album { id, .. } => format!("album-{id}"),
            PlayOrigin::Playlist { id, .. } => format!("playlist-{id}"),
            PlayOrigin::Artist { id, .. } => format!("artist-{id}"),
            PlayOrigin::Station { station, .. } => format!("station-{}", station.id()),
        }
    }

    pub fn title(&self) -> String {
        match self {
            PlayOrigin::Album { name, .. } | PlayOrigin::Playlist { name, .. } | PlayOrigin::Artist { name, .. } => {
                name.clone()
            }
            PlayOrigin::Station { station, .. } => station.title(),
        }
    }

    pub fn subtitle(&self) -> String {
        match self {
            PlayOrigin::Album { artist, .. } => artist.clone().unwrap_or_else(|| "Album".into()),
            PlayOrigin::Playlist { .. } => "Playlist".into(),
            PlayOrigin::Artist { .. } => "Artist".into(),
            PlayOrigin::Station { .. } => "Station".into(),
        }
    }

    pub fn cover_art(&self) -> Option<&str> {
        match self {
            PlayOrigin::Album { cover_art, .. }
            | PlayOrigin::Playlist { cover_art, .. }
            | PlayOrigin::Artist { cover_art, .. }
            | PlayOrigin::Station { cover_art, .. } => cover_art.as_deref(),
        }
    }

    /// What a list put on came from, when it can be told: a station, an album played as
    /// itself, a playlist by its name, an artist's songs.
    pub fn infer(
        songs: &[Song],
        source: &str,
        station: Option<&Station>,
        playlists: &[Playlist],
    ) -> Option<PlayOrigin> {
        let first = songs.first()?;
        if let Some(station) = station {
            return Some(PlayOrigin::Station {
                station: station.clone(),
                cover_art: first.cover_art.clone(),
            });
        }
        if let Some(album_id) = &first.album_id
            && songs.iter().all(|s| s.album_id.as_ref() == Some(album_id))
            && Some(source) == first.album.as_deref()
        {
            let artist = first
                .album_artists
                .as_ref()
                .and_then(|a| a.first())
                .map(|a| a.name.clone())
                .or_else(|| first.artist.clone());
            return Some(PlayOrigin::Album {
                id: album_id.clone(),
                name: source.into(),
                artist,
                cover_art: first.cover_art.clone(),
            });
        }
        if let Some(p) = playlists.iter().find(|p| p.name == source) {
            return Some(PlayOrigin::Playlist {
                id: p.id.clone(),
                name: p.name.clone(),
                cover_art: p.cover_art.clone().or_else(|| first.cover_art.clone()),
            });
        }
        if let Some(artist_id) = first.primary_artist_id() {
            let name = first
                .album_artists
                .as_ref()
                .and_then(|a| a.first())
                .map(|a| a.name.clone())
                .or_else(|| first.artist.clone());
            if songs.iter().all(|s| s.primary_artist_id() == Some(artist_id)) && name.as_deref() == Some(source) {
                return Some(PlayOrigin::Artist {
                    id: artist_id.to_string(),
                    name: source.into(),
                    cover_art: first.cover_art.clone(),
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecentPlays {
    #[serde(default)]
    pub origins: Vec<PlayOrigin>,
}

pub const LIMIT: usize = 20;
const KEY: &str = "recentPlays";

impl RecentPlays {
    /// The ones to show: the chosen library's (`LibraryFilter::holds_origin`), or every one.
    pub fn shown(&self, filter: Option<&crate::library_filter::LibraryFilter>) -> Vec<PlayOrigin> {
        match filter {
            None => self.origins.clone(),
            Some(filter) => self
                .origins
                .iter()
                .filter(|o| filter.holds_origin(o))
                .cloned()
                .collect(),
        }
    }

    pub fn record(&mut self, origin: PlayOrigin) {
        let id = origin.id();
        self.origins.retain(|o| o.id() != id);
        self.origins.insert(0, origin);
        self.origins.truncate(LIMIT);
    }

    pub fn load(settings: &Settings) -> Self {
        settings
            .data(KEY)
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, settings: &Settings) {
        if let Ok(data) = serde_json::to_vec(self) {
            settings.set(KEY, music_core::settings::Value::Data(data));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_swift_shape() {
        let text = r#"{"origins":[{"playlist":{"name":"Test List","coverArt":"pl-1","id":"p1"}},{"station":{"_0":{"artistMix":{"ids":["a1"],"names":["Test Artist"]}},"coverArt":"c"}},{"album":{"id":"al","name":"Test Album","artist":"Test Artist"}}]}"#;
        let recent: RecentPlays = serde_json::from_str(text).unwrap();
        assert_eq!(recent.origins.len(), 3);
        assert_eq!(recent.origins[0].title(), "Test List");
        assert_eq!(recent.origins[1].subtitle(), "Station");
        assert_eq!(recent.origins[2].subtitle(), "Test Artist");
        let again: RecentPlays = serde_json::from_str(&serde_json::to_string(&recent).unwrap()).unwrap();
        assert_eq!(again, recent);
    }

    #[test]
    fn newest_first_one_each_twenty_at_most() {
        let mut r = RecentPlays::default();
        for i in 0..25 {
            r.record(PlayOrigin::Playlist {
                id: format!("p{}", i % 22),
                name: "x".into(),
                cover_art: None,
            });
        }
        assert_eq!(r.origins.len(), LIMIT);
        assert_eq!(r.origins[0].id(), "playlist-p2");
    }
}
