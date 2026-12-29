use serde::{Deserialize, Serialize};

use super::*;
use crate::server_text::ServerText;

pub trait PayloadKeyed: serde::de::DeserializeOwned {
    const PAYLOAD_KEY: &'static str;
}

pub fn decode_payload<T: PayloadKeyed>(json: &serde_json::Value) -> Result<T, String> {
    let payload = json
        .get(T::PAYLOAD_KEY)
        .ok_or_else(|| format!("missing payload key `{}`", T::PAYLOAD_KEY))?;
    serde_json::from_value(payload.clone()).map_err(|e| e.to_string())
}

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
    pub fn albums(&self) -> Vec<Album> {
        let mut albums = self.album.clone().unwrap_or_default();
        albums.sort_by_key(|album| std::cmp::Reverse(album.year.unwrap_or(0)));
        albums
    }

    pub fn is_favorite(&self) -> bool {
        self.starred.is_some()
    }
}

/// Everything here comes from the server's metadata agents (Last.fm, Spotify) and is empty on a server without
/// them configured — which is a normal state, not an error, so every field is optional and the page shows what
/// there is.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_order: Option<Vec<String>>,
}

impl PayloadKeyed for PlaylistDetail {
    const PAYLOAD_KEY: &'static str = "playlist";
}

impl PlaylistDetail {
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

/// Decoded tolerantly on purpose: the songLyrics v2 extension may add word-level timing fields, and unknown keys
/// must not break decoding. Encodable too, because lyrics are cached to disk alongside downloaded audio.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredLyrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Vec<Song>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    /// Ours is skipped, so the app never adopts its own save back over a queue the user has since changed
    /// locally.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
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

/// A bookmark is per song, survives the queue being replaced, and is what a two-hour live set or a DJ mix needs.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub entry: Song,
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
