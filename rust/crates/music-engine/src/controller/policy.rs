//! Where each song's bytes come from, its processing chain and how a transition sounds:
//! the answers the player asks for, from any thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use music_core::models::Song;
use music_player::dsp::DspChain;
use music_player::output::{Fade, Policy};
use music_player::track::MediaLocation;

use crate::context::{AppContext, Delivery, Network, Variant};

/// The answers the player asks for, from any thread: where a song's bytes are, its chain,
/// and how a transition should sound. Shared with the controller, which reads `sources` for
/// the log.
pub struct PlaybackPolicy {
    app: Arc<dyn AppContext>,
    /// Where each track was found when the output asked, for the log and the signal path.
    sources: Mutex<HashMap<String, Delivery>>,
    /// The last pair whose fade was logged: once a pair is enough unless the answer changes.
    last_fade_note: Mutex<String>,
}

impl PlaybackPolicy {
    pub fn new(app: Arc<dyn AppContext>) -> Arc<Self> {
        Arc::new(PlaybackPolicy {
            app,
            sources: Mutex::new(HashMap::new()),
            last_fade_note: Mutex::new(String::new()),
        })
    }

    pub fn source_of(&self, song_id: &str) -> Option<String> {
        self.delivery_of(song_id).map(|delivery| delivery.to_string())
    }

    pub fn delivery_of(&self, song_id: &str) -> Option<Delivery> {
        self.sources.lock().unwrap().get(song_id).copied()
    }

    fn located(&self, song: &Song, from: Delivery, location: MediaLocation) -> MediaLocation {
        let mut sources = self.sources.lock().unwrap();
        if sources.len() > 100 {
            sources.clear();
        }
        sources.insert(song.id.clone(), from);
        location
    }

    fn note_fade(&self, from: &Song, to: &Song, what: &str) {
        let note = format!("{}>{}: {what}", from.id, to.id);
        let mut last = self.last_fade_note.lock().unwrap();
        if *last == note {
            return;
        }
        *last = note;
        self.app.log(
            "fades",
            &format!(
                "\u{201c}{}\u{201d} into \u{201c}{}\u{201d}: {what}",
                from.title, to.title
            ),
        );
    }

    /// Whether `locate` plays a song from its stored file rather than a server conversion.
    fn plays_stored_file(&self, song: &Song) -> bool {
        let app = &self.app;
        if needs_transcode(song.suffix.as_deref()) {
            return false;
        }
        let network = app.network();
        if app.download_path(song).is_some() && app.uses_download(network) {
            return app.download_is_original(&song.id);
        }
        let variant = app.variant(song, network);
        if network == Network::Offline || app.cached_file(&song.id, variant).is_some() {
            return app.cached_file(&song.id, Variant::Original).is_some();
        }
        variant == Variant::Original
    }
}

impl Policy for PlaybackPolicy {
    /// Where a song's bytes are, in Plexamp's order: a download (if the setting prefers it on
    /// this network), then a cached copy at least as good as this network asks for, then
    /// another device's download if the server is out of reach, then the stream. Each but a
    /// conversion carries the server's conversion of the song, for bytes that will not decode.
    fn locate(&self, song: &Song) -> Option<MediaLocation> {
        let app = &self.app;
        let network = app.network();
        let download = app.download_path(song);
        let variant = app.variant(song, network);
        let mut is_conversion = false;
        let (from, location) = if let Some(path) = download.clone().filter(|_| app.uses_download(network)) {
            (Delivery::Download, file(path))
        } else if let Some(cached) = app.cached_file(&song.id, variant) {
            (Delivery::Cache, file(cached))
        } else if network != Network::Offline
            && app.is_server_silent()
            && download.is_none()
            && let Some(peer) = app.peer_url(song)
        {
            (Delivery::Peer, stream(peer, original_mime(song)))
        } else if network == Network::Offline
            && let Some(local) = download.or_else(|| app.any_cached_file(&song.id))
        {
            (Delivery::Offline, file(local))
        } else {
            let url = app.stream_url(song, variant)?;
            is_conversion = variant == Variant::Mp3;
            let mime = if is_conversion {
                Some("audio/mpeg".into())
            } else {
                original_mime(song)
            };
            (Delivery::Stream(variant, network), stream(url, mime))
        };
        let fallback = if is_conversion || network == Network::Offline || app.is_server_silent() {
            None
        } else {
            app.converted_url(song)
                .map(|url| Box::new(stream(url, Some("audio/mpeg".into()))))
        };
        Some(self.located(song, from, MediaLocation { fallback, ..location }))
    }

    fn make_chain(&self, song: &Song) -> Option<DspChain> {
        self.app.make_chain(song)
    }

    /// Sweet Fades' rule, then a beat-matched start for the fade when the setting is on and
    /// both tracks play from their stored files (the beats were measured on those).
    fn transition(&self, from: &Song, to: &Song) -> Option<Fade> {
        let overlap = self.app.transition_overlap(from, to)?;
        let mut fade = Fade { overlap, beats: None };
        if !self.app.beat_matched_fades() {
            return Some(fade);
        }
        if !self.plays_stored_file(from) || !self.plays_stored_file(to) {
            self.note_fade(
                from,
                to,
                "plain fade: one of them plays from a converted copy, whose beats can be off",
            );
            return Some(fade);
        }
        match self.app.beat_match(from, to, overlap) {
            Ok(plan) => {
                let bpm = 60.0 * plan.beats as f64 / plan.overlap().max(0.001);
                self.note_fade(
                    from,
                    to,
                    &format!(
                        "beat-matched: {} beats ({:.1} s, about {:.0} BPM), the incoming one at {:.1}% speed",
                        plan.beats,
                        plan.overlap(),
                        bpm,
                        plan.rate * 100.0
                    ),
                );
                fade.beats = Some(plan);
            }
            Err(refusal) => self.note_fade(from, to, &format!("plain fade: {refusal}")),
        }
        Some(fade)
    }
}

pub fn needs_transcode(suffix: Option<&str>) -> bool {
    music_core::streaming::StreamingPolicy::needs_transcode(suffix)
}

fn file(path: String) -> MediaLocation {
    MediaLocation {
        url: path,
        mime_type: None,
        is_local: true,
        fallback: None,
    }
}

fn stream(url: String, mime_type: Option<String>) -> MediaLocation {
    MediaLocation {
        url,
        mime_type,
        is_local: false,
        fallback: None,
    }
}

fn original_mime(song: &Song) -> Option<String> {
    song.content_type.clone().or_else(|| mime_type(song.suffix.as_deref()))
}

fn mime_type(suffix: Option<&str>) -> Option<String> {
    Some(
        match suffix?.to_ascii_lowercase().as_str() {
            "flac" => "audio/flac",
            "mp3" => "audio/mpeg",
            "m4a" | "aac" | "mp4" => "audio/mp4",
            "wav" => "audio/wav",
            "aiff" | "aif" => "audio/aiff",
            _ => return None,
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Copies {
        network: Network,
        variant: Variant,
        download: Option<String>,
        silent: bool,
    }

    impl AppContext for Copies {
        fn network(&self) -> Network {
            self.network
        }
        fn download_path(&self, _song: &Song) -> Option<String> {
            self.download.clone()
        }
        fn variant(&self, _song: &Song, _network: Network) -> Variant {
            self.variant
        }
        fn stream_url(&self, song: &Song, variant: Variant) -> Option<String> {
            Some(format!("stream/{}/{variant:?}", song.id))
        }
        fn converted_url(&self, song: &Song) -> Option<String> {
            Some(format!("converted/{}", song.id))
        }
        fn is_server_silent(&self) -> bool {
            self.silent
        }
    }

    fn locate(app: Copies) -> MediaLocation {
        let song = Song {
            id: "a".into(),
            suffix: Some("flac".into()),
            ..Default::default()
        };
        PlaybackPolicy::new(Arc::new(app)).locate(&song).expect("a location")
    }

    fn copies(download: Option<&str>, variant: Variant) -> Copies {
        Copies {
            network: Network::Wifi,
            variant,
            download: download.map(str::to_string),
            silent: false,
        }
    }

    fn fallback_of(location: &MediaLocation) -> Option<&str> {
        location.fallback.as_deref().map(|f| f.url.as_str())
    }

    #[test]
    fn a_download_and_an_original_stream_carry_the_servers_conversion() {
        let download = locate(copies(Some("/media/a.opus"), Variant::Original));
        assert_eq!(download.url, "/media/a.opus");
        assert_eq!(fallback_of(&download), Some("converted/a"));
        let original = locate(copies(None, Variant::Original));
        assert_eq!(original.url, "stream/a/Original");
        assert_eq!(fallback_of(&original), Some("converted/a"));
    }

    #[test]
    fn a_conversion_has_nothing_to_fall_back_on() {
        let converted = locate(copies(None, Variant::Mp3));
        assert_eq!(converted.url, "stream/a/Mp3");
        assert_eq!(fallback_of(&converted), None);
    }

    #[test]
    fn offline_or_with_the_server_silent_there_is_no_conversion_to_ask_for() {
        let offline = locate(Copies {
            network: Network::Offline,
            ..copies(Some("/media/a.opus"), Variant::Original)
        });
        assert_eq!(fallback_of(&offline), None);
        let silent = locate(Copies {
            silent: true,
            ..copies(Some("/media/a.opus"), Variant::Original)
        });
        assert_eq!(fallback_of(&silent), None);
    }
}
