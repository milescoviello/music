//! Every struct mirrors Swift's `Codable` shapes exactly -- same key names (camelCase), same optional/required
//! split -- so a cache written by one app decodes in the other. Fields are serialized with `skip_serializing_if`
//! on optionals so a written cache carries no nulls, the way Swift's synthesized encoder emits none.

use serde::{Deserialize, Serialize};

use crate::server_date::ServerDate;

mod payloads;

pub use payloads::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AlbumSort {
    Recent,
    Newest,
    Frequent,
    AlphabeticalByName,
    Random,
}

impl AlbumSort {
    pub const ALL: [AlbumSort; 5] = [
        AlbumSort::Recent,
        AlbumSort::Newest,
        AlbumSort::Frequent,
        AlbumSort::AlphabeticalByName,
        AlbumSort::Random,
    ];

    pub fn title(&self) -> &'static str {
        match self {
            AlbumSort::Recent => "Recently Played",
            AlbumSort::Newest => "Recently Added",
            AlbumSort::Frequent => "Most Played",
            AlbumSort::AlphabeticalByName => "A–Z",
            AlbumSort::Random => "Random",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            AlbumSort::Recent => "recent",
            AlbumSort::Newest => "newest",
            AlbumSort::Frequent => "frequent",
            AlbumSort::AlphabeticalByName => "alphabeticalByName",
            AlbumSort::Random => "random",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NamedItem {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct ItemDate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<i64>,
}

impl ItemDate {
    pub fn spelled_out(&self) -> Option<String> {
        let year = self.year?;
        if year <= 0 {
            return None;
        }
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        let month_name = match self.month {
            Some(m) if (1..=12).contains(&m) => MONTHS[(m - 1) as usize],
            _ => return Some(year.to_string()),
        };
        match self.day {
            None => Some(format!("{month_name} {year}")),
            Some(day) => Some(format!("{day} {month_name} {year}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArtistLink {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayGain {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_peak: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_peak: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_gain: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReleaseKind {
    Album,
    SingleOrEP,
    Live,
    Compilation,
    Soundtrack,
    Remix,
    Other,
}

impl ReleaseKind {
    pub const ALL: [ReleaseKind; 7] = [
        ReleaseKind::Album,
        ReleaseKind::SingleOrEP,
        ReleaseKind::Live,
        ReleaseKind::Compilation,
        ReleaseKind::Soundtrack,
        ReleaseKind::Remix,
        ReleaseKind::Other,
    ];

    pub fn title(&self) -> &'static str {
        match self {
            ReleaseKind::Album => "Albums",
            ReleaseKind::SingleOrEP => "Singles & EPs",
            ReleaseKind::Live => "Live",
            ReleaseKind::Compilation => "Compilations",
            ReleaseKind::Soundtrack => "Soundtracks",
            ReleaseKind::Remix => "Remixes",
            ReleaseKind::Other => "Other",
        }
    }

    /// A live compilation is filed as live, and a soundtrack single as a soundtrack, because those are the words
    /// that describe what it sounds like. With no types at all it is an album -- that is what every release was
    /// before tags said otherwise -- unless it holds one song: a lone download of a hit, untyped, sat among the
    /// albums under the song's own name.
    pub fn from_album(album: &Album) -> ReleaseKind {
        let types: std::collections::HashSet<String> =
            album.release_types.iter().flatten().map(|t| t.to_lowercase()).collect();
        if types.contains("live") {
            ReleaseKind::Live
        } else if types.contains("soundtrack") {
            ReleaseKind::Soundtrack
        } else if types.contains("compilation") || album.is_compilation == Some(true) {
            ReleaseKind::Compilation
        } else if types.contains("remix") {
            ReleaseKind::Remix
        } else if types.contains("single") || types.contains("ep") || (types.is_empty() && album.song_count == Some(1))
        {
            ReleaseKind::SingleOrEP
        } else if types.is_empty() || types.contains("album") {
            ReleaseKind::Album
        } else {
            ReleaseKind::Other
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<String>,

    // Every one optional and appended, so a cached album written before they existed still decodes, and a server
    // that predates them simply leaves them nil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_types: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_labels: Option<Vec<NamedItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_compilation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<NamedItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moods: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_release_date: Option<ItemDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<ItemDate>,
}

impl Album {
    pub fn is_favorite(&self) -> bool {
        self.starred.is_some()
    }

    pub fn last_played_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        ServerDate::parse(self.played.as_deref())
    }

    pub fn added_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        ServerDate::parse(self.created.as_deref())
    }

    pub fn kind(&self) -> ReleaseKind {
        ReleaseKind::from_album(self)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling_rate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_count: Option<i64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_gain: Option<ReplayGain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<NamedItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moods: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artists: Option<Vec<ArtistLink>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artists: Option<Vec<ArtistLink>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_artist: Option<String>,
}

impl Song {
    pub fn is_favorite(&self) -> bool {
        self.starred.is_some()
    }

    pub fn last_played_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        ServerDate::parse(self.played.as_deref())
    }

    pub fn album_order(&self) -> i64 {
        self.disc_number.unwrap_or(1) * 1000 + self.track.unwrap_or(0)
    }

    pub fn primary_artist_id(&self) -> Option<&str> {
        self.album_artists
            .as_ref()
            .and_then(|list| list.first())
            .map(|link| link.id.as_str())
            .or(self.artist_id.as_deref())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_image_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MusicFolder {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Genre {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_count: Option<i64>,
}

impl Genre {
    pub fn id(&self) -> &str {
        &self.value
    }
}

// Pushed onto a navigation stack instead of full models: cheap to compare, and a search result can navigate
// without first fetching a complete payload.

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AlbumRef {
    pub id: String,
    pub name: String,
    pub artist: Option<String>,
    pub cover_art: Option<String>,
}

impl AlbumRef {
    pub fn new(id: &str, name: &str, artist: Option<String>, cover_art: Option<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            artist,
            cover_art,
        }
    }

    pub fn from_album(album: &Album) -> Self {
        Self::new(&album.id, &album.name, album.artist.clone(), album.cover_art.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ArtistRef {
    pub id: String,
    pub name: String,
    pub cover_art: Option<String>,
}

impl ArtistRef {
    pub fn new(id: &str, name: &str, cover_art: Option<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            cover_art,
        }
    }

    pub fn from_artist(artist: &Artist) -> Self {
        Self::new(&artist.id, &artist.name, artist.cover_art.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlaylistRef {
    pub id: String,
    pub name: String,
    pub cover_art: Option<String>,
}

impl PlaylistRef {
    pub fn new(id: &str, name: &str, cover_art: Option<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            cover_art,
        }
    }

    pub fn from_playlist(playlist: &Playlist) -> Self {
        Self::new(&playlist.id, &playlist.name, playlist.cover_art.clone())
    }
}

pub fn as_duration(seconds: i64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    format!("{minutes}:{seconds:02}")
}

pub fn as_long_duration(seconds: i64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        format!("{hours} hr {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

pub fn as_file_size(bytes: i64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let sign = if bytes < 0 { "-" } else { "" };
    let mut value = bytes.unsigned_abs() as f64;
    let mut unit = 0usize;
    while value >= 1000.0 && unit + 1 < units.len() {
        value /= 1000.0;
        unit += 1;
    }
    let digits = if unit == 0 {
        0
    } else if value < 10.0 {
        2
    } else if value < 100.0 {
        1
    } else {
        0
    };
    format!("{sign}{value:.digits$} {}", units[unit], digits = digits)
}

/// The track cache's sizes: 1024-based, the way the Settings pane shows them, so a full cache reads as exactly
/// its limit.
pub fn as_cache_size(bytes: i64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let sign = if bytes < 0 { "-" } else { "" };
    let mut value = bytes.unsigned_abs() as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if unit == 0 { 0 } else { 1 };
    format!("{sign}{value:.digits$} {}", units[unit], digits = digits)
}

pub mod test_copy {
    pub fn is_on() -> bool {
        std::env::var("MUSIC_TEST_COPY").as_deref() == Ok("1")
    }
}
