use std::path::Path;
use std::sync::{Arc, Mutex};

use music_pictures::clip::Cover;
use music_pictures::face::{Action, Face, Now, Picture, Touch};
use music_pictures::shelf::Shelf;
use music_player::sample_buffer;

use crate::spectrum_slot;
use crate::transition_clip::{ClipCover, ClipError, ClipLettering, PhoneLettering};

#[derive(uniffi::Record)]
pub struct ListedSkin {
    pub id: String,
    pub name: String,
    pub by: String,
    pub is_own: bool,
}

fn shelf() -> Result<Shelf, ClipError> {
    let app = crate::app_slot().lock().unwrap().clone();
    let app = app.ok_or_else(|| failed("the player has not started".into()))?;
    Ok(Shelf::new(app.paths.root.join("Skins")))
}

fn failed(why: String) -> ClipError {
    ClipError::Failed { why }
}

#[uniffi::export]
pub fn listed_skins() -> Vec<ListedSkin> {
    let entries = shelf().map(|shelf| shelf.entries()).unwrap_or_default();
    entries
        .into_iter()
        .map(|entry| ListedSkin {
            id: entry.id,
            name: entry.name,
            by: entry.by,
            is_own: entry.is_own,
        })
        .collect()
}

#[uniffi::export]
pub fn add_skin(path: String) -> Result<String, ClipError> {
    shelf()?.add(Path::new(&path)).map_err(failed)
}

#[uniffi::export]
pub fn remove_skin(id: String) -> Result<(), ClipError> {
    shelf()?.remove(&id).map_err(failed)
}

#[uniffi::export]
pub fn open_skin(id: String) -> Result<Arc<PlayerFace>, ClipError> {
    let face = shelf()?.open(&id).map_err(failed)?;
    Ok(Arc::new(PlayerFace {
        shown: Mutex::new(Shown {
            face,
            pictures: Vec::new(),
        }),
    }))
}

#[derive(uniffi::Record)]
pub struct FaceNow {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub elapsed: f64,
    pub duration: f64,
    pub is_playing: bool,
    pub volume: f64,
}

#[derive(uniffi::Record)]
pub struct FacePiece {
    pub key: u64,
    pub xx: f32,
    pub yx: f32,
    pub xy: f32,
    pub yy: f32,
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
}

#[derive(uniffi::Record)]
pub struct FacePicture {
    pub width: u32,
    pub height: u32,
    pub premultiplied_rgba: Vec<u8>,
}

#[derive(uniffi::Enum)]
pub enum FaceTouch {
    Began,
    Moved,
    Ended,
}

#[derive(uniffi::Enum)]
pub enum FaceAction {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Seek { position: f64 },
    Volume { level: f64 },
}

struct Shown {
    face: Box<dyn Face>,
    pictures: Vec<(u64, Arc<Picture>)>,
}

#[derive(uniffi::Object)]
pub struct PlayerFace {
    shown: Mutex<Shown>,
}

#[uniffi::export]
impl PlayerFace {
    pub fn width(&self) -> f32 {
        self.shown.lock().unwrap().face.size().0
    }

    pub fn height(&self) -> f32 {
        self.shown.lock().unwrap().face.size().1
    }

    pub fn set_cover(&self, cover: Option<ClipCover>) {
        let cover = cover.map(Cover::from);
        self.shown.lock().unwrap().face.set_cover(cover);
    }

    pub fn pieces(
        &self,
        now: FaceNow,
        seconds_since_last: f64,
        canvas_width: u32,
        canvas_height: u32,
        letters: Arc<dyn ClipLettering>,
    ) -> Vec<FacePiece> {
        let mut shown = self.shown.lock().unwrap();
        let canvas = (canvas_width, canvas_height);
        let letters = PhoneLettering(letters);
        let pieces = shown
            .face
            .pieces(&with_sound(now), seconds_since_last, canvas, &letters);
        shown.pictures = pieces.iter().map(|piece| (piece.key, piece.picture.clone())).collect();
        pieces
            .iter()
            .map(|piece| {
                let [xx, yx, xy, yy, x, y] = piece.place;
                FacePiece {
                    key: piece.key,
                    xx,
                    yx,
                    xy,
                    yy,
                    x,
                    y,
                    opacity: piece.opacity,
                }
            })
            .collect()
    }

    /// Asked for once a key: the pictures seldom change, and crossing over copies them.
    pub fn picture(&self, key: u64) -> Option<FacePicture> {
        let shown = self.shown.lock().unwrap();
        let (_, picture) = shown.pictures.iter().find(|(known, _)| *known == key)?;
        Some(FacePicture {
            width: picture.width,
            height: picture.height,
            premultiplied_rgba: picture.premultiplied_rgba.clone(),
        })
    }

    pub fn can_touch(&self, now: FaceNow, x: f32, y: f32) -> bool {
        let shown = self.shown.lock().unwrap();
        shown.face.can_touch(&silent(now), (x, y))
    }

    pub fn touch(&self, now: FaceNow, x: f32, y: f32, touch: FaceTouch) -> Option<FaceAction> {
        let touch = match touch {
            FaceTouch::Began => Touch::Began,
            FaceTouch::Moved => Touch::Moved,
            FaceTouch::Ended => Touch::Ended,
        };
        let action = self.shown.lock().unwrap().face.touch(&silent(now), (x, y), touch)?;
        Some(match action {
            Action::PlayPause => FaceAction::PlayPause,
            Action::Play => FaceAction::Play,
            Action::Pause | Action::Stop => FaceAction::Pause,
            Action::Next => FaceAction::Next,
            Action::Previous => FaceAction::Previous,
            Action::Shuffle => FaceAction::Shuffle,
            Action::Repeat => FaceAction::Repeat,
            Action::Seek(position) => FaceAction::Seek { position },
            Action::Volume(level) => FaceAction::Volume { level },
        })
    }
}

fn silent(now: FaceNow) -> Now {
    Now {
        title: now.title,
        artist: now.artist,
        album: now.album,
        elapsed: now.elapsed,
        duration: now.duration,
        is_playing: now.is_playing,
        volume: now.volume,
        sample_rate: 48_000.0,
        ..Now::default()
    }
}

fn with_sound(now: FaceNow) -> Now {
    let mut now = silent(now);
    let slot = spectrum_slot().lock().unwrap();
    if let Some(buffer) = slot.as_ref().and_then(|buffer| buffer.lock().ok()) {
        now.samples = vec![0.0; sample_buffer::CAPACITY];
        now.sample_rate = buffer.sample_rate;
        buffer.snapshot(&mut now.samples);
    }
    now
}
