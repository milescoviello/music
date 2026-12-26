use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::clip::Cover;
use crate::lettering::Lettering;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub elapsed: f64,
    pub duration: f64,
    pub is_playing: bool,
    pub volume: f64,
    pub is_shuffled: bool,
    pub repeats: bool,
    pub kilobits: u32,
    pub kilohertz: u32,
    pub is_stereo: bool,
    pub samples: Vec<f32>,
    pub queue: Arc<Queue>,
    pub has_equalizer: bool,
    pub sample_rate: f64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Queue {
    pub at: usize,
    pub songs: Vec<QueuedSong>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueuedSong {
    pub title: String,
    pub artist: String,
    pub seconds: f64,
}

impl Now {
    pub fn position(&self) -> f64 {
        if self.duration > 0.0 {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Seek(f64),
    Volume(f64),
    PlayAt(usize),
    Equalizer,
    MoveWindow,
    Minimize,
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    Began,
    Moved,
    Ended,
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub premultiplied_rgba: Vec<u8>,
}

/// A part of a face, drawn once and then only moved: the graphics chip puts the parts together, so a
/// face in motion costs the processor next to nothing.
#[derive(Clone)]
pub struct Piece {
    pub key: u64,
    pub picture: Arc<Picture>,
    pub place: [f32; 6],
    pub opacity: f32,
    pub is_pixel_art: bool,
}

pub fn new_key() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

pub trait Face: Send {
    fn size(&self) -> (f32, f32);
    fn set_cover(&mut self, cover: Option<Cover>);
    fn pieces(&mut self, now: &Now, seconds_since_last: f64, canvas: (u32, u32), letters: &dyn Lettering)
    -> Vec<Piece>;
    fn can_touch(&self, now: &Now, at: (f32, f32)) -> bool;
    fn touch(&mut self, now: &Now, at: (f32, f32), touch: Touch) -> Option<Action>;
    fn scroll(&mut self, _now: &Now, _lines: f32) {}
}

pub fn fit(size: (f32, f32), (width, height): (u32, u32)) -> (f32, f32, f32) {
    let scale = (width as f32 / size.0).min(height as f32 / size.1);
    let left = (width as f32 - size.0 * scale) / 2.0;
    let top = (height as f32 - size.1 * scale) / 2.0;
    (scale, left, top)
}
