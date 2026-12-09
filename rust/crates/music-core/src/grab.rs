//! Getting music into the library from the app (`GrabClient`, `GrabItems`,
//! `SlskdMonitor` in `App/Core`).
//!
//! The catalog is the sonic service's: YouTube Music's songs and albums for a search, an
//! artist's official albums and EPs from MusicBrainz, each marked with whether the library
//! has it. A request is `music-grab serve`'s, on the server beside Navidrome, which sonic
//! relays to: it finds a lossless copy on Soulseek -- never anything lossy -- downloads it,
//! checks it, adds it and fetches its lyrics. The app asks, watches, and can pick the copy.

use std::time::Duration;

use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::models::Song;
use crate::sonic::{SonicClient, SonicError, SonicErrorKind};

/// One of the catalog's songs: a YouTube Music result the library may already have.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogSong {
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(rename = "albumId", default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub seconds: Option<i64>,
    #[serde(rename = "videoId", default)]
    pub video_id: Option<String>,
    #[serde(default)]
    pub cover: Option<Url>,
    /// The library has it already.
    pub have: bool,
}

impl CatalogSong {
    pub fn id(&self) -> String {
        self.video_id
            .clone()
            .unwrap_or_else(|| format!("{}\u{1F}{}", self.artist, self.title))
    }
}

/// One of the catalog's albums: a YouTube Music album the library may already have.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogAlbum {
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    #[serde(default)]
    pub year: Option<String>,
    /// "Album", "EP", "Single".
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "albumId")]
    pub album_id: String,
    #[serde(default)]
    pub cover: Option<Url>,
    pub have: bool,
}

impl CatalogAlbum {
    pub fn id(&self) -> String {
        self.album_id.clone()
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogResults {
    pub songs: Vec<CatalogSong>,
    pub albums: Vec<CatalogAlbum>,
}

/// One of an artist's own albums or EPs, as MusicBrainz lists it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogRecord {
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub mbid: Option<String>,
    pub have: bool,
}

impl CatalogRecord {
    pub fn id(&self) -> String {
        self.mbid.clone().unwrap_or_else(|| self.title.clone())
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogDiscography {
    #[serde(default)]
    pub artist: Option<String>,
    pub albums: Vec<CatalogRecord>,
}

/// What is asked for. The library is "music" or "my_music"; `choose` stops after the
/// search, for a copy to be picked; `album_too` gets a song's album after it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GrabAsk {
    pub kind: Kind,
    pub artist: String,
    pub title: String,
    pub library: Library,
    pub choose: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(rename = "albumId", skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(rename = "album_too")]
    pub album_too: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tracks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<i64>,
    /// A song in the library whose file is lossy, to be put right in place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replace: Option<String>,
    #[serde(rename = "video_id", skip_serializing_if = "Option::is_none")]
    pub video_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Song,
    Album,
}

/// The library a request goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Library {
    Music,
    MyMusic,
}

impl Library {
    pub const ALL: [Library; 2] = [Library::Music, Library::MyMusic];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Music => "music",
            Self::MyMusic => "my_music",
        }
    }

    /// What the screens call it.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Music => "Music",
            Self::MyMusic => "My Music",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw {
            "music" => Some(Self::Music),
            "my_music" => Some(Self::MyMusic),
            _ => None,
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct GrabProgress {
    pub done: i64,
    pub total: i64,
}

impl GrabProgress {
    pub fn fraction(&self) -> f64 {
        if self.total > 0 {
            (self.done as f64 / self.total as f64).min(1.0)
        } else {
            0.0
        }
    }
}

/// A copy found on Soulseek: one sharer's folder (or file, for a song).
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct GrabCopy {
    pub index: i64,
    pub peer: String,
    pub folder: String,
    pub tracks: i64,
    pub bytes: i64,
    #[serde(default)]
    pub free: Option<bool>,
    #[serde(default)]
    pub queue: Option<i64>,
    /// Bytes a second, as the sharer reports it.
    #[serde(default)]
    pub speed: Option<f64>,
    pub formats: Vec<String>,
    pub files: Vec<GrabFile>,
}

impl GrabCopy {
    pub fn id(&self) -> i64 {
        self.index
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct GrabFile {
    pub name: String,
    pub bytes: i64,
    pub seconds: i64,
}

/// Where a request stands. `Choosing` waits for a copy to be picked. A state from a newer
/// server reads as failed rather than breaking the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrabState {
    Searching,
    Choosing,
    Queued,
    Downloading,
    Importing,
    Done,
    Failed,
    Cancelled,
}

impl GrabState {
    /// Still going, so worth watching.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Searching | Self::Queued | Self::Downloading | Self::Importing
        )
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Searching => "searching",
            Self::Choosing => "choosing",
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Importing => "importing",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

impl<'de> Deserialize<'de> for GrabState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(deserializer)?.as_str() {
            "searching" => Self::Searching,
            "choosing" => Self::Choosing,
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "importing" => Self::Importing,
            "done" => Self::Done,
            "cancelled" => Self::Cancelled,
            _ => Self::Failed,
        })
    }
}

/// How long the app waits between looks at requests under way while no screen of them is
/// open (`GrabService`): half a minute while something moves, then twice as long after
/// each look that found nothing new, up to ten minutes. Getting music takes minutes to
/// hours; a request the server never finished (12-05: seven left "importing" for days) was
/// asked about every 30 s for as long as the app ran, the radio woken for each.
#[derive(Clone, Debug)]
pub struct GrabWatchPace {
    wait: f64,
}

impl GrabWatchPace {
    pub const FIRST: f64 = 30.0;
    pub const LONGEST: f64 = 600.0;

    /// After a look: back to the first wait if anything changed, twice as long if not.
    pub fn looked(&mut self, changed: bool) {
        self.wait = if changed {
            Self::FIRST
        } else {
            (self.wait * 2.0).min(Self::LONGEST)
        };
    }

    pub fn wait(&self) -> f64 {
        self.wait
    }
}

impl Default for GrabWatchPace {
    fn default() -> Self {
        Self { wait: Self::FIRST }
    }
}

/// One target of a request -- a song, or the album after it -- and, in one request's own
/// answer, every copy found for it. The list page gets the count instead of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct GrabTarget {
    pub key: String,
    pub kind: String,
    pub artist: String,
    pub title: String,
    pub state: GrabState,
    pub detail: String,
    pub choice: Option<i64>,
    pub progress: Option<GrabProgress>,
    /// Every copy found: only in one request's own answer.
    pub copies: Vec<GrabCopy>,
    /// The count the list page shows when the answer has no copies.
    pub copy_count: usize,
}

#[derive(Deserialize)]
struct TargetWire {
    key: String,
    kind: String,
    artist: String,
    title: String,
    state: GrabState,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    choice: Option<i64>,
    #[serde(default)]
    progress: Option<GrabProgress>,
    #[serde(default)]
    copies: CopiesWire,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CopiesWire {
    List(Vec<GrabCopy>),
    Count(usize),
}

impl Default for CopiesWire {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl From<TargetWire> for GrabTarget {
    fn from(w: TargetWire) -> Self {
        let (copies, copy_count) = match w.copies {
            CopiesWire::List(list) => {
                let count = list.len();
                (list, count)
            }
            CopiesWire::Count(count) => (Vec::new(), count),
        };
        Self {
            key: w.key,
            kind: w.kind,
            artist: w.artist,
            title: w.title,
            state: w.state,
            detail: w.detail.unwrap_or_default(),
            choice: w.choice,
            progress: w.progress,
            copies,
            copy_count,
        }
    }
}

impl<'de> Deserialize<'de> for GrabTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(TargetWire::deserialize(deserializer)?.into())
    }
}

/// One request: what was asked for, where it stands, and its targets.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct GrabRequest {
    pub id: String,
    #[serde(default)]
    pub created: Option<f64>,
    pub library: Library,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    pub choose: bool,
    pub state: GrabState,
    pub targets: Vec<GrabTarget>,
    #[serde(default)]
    pub progress: Option<GrabProgress>,
}

impl GrabRequest {
    /// When it was asked for, if the server said.
    pub fn created_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.created
            .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
    }

    /// What the row says under the title: the first target still going, else the first.
    pub fn detail(&self) -> &str {
        self.targets
            .iter()
            .find(|target| target.state == self.state)
            .or_else(|| self.targets.first())
            .map(|target| target.detail.as_str())
            .unwrap_or("")
    }
}

/// Why a request was not taken, in words to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrabError {
    pub message: String,
}

impl std::fmt::Display for GrabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for GrabError {}

/// The first letter uppercased, as Swift's `prefix(1).uppercased() + dropFirst()`.
fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// MARK: - The Soulseek monitor

/// slskd itself (signed in or not, what it shares, what it is sending), its downloads by
/// folder, and the imports that copy a finished download into the library.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdMonitor {
    pub slskd: SlskdStatus,
    /// music-grab jobs with a watcher running: downloads being followed to the library.
    pub running: i64,
    pub downloads: SlskdDownloads,
    pub imports: Vec<SlskdImport>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdStatus {
    /// slskd answered at all.
    pub reachable: bool,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub connected: Option<bool>,
    #[serde(rename = "loggedIn", default)]
    pub logged_in: Option<bool>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(rename = "updateAvailable", default)]
    pub update_available: Option<bool>,
    #[serde(default)]
    pub shares: Option<SlskdShares>,
    #[serde(default)]
    pub uploads: Option<SlskdUploads>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdShares {
    #[serde(default)]
    pub files: Option<i64>,
    #[serde(default)]
    pub folders: Option<i64>,
    pub scanning: bool,
    pub ready: bool,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdUploads {
    pub sending: i64,
    pub waiting: i64,
    /// Bytes a second, all uploads together.
    pub speed: f64,
}

impl SlskdStatus {
    pub fn is_online(&self) -> bool {
        self.reachable && self.logged_in == Some(true)
    }

    /// "Connected as name", or what is wrong.
    pub fn headline(&self) -> String {
        if !self.reachable {
            return "slskd isn't answering".into();
        }
        if self.logged_in == Some(true) {
            return match &self.username {
                Some(name) => format!("Connected as {name}"),
                None => "Connected".into(),
            };
        }
        if self.connected == Some(true) {
            return "Connected, not signed in".into();
        }
        "Not connected to Soulseek".into()
    }

    /// The server it is signed in at, or slskd's own words for where it stands.
    pub fn connection_line(&self) -> Option<String> {
        if !self.reachable {
            return self.error.clone();
        }
        if self.logged_in == Some(true) {
            return self.server.as_ref().map(|server| format!("Signed in at {server}"));
        }
        let mut parts: Vec<&str> = Vec::new();
        if let Some(state) = self.state.as_deref() {
            parts.push(state);
        }
        if let Some(server) = self.server.as_deref() {
            parts.push(server);
        }
        Some(parts.join(" · "))
    }

    pub fn sharing_line(&self) -> Option<String> {
        let shares = self.shares.as_ref()?;
        let files = shares.files?;
        let folders = match shares.folders {
            Some(folders) => format!(" in {}", count(folders, "folder")),
            None => String::new(),
        };
        Some(format!(
            "{}{}{}",
            count(files, "file"),
            folders,
            if shares.scanning { " · scanning" } else { "" }
        ))
    }

    pub fn uploads_line(&self) -> Option<String> {
        let uploads = self.uploads.as_ref()?;
        if uploads.sending + uploads.waiting == 0 {
            return Some("Nothing being sent".into());
        }
        let mut parts = vec![format!("{} sending", uploads.sending)];
        if uploads.waiting > 0 {
            parts.push(format!("{} waiting", uploads.waiting));
        }
        if uploads.speed > 0.0 {
            parts.push(speed(uploads.speed));
        }
        Some(parts.join(" · "))
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdDownloads {
    pub downloading: i64,
    pub queued: i64,
    /// Bytes a second, every download together.
    pub speed: f64,
    /// Under way first, then the last week's finished ones, newest first.
    pub folders: Vec<SlskdFolder>,
}

/// One sharer's folder being downloaded: slskd groups its files that way.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdFolder {
    pub id: String,
    pub user: String,
    pub folder: String,
    pub state: FolderState,
    pub files: i64,
    #[serde(rename = "filesDone")]
    pub files_done: i64,
    #[serde(rename = "filesFailed")]
    pub files_failed: i64,
    pub bytes: i64,
    #[serde(rename = "bytesDone")]
    pub bytes_done: i64,
    pub speed: f64,
    /// When a file in it last started or ended (seconds since 1970).
    #[serde(default)]
    pub at: Option<f64>,
    /// slskd's reason, for a file that did not come.
    #[serde(default)]
    pub why: Option<String>,
    /// The music-grab job it is for, when one asked for it; "Music app" for the app's.
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    pub items: Vec<SlskdFile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderState {
    Downloading,
    Queued,
    Done,
    Partial,
    Failed,
}

impl FolderState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Downloading => "downloading",
            Self::Queued => "queued",
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

impl<'de> Deserialize<'de> for FolderState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(deserializer)?.as_str() {
            "downloading" => Self::Downloading,
            "queued" => Self::Queued,
            "done" => Self::Done,
            "partial" => Self::Partial,
            _ => Self::Failed,
        })
    }
}

impl SlskdFolder {
    pub fn fraction(&self) -> f64 {
        if self.bytes > 0 {
            (self.bytes_done as f64 / self.bytes as f64).min(1.0)
        } else {
            0.0
        }
    }

    pub fn date(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.at
            .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
    }

    /// Whose it is and what it is for.
    pub fn source_line(&self) -> String {
        let mut parts: Vec<&str> = vec![&self.user];
        if let Some(source) = self.source.as_deref() {
            parts.push(source);
        }
        parts.join(" · ")
    }

    /// Where it stands, in a line.
    pub fn detail_line(&self, now: f64) -> String {
        let files = count(self.files, "file");
        let total = bytes(self.bytes);
        match self.state {
            FolderState::Downloading => {
                let mut parts = vec![
                    format!("{} of {}", self.files_done, files),
                    format!("{} of {}", bytes(self.bytes_done), total),
                ];
                if self.speed > 0.0 {
                    parts.push(speed(self.speed));
                }
                parts.join(" · ")
            }
            FolderState::Queued => {
                if self.files_done > 0 {
                    format!(
                        "{} of {} · the rest waiting in {}'s queue",
                        self.files_done, files, self.user
                    )
                } else {
                    format!("Waiting in {}'s queue · {}, {}", self.user, files, total)
                }
            }
            FolderState::Done => join_optional(&[Some(format!("{files}, {total}")), ago(self.at, now)]),
            FolderState::Partial => {
                let mut first = format!("{} of {} came; {} didn't", self.files_done, files, self.files_failed);
                if let Some(why) = self.why.as_deref() {
                    first.push_str(&format!(": {why}"));
                }
                join_optional(&[Some(first), ago(self.at, now)])
            }
            FolderState::Failed => {
                let mut first = String::from("Failed");
                if let Some(why) = self.why.as_deref() {
                    first.push_str(&format!(": {why}"));
                }
                join_optional(&[Some(first), ago(self.at, now)])
            }
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdFile {
    pub name: String,
    /// slskd's own words: "InProgress", "Queued, Remotely", "Completed, Succeeded"...
    pub state: String,
    pub bytes: i64,
    #[serde(rename = "bytesDone")]
    pub bytes_done: i64,
    #[serde(default)]
    pub why: Option<String>,
}

impl SlskdFile {
    /// slskd's state in plain words, with how far it has got.
    pub fn state_line(&self) -> String {
        if self.state.starts_with("InProgress") {
            let percent = if self.bytes > 0 {
                (self.bytes_done as f64 / self.bytes as f64 * 100.0) as i64
            } else {
                0
            };
            return format!("{percent}% of {}", bytes(self.bytes));
        }
        if self.state.starts_with("Queued") {
            return if self.state.contains("Remotely") {
                "In the sharer's queue".into()
            } else {
                "Waiting to start".into()
            };
        }
        if self.state.starts_with("Requested") || self.state.starts_with("Initializing") {
            return "Starting".into();
        }
        if self.state == "Completed, Succeeded" {
            return bytes(self.bytes);
        }
        let what = self.state.replace("Completed, ", "");
        match self.why.as_deref() {
            Some(why) => format!("{what}: {why}"),
            None => what,
        }
    }

    pub fn did_fail(&self) -> bool {
        self.state.starts_with("Completed") && self.state != "Completed, Succeeded"
    }
}

/// A finished download on its way into the library, or in it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct SlskdImport {
    pub id: String,
    pub job: String,
    pub source: String,
    pub kind: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub library: Option<String>,
    pub state: ImportState,
    pub detail: String,
    #[serde(default)]
    pub at: Option<f64>,
    #[serde(default)]
    pub files: Option<i64>,
    /// Files the fake-FLAC check flagged and let through.
    pub flagged: i64,
    /// Where it went, inside its library.
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportState {
    Importing,
    Indexing,
    Done,
    Failed,
    Held,
}

impl ImportState {
    pub fn is_under_way(&self) -> bool {
        matches!(self, Self::Importing | Self::Indexing)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Importing => "importing",
            Self::Indexing => "indexing",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Held => "held",
        }
    }
}

impl<'de> Deserialize<'de> for ImportState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(deserializer)?.as_str() {
            "importing" => Self::Importing,
            "indexing" => Self::Indexing,
            "done" => Self::Done,
            "held" => Self::Held,
            _ => Self::Failed,
        })
    }
}

impl SlskdImport {
    pub fn date(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.at
            .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
    }

    /// Who, what, and which library.
    pub fn subtitle(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(artist) = &self.artist {
            parts.push(artist.clone());
        }
        parts.push(if self.kind == "album" {
            "Album".into()
        } else {
            "Song".into()
        });
        match self.library.as_deref() {
            Some("my_music") => parts.push("My Music".into()),
            Some("music") => parts.push("Music".into()),
            _ => {}
        }
        parts.push(self.source.clone());
        parts.join(" · ")
    }

    pub fn detail_line(&self, now: f64) -> String {
        let mut parts = vec![self.detail.clone()];
        if self.state == ImportState::Done {
            if let Some(files) = self.files {
                parts.push(count(files, "file"));
            }
        }
        if self.flagged > 0 {
            parts.push(format!("{} flagged by the fake-FLAC check", self.flagged));
        }
        if let Some(ago) = ago(self.at, now) {
            parts.push(ago);
        }
        parts.join(" · ")
    }
}

impl SlskdMonitor {
    /// The one line a summary row shows: what is moving, else what is waiting, else quiet.
    pub fn activity_line(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.downloads.downloading > 0 {
            parts.push(format!("{} downloading", self.downloads.downloading));
        }
        if self.downloads.queued > 0 {
            parts.push(format!("{} waiting", self.downloads.queued));
        }
        let importing = self.imports.iter().filter(|item| item.state.is_under_way()).count();
        if importing > 0 {
            parts.push(format!("{importing} importing"));
        }
        if self.downloads.speed > 0.0 {
            parts.push(speed(self.downloads.speed));
        }
        if parts.is_empty() {
            "Nothing downloading".into()
        } else {
            parts.join(" · ")
        }
    }
}

// MARK: - The words

/// "68,633 files". Grouped by hand, as Swift does.
pub fn count(n: i64, noun: &str) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut groups: Vec<&str> = Vec::new();
    let mut rest = digits.as_str();
    while rest.len() > 3 {
        groups.push(&rest[rest.len() - 3..]);
        rest = &rest[..rest.len() - 3];
    }
    groups.push(rest);
    groups.reverse();
    format!(
        "{}{} {}{}",
        if n < 0 { "-" } else { "" },
        groups.join(","),
        noun,
        if n == 1 { "" } else { "s" }
    )
}

fn join_optional(parts: &[Option<String>]) -> String {
    parts.iter().flatten().cloned().collect::<Vec<_>>().join(" · ")
}

/// Byte counts the way Foundation's `ByteCountFormatter` `.file` writes them on this
/// Linux: 1000-based units, `min(2, max(0, unit - 1))` decimals, half-to-even rounding,
/// trailing zeros stripped -- 1048576 reads "1 MB", 1500 "2 KB", 12345678 "12.3 MB",
/// 1073741824 "1.07 GB", 1.2345 TB "1.23 TB". (Measured against Foundation 6.3.1; the
/// requests screens say exactly these.)
pub fn bytes(n: i64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB", "PB"];
    let sign = if n < 0 { "-" } else { "" };
    let value = n.unsigned_abs() as i128;
    let mut unit = 0usize;
    while unit < 5 && value >= 1000i128.pow((unit + 1) as u32) {
        unit += 1;
    }
    let places = unit.saturating_sub(1).min(2);
    let scale = 10i128.pow(places as u32);
    let divisor = 1000i128.pow(unit as u32);
    let mut scaled = value * scale / divisor;
    let remainder = value * scale % divisor;
    let twice = remainder * 2;
    if twice > divisor || (twice == divisor && scaled % 2 == 1) {
        scaled += 1;
    }
    let whole = scaled / scale;
    let fraction = scaled % scale;
    let out = if places == 0 {
        whole.to_string()
    } else {
        let fraction = format!("{fraction:0>width$}", width = places);
        let fraction = fraction.trim_end_matches('0');
        if fraction.is_empty() {
            whole.to_string()
        } else {
            format!("{whole}.{fraction}")
        }
    };
    format!("{sign}{out} {}", units[unit])
}

pub fn speed(bytes_per_second: f64) -> String {
    format!("{}/s", bytes(bytes_per_second as i64))
}

/// "5 min ago", "yesterday"; nothing for an unknown time.
pub fn ago(at: Option<f64>, now: f64) -> Option<String> {
    let at = at?;
    let seconds = (now - at).max(0.0);
    if seconds < 60.0 {
        Some("just now".into())
    } else if seconds < 3600.0 {
        Some(format!("{} min ago", (seconds / 60.0) as i64))
    } else if seconds < 86400.0 {
        Some(format!("{} hr ago", (seconds / 3600.0) as i64))
    } else {
        let days = (seconds / 86400.0) as i64;
        Some(if days == 1 {
            "yesterday".into()
        } else {
            format!("{days} days ago")
        })
    }
}

// MARK: - What to get

/// Something to get into the library: a song or an album it does not have, or a song it has
/// whose file is lossy, to be put right in place.
#[derive(Clone, Debug)]
pub enum AddMusicItem {
    Song {
        artist: String,
        title: String,
        album: Option<String>,
        album_id: Option<String>,
        seconds: Option<i64>,
        video_id: Option<String>,
        cover: Option<Url>,
    },
    Album {
        artist: String,
        title: String,
        year: Option<String>,
        album_id: Option<String>,
        cover: Option<Url>,
    },
    /// The full album a song in the library came from, when the library has it on its own
    /// (`Song::is_on_its_own`): the server looks the album up from the song.
    FullAlbum(Song),
    /// A song in the library whose file is lossy, to be put right in place.
    Lossless(Song),
}

impl AddMusicItem {
    pub fn id(&self) -> String {
        match self {
            Self::Song { artist, title, .. } => format!("song\u{1F}{artist}\u{1F}{title}"),
            Self::Album { artist, title, .. } => format!("album\u{1F}{artist}\u{1F}{title}"),
            Self::FullAlbum(song) => format!("full\u{1F}{}", song.id),
            Self::Lossless(song) => format!("lossless\u{1F}{}", song.id),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Song { title, .. } | Self::Album { title, .. } => title.clone(),
            Self::FullAlbum(song) => song.album.clone().unwrap_or_else(|| song.title.clone()),
            Self::Lossless(song) => song.title.clone(),
        }
    }

    pub fn artist(&self) -> String {
        match self {
            Self::Song { artist, .. } | Self::Album { artist, .. } => artist.clone(),
            Self::FullAlbum(song) | Self::Lossless(song) => song.artist.clone().unwrap_or_default(),
        }
    }

    pub fn cover(&self) -> Option<&Url> {
        match self {
            Self::Song { cover, .. } | Self::Album { cover, .. } => cover.as_ref(),
            Self::FullAlbum(_) | Self::Lossless(_) => None,
        }
    }

    /// The song's own cover-art id, for the library's artwork.
    pub fn cover_art(&self) -> Option<&str> {
        match self {
            Self::FullAlbum(song) | Self::Lossless(song) => song.cover_art.as_deref(),
            Self::Song { .. } | Self::Album { .. } => None,
        }
    }

    pub fn is_album(&self) -> bool {
        matches!(self, Self::Album { .. } | Self::FullAlbum(_))
    }

    /// A song in the library is put right in its own library; anything new asks which.
    pub fn asks_for_library(&self) -> bool {
        !matches!(self, Self::Lossless(_))
    }

    pub fn is_lossless(&self) -> bool {
        matches!(self, Self::Lossless(_))
    }

    /// The request, as far as the item says; the sheet adds the library and the rest.
    pub fn ask(&self, library: Library, choose: bool, album_too: bool) -> GrabAsk {
        match self {
            Self::Song {
                artist,
                title,
                album,
                album_id,
                seconds,
                video_id,
                ..
            } => GrabAsk {
                kind: Kind::Song,
                artist: artist.clone(),
                title: title.clone(),
                library,
                choose,
                album: album.clone(),
                album_id: album_id.clone(),
                album_too,
                year: None,
                tracks: None,
                length: seconds.clone(),
                replace: None,
                video_id: video_id.clone(),
            },
            Self::Album {
                artist,
                title,
                year,
                album_id,
                ..
            } => GrabAsk {
                kind: Kind::Album,
                artist: artist.clone(),
                title: title.clone(),
                library,
                choose,
                album: None,
                album_id: album_id.clone(),
                album_too,
                year: year.clone(),
                tracks: None,
                length: None,
                replace: None,
                video_id: None,
            },
            Self::FullAlbum(song) => {
                // The song is had already, so only its album is got.
                GrabAsk {
                    kind: Kind::Song,
                    artist: song.artist.clone().unwrap_or_default(),
                    title: song.title.clone(),
                    library,
                    choose,
                    album: None,
                    album_id: None,
                    album_too: true,
                    year: None,
                    tracks: None,
                    length: song.duration,
                    replace: None,
                    video_id: None,
                }
            }
            Self::Lossless(song) => GrabAsk {
                kind: Kind::Song,
                artist: song.artist.clone().unwrap_or_default(),
                title: song.title.clone(),
                library,
                choose,
                album: None,
                album_id: None,
                album_too,
                year: None,
                tracks: None,
                length: song.duration,
                replace: Some(song.id.clone()),
                video_id: None,
            },
        }
    }
}

/// A song the library has by itself: no album, or one named after it -- how a song got
/// alone (a single, or one asked for from YouTube) is filed. Worth getting its album.
pub fn is_on_its_own(song: &Song) -> bool {
    let album = match song.album.as_deref() {
        Some(album) if !album.is_empty() => album,
        _ => return true,
    };
    static PARENS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let parens = PARENS.get_or_init(|| regex::Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]").unwrap());
    let bare = |text: &str| -> String {
        text.to_lowercase()
            .chars()
            .filter(|c| c.is_alphabetic() || c.is_numeric())
            .collect()
    };
    let name = bare(&parens.replace_all(album, ""));
    let title = bare(&song.title);
    name == title || (name.starts_with(&title) && name.ends_with("single"))
}

/// Whether the file is lossy: worth getting again, lossless, in its place.
pub fn is_lossy(song: &Song) -> bool {
    let suffix = match song.suffix.as_deref() {
        Some(suffix) => suffix.to_lowercase(),
        None => return false,
    };
    ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wma", "mp4"].contains(&suffix.as_str())
        && !song.content_type.as_deref().unwrap_or("").contains("alac")
}

// MARK: - The calls

impl SonicClient {
    /// YouTube Music's songs and albums for a search, each marked with whether the library
    /// has it.
    pub async fn catalog_search(&self, query: &str, limit: i64) -> Result<CatalogResults, SonicError> {
        self.get(
            "v1/catalog/search",
            &[("q".into(), query.into()), ("limit".into(), limit.to_string())],
            Duration::from_secs(20),
        )
        .await
    }

    /// An artist's albums and EPs. `artist_id` is Navidrome's, whose MusicBrainz id the
    /// service looks up; the name is for an artist without one.
    pub async fn catalog_artist(&self, artist_id: &str, name: &str) -> Result<CatalogDiscography, SonicError> {
        self.get(
            "v1/catalog/artist",
            &[("id".into(), artist_id.into()), ("name".into(), name.into())],
            Duration::from_secs(40),
        )
        .await
    }

    /// Whether requests can be made: the service relays to music-grab, which answers.
    pub async fn grab_available(&self) -> bool {
        self.get_if_present::<std::collections::HashMap<String, bool>>("v1/grab/health", &[], Duration::from_secs(6))
            .await
            .ok()
            .flatten()
            .and_then(|health| health.get("ok").copied())
            == Some(true)
    }

    pub async fn grab_requests(&self) -> Result<Vec<GrabRequest>, SonicError> {
        #[derive(Deserialize)]
        struct List {
            items: Vec<GrabRequest>,
        }
        Ok(self
            .get_if_present::<List>("v1/grab/requests", &[], Duration::from_secs(10))
            .await?
            .map(|list| list.items)
            .unwrap_or_default())
    }

    /// One request, with every copy found for it.
    pub async fn grab_request(&self, id: &str) -> Result<Option<GrabRequest>, SonicError> {
        self.get_if_present(&format!("v1/grab/requests/{id}"), &[], Duration::from_secs(10))
            .await
    }

    /// slskd itself, its downloads and the imports, put together on the server. Nil when
    /// the request service is away.
    pub async fn slskd_monitor(&self) -> Result<Option<SlskdMonitor>, SonicError> {
        self.get_if_present("v1/grab/slskd", &[], Duration::from_secs(20)).await
    }

    pub async fn ask(&self, ask: &GrabAsk) -> Result<GrabRequest, SonicError> {
        self.grab_post("v1/grab/requests", ask).await
    }

    pub async fn choose(&self, request_id: &str, target: &str, copy: i64) -> Result<GrabRequest, SonicError> {
        #[derive(Serialize)]
        struct Choice<'a> {
            target: &'a str,
            choice: i64,
        }
        self.grab_post(
            &format!("v1/grab/requests/{request_id}/choose"),
            &Choice { target, choice: copy },
        )
        .await
    }

    pub async fn retry(&self, request_id: &str) -> Result<GrabRequest, SonicError> {
        #[derive(Serialize)]
        struct Empty {}
        self.grab_post(&format!("v1/grab/requests/{request_id}/retry"), &Empty {})
            .await
    }

    pub async fn cancel(&self, request_id: &str) -> Result<GrabRequest, SonicError> {
        #[derive(Serialize)]
        struct Empty {}
        self.grab_post(&format!("v1/grab/requests/{request_id}/cancel"), &Empty {})
            .await
    }

    async fn grab_post<B: Serialize>(&self, path: &str, body: &B) -> Result<GrabRequest, SonicError> {
        let (data, status) = self.post(path, body, Duration::from_secs(40)).await?;
        if !(200..300).contains(&status) {
            #[derive(Deserialize)]
            struct Problem {
                error: String,
            }
            if let Ok(problem) = serde_json::from_slice::<Problem>(&data) {
                return Err(SonicError {
                    kind: SonicErrorKind::Refused(capitalize_first(&problem.error)),
                });
            }
            return Err(SonicError::status(status));
        }
        serde_json::from_slice(&data).map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(format!("unreadable: {e}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str) -> Song {
        Song {
            id: "s".into(),
            title: title.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_list_counts_the_copies_and_one_request_lists_them() {
        let list: GrabRequest = serde_json::from_str(
            r#"{"id": "a1", "created": 1795620000, "library": "my_music", "kind": "album", "artist": "Glass Harbor",
                 "title": "Salt Year", "choose": true, "state": "choosing", "progress": null,
                 "targets": [{"key": "a000", "kind": "album", "artist": "Glass Harbor", "title": "Salt Year",
                              "status": "FOUND", "choice": 0, "copies": 3, "state": "choosing", "detail": "3 lossless copies"}]}"#,
        )
        .unwrap();
        assert_eq!(list.library, Library::MyMusic);
        assert_eq!(list.targets[0].copy_count, 3);
        assert!(list.targets[0].copies.is_empty());
        assert_eq!(list.detail(), "3 lossless copies");

        let one: GrabRequest = serde_json::from_str(
            r#"{"id": "a1", "library": "music", "choose": false, "state": "downloading",
                 "progress": {"done": 50, "total": 200},
                 "targets": [{"key": "s000", "kind": "song", "artist": "Glass Harbor", "title": "Low Tide",
                              "state": "downloading", "detail": "1 of 2 files", "progress": {"done": 50, "total": 200},
                              "copies": [{"index": 0, "peer": "someone", "folder": "Low Tide", "tracks": 1,
                                          "bytes": 200, "free": true, "queue": 0, "speed": 1000000.0,
                                          "formats": ["flac"], "files": [{"name": "01 Low Tide.flac", "bytes": 200, "seconds": 241}]}]}]}"#,
        )
        .unwrap();
        assert_eq!(
            one.targets[0].copies.first().map(|c| c.formats.clone()),
            Some(vec!["flac".to_string()])
        );
        assert_eq!(one.progress.as_ref().unwrap().fraction(), 0.25);
        assert!(one.state.is_active());
    }

    #[test]
    fn a_state_from_a_newer_server_reads_as_failed_rather_than_breaking_the_list() {
        let request: GrabRequest = serde_json::from_str(
            r#"{"id": "b", "library": "music", "choose": false, "state": "pondering", "targets": []}"#,
        )
        .unwrap();
        assert_eq!(request.state, GrabState::Failed);
    }

    #[test]
    fn what_is_sent_uses_the_servers_names() {
        let item = AddMusicItem::Song {
            artist: "Glass Harbor".into(),
            title: "Low Tide".into(),
            album: None,
            album_id: Some("MPREb_1".into()),
            seconds: None,
            video_id: Some("abcdefghijk".into()),
            cover: None,
        };
        let ask = item.ask(Library::MyMusic, true, true);
        let sent = serde_json::to_value(&ask).unwrap();
        assert_eq!(sent["library"], serde_json::json!("my_music"));
        assert_eq!(sent["album_too"], serde_json::json!(true));
        assert_eq!(sent["video_id"], serde_json::json!("abcdefghijk"));
        assert_eq!(sent["choose"], serde_json::json!(true));
        assert_eq!(sent["albumId"], serde_json::json!("MPREb_1"));
        assert!(sent.get("album").is_none());
        assert!(sent.get("year").is_none());
    }

    #[test]
    fn a_song_on_its_own_is_offered_its_album() {
        let mut s = song("Low Tide");
        s.album = Some("Low Tide".into());
        assert!(is_on_its_own(&s));
        s.album = Some("Low Tide (Radio Edit) - Single".into());
        assert!(is_on_its_own(&s));
        s.album = Some("Salt Year".into());
        assert!(!is_on_its_own(&s));
        s.album = Some("Low Tide".into());
        let ask = AddMusicItem::FullAlbum(s).ask(Library::Music, false, false);
        assert_eq!(ask.kind, Kind::Song);
        assert!(ask.album_too);
    }

    #[test]
    fn a_lossless_request_names_the_song_to_replace() {
        let mut s = song("Low Tide");
        s.id = "s1".into();
        s.artist = Some("Glass Harbor".into());
        s.suffix = Some("mp3".into());
        s.duration = Some(241);
        assert!(is_lossy(&s));
        let ask = AddMusicItem::Lossless(s.clone()).ask(Library::Music, false, false);
        assert_eq!(ask.replace.as_deref(), Some("s1"));
        assert_eq!(ask.length, Some(241));
        s.suffix = Some("flac".into());
        assert!(!is_lossy(&s));
        // ALAC is lossless whatever the extension says.
        s.suffix = Some("m4a".into());
        s.content_type = Some("audio/mp4; codecs=alac".into());
        assert!(!is_lossy(&s));
    }

    #[test]
    fn a_request_that_never_moves_is_asked_about_less_and_less_often() {
        let mut pace = GrabWatchPace::default();
        assert_eq!(pace.wait(), 30.0);
        let mut waits = Vec::new();
        for _ in 0..7 {
            pace.looked(false);
            waits.push(pace.wait());
        }
        assert_eq!(waits, [60.0, 120.0, 240.0, 480.0, 600.0, 600.0, 600.0]);
        // Something moved: half a minute again.
        pace.looked(true);
        assert_eq!(pace.wait(), 30.0);
    }

    #[test]
    fn the_monitor_reads_the_servers_answer() {
        let monitor: SlskdMonitor = serde_json::from_str(
            r#"{"checked": 1795620000,
                 "slskd": {"reachable": true, "state": "Connected, LoggedIn", "connected": true, "loggedIn": true,
                           "server": "server.example", "username": "someone", "version": "1.2.3", "updateAvailable": false,
                           "shares": {"files": 68633, "folders": 2838, "scanning": false, "ready": true},
                           "uploads": {"sending": 1, "waiting": 4, "speed": 2048}},
                 "running": 1,
                 "downloads": {"downloading": 1, "queued": 1, "speed": 1048576, "folders": [
                    {"id": "a\u001fx", "user": "sharer", "folder": "Salt Year", "state": "downloading", "files": 4,
                     "filesDone": 1, "filesFailed": 0, "bytes": 400, "bytesDone": 100, "speed": 1048576, "at": 1795619900,
                     "why": null, "job": "app-20261125aa", "source": "Music app",
                     "items": [{"name": "01 Low Tide.flac", "state": "InProgress", "bytes": 100, "bytesDone": 50, "why": null}]},
                    {"id": "b\u001fy", "user": "other", "folder": "Glass", "state": "queued", "files": 2, "filesDone": 0,
                     "filesFailed": 0, "bytes": 2048, "bytesDone": 0, "speed": 0, "at": null, "why": null, "job": null,
                     "source": null, "items": []},
                    {"id": "c\u001fz", "user": "third", "folder": "Old", "state": "rewinding", "files": 1, "filesDone": 0,
                     "filesFailed": 1, "bytes": 1, "bytesDone": 0, "speed": 0, "at": null, "why": "File not shared.",
                     "job": null, "source": null,
                     "items": [{"name": "x.flac", "state": "Completed, Rejected", "bytes": 1, "bytesDone": 0, "why": "File not shared."}]}]},
                 "imports": [{"id": "app-20261125aa/a000", "job": "app-20261125aa", "source": "Music app", "kind": "album",
                              "artist": "Glass Harbor", "title": "Salt Year", "library": "my_music", "state": "indexing",
                              "detail": "Copied in: waiting for Navidrome to list it", "at": 1795619000, "files": 4,
                              "flagged": 1, "folder": "Glass Harbor/Salt Year (2024)"}]}"#,
        )
        .unwrap();
        assert!(monitor.slskd.is_online());
        assert_eq!(monitor.slskd.headline(), "Connected as someone");
        assert_eq!(
            monitor.slskd.connection_line(),
            Some("Signed in at server.example".into())
        );
        assert_eq!(
            monitor.slskd.sharing_line(),
            Some("68,633 files in 2,838 folders".into())
        );
        assert_eq!(monitor.downloads.folders[0].fraction(), 0.25);
        // A state from a newer server reads as failed rather than breaking the page.
        assert_eq!(monitor.downloads.folders[2].state, FolderState::Failed);
        assert!(monitor.imports[0].state.is_under_way());
        assert_eq!(
            monitor.activity_line(),
            "1 downloading · 1 waiting · 1 importing · 1 MB/s"
        );
        let now = 1_795_620_000.0;
        let folders = &monitor.downloads.folders;
        assert_eq!(
            folders[0].detail_line(now),
            "1 of 4 files · 100 bytes of 400 bytes · 1 MB/s"
        );
        assert_eq!(folders[0].source_line(), "sharer · Music app");
        assert_eq!(folders[1].detail_line(now), "Waiting in other's queue · 2 files, 2 KB");
        assert_eq!(folders[2].detail_line(now), "Failed: File not shared.");
        assert_eq!(folders[2].items[0].state_line(), "Rejected: File not shared.");
        assert_eq!(folders[0].items[0].state_line(), "50% of 100 bytes");
        let item = &monitor.imports[0];
        assert_eq!(item.subtitle(), "Glass Harbor · Album · My Music · Music app");
        assert_eq!(
            item.detail_line(now),
            "Copied in: waiting for Navidrome to list it · 1 flagged by the fake-FLAC check · 16 min ago"
        );
    }

    #[test]
    fn slskd_away_or_signed_out_says_so() {
        let away: SlskdStatus = serde_json::from_str(r#"{"reachable": false, "error": "timed out"}"#).unwrap();
        assert_eq!(away.headline(), "slskd isn't answering");
        assert_eq!(away.connection_line(), Some("timed out".into()));
        assert!(!away.is_online());
        let out: SlskdStatus = serde_json::from_str(
            r#"{"reachable": true, "state": "Disconnected", "connected": false, "loggedIn": false,
                 "server": "server.example", "username": "someone"}"#,
        )
        .unwrap();
        assert_eq!(out.headline(), "Not connected to Soulseek");
        assert_eq!(out.connection_line(), Some("Disconnected · server.example".into()));
    }

    #[test]
    fn counts_and_times_read_naturally() {
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(999, "file"), "999 files");
        assert_eq!(count(1_234_567, "file"), "1,234,567 files");
        let now = 1_000_000.0;
        assert_eq!(ago(Some(now - 20.0), now), Some("just now".into()));
        assert_eq!(ago(Some(now - 3.0 * 3600.0), now), Some("3 hr ago".into()));
        assert_eq!(ago(Some(now - 86_405.0), now), Some("yesterday".into()));
        assert_eq!(ago(None, now), None);
    }

    #[test]
    fn byte_counts_read_as_foundation_writes_them() {
        // Measured against Foundation 6.3.1's `.file` style on this Linux.
        assert_eq!(bytes(0), "0 bytes");
        assert_eq!(bytes(400), "400 bytes");
        assert_eq!(bytes(999), "999 bytes");
        assert_eq!(bytes(1024), "1 KB");
        assert_eq!(bytes(1500), "2 KB");
        assert_eq!(bytes(2048), "2 KB");
        assert_eq!(bytes(2500), "2 KB");
        assert_eq!(bytes(10_500), "10 KB");
        assert_eq!(bytes(99_999), "100 KB");
        assert_eq!(bytes(1_000_000), "1 MB");
        assert_eq!(bytes(1_048_576), "1 MB");
        assert_eq!(bytes(1_050_000), "1 MB");
        assert_eq!(bytes(1_100_000), "1.1 MB");
        assert_eq!(bytes(1_105_000), "1.1 MB");
        assert_eq!(bytes(2_600_000), "2.6 MB");
        assert_eq!(bytes(12_345_678), "12.3 MB");
        assert_eq!(bytes(104_857_600), "104.9 MB");
        assert_eq!(bytes(1_000_000_000), "1 GB");
        assert_eq!(bytes(1_005_000_000), "1 GB");
        assert_eq!(bytes(1_015_000_000), "1.02 GB");
        assert_eq!(bytes(1_073_741_824), "1.07 GB");
        assert_eq!(bytes(1_500_000_000), "1.5 GB");
        assert_eq!(bytes(1_000_000_000_000), "1 TB");
        assert_eq!(bytes(1_099_511_627_776), "1.1 TB");
        assert_eq!(bytes(1_234_500_000_000), "1.23 TB");
        assert_eq!(bytes(1_000_000_000_000_000), "1 PB");
        assert_eq!(bytes(1_234_500_000_000_000), "1.23 PB");
        assert_eq!(bytes(12_345_000_000), "12.34 GB");
        assert_eq!(bytes(123_450_000_000), "123.45 GB");
        assert_eq!(speed(1_048_576.0), "1 MB/s");
    }
}
