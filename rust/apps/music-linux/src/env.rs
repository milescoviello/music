//! What every screen is given: the app's services, the engine, and the values screens watch.
//! (Swift: `Env` -- the app state and the navigation -- plus the observable state of
//! `AppState` the pages read.)

use std::cell::RefCell;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gtk4::glib;
use music_core::models::{Playlist, Song};
use music_engine::app::{App, EngineContext, Phase};
use music_engine::context::AppContext;
use music_engine::controller::{PlaybackController, PlaybackPolicy};
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::runtime::{self, Engine, EngineHandle, PlaybackSnapshot};
use music_player::queue_output::QueueOutput;

use crate::reactive::Observable;

/// Where a page leads: every destination the app can show. (Swift: `Destination`.)
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    Album { id: String, name: String, artist: Option<String>, cover_art: Option<String> },
    Artist { id: String, name: String, cover_art: Option<String> },
    Playlist { id: String, name: String, cover_art: Option<String> },
    Genre(String),
    /// Every album in one order: `AlbumSort`'s raw value ("newest", "recent", ...).
    Albums(String),
    Artists,
    Playlists,
    Genres,
    Favorites,
    Downloads,
    DownloadFolder(String),
    Settings,
    AudioSettings,
    Equalizer,
    StreamingSettings,
    ExperienceSettings,
    SonicSettings,
    Requests,
    GrabRequest(String),
    Soulseek,
    OfflineSettings,
    RemoteControl,
    ServerApi,
    Diagnostics,
    Stats,
    Rank(String),
    Listening(Box<music_engine::insights::ListeningSubject>),
    /// A day of listening, by its start (unix seconds).
    ListeningDay(i64),
    Recap(i64),
    DailyMix(String),
    Decade(i64),
    DailyMixes,
    Stations,
    SonicAdventure(Box<Song>),
    /// `LibraryFacet`'s raw value: compilations, soundtracks, live, singles, labels, moods.
    LibraryFacet(String),
    AlbumCollection { title: String, albums: Vec<music_core::models::Album> },
    Charts,
    Tracks,
    /// A folder of the server's file tree; `None` for its top.
    Folder(Option<(String, String)>),
}

impl Destination {
    pub fn album(album: &music_core::models::Album) -> Destination {
        Destination::Album { id: album.id.clone(), name: album.name.clone(), artist: album.artist.clone(), cover_art: album.cover_art.clone() }
    }

    pub fn playlist(playlist: &Playlist) -> Destination {
        Destination::Playlist { id: playlist.id.clone(), name: playlist.name.clone(), cover_art: playlist.cover_art.clone() }
    }
}

/// The hub's changes, counted, for pages to follow (Swift: observing `AppState`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hub {
    /// Times the server came back after a silence: pages showing saved copies load again.
    pub server_returns: u64,
    pub server_silent: bool,
    /// Another library was chosen.
    pub scope: u64,
    pub recent_plays: u64,
    pub history_relinked: u64,
    pub playlists: u64,
    pub cached_data: bool,
    /// A station started or finished being fetched.
    pub stations: u64,
    pub mixes: u64,
    pub opinions: u64,
    pub recent_searches: u64,
    /// A love or rating changed.
    pub user_state: u64,
    pub downloads: u64,
    /// A playlist's own cover was chosen or removed.
    pub playlist_artwork: u64,
    /// Autoplay's carousel or the songs under it.
    pub autoplay: u64,
    pub guest_dj: u64,
    pub player_settings: u64,
    pub sleep_timer: u64,
    pub seekbar_levels: u64,
    /// Leveling, Sweet Fades or the equaliser.
    pub audio: u64,
    pub playlist_sync: u64,
    pub streaming: u64,
    /// The latest thing to tell the user, numbered so the same words twice show twice.
    pub message: Option<(u64, String)>,
}

pub struct EnvInner {
    pub app: Arc<App>,
    pub hub: Observable<Hub>,
    pub engine: EngineHandle,
    pub playback: Observable<PlaybackSnapshot>,
    pub phase: Observable<Phase>,
    pub playlists: Observable<Vec<Playlist>>,
    pub pinned: Observable<Vec<String>>,
    pub shows_player: Observable<bool>,
    /// The stream's volume, 0...1, as the desktop's mixer shows it.
    pub volume: Observable<f64>,
    /// The ring the mixer copies what it plays into, while the visualiser is up.
    pub spectrum_buffer: Arc<std::sync::Mutex<music_player::sample_buffer::SampleBuffer>>,
    audio: Arc<dyn music_player::backend::Backend>,
    /// Where the song was at the last snapshot, and when that came: for what moves faster
    /// than snapshots (words lighting up as they are sung).
    clock: std::cell::Cell<(f64, std::time::Instant, bool, f32)>,
    navigate: RefCell<Option<Box<dyn Fn(Destination)>>>,
    nav_buttons: RefCell<Option<Box<dyn Fn(&libadwaita::HeaderBar)>>>,
    go_back: RefCell<Option<Box<dyn Fn()>>>,
    toast: RefCell<Option<Box<dyn Fn(&str)>>>,
}

/// Cheap to clone: one per window, shared by every page.
#[derive(Clone)]
pub struct Env(pub Rc<EnvInner>);

impl std::ops::Deref for Env {
    type Target = EnvInner;
    fn deref(&self) -> &EnvInner {
        &self.0
    }
}

impl Env {
    /// The app and its engine, started: the queue restored, paused.
    pub fn start(app: Arc<App>) -> Env {
        let context: Arc<dyn AppContext> = Arc::new(EngineContext(app.clone()));
        let backend = music_player::backend::system();
        let audio = backend.clone();
        let volume = Observable::new(1.0f64);
        let volume_sender = volume.sender();
        audio.set_on_volume(Box::new(move |level| {
            let _ = volume_sender.send_blocking(level);
        }));
        // Where the sound is going: each output keeps its own equaliser.
        let for_output = app.clone();
        audio.set_on_output(Box::new(move |device| {
            let device = music_player::profiles::OutputDevice { id: device.id, name: device.name };
            music_engine::audio_settings::AudioSettings::output_changed(&for_output, device);
        }));
        let (events_tx, events_rx) = std::sync::mpsc::channel();
        let (bridge_tx, bridge_rx) = crossbeam_channel::unbounded();
        std::thread::Builder::new()
            .name("player events".into())
            .spawn(move || {
                for e in events_rx {
                    if bridge_tx.send(e).is_err() {
                        return;
                    }
                }
            })
            .expect("a thread");
        let policy = PlaybackPolicy::new(context.clone());
        let output = QueueOutput::new(backend, policy.clone(), events_tx);
        let store = PlaybackQueueStore::new(&app.paths.root, Some(app.paths.queue.clone()));
        let engine = runtime::start(bridge_rx, move |jobs| {
            let mut controller = PlaybackController::new(Box::new(output), context, policy, store, jobs);
            controller.restore();
            Engine::new(controller)
        });
        app.attach_engine(engine.clone());
        let playback = Observable::new(PlaybackSnapshot::default());
        let sender = playback.sender();
        engine.subscribe(move |snapshot| {
            let _ = sender.send_blocking(snapshot.clone());
        });
        let phase = Observable::new(app.phase());
        let phase_sender = phase.sender();
        *app.on_phase.lock().unwrap() = Some(Box::new(move |p| {
            let _ = phase_sender.send_blocking(p);
        }));
        let pinned = Observable::new(app.settings.strings("playlists.pinned").unwrap_or_default());
        let playlists = Observable::new(Vec::<Playlist>::new());
        let hub = Observable::new(Hub { server_silent: app.is_server_silent(), cached_data: app.is_showing_cached_data(), ..Default::default() });
        let (events_tx, events_rx) = async_channel::unbounded::<music_engine::app::Event>();
        app.subscribe(move |event| {
            let _ = events_tx.send_blocking(event);
        });
        {
            let (hub, app, playlists, pinned) = (hub.clone(), app.clone(), playlists.clone(), pinned.clone());
            glib::spawn_future_local(async move {
                use music_engine::app::Event;
                while let Ok(first) = events_rx.recv().await {
                    // Everything already waiting, as one change: download progress comes
                    // many times a second, and each change refreshes every row shown.
                    let mut events = vec![first];
                    while let Ok(more) = events_rx.try_recv() {
                        events.push(more);
                    }
                    if events.contains(&Event::Playlists) {
                        playlists.set(app.playlist_store.playlists());
                        pinned.set(app.pinned_playlists());
                    }
                    hub.update(|h| {
                        for event in &events {
                            match event {
                                Event::ServerReturned => {
                                    h.server_returns += 1;
                                    h.server_silent = false;
                                }
                                Event::ServerSilent => h.server_silent = true,
                                Event::Scope => h.scope += 1,
                                Event::RecentPlays => h.recent_plays += 1,
                                Event::HistoryRelinked => h.history_relinked += 1,
                                Event::Playlists => h.playlists += 1,
                                Event::CachedData => h.cached_data = app.is_showing_cached_data(),
                                Event::Stations => h.stations += 1,
                                Event::Mixes => h.mixes += 1,
                                Event::Opinions => h.opinions += 1,
                                Event::RecentSearches => h.recent_searches += 1,
                                Event::UserState => h.user_state += 1,
                                Event::Downloads => h.downloads += 1,
                                Event::Autoplay => h.autoplay += 1,
                                Event::GuestDJ => h.guest_dj += 1,
                                Event::PlayerSettings => h.player_settings += 1,
                                Event::SleepTimer => h.sleep_timer += 1,
                                Event::SeekbarLevels => h.seekbar_levels += 1,
                                Event::AudioSettings => h.audio += 1,
                                Event::PlaylistSync => h.playlist_sync += 1,
                                Event::Streaming => h.streaming += 1,
                                Event::PlaylistMessage => {
                                    if let Some(text) = app.playlist_store.take_message() {
                                        let n = h.message.as_ref().map(|m| m.0 + 1).unwrap_or(0);
                                        h.message = Some((n, text));
                                    }
                                }
                            }
                        }
                    });
                }
            });
        }
        let env = Env(Rc::new(EnvInner {
            app,
            hub,
            engine,
            playback,
            phase,
            playlists,
            pinned,
            shows_player: Observable::new(false),
            volume,
            spectrum_buffer: Arc::new(std::sync::Mutex::new(music_player::sample_buffer::SampleBuffer::new())),
            audio,
            clock: std::cell::Cell::new((0.0, std::time::Instant::now(), false, 1.0)),
            navigate: RefCell::new(None),
            nav_buttons: RefCell::new(None),
            go_back: RefCell::new(None),
            toast: RefCell::new(None),
        }));
        env.refresh_playlists();
        let weak = env.weak();
        env.playback.observe(move |s| {
            let Some(env) = weak.upgrade() else { return false };
            env.clock.set((s.elapsed, std::time::Instant::now(), s.is_playing && !s.is_buffering, s.speed));
            true
        });
        env
    }

    pub fn set_volume(&self, level: f64) {
        self.audio.set_volume(level);
        self.volume.set(level);
    }

    /// Where the song is now, between snapshots.
    pub fn elapsed_now(&self) -> f64 {
        let (elapsed, at, moving, speed) = self.clock.get();
        if moving { elapsed + at.elapsed().as_secs_f64() * speed as f64 } else { elapsed }
    }

    pub fn is_time_moving(&self) -> bool {
        self.clock.get().2
    }

    pub fn weak(&self) -> Weak<EnvInner> {
        Rc::downgrade(&self.0)
    }

    /// Runs `work` on the app's network runtime and `then` back on the main loop.
    pub fn load<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static, then: impl FnOnce(T) + 'static) {
        let handle = self.app.runtime.spawn(work);
        glib::spawn_future_local(async move {
            if let Ok(value) = handle.await {
                then(value);
            }
        });
    }

    /// A copy of the Subsonic client for a background task.
    pub fn client(&self) -> music_core::subsonic::SubsonicClient {
        self.app.client.read().unwrap().clone_for_tasks()
    }

    pub fn refresh_playlists(&self) {
        let app = self.app.clone();
        let playlists = self.playlists.clone();
        let a = app.clone();
        self.load(async move { a.playlist_store.load(&a).await }, move |_| playlists.set(app.playlist_store.playlists()));
    }

    pub fn set_navigator(&self, navigate: impl Fn(Destination) + 'static) {
        *self.navigate.borrow_mut() = Some(Box::new(navigate));
    }

    /// Back and forward on a header the shell did not make (the Library's tabs).
    pub fn set_nav_buttons(&self, add: impl Fn(&libadwaita::HeaderBar) + 'static) {
        *self.nav_buttons.borrow_mut() = Some(Box::new(add));
    }

    pub fn add_nav_buttons(&self, header: &libadwaita::HeaderBar) {
        if let Some(add) = self.nav_buttons.borrow().as_ref() {
            add(header);
        }
    }

    pub fn set_go_back(&self, back: impl Fn() + 'static) {
        *self.go_back.borrow_mut() = Some(Box::new(back));
    }

    /// Back a step, as the header's back button (Swift: `navigation.pop()`).
    pub fn go_back(&self) {
        if let Some(back) = self.go_back.borrow().as_ref() {
            back();
        }
    }

    pub fn open(&self, destination: Destination) {
        if let Some(n) = self.navigate.borrow().as_ref() {
            n(destination);
        }
    }

    pub fn set_toaster(&self, toast: impl Fn(&str) + 'static) {
        *self.toast.borrow_mut() = Some(Box::new(toast));
    }

    pub fn toast(&self, text: &str) {
        if let Some(t) = self.toast.borrow().as_ref() {
            t(text);
        }
    }

    // MARK: Playback, sent to the engine thread

    pub fn play(&self, songs: Vec<Song>, index: usize, source: &str, shuffled: bool) {
        let source = source.to_string();
        self.engine.send(move |e| e.playback.play_songs(songs, index, &source, shuffled, 0.0, None));
    }

    pub fn command(&self, f: impl FnOnce(&mut PlaybackController) + Send + 'static) {
        self.engine.send(move |e| f(&mut e.playback));
    }
}
