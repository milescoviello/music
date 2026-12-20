//! A track's analysis (the server's `music-analyse` worker, or an app's own pass): the one
//! document the server stores and serves and an app caches, and the store that keeps the
//! last copy of each on disk. Times are seconds from the start of the track; every value
//! is estimated from the audio.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};

use crate::sonic::{SonicClient, SonicError};

mod facts;
pub use facts::{Fact, FactGroup, camelot, facts, keys_mix, section_title};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub version: u32,
    pub duration: f64,
    pub loudness: Loudness,
    /// Momentary loudness every 100 ms in LUFS, floored at -40: the seek bar's levels.
    pub levels: Vec<f32>,
    pub tempo: Option<Tempo>,
    pub key: Option<Key>,
    pub chords: Vec<Chord>,
    pub sections: Vec<Section>,
    /// How much the music changes at each moment: where sections were cut.
    pub novelty: Curve,
    /// RMS level in dBFS over the track.
    pub energy: Curve,
    pub spectrogram: Spectrogram,
    /// `None` without the network, which is what hears the voice.
    pub vocals: Option<Vocals>,
    /// The network's tags, most likely first.
    pub tags: Vec<Tag>,
    pub fingerprint: Fingerprint,
    pub summary: Summary,
    /// Where the spectrum stops; `None` in a document made before the check was part of
    /// the analysis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth: Option<Bandwidth>,
    /// What the server adds about the library around the track when it serves the document;
    /// not part of the analysis, and never in a document an analysis makes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<InLibrary>,
}

/// The check of where a track's spectrum stops (`music_analysis::bandwidth`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bandwidth {
    /// `None`: too quiet throughout to say.
    pub reach: Option<Reach>,
}

/// What the top of a track's spectrum says of where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Reach {
    /// Up to half the sample rate, or falling away there as a recording does.
    Full,
    /// Cut at a shelf at 21 kHz or below, well under half the rate: probably from a lossy
    /// file.
    LossySource { cutoff_hz: f32 },
    /// A high-resolution file with nothing above a CD rate's half: probably made from one.
    Upsampled { cutoff_hz: f32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InLibrary {
    /// The analysed tracks' average integrated loudness, LUFS.
    pub loudness_average: Option<f64>,
    /// The track's other copies of its recording, found by fingerprint.
    #[serde(default)]
    pub copies: Vec<Copy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Copy {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// "FLAC", "MP3".
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    /// LUFS, gated, over the whole track.
    pub integrated: Option<f64>,
    /// LU between the quiet and loud parts (EBU Tech 3342).
    pub range: Option<f64>,
    /// dBTP, from 4x oversampling.
    pub true_peak: Option<f64>,
    pub sample_peak: Option<f64>,
    /// dBFS.
    pub rms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tempo {
    pub bpm: f64,
    /// How steady and clear the beat is, on the 0 to 5.32 scale the stored beats used.
    pub confidence: f64,
    pub beats: Vec<f32>,
    pub downbeats: Vec<f32>,
    /// Beats in a bar: 3 or 4.
    pub meter: u8,
}

/// The twelve notes as keys, chords and the pitch-class summary name them, from C.
pub const PITCH_CLASSES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    /// One of [`PITCH_CLASSES`].
    pub tonic: String,
    /// "major" or "minor".
    pub scale: String,
    /// The profile's correlation with the music, 0 to 1.
    pub strength: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chord {
    pub start: f32,
    pub end: f32,
    /// "C", "Am", or "N" where no chord sounds.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub start: f32,
    pub end: f32,
    /// Sections that sound alike share a letter: "A", "B", "C".
    pub group: String,
    /// "intro", "verse", "chorus", "bridge", "outro" or "section": a guess from where the
    /// section falls, how often its group returns and how loud it is.
    pub name: String,
}

/// Values at a fixed rate from the start of the track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Curve {
    /// Values per second.
    pub rate: f32,
    pub values: Vec<f32>,
}

/// A grid of levels: `bands` rows, one column every `1 / rate` seconds, column after
/// column, 0 for the track's quietest and 255 for its loudest, in base64.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spectrogram {
    pub bands: u16,
    pub rate: f32,
    pub low_hz: f32,
    pub high_hz: f32,
    /// What 0 and 255 stand for, in dB.
    pub floor_db: f32,
    pub ceiling_db: f32,
    pub data: String,
}

impl Spectrogram {
    pub fn cells(&self) -> Vec<u8> {
        STANDARD.decode(&self.data).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vocals {
    /// The part of the track with a voice in it, 0 to 1.
    pub share: f32,
    pub spans: Vec<Span>,
    /// Mostly without a voice.
    pub instrumental: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: f32,
    pub end: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub name: String,
    pub score: f32,
}

/// Sub-fingerprints of 32 bits, `rate` per second, in base64 (little-endian u32).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprint {
    pub rate: f32,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Spectral centroid, Hz: higher is brighter.
    pub brightness: Option<f32>,
    /// Side over mid energy: 0 for mono.
    pub stereo_width: Option<f32>,
    /// How far the tuning is from A = 440 Hz, in cents.
    pub tuning: Option<f32>,
    pub silence_at_start: f32,
    pub silence_at_end: f32,
    pub intro: Option<f32>,
    pub outro: Option<f32>,
    /// True peak over the integrated loudness, dB: how much room the peaks have.
    pub peak_to_loudness: Option<f32>,
    /// Peak over RMS, dB.
    pub crest: Option<f32>,
    /// The part of the track, 0 to 1, louder than its average.
    pub energy: Option<f32>,
    /// How much each pitch class sounds over the whole track, C first, the loudest 1.
    pub pitch_classes: Vec<f32>,
}

/// Little-endian u32s from base64: a fingerprint's sub-fingerprints.
pub fn decode_u32(text: &str) -> Vec<u32> {
    STANDARD
        .decode(text)
        .unwrap_or_default()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

/// The last copy of each track's analysis from one server, one JSON file a track: the same
/// id can be other music on another server. A copy with the detailed spectrogram is about
/// a megabyte, so the copies written longest ago go once they pass `KEPT_BYTES`.
pub struct AnalysisStore {
    folder: PathBuf,
    most_bytes: u64,
}

pub const KEPT_BYTES: u64 = 400 << 20;

impl AnalysisStore {
    pub fn for_server(caches: &Path, base_url: &str) -> Self {
        let server = Md5::digest(base_url.as_bytes());
        AnalysisStore {
            folder: caches.join("analysis").join(format!("{server:x}")),
            most_bytes: KEPT_BYTES,
        }
    }

    /// The analyses made on this device for tracks the server had not analysed, apart from
    /// the server's copies: a "not analysed yet" from the server removes its copy, not these.
    pub fn made_here(caches: &Path, base_url: &str) -> Self {
        let server = Md5::digest(base_url.as_bytes());
        AnalysisStore {
            folder: caches.join("analysis-made-here").join(format!("{server:x}")),
            most_bytes: KEPT_BYTES,
        }
    }

    /// The copies kept with downloads, in Application Support: never trimmed, and only
    /// the downloads' (`keep_only`).
    pub fn for_downloads(analyses: &Path, base_url: &str) -> Self {
        let server = Md5::digest(base_url.as_bytes());
        AnalysisStore {
            folder: analyses.join(format!("{server:x}")),
            most_bytes: u64::MAX,
        }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{:x}.json", Md5::digest(id.as_bytes())))
    }

    /// At most `bytes` of copies, the ones written longest ago going first.
    pub fn limited_to(self, bytes: u64) -> Self {
        AnalysisStore {
            most_bytes: bytes,
            ..self
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.file(id).exists()
    }

    /// Removes the copies of every track but `ids`.
    pub fn keep_only<'a>(&self, ids: impl IntoIterator<Item = &'a str>) {
        let wanted: std::collections::HashSet<PathBuf> = ids.into_iter().map(|id| self.file(id)).collect();
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json") && !wanted.contains(&path) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    pub fn forget_all(&self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }

    /// The copy kept, if it reads.
    pub fn kept(&self, id: &str) -> Option<Analysis> {
        let bytes = std::fs::read(self.file(id)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Written to a new file and renamed over the old, so a reader never sees half of it.
    pub fn keep(&self, id: &str, analysis: &Analysis) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let file = self.file(id);
        let partial = file.with_extension("json.part");
        std::fs::write(&partial, serde_json::to_vec(analysis)?)?;
        std::fs::rename(&partial, &file)?;
        self.trim();
        Ok(())
    }

    /// The copies written longest ago, removed until the rest fit in `most_bytes`.
    fn trim(&self) {
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let metadata = entry.metadata().ok()?;
                Some((metadata.modified().ok()?, metadata.len(), entry.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        files.sort_by_key(|(written, _, _)| *written);
        for (_, size, path) in files {
            if total <= self.most_bytes {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= size;
            }
        }
    }

    pub fn forget(&self, id: &str) {
        let _ = std::fs::remove_file(self.file(id));
    }

    /// The server's analysis with its spectrogram in detail, kept for next time; `None` when
    /// it has none yet (and then the copy kept is withdrawn). When the server cannot be
    /// asked, the copy kept, marked so. The server makes the detailed spectrogram the first
    /// time it is asked, hence the longer wait.
    pub async fn fetch(&self, client: &SonicClient, id: &str) -> Result<Fetched, SonicError> {
        let path = format!(
            "/v1/tracks/{}/analysis",
            url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>()
        );
        let detail = [("detail".to_string(), "1".to_string())];
        match client
            .get_if_present::<Analysis>(&path, &detail, Duration::from_secs(30))
            .await
        {
            Ok(Some(analysis)) => {
                let _ = self.keep(id, &analysis);
                Ok(Fetched::Server(analysis))
            }
            Ok(None) => {
                self.forget(id);
                Ok(Fetched::NotYet)
            }
            Err(error) => match self.kept(id) {
                Some(analysis) => Ok(Fetched::Kept(analysis)),
                None => Err(error),
            },
        }
    }
}

/// Where an analysis came from.
#[derive(Debug, Clone, PartialEq)]
pub enum Fetched {
    Server(Analysis),
    /// The copy kept, the server out of reach.
    Kept(Analysis),
    /// The server has not analysed the track yet.
    NotYet,
    /// Made on this device, as the server has not analysed the track yet (no tags or voice).
    Here(Analysis),
}

impl Fetched {
    pub fn analysis(&self) -> Option<&Analysis> {
        match self {
            Fetched::Server(a) | Fetched::Kept(a) | Fetched::Here(a) => Some(a),
            Fetched::NotYet => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn sample() -> Analysis {
        serde_json::from_str(SAMPLE).expect("the sample reads")
    }

    const SAMPLE: &str = r#"{"version":3,"duration":12.5,"loudness":{"integrated":-9.5,"range":4.0,"truePeak":-0.3,"samplePeak":-0.5,"rms":-12.0},"levels":[-40.0,-12.0],"tempo":{"bpm":120.0,"confidence":3.9,"beats":[0.5,1.0],"downbeats":[0.5],"meter":4},"key":{"tonic":"A","scale":"minor","strength":0.8},"chords":[{"start":0.0,"end":2.0,"label":"Am"}],"sections":[{"start":0.0,"end":12.5,"group":"A","name":"section"}],"novelty":{"rate":2.0,"values":[0.0]},"energy":{"rate":2.0,"values":[-20.0]},"spectrogram":{"bands":2,"rate":4.0,"lowHz":40.0,"highHz":11000.0,"floorDb":-80.0,"ceilingDb":0.0,"data":"AP8="},"vocals":{"share":0.5,"spans":[{"start":3.0,"end":6.0}],"instrumental":false},"tags":[{"name":"rock","score":0.4}],"fingerprint":{"rate":43.07,"data":"AQAAAA=="},"summary":{"brightness":2000.0,"stereoWidth":0.2,"tuning":-3.0,"silenceAtStart":0.1,"silenceAtEnd":0.2,"intro":null,"outro":null,"peakToLoudness":9.2,"crest":11.5,"energy":0.5,"pitchClasses":[1.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.5,0.0,0.0]}}"#;

    #[test]
    fn analyses_made_here_are_kept_apart_from_the_servers() {
        let caches = std::env::temp_dir().join(format!("analysis-here-{}", std::process::id()));
        let (server, here) = (
            AnalysisStore::for_server(&caches, "https://music.example"),
            AnalysisStore::made_here(&caches, "https://music.example"),
        );
        here.keep("song-a", &sample()).unwrap();
        server.keep("song-a", &sample()).unwrap();
        server.forget("song-a");
        assert!(server.kept("song-a").is_none());
        assert_eq!(here.kept("song-a"), Some(sample()));
        let _ = std::fs::remove_dir_all(&caches);
    }

    #[test]
    fn a_document_reads_and_its_packed_parts_unpack() {
        let a = sample();
        assert_eq!(a.spectrogram.cells(), vec![0, 255]);
        assert_eq!(decode_u32(&a.fingerprint.data), vec![1]);
        assert_eq!(a.key.as_ref().map(|k| k.tonic.as_str()), Some("A"));
    }

    #[test]
    fn the_copies_written_longest_ago_go_once_they_pass_the_space_kept() {
        let dir = std::env::temp_dir().join(format!("analysis-trim-{}", std::process::id()));
        let mut store = AnalysisStore::for_server(&dir, "http://one.invalid");
        let size = serde_json::to_vec(&sample()).unwrap().len() as u64;
        store.most_bytes = size * 2;
        let start = SystemTime::now() - Duration::from_secs(600);
        for (n, id) in ["t1", "t2"].iter().enumerate() {
            store.keep(id, &sample()).unwrap();
            let file = std::fs::File::options().write(true).open(store.file(id)).unwrap();
            file.set_modified(start + Duration::from_secs(n as u64 * 60)).unwrap();
        }
        store.keep("t3", &sample()).unwrap();
        assert_eq!(store.kept("t1"), None);
        assert_eq!(store.kept("t2"), Some(sample()));
        assert_eq!(store.kept("t3"), Some(sample()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_kept_with_downloads_are_never_trimmed_and_only_the_downloads_stay() {
        let dir = std::env::temp_dir().join(format!("analysis-downloads-{}", std::process::id()));
        let store = AnalysisStore::for_downloads(&dir, "http://one.invalid");
        for id in ["t1", "t2", "t3"] {
            store.keep(id, &sample()).unwrap();
        }
        assert!(["t1", "t2", "t3"].iter().all(|id| store.has(id)));
        store.keep_only(["t1", "t3"]);
        assert!(store.has("t1") && !store.has("t2") && store.has("t3"));
        store.forget_all();
        assert!(!store.has("t1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_copy_is_per_server_and_per_track() {
        let dir = std::env::temp_dir().join(format!("analysis-store-{}", std::process::id()));
        let one = AnalysisStore::for_server(&dir, "http://one.invalid");
        let two = AnalysisStore::for_server(&dir, "http://two.invalid");
        one.keep("t1", &sample()).unwrap();
        assert_eq!(one.kept("t1"), Some(sample()));
        assert_eq!(two.kept("t1"), None);
        assert_eq!(one.kept("t2"), None);
        one.forget("t1");
        assert_eq!(one.kept("t1"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
