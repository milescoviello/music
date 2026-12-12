//! Where a page leads. (Swift: `Destination`.)

use super::*;

/// Where a page leads: every destination the app can show. (Swift: `Destination`.)
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    Album {
        id: String,
        name: String,
        artist: Option<String>,
        cover_art: Option<String>,
    },
    Artist {
        id: String,
        name: String,
        cover_art: Option<String>,
    },
    Playlist {
        id: String,
        name: String,
        cover_art: Option<String>,
    },
    Genre(String),
    /// Every album in one order: `AlbumSort`'s raw value ("newest", "recent", ...).
    Albums(String),
    Favorites,
    Downloads,
    DownloadFolder(String),
    Settings,
    AudioSettings,
    Equalizer,
    StreamingSettings,
    ExperienceSettings,
    SonicSettings,
    Requests,
    GrabRequest(String),
    Soulseek,
    OfflineSettings,
    RemoteControl,
    ServerApi,
    Diagnostics,
    Rank(String),
    /// Every score given and note left (`pages::your_ratings`).
    YourRatings,
    Listening(Box<music_engine::insights::ListeningSubject>),
    /// A day of listening, by its start (unix seconds).
    ListeningDay(i64),
    Recap(i64),
    DailyMix(String),
    Decade(i64),
    DailyMixes,
    Stations,
    SonicAdventure(Box<Song>),
    AlbumCollection {
        title: String,
        albums: Vec<music_core::models::Album>,
    },
    /// A folder of the server's file tree; `None` for its top.
    Folder(Option<(String, String)>),
}

impl Destination {
    pub fn album(album: &music_core::models::Album) -> Destination {
        Destination::Album {
            id: album.id.clone(),
            name: album.name.clone(),
            artist: album.artist.clone(),
            cover_art: album.cover_art.clone(),
        }
    }

    pub fn playlist(playlist: &Playlist) -> Destination {
        Destination::Playlist {
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            cover_art: playlist.cover_art.clone(),
        }
    }
}
