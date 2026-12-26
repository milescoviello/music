use std::fmt;
use std::sync::Arc;

use music_core::models::Song;
use music_engine::transition_clip;
use music_pictures::clip::{ClipPicture, Cover, FRAMES_PER_SECOND, SIDE, Side};
use music_pictures::lettering::{LetterMask, Lettering};
use music_player::clip::ClipSound;

#[derive(Debug, uniffi::Error)]
pub enum ClipError {
    Failed { why: String },
}

impl fmt::Display for ClipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ClipError::Failed { why } = self;
        f.write_str(why)
    }
}

impl std::error::Error for ClipError {}

#[derive(uniffi::Record)]
pub struct ClipLetters {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

#[uniffi::export(with_foreign)]
pub trait ClipLettering: Send + Sync {
    fn line_within(&self, text: String, size: f32, is_bold: bool, widest: f32) -> ClipLetters;
}

pub(crate) struct PhoneLettering(pub(crate) Arc<dyn ClipLettering>);

impl Lettering for PhoneLettering {
    fn line_within(&self, text: &str, size: f32, is_bold: bool, widest: f32) -> LetterMask {
        let drawn = self.0.line_within(text.to_string(), size, is_bold, widest);
        LetterMask {
            width: drawn.width,
            height: drawn.height,
            alpha: drawn.alpha,
        }
    }
}

#[derive(uniffi::Record)]
pub struct ClipCover {
    pub straight_rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl From<ClipCover> for Cover {
    fn from(cover: ClipCover) -> Cover {
        Cover {
            straight_rgba: cover.straight_rgba,
            width: cover.width,
            height: cover.height,
        }
    }
}

#[derive(uniffi::Record)]
pub struct ClipSong {
    pub title: String,
    pub artist: String,
    pub cover_art: Option<String>,
}

impl From<&Song> for ClipSong {
    fn from(song: &Song) -> ClipSong {
        ClipSong {
            title: song.title.clone(),
            artist: song.artist.clone().unwrap_or_default(),
            cover_art: song.cover_art.clone(),
        }
    }
}

#[derive(uniffi::Object)]
pub struct TransitionPair {
    from: Song,
    into: Song,
}

#[derive(uniffi::Record)]
pub struct ShareableTransitions {
    pub last: Option<Arc<TransitionPair>>,
    pub coming: Option<Arc<TransitionPair>>,
}

#[uniffi::export]
pub fn shareable_transitions() -> ShareableTransitions {
    let engine = crate::engine_slot().lock().unwrap().clone();
    let pairs =
        engine.and_then(|engine| engine.ask(|e| (e.playback.last_transition(), e.playback.coming_transition())));
    let (last, coming) = pairs.unwrap_or_default();
    let shareable = |pair: Option<(Song, Song)>| pair.map(|(from, into)| Arc::new(TransitionPair { from, into }));
    ShareableTransitions {
        last: shareable(last),
        coming: shareable(coming),
    }
}

#[uniffi::export]
impl TransitionPair {
    pub fn outgoing(&self) -> ClipSong {
        ClipSong::from(&self.from)
    }

    pub fn incoming(&self) -> ClipSong {
        ClipSong::from(&self.into)
    }

    /// Blocks while both songs are fetched and decoded: never from the main thread.
    pub fn record(
        &self,
        outgoing_cover: Option<ClipCover>,
        incoming_cover: Option<ClipCover>,
        letters: Arc<dyn ClipLettering>,
    ) -> Result<Arc<TransitionClip>, ClipError> {
        let failed = |why: String| ClipError::Failed { why };
        let app = crate::app_slot().lock().unwrap().clone();
        let app = app.ok_or_else(|| failed("the player has not started".into()))?;
        let made = transition_clip::record(&app, self.from.clone(), self.into.clone()).map_err(failed)?;
        let sides = [
            side(self.outgoing(), outgoing_cover),
            side(self.incoming(), incoming_cover),
        ];
        let picture = ClipPicture::new(sides, &made.caption, &made.sound, &PhoneLettering(letters))
            .ok_or_else(|| failed("the picture could not be drawn".into()))?;
        Ok(Arc::new(TransitionClip {
            picture,
            sound: made.sound,
        }))
    }
}

fn side(song: ClipSong, cover: Option<ClipCover>) -> Side {
    Side {
        title: song.title,
        artist: song.artist,
        cover: cover.map(Cover::from),
    }
}

#[derive(uniffi::Object)]
pub struct TransitionClip {
    picture: ClipPicture,
    sound: ClipSound,
}

#[uniffi::export]
impl TransitionClip {
    pub fn side(&self) -> u32 {
        SIDE
    }

    pub fn frames(&self) -> u32 {
        self.picture.frames()
    }

    pub fn frames_per_second(&self) -> u32 {
        FRAMES_PER_SECOND
    }

    pub fn opaque_rgba(&self, index: u32) -> Vec<u8> {
        self.picture.opaque_rgba(index)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sound.rate
    }

    /// As bytes, which cross to Swift in one copy; a list of floats is read one by one.
    pub fn interleaved_stereo_f32_le(&self) -> Vec<u8> {
        self.sound.interleaved.iter().flat_map(|s| s.to_le_bytes()).collect()
    }
}
