use std::sync::Arc;

use music_core::models::Song;
use music_player::clip::{self, ClipSound};
use music_player::dsp::{DspChain, DspStore};
use music_player::output::{Fade, Policy};
use music_player::source::TrackSource;

use crate::app::{App, EngineContext};
use crate::controller::PlaybackPolicy;

const RATE: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Last,
    Coming,
}

pub struct Recording {
    pub from: Song,
    pub into: Song,
    pub sound: ClipSound,
    pub caption: String,
}

pub async fn pair(app: &Arc<App>, which: Which) -> Option<(Song, Song)> {
    app.engine_ask(move |e| match which {
        Which::Last => e.playback.last_transition(),
        Which::Coming => e.playback.coming_transition(),
    })
    .await
    .flatten()
}

/// Blocking: both tracks are opened and decoded, over the network when neither is here.
pub fn record(app: &Arc<App>, from: Song, into: Song) -> Result<Recording, String> {
    let policy = PlaybackPolicy::new(Arc::new(EngineContext(app.clone())));
    let levelled_without_equalizer = Arc::new(DspStore::new());
    let source = |song: &Song| {
        let location = policy
            .locate(song)
            .ok_or_else(|| format!("\u{201c}{}\u{201d} cannot be reached from here", song.title))?;
        let chain = DspChain::new(song.replay_gain.clone(), levelled_without_equalizer.clone());
        Ok::<_, String>(TrackSource::new(song.clone(), location, RATE, Some(chain)))
    };
    let fade = policy.transition(&from, &into);
    let caption = caption(fade.as_ref());
    let sound = clip::record(source(&from)?, source(&into)?, fade)?;
    Ok(Recording {
        from,
        into,
        sound,
        caption,
    })
}

fn caption(fade: Option<&Fade>) -> String {
    match fade {
        Some(Fade { beats: Some(beats), .. }) => {
            let bpm = 60.0 * beats.beats as f64 / beats.overlap().max(0.001);
            format!("Beat-matched at {bpm:.0} BPM")
        }
        Some(fade) => format!("Crossfade, {:.1} seconds", fade.overlap),
        None => "Gapless".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use music_player::beatmatch::Plan;

    use super::*;

    #[test]
    fn the_caption_says_how_the_two_were_joined() {
        assert_eq!(caption(None), "Gapless");
        let mut fade = Fade {
            overlap: 4.25,
            beats: None,
            plain_because: Some("tempos too far apart".into()),
        };
        assert_eq!(caption(Some(&fade)), "Crossfade, 4.2 seconds");
        fade.beats = Some(Plan {
            start: 100.0,
            outgoing_duration: 110.0,
            rate: 1.02,
            ease_out: 2.0,
            beats: 16,
            cut: 2.0,
            at_section_start: false,
            on_the_bar: true,
        });
        assert_eq!(caption(Some(&fade)), "Beat-matched at 120 BPM");
    }
}
