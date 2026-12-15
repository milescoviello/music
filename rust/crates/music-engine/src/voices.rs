//! The instrumental filter for what the app picks by itself (Autoplay, stations, mixes) and
//! for the library and search: the choice, kept in settings, and the server's list of the
//! tracks mostly without a voice, asked for every few hours.

use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use music_core::models::{SearchResult3, Song};
use music_core::search::TopResult;
use music_core::settings::Settings;
use music_core::voices::{VoiceFilter, Voices};

use crate::app::{App, Event};

const FILTER_KEY: &str = "voices.filter";
const REFRESH: Duration = Duration::from_secs(6 * 3600);
const RETRY: Duration = Duration::from_secs(10 * 60);

pub struct VoicesService {
    settings: Settings,
    voices: RwLock<Arc<Voices>>,
    /// When the list was last asked for, and whether that worked.
    asked: Mutex<Option<(Instant, bool)>>,
    /// One ask at a time.
    asking: tokio::sync::Mutex<()>,
}

impl VoicesService {
    pub fn new(settings: &Settings) -> VoicesService {
        VoicesService {
            settings: settings.clone(),
            voices: RwLock::new(Arc::new(Voices::default())),
            asked: Mutex::new(None),
            asking: tokio::sync::Mutex::new(()),
        }
    }

    pub fn filter(&self) -> VoiceFilter {
        self.settings
            .string(FILTER_KEY)
            .and_then(|key| VoiceFilter::from_key(&key))
            .unwrap_or_default()
    }

    pub fn set_filter(app: &Arc<App>, filter: VoiceFilter) {
        app.sonic.voices.settings.set(FILTER_KEY, filter.key());
        app.log("voices", &format!("filter: {}", filter.key()));
        app.emit(Event::PlayerSettings);
        Self::refresh_soon(app);
    }

    /// The songs the filter keeps, in their order, for a pick of the app's own. The list is
    /// asked for first when it is due. With no list from the server nothing can be told
    /// apart, so nothing is left out, and the log says so.
    pub async fn keep(app: &Arc<App>, songs: Vec<Song>) -> Vec<Song> {
        let me = &app.sonic.voices;
        let filter = me.filter();
        if filter == VoiceFilter::Any {
            return songs;
        }
        Self::load(app).await;
        let voices = me.voices.read().unwrap().clone();
        if voices.known == 0 {
            app.log("voices", "no list from the server: nothing left out");
            return songs;
        }
        songs.into_iter().filter(|s| voices.keeps(filter, &s.id)).collect()
    }

    /// For a page showing songs: whether the filter keeps one, by the list in hand (`None`
    /// while there is none, when a page shows everything).
    pub fn keeps(&self, song_id: &str) -> Option<bool> {
        let voices = self.voices.read().unwrap();
        (voices.known > 0).then(|| voices.keeps(self.filter(), song_id))
    }

    /// A search's songs without those the filter leaves out, and its top result gone when
    /// it is one of them. Everything while there is no list.
    pub fn keep_results(&self, results: &mut SearchResult3, top: &mut Option<TopResult>) {
        if let Some(songs) = results.song.take() {
            results.song = Some(songs.into_iter().filter(|s| self.keeps(&s.id) != Some(false)).collect());
        }
        if let Some(TopResult::Song(song)) = top
            && self.keeps(&song.id) == Some(false)
        {
            *top = None;
        }
    }

    /// `load` on a task of its own, for a page that reads the list in hand.
    pub fn refresh_soon(app: &Arc<App>) {
        if app.sonic.voices.filter() == VoiceFilter::Any {
            return;
        }
        let app = app.clone();
        app.runtime.spawn({
            let app = app.clone();
            async move { Self::load(&app).await }
        });
    }

    /// Asks the server for the list when it is due: every six hours, ten minutes after a
    /// failed ask, and only while a filter is chosen.
    pub async fn load(app: &Arc<App>) {
        let me = &app.sonic.voices;
        if me.filter() == VoiceFilter::Any {
            return;
        }
        let _one = me.asking.lock().await;
        let due = me
            .asked
            .lock()
            .unwrap()
            .is_none_or(|(at, ok)| at.elapsed() >= if ok { REFRESH } else { RETRY });
        if !due {
            return;
        }
        let client = app.sonic.client(app);
        let answer = Voices::fetch(&client).await;
        *me.asked.lock().unwrap() = Some((Instant::now(), answer.is_ok()));
        match answer {
            Ok(voices) => {
                app.log(
                    "voices",
                    &format!("{} instrumental of {} known", voices.instrumental.len(), voices.known),
                );
                *me.voices.write().unwrap() = Arc::new(voices);
                app.emit(Event::PlayerSettings);
            }
            Err(error) => app.log("voices", &format!("could not ask the server: {error}")),
        }
    }
}
