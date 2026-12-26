use std::path::Path;
use std::sync::{Arc, Mutex};

use music_engine::models::RepeatMode;
use music_engine::queue::PlaybackQueue;
use music_engine::shown_song::ShownSong;
use music_pictures::clip::Cover;
use music_pictures::face::{Action, Face, Now, Picture, Queue, QueuedSong, Space, Touch};
use music_pictures::shelf::{Entry, Shelf};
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
    listed(shelf().map(|shelf| shelf.entries()))
}

#[uniffi::export]
pub fn listed_classic_skins() -> Vec<ListedSkin> {
    listed(shelf().map(|shelf| shelf.classics()))
}

fn listed(entries: Result<Vec<Entry>, ClipError>) -> Vec<ListedSkin> {
    entries
        .unwrap_or_default()
        .into_iter()
        .map(|entry| ListedSkin {
            id: entry.id,
            name: entry.name,
            by: entry.by,
            is_own: entry.is_own,
        })
        .collect()
}

#[derive(uniffi::Record)]
pub struct AddedSkin {
    pub id: String,
    pub is_classic: bool,
}

#[uniffi::export]
pub fn add_skin(path: String) -> Result<AddedSkin, ClipError> {
    shelf()?
        .add(Path::new(&path))
        .map(|added| AddedSkin {
            id: added.id,
            is_classic: added.is_classic,
        })
        .map_err(failed)
}

#[uniffi::export]
pub fn remove_skin(id: String) -> Result<(), ClipError> {
    shelf()?.remove(&id).map_err(failed)
}

#[uniffi::export]
pub fn open_skin(id: String) -> Result<Arc<PlayerFace>, ClipError> {
    Ok(PlayerFace::of(shelf()?.open(&id).map_err(failed)?, None))
}

#[uniffi::export]
pub fn open_classic_skin(id: String, shows_playlist: bool) -> Result<Arc<PlayerFace>, ClipError> {
    let mut face = shelf()?.open_classic(&id).map_err(failed)?;
    face.show_playlist(shows_playlist);
    let nothing_seen = QueueSeen {
        at: (u64::MAX, 0),
        queue: Arc::default(),
    };
    Ok(PlayerFace::of(Box::new(face), Some(nothing_seen)))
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
pub struct FaceSpace {
    pub width: u32,
    pub height: u32,
    pub above: u32,
    pub below: u32,
}

#[derive(uniffi::Record)]
pub struct FaceRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The parts of a skin that the phone's own controls lie over: only the system can open these.
#[derive(uniffi::Enum)]
pub enum FacePart {
    Menu,
    Output,
    Close,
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
    pub is_pixel_art: bool,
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
    Cancelled,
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
    PlayAt { index: u32 },
    Equalizer,
    Leave,
    Menu,
    Queue,
    Lyrics,
    Output,
}

struct Shown {
    face: Box<dyn Face>,
    pictures: Vec<(u64, Arc<Picture>)>,
    queue: Option<QueueSeen>,
    song: ShownSong,
}

struct QueueSeen {
    at: (u64, usize),
    queue: Arc<Queue>,
}

#[derive(uniffi::Object)]
pub struct PlayerFace {
    shown: Mutex<Shown>,
}

impl PlayerFace {
    fn of(face: Box<dyn Face>, queue: Option<QueueSeen>) -> Arc<PlayerFace> {
        let shown = Shown {
            face,
            pictures: Vec::new(),
            queue,
            song: ShownSong::default(),
        };
        Arc::new(PlayerFace {
            shown: Mutex::new(shown),
        })
    }
}

#[uniffi::export]
impl PlayerFace {
    pub fn set_cover(&self, cover: Option<ClipCover>) {
        let cover = cover.map(Cover::from);
        self.shown.lock().unwrap().face.set_cover(cover);
    }

    pub fn pieces(
        &self,
        now: FaceNow,
        seconds_since_last: f64,
        space: FaceSpace,
        letters: Arc<dyn ClipLettering>,
    ) -> Vec<FacePiece> {
        let mut shown = self.shown.lock().unwrap();
        let space = Space {
            width: space.width,
            height: space.height,
            above: space.above,
            below: space.below,
        };
        let letters = PhoneLettering(letters);
        let mut now = shown.now(now);
        add_sound(&mut now);
        let mut pieces: Vec<_> = shown.face.behind(space.width, space.height).into_iter().collect();
        pieces.extend(shown.face.pieces(&now, seconds_since_last, space, &letters));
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
                    is_pixel_art: piece.is_pixel_art,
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

    pub fn place_of(&self, part: FacePart) -> Option<FaceRect> {
        let action = match part {
            FacePart::Menu => Action::Menu,
            FacePart::Output => Action::Output,
            FacePart::Close => Action::Leave,
        };
        let [x, y, width, height] = self.shown.lock().unwrap().face.place_of(action)?;
        Some(FaceRect { x, y, width, height })
    }

    pub fn can_touch(&self, now: FaceNow, x: f32, y: f32) -> bool {
        let mut shown = self.shown.lock().unwrap();
        let now = shown.now(now);
        shown.face.can_touch(&now, (x, y))
    }

    pub fn touch(&self, now: FaceNow, x: f32, y: f32, touch: FaceTouch) -> Option<FaceAction> {
        let touch = match touch {
            FaceTouch::Began => Touch::Began,
            FaceTouch::Moved => Touch::Moved,
            FaceTouch::Ended => Touch::Ended,
            FaceTouch::Cancelled => Touch::Cancelled,
        };
        let mut shown = self.shown.lock().unwrap();
        let now = shown.now(now);
        let action = shown.face.touch(&now, (x, y), touch)?;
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
            Action::PlayAt(index) => FaceAction::PlayAt { index: index as u32 },
            Action::Equalizer => FaceAction::Equalizer,
            Action::Leave | Action::Minimize | Action::MoveWindow => FaceAction::Leave,
            Action::Menu => FaceAction::Menu,
            Action::Queue => FaceAction::Queue,
            Action::Lyrics => FaceAction::Lyrics,
            Action::Output => FaceAction::Output,
        })
    }
}

impl Shown {
    fn now(&mut self, now: FaceNow) -> Now {
        let mut made = Now {
            title: now.title,
            artist: now.artist,
            album: now.album,
            elapsed: now.elapsed,
            duration: now.duration,
            is_playing: now.is_playing,
            volume: now.volume,
            sample_rate: 48_000.0,
            ..Now::default()
        };
        let engine = crate::engine_slot().lock().unwrap().clone();
        let app = crate::app_slot().lock().unwrap().clone();
        let (Some(engine), Some(app)) = (engine, app) else {
            return made;
        };
        let snapshot = engine.snapshot();
        made.is_shuffled = snapshot.is_shuffled;
        made.repeats = snapshot.repeat != RepeatMode::Off;
        made.has_equalizer = app.audio.state().equalizer;
        if let Some(seen) = &mut self.queue {
            let at = (snapshot.queue_version, snapshot.position);
            if seen.at != at {
                seen.at = at;
                let queue = engine.ask(|engine| queue_of(engine.playback.queue()));
                seen.queue = Arc::new(queue.unwrap_or_default());
            }
            made.queue = seen.queue.clone();
        } else {
            self.song.follow(&app, snapshot.current.as_ref());
            made.waveform = self.song.waveform.clone();
            made.format = self.song.format.clone();
        }
        if let Some(song) = &snapshot.current {
            made.kilobits = song.bit_rate.unwrap_or(0).max(0) as u32;
            made.kilohertz = song.sampling_rate.unwrap_or(0).max(0) as u32 / 1_000;
            made.is_stereo = song.channel_count != Some(1);
        }
        made
    }
}

fn queue_of(queue: &PlaybackQueue) -> Queue {
    let songs = queue.order.iter().filter_map(|index| queue.tracks.get(*index));
    Queue {
        at: queue.position,
        songs: songs
            .map(|song| QueuedSong {
                title: song.title.clone(),
                artist: song.artist.clone().unwrap_or_default(),
                seconds: song.duration.unwrap_or(0) as f64,
            })
            .collect(),
    }
}

fn add_sound(now: &mut Now) {
    let slot = spectrum_slot().lock().unwrap();
    if let Some(buffer) = slot.as_ref().and_then(|buffer| buffer.lock().ok()) {
        now.samples = vec![0.0; sample_buffer::CAPACITY];
        now.sample_rate = buffer.sample_rate;
        buffer.snapshot(&mut now.samples);
        now.levels = buffer.levels();
    }
}
