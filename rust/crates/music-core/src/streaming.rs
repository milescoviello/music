//! Plexamp's Quality and Caching settings, and every decision that follows from them.
//! Port of `StreamingPolicy.swift`, `StreamingSettings.swift` and `StreamCacheIndex`'s
//! `StreamVariant`.
//!
//! Defaults are Plexamp's except in three places: cellular streams the original rather
//! than 128 kbps, downloads are always preferred rather than only on cellular
//! (downloads here are the original file unless asked otherwise, so streaming over one
//! on Wi-Fi would only ever cost), and cellular caches further ahead than Wi-Fi, never
//! less. Away from Wi-Fi is when the server is likeliest to be lost, and a song already
//! here plays; the data it costs doesn't matter.

use serde::{Deserialize, Serialize};

use crate::models::Song;

/// The network the device is on, as far as streaming is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkKind {
    Wifi,
    /// Cellular, a personal hotspot, or Low Data Mode — anything that costs.
    Cellular,
    Offline,
}

/// A streaming bitrate ceiling.
///
/// Plexamp's list, minus its 2 Mbps and 1 Mbps rungs: those are lossless-to-lossy
/// conversions at high rates that Plex can produce and Navidrome cannot. Everything
/// else maps straight onto `stream.view?format=mp3&maxBitRate=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StreamQuality(pub i64);

impl StreamQuality {
    pub const ORIGINAL: StreamQuality = StreamQuality(0);
    pub const KBPS320: StreamQuality = StreamQuality(320);
    pub const KBPS256: StreamQuality = StreamQuality(256);
    pub const KBPS192: StreamQuality = StreamQuality(192);
    pub const KBPS160: StreamQuality = StreamQuality(160);
    pub const KBPS128: StreamQuality = StreamQuality(128);
    pub const KBPS96: StreamQuality = StreamQuality(96);
    pub const KBPS64: StreamQuality = StreamQuality(64);

    pub const ALL: [StreamQuality; 8] = [
        StreamQuality::ORIGINAL,
        StreamQuality::KBPS320,
        StreamQuality::KBPS256,
        StreamQuality::KBPS192,
        StreamQuality::KBPS160,
        StreamQuality::KBPS128,
        StreamQuality::KBPS96,
        StreamQuality::KBPS64,
    ];

    /// Nil for the stored file, unconverted.
    pub fn max_bit_rate(&self) -> Option<i64> {
        if *self == Self::ORIGINAL { None } else { Some(self.0) }
    }

    pub fn label(&self) -> String {
        if *self == Self::ORIGINAL {
            "Maximum".into()
        } else {
            format!("{} kbps", self.0)
        }
    }

    /// Plexamp offers the two lowest rates on cellular only.
    pub fn wifi_options() -> [StreamQuality; 6] {
        [
            StreamQuality::ORIGINAL,
            StreamQuality::KBPS320,
            StreamQuality::KBPS256,
            StreamQuality::KBPS192,
            StreamQuality::KBPS160,
            StreamQuality::KBPS128,
        ]
    }

    pub fn cellular_options() -> [StreamQuality; 8] {
        Self::ALL
    }
}

/// When a downloaded copy is played instead of the stream. Plexamp's three choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PreferDownloads(pub i64);

impl PreferDownloads {
    pub const ALWAYS: PreferDownloads = PreferDownloads(2);
    pub const ON_CELLULAR: PreferDownloads = PreferDownloads(1);
    pub const NEVER: PreferDownloads = PreferDownloads(0);

    pub fn label(&self) -> &'static str {
        match self.0 {
            2 => "Always",
            1 => "On Cellular",
            _ => "Never",
        }
    }
}

/// What a cached or streamed file is: the stored original, or a server transcode.
///
/// Swift's Codable shape: `{"original":{}}` or `{"mp3":{"kbps":320}}` -- written by
/// hand so a cache written by either app reads in the other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StreamVariant {
    Original,
    Mp3(i64),
}

impl Serialize for StreamVariant {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(1))?;
        match self {
            StreamVariant::Original => {
                map.serialize_entry("original", &serde_json::Value::Object(Default::default()))?
            }
            StreamVariant::Mp3(kbps) => {
                map.serialize_entry("mp3", &serde_json::json!({"kbps": kbps}))?;
            }
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for StreamVariant {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Kbps {
            kbps: i64,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            Original {},
            Mp3 { mp3: Kbps },
        }
        Ok(match Shape::deserialize(deserializer)? {
            Shape::Original {} => StreamVariant::Original,
            Shape::Mp3 { mp3 } => StreamVariant::Mp3(mp3.kbps),
        })
    }
}

impl StreamVariant {
    /// For the log: "original", "MP3 320k".
    pub fn label(&self) -> String {
        match self {
            StreamVariant::Original => "original".into(),
            StreamVariant::Mp3(kbps) => format!("MP3 {kbps}k"),
        }
    }

    /// Whether a file of this variant can stand in for a request for `wanted`.
    ///
    /// The original satisfies anything, and a transcode satisfies any request for the
    /// same rate or lower: a 320 kbps file already on the phone is a better answer to
    /// "128 kbps, please" than fetching the 128 kbps one. Never the other way — a cached
    /// 128 kbps file must not quietly stand in for the original on Wi-Fi.
    pub fn satisfies(&self, wanted: &StreamVariant) -> bool {
        match (self, wanted) {
            (StreamVariant::Original, _) => true,
            (StreamVariant::Mp3(_), StreamVariant::Original) => false,
            (StreamVariant::Mp3(have), StreamVariant::Mp3(want)) => have >= want,
        }
    }

    pub fn file_extension(&self) -> Option<&'static str> {
        match self {
            StreamVariant::Original => None,
            StreamVariant::Mp3(_) => Some("mp3"),
        }
    }
}

/// Plexamp's streaming and caching settings, and every decision that follows from them.
///
/// Every field optional on the way in, so a setting added later does not reset the ones
/// already chosen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamingPolicy {
    #[serde(default = "default_wifi_quality")]
    pub wifi_quality: StreamQuality,
    #[serde(default = "default_cellular_quality")]
    pub cellular_quality: StreamQuality,
    /// Tracks to fetch ahead of the one playing. Zero is Plexamp's "Only next track".
    #[serde(default = "default_wifi_ahead")]
    pub wifi_cache_ahead: i64,
    #[serde(default = "default_cellular_ahead")]
    pub cellular_cache_ahead: i64,
    #[serde(default = "default_cache_megabytes")]
    pub cache_megabytes: i64,
    #[serde(default = "default_prefer_downloads")]
    pub prefer_downloads: PreferDownloads,
}

fn default_wifi_quality() -> StreamQuality {
    StreamQuality::ORIGINAL
}
fn default_cellular_quality() -> StreamQuality {
    StreamQuality::ORIGINAL
}
fn default_wifi_ahead() -> i64 {
    15
}
fn default_cellular_ahead() -> i64 {
    25
}
fn default_cache_megabytes() -> i64 {
    1_024
}
fn default_prefer_downloads() -> PreferDownloads {
    PreferDownloads(2)
}

impl Default for StreamingPolicy {
    fn default() -> Self {
        Self {
            wifi_quality: default_wifi_quality(),
            cellular_quality: default_cellular_quality(),
            wifi_cache_ahead: default_wifi_ahead(),
            cellular_cache_ahead: default_cellular_ahead(),
            cache_megabytes: default_cache_megabytes(),
            prefer_downloads: default_prefer_downloads(),
        }
    }
}

impl StreamingPolicy {
    pub const CACHE_AHEAD_OPTIONS: [i64; 7] = [0, 5, 10, 15, 20, 25, 40];
    /// Plexamp's mobile list. 512 MB is its default; 1 GB here, because fifteen tracks
    /// of lossless ahead is already about half a gigabyte.
    pub const CACHE_SIZE_OPTIONS: [i64; 7] = [512, 1_024, 2_048, 4_096, 8_192, 16_384, 32_768];

    pub fn cache_bytes(&self) -> i64 {
        self.cache_megabytes * 1_024 * 1_024
    }

    pub fn quality(&self, network: NetworkKind) -> StreamQuality {
        match network {
            NetworkKind::Wifi => self.wifi_quality,
            _ => self.cellular_quality,
        }
    }

    /// Tracks after the current one to have on the phone before they play.
    pub fn tracks_ahead(&self, network: NetworkKind) -> i64 {
        match network {
            NetworkKind::Wifi => self.wifi_cache_ahead.max(1),
            NetworkKind::Cellular => self.cellular_cache_ahead.max(1).max(self.wifi_cache_ahead),
            NetworkKind::Offline => 0,
        }
    }

    /// Whether a completed download should be played rather than streaming.
    ///
    /// Offline it always is, whatever the setting: "never" is a preference about which
    /// copy sounds better, and silence is not a better copy.
    pub fn uses_download(&self, network: NetworkKind) -> bool {
        match self.prefer_downloads.0 {
            2 => true,
            1 => network != NetworkKind::Wifi,
            _ => network == NetworkKind::Offline,
        }
    }

    /// Containers the player cannot decode, converted by the server on every platform.
    ///
    /// One player on both apps since the Rust port (symphonia): FLAC, MP3, AAC and ALAC in
    /// M4A, Ogg Vorbis and WAV play as they are, on the phone too -- where Ogg used to be
    /// converted because AVFoundation had no Vorbis decoder. Opus, WMA, Monkey's Audio and
    /// WavPack are not decoded by it, so those are converted everywhere (the desktop's FFmpeg
    /// used to take them; none are in the library as of 2026-12). Kept explicit rather than
    /// inverted from a supported list, so a container that merely lacks a MIME mapping is
    /// not needlessly converted.
    pub fn needs_transcode(suffix: Option<&str>) -> bool {
        ["opus", "wma", "ape", "wv"].contains(&suffix.unwrap_or("").to_lowercase().as_str())
    }

    /// The server's MP3 conversion, for a format the player cannot read: 320 kbps unless
    /// the ceiling is lower.
    pub fn conversion(&self, network: NetworkKind) -> StreamVariant {
        StreamVariant::Mp3(self.quality(network).max_bit_rate().unwrap_or(320).min(320))
    }

    /// What to ask the server for.
    ///
    /// The ceiling only ever lowers quality: a file already at or under it is fetched as
    /// it is, because converting a 128 kbps MP3 to "320 kbps" adds nothing but a second
    /// generation of loss. Containers iOS cannot decode are converted whatever the
    /// setting — at 320 kbps unless the ceiling is lower.
    pub fn variant(&self, song: &Song, network: NetworkKind) -> StreamVariant {
        let ceiling = self.quality(network).max_bit_rate();
        if Self::needs_transcode(song.suffix.as_deref()) {
            return self.conversion(network);
        }
        let Some(ceiling) = ceiling else {
            return StreamVariant::Original;
        };
        if let Some(rate) = song.bit_rate
            && rate > 0
            && rate <= ceiling
        {
            return StreamVariant::Original;
        }
        StreamVariant::Mp3(ceiling)
    }

    /// The server request for a variant: the endpoint and its query.
    ///
    /// `raw` for the original, never a transcode at full rate: a transcoded response is
    /// chunked with no Content-Length and no byte ranges, which breaks seeking.
    pub fn stream_query(song: &Song, variant: &StreamVariant) -> Vec<(String, String)> {
        match variant {
            StreamVariant::Original => vec![("id".into(), song.id.clone()), ("format".into(), "raw".into())],
            StreamVariant::Mp3(kbps) => vec![
                ("id".into(), song.id.clone()),
                ("format".into(), "mp3".into()),
                ("maxBitRate".into(), kbps.to_string()),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(suffix: &str, bit_rate: Option<i64>) -> Song {
        Song {
            id: "s".into(),
            title: "S".into(),
            suffix: Some(suffix.into()),
            bit_rate,
            ..Default::default()
        }
    }

    #[test]
    fn maximum_asks_for_the_stored_file() {
        let policy = StreamingPolicy::default();
        assert_eq!(
            policy.variant(&song("flac", Some(900)), NetworkKind::Wifi),
            StreamVariant::Original
        );
        assert_eq!(
            policy.variant(&song("flac", Some(900)), NetworkKind::Cellular),
            StreamVariant::Original
        );
    }

    #[test]
    fn a_ceiling_converts_only_what_is_above_it() {
        let policy = StreamingPolicy {
            cellular_quality: StreamQuality::KBPS128,
            ..Default::default()
        };
        assert_eq!(
            policy.variant(&song("flac", Some(900)), NetworkKind::Cellular),
            StreamVariant::Mp3(128)
        );
        // Converting a 128 kbps MP3 to 128 kbps would only add a generation of loss.
        assert_eq!(
            policy.variant(&song("mp3", Some(128)), NetworkKind::Cellular),
            StreamVariant::Original
        );
        assert_eq!(
            policy.variant(&song("mp3", Some(320)), NetworkKind::Cellular),
            StreamVariant::Mp3(128)
        );
        // Wi-Fi is its own setting.
        assert_eq!(
            policy.variant(&song("flac", Some(900)), NetworkKind::Wifi),
            StreamVariant::Original
        );
    }

    #[test]
    fn undecodable_containers_are_converted_and_vorbis_is_not() {
        // One player on both platforms: Opus is converted everywhere, Ogg Vorbis nowhere.
        let mut policy = StreamingPolicy::default();
        assert_eq!(
            policy.variant(&song("opus", Some(160)), NetworkKind::Wifi),
            StreamVariant::Mp3(320)
        );
        policy.wifi_quality = StreamQuality::KBPS192;
        assert_eq!(
            policy.variant(&song("opus", None), NetworkKind::Wifi),
            StreamVariant::Mp3(192)
        );
        assert_eq!(
            policy.variant(&song("ogg", Some(160)), NetworkKind::Wifi),
            StreamVariant::Original
        );
    }

    #[test]
    fn downloads_win_according_to_the_setting_but_always_offline() {
        let mut policy = StreamingPolicy::default();
        assert!(policy.uses_download(NetworkKind::Wifi));

        policy.prefer_downloads = PreferDownloads(1);
        assert!(!policy.uses_download(NetworkKind::Wifi));
        assert!(policy.uses_download(NetworkKind::Cellular));

        policy.prefer_downloads = PreferDownloads(0);
        assert!(!policy.uses_download(NetworkKind::Cellular));
        assert!(policy.uses_download(NetworkKind::Offline));
    }

    #[test]
    fn only_next_track_still_caches_the_next_track() {
        let policy = StreamingPolicy {
            wifi_cache_ahead: 0,
            ..Default::default()
        };
        assert_eq!(policy.tracks_ahead(NetworkKind::Wifi), 1);
        assert_eq!(policy.tracks_ahead(NetworkKind::Cellular), 25);
        assert_eq!(policy.tracks_ahead(NetworkKind::Offline), 0);
    }

    #[test]
    fn cellular_never_caches_less_far_ahead_than_wifi() {
        let mut policy = StreamingPolicy {
            wifi_cache_ahead: 40,
            cellular_cache_ahead: 5,
            ..Default::default()
        };
        assert_eq!(policy.tracks_ahead(NetworkKind::Cellular), 40);
        policy.cellular_cache_ahead = 25;
        policy.wifi_cache_ahead = 15;
        assert_eq!(policy.tracks_ahead(NetworkKind::Cellular), 25);
    }

    #[test]
    fn the_original_is_fetched_raw_so_it_can_be_seeked() {
        let song = song("flac", Some(900));
        let query = StreamingPolicy::stream_query(&song, &StreamVariant::Original);
        assert!(query.contains(&("format".into(), "raw".into())));
        let converted = StreamingPolicy::stream_query(&song, &StreamVariant::Mp3(96));
        assert!(converted.contains(&("format".into(), "mp3".into())));
        assert!(converted.contains(&("maxBitRate".into(), "96".into())));
    }

    #[test]
    fn a_policy_from_an_older_build_still_decodes() {
        let stored = serde_json::to_string(&StreamingPolicy::default()).unwrap();
        let decoded: StreamingPolicy = serde_json::from_str(&stored).unwrap();
        assert_eq!(decoded, StreamingPolicy::default());

        // Only some of the fields, as a build with fewer settings would have written.
        let partial: StreamingPolicy = serde_json::from_str(r#"{"cellularQuality":128}"#).unwrap();
        assert_eq!(partial.cellular_quality, StreamQuality::KBPS128);
        assert_eq!(partial.wifi_cache_ahead, 15);
    }

    #[test]
    fn a_cached_transcode_stands_in_for_a_lower_request() {
        assert!(StreamVariant::Mp3(320).satisfies(&StreamVariant::Mp3(128)));
        assert!(!StreamVariant::Mp3(128).satisfies(&StreamVariant::Mp3(320)));
        assert!(!StreamVariant::Mp3(128).satisfies(&StreamVariant::Original));
        assert!(StreamVariant::Original.satisfies(&StreamVariant::Mp3(320)));
    }
}
