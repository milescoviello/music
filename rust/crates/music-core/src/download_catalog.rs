//! Which songs are on this device, and where. (Swift: `DownloadCatalog`, `DownloadQuality`,
//! `DownloadCatalogStore`.)
//!
//! One JSON file, `catalog.json`, in the shape Swift's `Codable` wrote it (dates as seconds
//! since 2001), so the Rust app opens the downloads the Swift app made. `entries` are files
//! on disk; `pending` are asked for and not yet here. Each song can belong to several
//! downloaded albums or playlists at once (`memberships_`): removing one playlist's download
//! keeps a song another downloaded playlist still has.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::models::{Album, Song};
use crate::paths::Paths;

/// Seconds since 2001-01-01: how Foundation's JSONEncoder writes a `Date` by default.
/// A whole number of seconds is written without a fraction, as Foundation does, so files
/// the Rust app saves read back byte for byte like the Swift app's.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Deserialize, Default)]
#[serde(transparent)]
pub struct SwiftDate(pub f64);

impl Serialize for SwiftDate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 && self.0.abs() < 9.0e15 {
            serializer.serialize_i64(self.0 as i64)
        } else {
            serializer.serialize_f64(self.0)
        }
    }
}

/// Seconds between 1970-01-01 and 2001-01-01.
pub const REFERENCE_OFFSET: f64 = 978_307_200.0;

impl SwiftDate {
    pub fn now() -> Self {
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        SwiftDate(unix - REFERENCE_OFFSET)
    }

    pub fn unix(self) -> f64 {
        self.0 + REFERENCE_OFFSET
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DownloadQuality {
    #[default]
    Original,
    High,
    Standard,
    Small,
}

impl DownloadQuality {
    pub const ALL: [DownloadQuality; 4] = [Self::Original, Self::High, Self::Standard, Self::Small];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::High => "high",
            Self::Standard => "standard",
            Self::Small => "small",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.raw() == raw)
    }

    pub fn max_bit_rate(self) -> Option<i64> {
        match self {
            Self::Original => None,
            Self::High => Some(320),
            Self::Standard => Some(256),
            Self::Small => Some(128),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::High => "High",
            Self::Standard => "Standard",
            Self::Small => "Small",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Original => "Lossless, as stored on the server",
            Self::High => "320 kbps MP3",
            Self::Standard => "256 kbps MP3",
            Self::Small => "128 kbps MP3",
        }
    }

    pub fn estimated_bytes(self, song: &Song) -> i64 {
        match self.max_bit_rate() {
            None => song.size.unwrap_or(0),
            Some(kbps) => song.duration.unwrap_or(0) * kbps * 1_000 / 8,
        }
    }
}

/// A downloaded album or playlist a song belongs to; the empty id is "downloaded on its own".
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Membership {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Membership {
    pub fn own() -> Self {
        Membership {
            id: String::new(),
            name: None,
        }
    }

    pub fn is_own(&self) -> bool {
        self.id.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub song: Song,
    pub filename: String,
    pub byte_count: i64,
    pub added_at: SwiftDate,
    #[serde(rename = "groupID", default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_raw: Option<String>,
    #[serde(rename = "memberships_", default, skip_serializing_if = "Option::is_none")]
    pub memberships_stored: Option<Vec<Membership>>,
}

impl Entry {
    pub fn quality(&self) -> DownloadQuality {
        self.quality_raw
            .as_deref()
            .and_then(DownloadQuality::from_raw)
            .unwrap_or_default()
    }

    pub fn path(&self, paths: &Paths) -> PathBuf {
        paths.media.join(&self.filename)
    }

    /// Every group it was downloaded as; older catalogs knew one group, or none (its own).
    pub fn memberships(&self) -> Vec<Membership> {
        self.memberships_stored.clone().unwrap_or_else(|| {
            vec![match &self.group_id {
                Some(id) => Membership {
                    id: id.clone(),
                    name: self.group_name.clone(),
                },
                None => Membership::own(),
            }]
        })
    }

    pub fn set_memberships(&mut self, memberships: Vec<Membership>) {
        let first = memberships.iter().find(|m| !m.is_own()).cloned();
        self.group_id = first.as_ref().map(|m| m.id.clone());
        self.group_name = first.and_then(|m| m.name);
        self.memberships_stored = Some(memberships);
    }

    /// A member of `group_id`: downloaded as it, or on its own as part of its album.
    pub fn is_member_of(&self, group_id: &str) -> bool {
        self.memberships()
            .iter()
            .any(|m| m.id == group_id || (m.is_own() && self.song.album_id.as_deref() == Some(group_id)))
    }

    pub fn leaving(&self, group_id: &str) -> Option<Entry> {
        let rest: Vec<Membership> = self
            .memberships()
            .into_iter()
            .filter(|m| !(m.id == group_id || (m.is_own() && self.song.album_id.as_deref() == Some(group_id))))
            .collect();
        if rest.is_empty() {
            return None;
        }
        let mut entry = self.clone();
        entry.set_memberships(rest);
        Some(entry)
    }

    pub fn joining(&self, membership: Membership) -> Entry {
        let current = self.memberships();
        if current.iter().any(|m| m.id == membership.id) {
            return self.clone();
        }
        let mut entry = self.clone();
        entry.set_memberships(current.into_iter().chain(std::iter::once(membership)).collect());
        entry
    }
}

/// How a collection's download looks: off, under way (with how far), or all here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CollectionState {
    None,
    Working(f64),
    Complete,
}

impl CollectionState {
    pub fn is_on(self) -> bool {
        self != CollectionState::None
    }
}

pub const CURRENT_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadCatalog {
    pub version: i64,
    #[serde(default)]
    pub entries: BTreeMap<String, Entry>,
    #[serde(default)]
    pub pending: BTreeMap<String, Entry>,
}

impl Default for DownloadCatalog {
    fn default() -> Self {
        DownloadCatalog {
            version: CURRENT_VERSION,
            entries: BTreeMap::new(),
            pending: BTreeMap::new(),
        }
    }
}

impl DownloadCatalog {
    pub fn total_bytes(&self) -> i64 {
        self.entries.values().map(|e| e.byte_count).sum()
    }

    pub fn song_ids_downloaded_as(&self, group_id: &str) -> Vec<String> {
        self.entries
            .values()
            .chain(self.pending.values())
            .filter(|e| e.is_member_of(group_id))
            .map(|e| e.song.id.clone())
            .collect()
    }

    /// Takes `group_id` off its songs (or only off `song_ids`); a song in no other group goes.
    pub fn leave(&mut self, group_id: &str, song_ids: Option<&HashSet<String>>) -> (Vec<Entry>, Vec<Entry>) {
        fn sweep(
            table: &mut BTreeMap<String, Entry>,
            group_id: &str,
            song_ids: Option<&HashSet<String>>,
        ) -> Vec<Entry> {
            let mut gone = Vec::new();
            let ids: Vec<String> = table.keys().cloned().collect();
            for id in ids {
                let entry = &table[&id];
                if !entry.is_member_of(group_id) || !song_ids.is_none_or(|s| s.contains(&id)) {
                    continue;
                }
                match entry.leaving(group_id) {
                    Some(staying) => {
                        table.insert(id, staying);
                    }
                    None => {
                        if let Some(e) = table.remove(&id) {
                            gone.push(e);
                        }
                    }
                }
            }
            gone
        }
        let finished = sweep(&mut self.entries, group_id, song_ids);
        let waiting = sweep(&mut self.pending, group_id, song_ids);
        (finished, waiting)
    }

    pub fn join(&mut self, song_ids: &[String], membership: &Membership) -> bool {
        let mut changed = false;
        for id in song_ids {
            for table in [&mut self.entries, &mut self.pending] {
                if let Some(entry) = table.get(id) {
                    let joined = entry.joining(membership.clone());
                    if joined.memberships() != entry.memberships() {
                        table.insert(id.clone(), joined);
                        changed = true;
                    }
                    break;
                }
            }
        }
        changed
    }

    pub fn group_ids(&self) -> HashSet<String> {
        self.entries
            .values()
            .chain(self.pending.values())
            .flat_map(|e| e.memberships())
            .filter(|m| !m.is_own())
            .map(|m| m.id)
            .collect()
    }

    /// Albums with any song downloaded, newest first, counting the songs here.
    pub fn downloaded_albums(&self) -> Vec<Album> {
        let mut by_album: HashMap<String, (Album, f64, i64)> = HashMap::new();
        for entry in self.entries.values() {
            let song = &entry.song;
            let id = song
                .album_id
                .clone()
                .unwrap_or_else(|| format!("album-{}", song.album.clone().unwrap_or_else(|| song.id.clone())));
            match by_album.get_mut(&id) {
                Some(existing) => {
                    existing.2 += 1;
                    existing.1 = existing.1.max(entry.added_at.0);
                }
                None => {
                    let album = Album {
                        id: id.clone(),
                        name: song.album.clone().unwrap_or_else(|| "Unknown Album".into()),
                        artist: song.artist.clone(),
                        cover_art: song.cover_art.clone(),
                        song_count: Some(1),
                        year: song.year,
                        ..Default::default()
                    };
                    by_album.insert(id, (album, entry.added_at.0, 1));
                }
            }
        }
        let mut albums: Vec<(Album, f64, i64)> = by_album.into_values().collect();
        albums.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        albums
            .into_iter()
            .map(|(mut album, _, count)| {
                album.song_count = Some(count);
                album
            })
            .collect()
    }

    /// Bytes per second of this library's originals, for estimates; 1 MB/s until there is
    /// enough downloaded to measure.
    pub fn measured_bytes_per_second(&self) -> f64 {
        let (mut bytes, mut seconds) = (0.0, 0.0);
        for entry in self
            .entries
            .values()
            .filter(|e| e.quality() == DownloadQuality::Original)
        {
            if let Some(d) = entry.song.duration.filter(|d| *d > 0) {
                if entry.byte_count > 0 {
                    bytes += entry.byte_count as f64;
                    seconds += d as f64;
                }
            }
        }
        if seconds > 60.0 { bytes / seconds } else { 1_000_000.0 }
    }

    pub fn collection_state(
        &self,
        song_ids: &[String],
        group_id: &str,
        progress: &HashMap<String, f64>,
        asked: bool,
    ) -> CollectionState {
        if song_ids.is_empty() {
            return CollectionState::None;
        }
        let is_own = asked
            || song_ids.iter().any(|id| {
                self.entries
                    .get(id)
                    .or(self.pending.get(id))
                    .is_some_and(|e| e.is_member_of(group_id))
            });
        if !is_own {
            return CollectionState::None;
        }
        let (mut downloaded, mut arriving, mut transferred) = (0usize, 0usize, 0.0);
        for id in song_ids {
            if self.entries.contains_key(id) {
                downloaded += 1;
            } else if let Some(fraction) = progress.get(id) {
                arriving += 1;
                transferred += fraction;
            } else if self.pending.contains_key(id) {
                arriving += 1;
            }
        }
        if arriving > 0 {
            // Across the whole collection, counting the songs already here, so the ring never
            // jumps backwards at every song.
            return CollectionState::Working((downloaded as f64 + transferred) / song_ids.len() as f64);
        }
        if downloaded == song_ids.len() {
            CollectionState::Complete
        } else {
            CollectionState::None
        }
    }
}

/// The catalog on disk: loaded once, written after each change (a finished download after a
/// second, so a burst of completions is one write).
pub struct DownloadCatalogStore {
    pub paths: Paths,
    catalog: DownloadCatalog,
    loaded: bool,
    dirty_since: Option<std::time::Instant>,
}

impl DownloadCatalogStore {
    pub fn new(paths: Paths) -> Self {
        DownloadCatalogStore {
            paths,
            catalog: DownloadCatalog::default(),
            loaded: false,
            dirty_since: None,
        }
    }

    pub fn load(&mut self) -> &DownloadCatalog {
        if !self.loaded {
            self.loaded = true;
            self.catalog = std::fs::read(&self.paths.catalog)
                .ok()
                .and_then(|data| serde_json::from_slice::<DownloadCatalog>(&data).ok())
                .filter(|c| c.version == CURRENT_VERSION)
                .unwrap_or_default();
        }
        &self.catalog
    }

    pub fn catalog(&mut self) -> &DownloadCatalog {
        self.load()
    }

    fn save(&mut self) {
        self.dirty_since = None;
        if let Some(dir) = self.paths.catalog.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let temporary = self.paths.catalog.with_extension("json.new");
        if let Ok(data) = serde_json::to_vec(&self.catalog) {
            if std::fs::write(&temporary, data).is_ok() {
                let _ = std::fs::rename(&temporary, &self.paths.catalog);
            }
        }
    }

    /// Writes a change made with `save_soon`, once a second has passed. Called by the owner's
    /// loop; also on quit.
    pub fn flush(&mut self, force: bool) {
        if let Some(since) = self.dirty_since {
            if force || since.elapsed() >= std::time::Duration::from_secs(1) {
                self.save();
            }
        }
    }

    fn save_soon(&mut self) {
        if self.dirty_since.is_none() {
            self.dirty_since = Some(std::time::Instant::now());
        }
    }

    pub fn mark_pending(&mut self, entries: Vec<Entry>) {
        self.load();
        for entry in entries {
            self.catalog.pending.insert(entry.song.id.clone(), entry);
        }
        self.save();
    }

    pub fn complete(&mut self, song_id: &str, byte_count: i64) {
        self.load();
        if let Some(mut entry) = self.catalog.pending.remove(song_id) {
            entry.byte_count = byte_count;
            entry.added_at = SwiftDate::now();
            self.catalog.entries.insert(song_id.to_string(), entry);
            self.save_soon();
        }
    }

    pub fn cancel_pending(&mut self, song_id: &str) {
        self.load();
        self.catalog.pending.remove(song_id);
        self.save();
    }

    fn remove_kept_lyrics(&self, song_id: &str) {
        for file in self.paths.kept_lyrics_files(song_id) {
            let _ = std::fs::remove_file(file);
        }
    }

    pub fn remove(&mut self, song_ids: &[String]) {
        self.load();
        for id in song_ids {
            if let Some(entry) = self.catalog.entries.remove(id) {
                let _ = std::fs::remove_file(entry.path(&self.paths));
            }
            self.catalog.pending.remove(id);
            self.remove_kept_lyrics(id);
        }
        self.save();
    }

    pub fn join(&mut self, song_ids: &[String], membership: &Membership) {
        self.load();
        if self.catalog.join(song_ids, membership) {
            self.save();
        }
    }

    /// Takes a group off; returns the songs that went (their files deleted).
    pub fn leave(&mut self, group_id: &str, song_ids: Option<&HashSet<String>>) -> Vec<String> {
        self.load();
        let (finished, waiting) = self.catalog.leave(group_id, song_ids);
        for entry in &finished {
            let _ = std::fs::remove_file(entry.path(&self.paths));
        }
        for entry in finished.iter().chain(waiting.iter()) {
            self.remove_kept_lyrics(&entry.song.id);
        }
        self.save();
        finished
            .iter()
            .chain(waiting.iter())
            .map(|e| e.song.id.clone())
            .collect()
    }

    pub fn remove_all(&mut self) {
        self.load();
        self.catalog = DownloadCatalog::default();
        self.save();
        for dir in [&self.paths.media, &self.paths.incoming, &self.paths.lyrics] {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if entry.file_type().is_ok_and(|t| t.is_file()) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
    }

    /// A server error saved as a track (a small JSON or HTML body): it would "play" as silence.
    pub fn is_error_body(path: &Path) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if meta.len() >= 8_192 {
            return false;
        }
        let Ok(bytes) = std::fs::read(path) else { return false };
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64)])
            .trim()
            .to_string();
        head.starts_with('{') || head.starts_with('<')
    }

    /// Makes the catalog match the disk: entries whose file is gone or an error body go;
    /// pending songs whose file arrived are promoted; staged files are cleared.
    pub fn reconcile(&mut self) {
        self.load();
        let mut changed = false;
        let ids: Vec<String> = self.catalog.entries.keys().cloned().collect();
        for id in ids {
            let path = self.catalog.entries[&id].path(&self.paths);
            if !path.exists() {
                self.catalog.entries.remove(&id);
                changed = true;
            } else if Self::is_error_body(&path) {
                let _ = std::fs::remove_file(&path);
                self.catalog.entries.remove(&id);
                changed = true;
            }
        }
        let pending: Vec<String> = self.catalog.pending.keys().cloned().collect();
        for id in pending {
            let path = self.catalog.pending[&id].path(&self.paths);
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size == 0 {
                continue;
            }
            if let Some(mut entry) = self.catalog.pending.remove(&id) {
                entry.byte_count = size as i64;
                entry.added_at = SwiftDate::now();
                self.catalog.entries.insert(id, entry);
                changed = true;
            }
        }
        if let Ok(staged) = std::fs::read_dir(&self.paths.incoming) {
            for file in staged.flatten() {
                let _ = std::fs::remove_file(file.path());
            }
        }
        if changed {
            self.save();
        }
    }

    /// Files in the media folder the catalog does not know: `<songID>.<ext>`.
    pub fn untracked_media(&mut self) -> Vec<(String, PathBuf)> {
        self.load();
        let known: HashSet<&String> = self
            .catalog
            .entries
            .values()
            .chain(self.catalog.pending.values())
            .map(|e| &e.filename)
            .collect();
        let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&self.paths.media)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| {
                let path = e.path();
                let name = path.file_name()?.to_string_lossy().into_owned();
                let ext = path.extension()?.to_string_lossy().into_owned();
                if ext.is_empty() || known.contains(&name) {
                    return None;
                }
                let id = path.file_stem()?.to_string_lossy().into_owned();
                (!id.is_empty()).then_some((id, path))
            })
            .collect();
        found.sort();
        found
    }

    /// Adopts a file found on disk for `song`; its quality guessed from its suffix and size.
    pub fn adopt(&mut self, song: &Song, file: &Path) {
        self.load();
        if self.catalog.entries.contains_key(&song.id) || self.catalog.pending.contains_key(&song.id) {
            return;
        }
        if Self::is_error_body(file) {
            let _ = std::fs::remove_file(file);
            return;
        }
        let size = std::fs::metadata(file).map(|m| m.len() as i64).unwrap_or(0);
        if size <= 0 {
            return;
        }
        let ext = file
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let quality = if ext == song.suffix.clone().unwrap_or_default().to_lowercase() {
            DownloadQuality::Original
        } else {
            DownloadQuality::ALL
                .into_iter()
                .filter(|q| *q != DownloadQuality::Original)
                .min_by_key(|q| (q.estimated_bytes(song) - size).abs())
                .unwrap_or(DownloadQuality::Standard)
        };
        self.catalog.entries.insert(
            song.id.clone(),
            Entry {
                song: song.clone(),
                filename: file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                byte_count: size,
                added_at: SwiftDate::now(),
                group_id: None,
                group_name: None,
                quality_raw: Some(quality.raw().into()),
                memberships_stored: None,
            },
        );
        self.save();
    }

    /// The file of a downloaded song, when it is here.
    pub fn local_path(&mut self, song_id: &str) -> Option<PathBuf> {
        self.load();
        self.catalog.entries.get(song_id).map(|e| e.path(&self.paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One entry in the shape the Swift app wrote, every song key the real catalog has.
    const SWIFT_ENTRY: &str = r#"{"version":1,"pending":{},"entries":{"s1":{"song":{"id":"s1","title":"Song A","album":"Test Album","albumId":"al1","artist":"Test Artist","artistId":"ar1","artists":[{"id":"ar1","name":"Test Artist"}],"albumArtists":[{"id":"ar1","name":"Test Artist"}],"displayArtist":"Test Artist","coverArt":"al-al1","duration":201,"track":3,"discNumber":1,"year":2001,"genre":"Rock","genres":[{"name":"Rock"}],"moods":["calm"],"size":24000000,"suffix":"flac","contentType":"audio/flac","bitRate":955,"bitDepth":16,"samplingRate":44100,"channelCount":2,"playCount":12,"played":"2026-12-01T10:00:00Z","created":"2025-01-02T03:04:05Z","bpm":120,"comment":"x","replayGain":{"trackGain":-6.5,"albumGain":-6.1,"trackPeak":0.99,"albumPeak":1.0}},"filename":"s1.flac","byteCount":24000000,"addedAt":816970760.0867941,"groupID":"pl1","groupName":"A Playlist","qualityRaw":"original","memberships_":[{"id":"pl1","name":"A Playlist"},{"id":""}]}}}"#;

    #[test]
    fn the_swift_catalog_round_trips_every_key() {
        let catalog: DownloadCatalog = serde_json::from_str(SWIFT_ENTRY).unwrap();
        let again = serde_json::to_value(&catalog).unwrap();
        let original: serde_json::Value = serde_json::from_str(SWIFT_ENTRY).unwrap();
        let song_keys = |v: &serde_json::Value| -> Vec<String> {
            let mut k: Vec<String> = v["entries"]["s1"]["song"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            k.sort();
            k
        };
        assert_eq!(song_keys(&again), song_keys(&original), "every song key survives");
        assert_eq!(again["entries"]["s1"]["addedAt"], original["entries"]["s1"]["addedAt"]);
        assert_eq!(
            again["entries"]["s1"]["memberships_"],
            original["entries"]["s1"]["memberships_"]
        );
        let entry = &catalog.entries["s1"];
        assert!(entry.is_member_of("pl1"));
        assert!(entry.is_member_of("al1"), "on its own as part of its album");
    }

    #[test]
    fn leaving_one_playlist_keeps_songs_another_still_has() {
        let mut catalog: DownloadCatalog = serde_json::from_str(SWIFT_ENTRY).unwrap();
        let (gone, _) = catalog.leave("pl1", None);
        assert!(gone.is_empty(), "still downloaded on its own");
        let (gone, _) = catalog.leave("al1", None);
        assert_eq!(gone.len(), 1);
        assert!(catalog.entries.is_empty());
    }

    #[test]
    fn collection_progress_counts_what_is_here() {
        let catalog: DownloadCatalog = serde_json::from_str(SWIFT_ENTRY).unwrap();
        let ids = vec!["s1".to_string(), "s2".to_string()];
        let mut progress = HashMap::new();
        progress.insert("s2".to_string(), 0.5);
        assert_eq!(
            catalog.collection_state(&ids, "pl1", &progress, false),
            CollectionState::Working(0.75)
        );
        assert_eq!(
            catalog.collection_state(&ids[..1], "pl1", &HashMap::new(), false),
            CollectionState::Complete
        );
    }
}
