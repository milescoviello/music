//! Where a song's bytes are. (Swift: `MediaLocation`, `AudioOutput.swift`.)
//!
//! The `Song` model and `ReplayGain` come from `music-core`; the player reads them, it
//! does not own them.

/// Where a song's bytes are, and what they are.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaLocation {
    pub url: String,
    /// Needed only when streaming: `stream.view` has no path extension, so the demuxer
    /// has nothing to sniff and FLAC fails to pick a decoder.
    pub mime_type: Option<String>,
    /// A file on this device — a download or a cached stream.
    pub is_local: bool,
}
