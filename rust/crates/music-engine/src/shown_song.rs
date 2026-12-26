use std::sync::Arc;

use music_core::models::Song;
use music_core::seekbar_shape;

use crate::app::App;
use crate::seekbar_levels::{LEVEL_POINTS, SeekbarLevels};

#[derive(Default)]
pub struct ShownSong {
    id: Option<String>,
    pub waveform: Arc<Vec<f32>>,
    pub format: String,
}

impl ShownSong {
    pub fn follow(&mut self, app: &Arc<App>, song: Option<&Song>) {
        let id = song.map(|song| &song.id);
        if self.id.as_ref() != id {
            self.id = id.cloned();
            self.waveform = Arc::default();
            self.format = song
                .map(|song| app.quality(song).replace(" \u{b7} ", " "))
                .unwrap_or_default();
        }
        let Some(id) = id.filter(|_| self.waveform.is_empty()) else {
            return;
        };
        SeekbarLevels::request(app, id);
        if let Some(levels) = app.seekbar_levels.levels(id) {
            let heights = seekbar_shape::heights(&levels);
            self.waveform = Arc::new(seekbar_shape::resampled(&heights, LEVEL_POINTS as usize));
        }
    }
}
