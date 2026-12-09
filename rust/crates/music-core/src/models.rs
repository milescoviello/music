//! The data layer: `App/Core/Models.swift`.
//!
//! Every struct mirrors Swift's `Codable` shapes exactly -- same key names (camelCase),
//! same optional/required split -- so a cache written by one app decodes in the other.
//! Missing keys decode as `None`; unknown keys are ignored. Fields are serialized with
//! `skip_serializing_if` on optionals so a written cache carries no nulls, the way
//! Swift's synthesized encoder emits none.

use serde::{Deserialize, Serialize};

use crate::server_date::ServerDate;
use crate::server_text::ServerText;

/// `getAlbumList2` sort orders. Only the ones the UI offers are listed.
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

/// `{ "name": "Saltbox" }` — the shape OpenSubsonic uses for genres and record labels alike.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NamedItem {
    pub name: String,
}

/// A release date broken into parts, any of which may be missing: plenty of tags carry a
/// year and nothing else.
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
    /// "3 June 1997", "June 1997" or "1997": as much of the date as the tags give.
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

/// An `{ "id", "name" }` pair for one of a track's several credited artists.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArtistLink {
    pub id: String,
    pub name: String,
}

/// Volume normalisation data, read from the file's ReplayGain or R128 tags by the server.
///
/// Decibels relative to the ReplayGain 2.0 reference of −18 LUFS: a loud modern master
/// typically carries a gain around −8, a quiet 1970s pressing something positive.
/// Peaks are linear, 1.0 being full scale.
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
    /// A gain the server applies on top, for formats whose tags are relative to a
    /// different reference (Opus R128). Usually absent or zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_gain: Option<f64>,
}

/// How an artist page groups its releases. Plexamp splits a discography into Albums,
/// Singles & EPs, Live, Compilations and so on; this is the same split, read from the
/// release types the server reports. Case order is the order on the page.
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

    /// The first type that settles it, in precedence order. A live compilation is filed as
    /// live, and a soundtrack single as a soundtrack, because those are the words that
    /// describe what it sounds like. With no types at all it is an album -- that is what
    /// every release was before tags said otherwise -- unless it holds one song: a lone
    /// download of a hit, untyped, sat among the albums under the song's own name.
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
        } else if types.contains("single") || types.contains("ep") {
            ReleaseKind::SingleOrEP
        } else if types.is_empty() && album.song_count == Some(1) {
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

    // OpenSubsonic. Every one optional and appended, so a cached album written before they
    // existed still decodes, and a server that predates them simply leaves them nil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_count: Option<i64>,
    /// ISO timestamp of the last play.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<i64>,
    /// When it was added to the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// MusicBrainz release types, lowercased by Navidrome: "album", "single", "ep",
    /// "compilation", "live", "soundtrack", "remix"… What lets an artist page split
    /// Albums from Singles & EPs the way Plexamp does.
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

/// The server's copy of a song. Field order matters only for `Debug` output; the JSON
/// shapes are what the tests and the caches pin.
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
    /// Present on OpenSubsonic servers. Together these are what turns a bare "FLAC"
    /// badge into "FLAC 24/96", which is the readout that actually answers "is this
    /// lossless".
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

    // OpenSubsonic, optional and appended for the same reason as on `Album`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_gain: Option<ReplayGain>,
    /// ISO timestamp of the last play.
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
    /// Every credited track artist, where `artist` is one display string.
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

    /// Stable sort key that keeps multi-disc albums in playing order.
    pub fn album_order(&self) -> i64 {
        self.disc_number.unwrap_or(1) * 1000 + self.track.unwrap_or(0)
    }

    /// The album artist when the server says who that is, else the track artist. What
    /// "same artist" means for a DJ or a mix: a guest verse should not count as a new
    /// artist.
    pub fn primary_artist_id(&self) -> Option<&str> {
        self.album_artists
            .as_ref()
            .and_then(|list| list.first())
            .map(|link| link.id.as_str())
            .or(self.artist_id.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    /// True for a smart playlist, which fills itself, and for someone else's: the server
    /// refuses additions to both.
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

// MARK: - Lightweight navigation references
//
// Pushed onto a navigation stack instead of full models: cheap to compare, and a search
// result can navigate without first fetching a complete payload.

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

// MARK: - Envelope payloads
//
// Every list field stays optional with an empty-slice accessor: Navidrome omits the key
// entirely rather than returning an empty array when there are no results.

/// The key a Subsonic response nests its payload under, so the envelope decoder can
/// reach through one generic layer instead of every model spelling out a wrapper.
pub trait PayloadKeyed: serde::de::DeserializeOwned {
    const PAYLOAD_KEY: &'static str;
}

/// Reach through the envelope: `{"albumList2": [...]}` becomes the payload itself.
pub fn decode_payload<T: PayloadKeyed>(json: &serde_json::Value) -> Result<T, String> {
    let payload = json
        .get(T::PAYLOAD_KEY)
        .ok_or_else(|| format!("missing payload key `{}`", T::PAYLOAD_KEY))?;
    serde_json::from_value(payload.clone()).map_err(|e| e.to_string())
}

/// The payload *is* the model (e.g. `{"song": {...}}`): the envelope consumed the key and
/// this decodes from the same object.
pub fn decode_payload_object<T: serde::de::DeserializeOwned>(json: &serde_json::Value, key: &str) -> Result<T, String> {
    let payload = json.get(key).ok_or_else(|| format!("missing payload key `{key}`"))?;
    serde_json::from_value(payload.clone()).map_err(|e| e.to_string())
}

macro_rules! payload_struct {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? } => $key:expr) => {
        #[derive(Debug, Clone, PartialEq, serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub struct $name { $(#[serde(default)] pub $field: $ty),* }
        impl PayloadKeyed for $name { const PAYLOAD_KEY: &'static str = $key; }
    };
}

payload_struct!(MusicFolders { music_folder: Option<Vec<MusicFolder>> } => "musicFolders");
payload_struct!(AlbumList2 { album: Option<Vec<Album>> } => "albumList2");
payload_struct!(ArtistsRoot { index: Option<Vec<ArtistIndex>> } => "artists");
payload_struct!(TopSongs { song: Option<Vec<Song>> } => "topSongs");
payload_struct!(Playlists { playlist: Option<Vec<Playlist>> } => "playlists");
payload_struct!(Genres { genre: Option<Vec<Genre>> } => "genres");
payload_struct!(SongsByGenre { song: Option<Vec<Song>> } => "songsByGenre");
payload_struct!(RandomSongs { song: Option<Vec<Song>> } => "randomSongs");
payload_struct!(SimilarSongs { song: Option<Vec<Song>> } => "similarSongs2");
payload_struct!(BookmarkList { bookmark: Option<Vec<Bookmark>> } => "bookmarks");
payload_struct!(LyricsList { structured_lyrics: Option<Vec<StructuredLyrics>> } => "lyricsList");

// Note: payload keys that are not the struct's own field names use explicit serde renames.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct MusicDirectory {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub child: Option<Vec<DirectoryChild>>,
}

impl PayloadKeyed for MusicDirectory {
    const PAYLOAD_KEY: &'static str = "directory";
}

impl MusicDirectory {
    pub fn folders(&self) -> Vec<&DirectoryChild> {
        self.child.iter().flatten().filter(|child| child.is_dir).collect()
    }

    pub fn songs(&self) -> Vec<Song> {
        let mut songs: Vec<Song> = self
            .child
            .iter()
            .flatten()
            .filter(|child| !child.is_dir)
            .map(|child| child.song.clone())
            .collect();
        songs.sort_by_key(|song| song.album_order());
        songs
    }
}

/// A folder entry: a subfolder or a file. Both carry a song's fields — a subfolder its
/// title and cover — so the entry is decoded as a song plus the one flag that tells them
/// apart.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct DirectoryChild {
    #[serde(default, rename = "isDir")]
    pub is_dir: bool,
    #[serde(flatten)]
    pub song: Song,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Deserialize, serde::Serialize)]
pub struct ArtistIndex {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<Vec<Artist>>,
}

impl ArtistIndex {
    pub fn id(&self) -> &str {
        &self.name
    }

    pub fn artists(&self) -> &[Artist] {
        self.artist.as_deref().unwrap_or(&[])
    }
}

/// `getIndexes`: the library's top-level folders, by letter. The same shape as the
/// artist index, which is what a top-level folder was in the original Subsonic.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct FolderIndexes {
    pub index: Option<Vec<ArtistIndex>>,
}

impl PayloadKeyed for FolderIndexes {
    const PAYLOAD_KEY: &'static str = "indexes";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<Vec<Song>>,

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

impl PayloadKeyed for AlbumDetail {
    const PAYLOAD_KEY: &'static str = "album";
}

impl AlbumDetail {
    pub fn songs(&self) -> Vec<Song> {
        let mut songs: Vec<Song> = self.song.clone().unwrap_or_default();
        songs.sort_by_key(|song| song.album_order());
        songs
    }

    pub fn is_favorite(&self) -> bool {
        self.starred.is_some()
    }

    pub fn has_multiple_discs(&self) -> bool {
        let discs: std::collections::HashSet<i64> =
            self.songs().iter().map(|song| song.disc_number.unwrap_or(1)).collect();
        discs.len() > 1
    }

    /// The list-row form of this album, for anything that only takes an `Album`.
    pub fn summary(&self) -> Album {
        Album {
            id: self.id.clone(),
            name: self.name.clone(),
            artist: self.artist.clone(),
            artist_id: self.artist_id.clone(),
            cover_art: self.cover_art.clone(),
            song_count: self.song_count,
            duration: self.duration,
            year: self.year,
            genre: self.genre.clone(),
            starred: self.starred.clone(),
            play_count: self.play_count,
            played: self.played.clone(),
            user_rating: self.user_rating,
            created: self.created.clone(),
            release_types: self.release_types.clone(),
            record_labels: self.record_labels.clone(),
            is_compilation: self.is_compilation,
            genres: self.genres.clone(),
            moods: self.moods.clone(),
            original_release_date: self.original_release_date.clone(),
            release_date: self.release_date.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_image_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<Vec<Album>>,
}

impl PayloadKeyed for ArtistDetail {
    const PAYLOAD_KEY: &'static str = "artist";
}

impl ArtistDetail {
    /// Newest first: for an artist you almost always want the latest release.
    pub fn albums(&self) -> Vec<Album> {
        let mut albums = self.album.clone().unwrap_or_default();
        albums.sort_by(|a, b| b.year.unwrap_or(0).cmp(&a.year.unwrap_or(0)));
        albums
    }

    pub fn is_favorite(&self) -> bool {
        self.starred.is_some()
    }
}

/// `getArtistInfo2`. Everything here comes from the server's metadata agents (Last.fm,
/// Spotify) and is empty on a server without them configured — which is a normal state,
/// not an error, so every field is optional and the page shows what there is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biography: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_brainz_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fm_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_image_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similar_artist: Option<Vec<Artist>>,
}

impl PayloadKeyed for ArtistInfo {
    const PAYLOAD_KEY: &'static str = "artistInfo2";
}

impl ArtistInfo {
    pub fn similar_artists(&self) -> &[Artist] {
        self.similar_artist.as_deref().unwrap_or(&[])
    }

    pub fn plain_biography(&self) -> Option<String> {
        ServerText::plain(self.biography.as_deref())
    }
}

/// `getAlbumInfo2`: Plexamp's "Album Review", when the server's agents have one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_brainz_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fm_url: Option<String>,
}

impl PayloadKeyed for AlbumInfo {
    const PAYLOAD_KEY: &'static str = "albumInfo";
}

impl AlbumInfo {
    pub fn plain_notes(&self) -> Option<String> {
        ServerText::plain(self.notes.as_deref())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetail {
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
    pub entry: Option<Vec<Song>>,
}

impl PayloadKeyed for PlaylistDetail {
    const PAYLOAD_KEY: &'static str = "playlist";
}

impl PlaylistDetail {
    /// Playlist order is the server's order -- never re-sorted.
    pub fn songs(&self) -> &[Song] {
        self.entry.as_deref().unwrap_or(&[])
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult3 {
    #[serde(default)]
    pub artist: Option<Vec<Artist>>,
    #[serde(default)]
    pub album: Option<Vec<Album>>,
    #[serde(default)]
    pub song: Option<Vec<Song>>,
}

impl PayloadKeyed for SearchResult3 {
    const PAYLOAD_KEY: &'static str = "searchResult3";
}

impl SearchResult3 {
    pub fn artists(&self) -> &[Artist] {
        self.artist.as_deref().unwrap_or(&[])
    }
    pub fn albums(&self) -> &[Album] {
        self.album.as_deref().unwrap_or(&[])
    }
    pub fn songs(&self) -> &[Song] {
        self.song.as_deref().unwrap_or(&[])
    }
    pub fn is_empty(&self) -> bool {
        self.artists().is_empty() && self.albums().is_empty() && self.songs().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Starred2 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<Vec<Song>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<Vec<Album>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<Vec<Artist>>,
}

impl PayloadKeyed for Starred2 {
    const PAYLOAD_KEY: &'static str = "starred2";
}

impl Starred2 {
    pub fn songs(&self) -> &[Song] {
        self.song.as_deref().unwrap_or(&[])
    }
    pub fn albums(&self) -> &[Album] {
        self.album.as_deref().unwrap_or(&[])
    }
    pub fn artists(&self) -> &[Artist] {
        self.artist.as_deref().unwrap_or(&[])
    }
}

// MARK: - Lyrics

/// Decoded tolerantly on purpose: the songLyrics v2 extension may add word-level
/// timing fields, and unknown keys must not break decoding. Encodable too, because
/// lyrics are cached to disk alongside downloaded audio.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredLyrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// Milliseconds, applied to every line in this set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<i64>,
    pub synced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Vec<LyricLine>>,
}

impl StructuredLyrics {
    pub fn lines(&self) -> &[LyricLine] {
        self.line.as_deref().unwrap_or(&[])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    /// Milliseconds from the start of the track. Absent on unsynced lyrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    pub value: String,
}

/// The server's copy of the play queue, shared by every client on this account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Vec<Song>>,
    /// Song id of the track that was playing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// Milliseconds into `current`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<i64>,
    /// ISO timestamp of the last save, used to decide whose queue is newer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    /// The `c=` client name that saved it. Ours is skipped, so the app never adopts
    /// its own save back over a queue the user has since changed locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<String>,
}

impl PayloadKeyed for SavedQueue {
    const PAYLOAD_KEY: &'static str = "playQueue";
}

impl SavedQueue {
    pub fn songs(&self) -> &[Song] {
        self.entry.as_deref().unwrap_or(&[])
    }

    pub fn changed_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        ServerDate::parse(self.changed.as_deref())
    }
}

/// A track another client is playing right now. The song fields are inlined by the
/// server rather than nested, so this repeats them rather than embedding a `Song`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    /// Which client, e.g. "Feishin" or "Music".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Minutes since it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes_ago: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingList {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Vec<NowPlayingEntry>>,
}

impl PayloadKeyed for NowPlayingList {
    const PAYLOAD_KEY: &'static str = "nowPlaying";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStatus {
    pub scanning: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_time: Option<i64>,
}

impl PayloadKeyed for ScanStatus {
    const PAYLOAD_KEY: &'static str = "scanStatus";
}

impl ScanStatus {
    pub fn last_scan_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        ServerDate::parse(self.last_scan.as_deref())
    }
}

/// A per-track resume position.
///
/// **Not** `savePlayQueue`, which stores one position for the whole queue and is how this
/// app and desktop Feishin share a session. A bookmark is per song, survives the queue
/// being replaced, and is what a two-hour live set or a DJ mix needs. Don't merge them.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub entry: Song,
    /// Milliseconds — the unit `savePlayQueue` uses, not the seconds `scrobble` wants.
    pub position: i64,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub changed: Option<String>,
}

impl Bookmark {
    pub fn id(&self) -> &str {
        &self.entry.id
    }

    pub fn seconds(&self) -> f64 {
        self.position as f64 / 1_000.0
    }
}

// MARK: - Formatting

/// Seconds as `m:ss`.
pub fn as_duration(seconds: i64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    format!("{minutes}:{seconds:02}")
}

/// Seconds as a human total, e.g. `1 hr 23 min` or `47 min`.
pub fn as_long_duration(seconds: i64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        format!("{hours} hr {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

/// Byte counts the way `ByteCountFormatter.countStyle = .file` does: thousands,
/// "1.07 GB" for a gigabyte.
pub fn as_file_size(bytes: i64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let sign = if bytes < 0 { "-" } else { "" };
    let mut value = bytes.unsigned_abs() as f64;
    let mut unit = 0usize;
    while value >= 1000.0 && unit + 1 < units.len() {
        value /= 1000.0;
        unit += 1;
    }
    // Two decimals under ten, one under a hundred, none above (as Foundation does).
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

/// The track cache's sizes: 1024-based, the way the Settings pane shows them, so a full
/// cache reads as exactly its limit.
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

/// `TestCopy`: a copy of the app run to check it (`MUSIC_TEST_COPY=1`: the the server sandbox,
/// the test laptop) keeps its hands off what the real devices share.
pub mod test_copy {
    pub fn is_on() -> bool {
        std::env::var("MUSIC_TEST_COPY").as_deref() == Ok("1")
    }
}
