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
use music_engine::context::{AppContext, Network};
use music_engine::controller::{PlaybackController, PlaybackPolicy};
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::runtime::{self, Engine, EngineHandle, PlaybackSnapshot};
use music_player::queue_output::QueueOutput;

use crate::reactive::Observable;

/// Where a page leads: every destination the app can show. (Swift: `Destination`.)
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    Album {
        id: String,
        name: String,
        artist: Option<String>,
        cover_art: Option<String>,
    },
    Artist {
        id: String,
        name: String,
        cover_art: Option<String>,
    },
    Playlist {
        id: String,
        name: String,
        cover_art: Option<String>,
    },
    Genre(String),
    /// Every album in one order: `AlbumSort`'s raw value ("newest", "recent", ...).
    Albums(String),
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
    /// Every score given and note left (`pages::your_ratings`).
    YourRatings,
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
    AlbumCollection {
        title: String,
        albums: Vec<music_core::models::Album>,
    },
    /// A folder of the server's file tree; `None` for its top.
    Folder(Option<(String, String)>),
}

impl Destination {
    pub fn album(album: &music_core::models::Album) -> Destination {
        Destination::Album {
            id: album.id.clone(),
            name: album.name.clone(),
            artist: album.artist.clone(),
            cover_art: album.cover_art.clone(),
        }
    }

    pub fn playlist(playlist: &Playlist) -> Destination {
        Destination::Playlist {
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            cover_art: playlist.cover_art.clone(),
        }
    }
}

/// The hub's changes, counted, for pages to follow (Swift: observing `AppState`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hub {
    /// Times the server came back after a silence: pages showing saved copies load again.
    pub server_returns: u64,
    pub server_silent: bool,
    /// Whether there is a network at all (GIO's monitor).
    pub online: bool,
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
    /// The radar's or the shows' answer arrived: Home's discovery shelves.
    pub discovery: u64,
    /// A request was asked for, moved on or landed; or the Soulseek monitor changed.
    pub requests: u64,
    /// A song's video was found, chosen or reset.
    pub video: u64,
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
    /// What the desktop's Raise does: open or raise the window. Set by the app.
    pub desktop_raise: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    /// What the desktop's Quit does: end the application. Set by the app.
    pub desktop_quit: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    /// What the local client's `quit` does: end the engine only while no window is open.
    pub desktop_local_quit: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    /// The desktop's media controls. (Swift: `NowPlayingCenter`.)
    pub mpris: music_engine::mpris::Mpris,
    /// The stream's volume as the phone's player screen reads it.
    pub remote_volume: Arc<std::sync::Mutex<f64>>,
    /// The stream's volume, set the way the desktop's slider sets it: what a handoff's
    /// carry plays at. (Swift: the `setVolume` the player keeps.)
    pub volume_mirror: Arc<dyn Fn(f64) + Send + Sync>,
    /// The state a press of play keeps: who went quiet, the question up. (Swift:
    /// `Handoff`'s `silentSince`/`question`.)
    pub handoff: Arc<std::sync::Mutex<crate::handoff::State>>,
    /// The question going up or down: what the window listens on to show or drop the ask.
    pub handoff_wake: async_channel::Receiver<()>,
    /// The port the engine's control server took, while it listens.
    pub remote: Option<std::sync::Arc<crate::remote::Remote>>,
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
    pub fn start(app: Arc<App>, headless: bool) -> Env {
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
            let device = music_player::profiles::OutputDevice {
                id: device.id,
                name: device.name,
            };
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
        // The desktop's media controls: MPRIS on the session bus. (Swift: `NowPlayingCenter`.)
        let volume_for_desktop = volume.sender();
        let audio_for_desktop = audio.clone();
        let set_volume: Arc<dyn Fn(f64) + Send + Sync> = Arc::new(move |level| {
            audio_for_desktop.set_volume(level);
            let _ = volume_for_desktop.send_blocking(level);
        });
        // What a handoff's carry plays at: the same setter the desktop's slider uses.
        let volume_mirror = set_volume.clone();
        // The state a press of play keeps: who went quiet, the question up.
        let handoff = Arc::new(std::sync::Mutex::new(crate::handoff::State::default()));
        // The question's bell: rung when it goes up or down, so the window can act on the
        // main loop. (Swift: the window's `observe` on `handoff.question`.)
        let (handoff_wake_tx, handoff_wake_rx) = async_channel::bounded::<()>(1);
        handoff.lock().unwrap().set_wake(handoff_wake_tx);
        // Following a paired device that plays while this one is idle. (Swift:
        // `Handoff`'s watch/listen/keepUp.) Started once; it watches nothing without a
        // pairing, and lets the followed device go when the music moves here.
        let hub = crate::follow::Hub::new(app.clone(), engine.clone(), handoff.clone());
        crate::follow::start(hub);
        // The mirror the phone's player screen reads, kept current by the app's own slider.
        let remote_volume = Arc::new(std::sync::Mutex::new(1.0));
        enum DesktopAction {
            Raise,
            Quit,
            /// The local client's `quit`: ends the engine only while no window is open.
            LocalQuit,
        }
        let (desktop_tx, desktop_rx) = async_channel::unbounded::<DesktopAction>();
        let desktop_raise_tx = desktop_tx.clone();
        let desktop_quit_tx = desktop_tx.clone();
        let desktop_local_quit_tx = desktop_tx.clone();
        let raise: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = desktop_raise_tx.send_blocking(DesktopAction::Raise);
        });
        let quit: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = desktop_quit_tx.send_blocking(DesktopAction::Quit);
        });
        let local_quit: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = desktop_local_quit_tx.send_blocking(DesktopAction::LocalQuit);
        });
        let desktop_raise: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let desktop_quit: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let desktop_local_quit: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        {
            let raise = desktop_raise.clone();
            let quit = desktop_quit.clone();
            let local_quit = desktop_local_quit.clone();
            glib::spawn_future_local(async move {
                while let Ok(action) = desktop_rx.recv().await {
                    match action {
                        DesktopAction::Raise => {
                            if let Some(f) = raise.borrow().as_ref() {
                                f();
                            }
                        }
                        DesktopAction::Quit => {
                            if let Some(f) = quit.borrow().as_ref() {
                                f();
                            }
                        }
                        DesktopAction::LocalQuit => {
                            if let Some(f) = local_quit.borrow().as_ref() {
                                f();
                            }
                        }
                    }
                }
            });
        }
        let remote = crate::remote::start(
            &app,
            engine.clone(),
            remote_volume.clone(),
            set_volume.clone(),
            headless,
            Some(local_quit),
        );
        // The log to the server every 15 minutes (Swift: `AutoLogs`), in the version the
        // server's device list shows.
        let version = remote
            .as_ref()
            .map(|r| r.link.version.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(crate::pages::settings::version_string);
        music_engine::auto_logs::AutoLogs::start(&app, &version);
        let mpris = music_engine::mpris::Mpris::start(
            app.runtime.handle(),
            engine.clone(),
            &app.paths,
            set_volume,
            raise,
            quit,
        );
        // The stream's volume, however it changes -- the slider, the desktop's Set, or the
        // backend's own callback (the desktop mixer, Pulse's on_volume) -- reaches the
        // published Volume and the phone's mirror, not only the slider's path.
        {
            let mpris = mpris.clone();
            let remote_volume = remote_volume.clone();
            volume.observe(move |level| {
                *remote_volume.lock().unwrap() = *level;
                mpris.note_volume(*level);
                true
            });
        }
        // Covers for `mpris:artUrl`: the current song's, fetched the way the screens fetch
        // theirs -- the kept copy, then the cache, then the server.
        let mpris_for_art = mpris.clone();
        let app_for_art = app.clone();
        let last_art: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
        engine.subscribe(move |snapshot| {
            let id = snapshot.current.as_ref().map(|s| s.id.clone());
            {
                let mut last = last_art.lock().unwrap();
                if last.as_deref() == id.as_deref() {
                    return;
                }
                *last = id.clone();
            }
            let Some(id) = id else { return };
            let mpris = mpris_for_art.clone();
            let artwork = app_for_art.paths.artwork.clone();
            let caches = app_for_art.paths.caches.clone();
            let remote = app_for_art.cover_url(&id, 512);
            app_for_art.runtime.spawn(async move {
                let safe = id.replace('/', "_");
                let kept = artwork.join(format!("{safe}@512.jpg"));
                let cache = caches.join("Artwork").join(format!("{safe}@512"));
                if let Some(bytes) = crate::artwork::fetch(&id, kept, cache, remote).await {
                    mpris.set_artwork(Some(id), bytes);
                }
            });
        });
        // GIO's network monitor: none at all is offline, and a metered one (a phone's
        // hotspot) is treated as cellular, as the phone's Low Data Mode is: the streaming
        // settings go by it. (Swift: `Reachability`.)
        {
            use gtk4::gio::prelude::NetworkMonitorExt;
            fn read(monitor: &gtk4::gio::NetworkMonitor) -> Network {
                if !monitor.is_network_available() {
                    Network::Offline
                } else if monitor.is_network_metered() {
                    Network::Cellular
                } else {
                    Network::Wifi
                }
            }
            let monitor = gtk4::gio::NetworkMonitor::default();
            app.network_changed(read(&monitor));
            let a = app.clone();
            monitor.connect_network_changed(move |m, _| a.network_changed(read(m)));
            let a = app.clone();
            monitor.connect_network_metered_notify(move |m| a.network_changed(read(m)));
        }
        let phase = Observable::new(app.phase());
        // The account's token follows the sign-in.
        {
            let app = app.clone();
            phase.observe(move |_| {
                if let Some(server) = crate::remote::shared() {
                    server.state.lock().unwrap().account_token = crate::remote::account_token(&app);
                }
                true
            });
        }
        let phase_sender = phase.sender();
        *app.on_phase.lock().unwrap() = Some(Box::new(move |p| {
            let _ = phase_sender.send_blocking(p);
        }));
        let pinned = Observable::new(app.settings.strings("playlists.pinned").unwrap_or_default());
        let playlists = Observable::new(Vec::<Playlist>::new());
        let hub = Observable::new(Hub {
            server_silent: app.is_server_silent(),
            online: app.network() != Network::Offline,
            cached_data: app.is_showing_cached_data(),
            ..Default::default()
        });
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
                                Event::Discovery => h.discovery += 1,
                                Event::Requests => h.requests += 1,
                                Event::Video => h.video += 1,
                                Event::Network => h.online = app.network() != Network::Offline,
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
            desktop_raise,
            desktop_quit,
            desktop_local_quit,
            mpris,
            remote_volume,
            volume_mirror,
            handoff,
            handoff_wake: handoff_wake_rx,
            remote,
        }));
        // The terminal's playlist-cover ask: the engine reads and checks the file, and
        // hands the bytes here; the store and the hub's bump stay on the main thread.
        {
            let (cover_tx, cover_rx) = async_channel::unbounded::<(String, Option<Vec<u8>>)>();
            music_engine::local_play::set_playlist_cover(move |id, data| {
                let _ = cover_tx.try_send((id.to_string(), data));
            });
            let e = env.clone();
            glib::spawn_future_local(async move {
                while let Ok((id, data)) = cover_rx.recv().await {
                    match data {
                        Some(bytes) => crate::playlist_artwork::set_image(&e, &bytes, &id),
                        None => crate::playlist_artwork::remove(&e, &id),
                    }
                }
            });
        }
        env.refresh_playlists();
        let weak = env.weak();
        env.playback.observe(move |s| {
            let Some(env) = weak.upgrade() else {
                return false;
            };
            env.clock.set((
                s.elapsed,
                std::time::Instant::now(),
                s.is_playing && !s.is_buffering,
                s.speed,
            ));
            true
        });
        // A phone asking to pair: its code, in the window and as a notification.
        crate::pairing_prompt::install(&env);
        // Play On's state, to the buttons, the banner and the picker.
        crate::play_on::install(&env);
        // The terminal's devices and remote pages, and its volume, from this app.
        if let Some(remote) = env.remote.clone() {
            music_engine::local_more::set_devices(std::sync::Arc::new(crate::remote_session::TerminalDevices(remote)));
        }
        {
            let (read, write) = (env.remote_volume.clone(), env.volume_mirror.clone());
            music_engine::local_more::set_volume_hooks(std::sync::Arc::new(move || *read.lock().unwrap()), write);
        }
        // The question on the player screens: "Playing on <device> -- move it here, or play
        // here and leave it playing there?" (Swift: the window's `observe` on
        // `handoff.question`, shown once per question.)
        {
            let e = env.clone();
            glib::spawn_future_local(async move {
                let mut shown = false;
                while e.handoff_wake.recv().await.is_ok() {
                    match crate::handoff::question(&e.handoff) {
                        Some(question) if !shown => {
                            shown = true;
                            let playing = [question.song, question.artist]
                                .iter()
                                .filter_map(|s| s.as_deref())
                                .collect::<Vec<_>>()
                                .join(" by ");
                            let body = if playing.is_empty() {
                                "Move it here, or play here and leave it playing there?".to_string()
                            } else {
                                format!("{playing}. Move it here, or play here and leave it playing there?")
                            };
                            crate::dialogs::alert(
                                &format!("Playing on {}", question.device_name),
                                Some(&body),
                                &[
                                    ("cancel", "Cancel", libadwaita::ResponseAppearance::Default),
                                    (
                                        "separate",
                                        "Play Here Separately",
                                        libadwaita::ResponseAppearance::Default,
                                    ),
                                    ("move", "Move It Here", libadwaita::ResponseAppearance::Suggested),
                                ],
                                Some("move"),
                                None,
                                {
                                    let e = e.clone();
                                    move |response| match response {
                                        "move" => e.answer_question(true),
                                        "separate" => e.answer_question(false),
                                        _ => e.dismiss_question(),
                                    }
                                },
                            );
                        }
                        None => shown = false,
                        _ => {}
                    }
                }
            });
        }
        env
    }

    pub fn set_volume(&self, level: f64) {
        self.audio.set_volume(level);
        self.volume.set(level);
        *self.remote_volume.lock().unwrap() = level;
        self.mpris.note_volume(level);
    }

    /// What MPRIS's Raise does: the app says how a window is opened or raised.
    pub fn set_desktop_raise(&self, f: impl Fn() + 'static) {
        *self.desktop_raise.borrow_mut() = Some(Box::new(f));
    }

    /// What MPRIS's Quit does: the app says how it ends.
    pub fn set_desktop_quit(&self, f: impl Fn() + 'static) {
        *self.desktop_quit.borrow_mut() = Some(Box::new(f));
    }

    /// What the local client's `quit` does: the app says when an open window keeps it.
    pub fn set_desktop_local_quit(&self, f: impl Fn() + 'static) {
        *self.desktop_local_quit.borrow_mut() = Some(Box::new(f));
    }

    /// Where the song is now, between snapshots.
    pub fn elapsed_now(&self) -> f64 {
        let (elapsed, at, moving, speed) = self.clock.get();
        if moving {
            elapsed + at.elapsed().as_secs_f64() * speed as f64
        } else {
            elapsed
        }
    }

    pub fn is_time_moving(&self) -> bool {
        self.clock.get().2
    }

    pub fn weak(&self) -> Weak<EnvInner> {
        Rc::downgrade(&self.0)
    }

    /// Runs `work` on the app's network runtime and `then` back on the main loop.
    pub fn load<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(T) + 'static,
    ) {
        let handle = self.app.runtime.spawn(work);
        glib::spawn_future_local(async move {
            if let Ok(value) = handle.await {
                then(value);
            }
        });
    }

    /// A copy of the Subsonic client for a background task.
    pub fn client(&self) -> music_core::subsonic::SubsonicClient {
        self.app.tasks_client()
    }

    pub fn refresh_playlists(&self) {
        let app = self.app.clone();
        let playlists = self.playlists.clone();
        let a = app.clone();
        self.load(async move { a.playlist_store.load(&a).await }, move |_| {
            playlists.set(app.playlist_store.playlists())
        });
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
        // A press of play with nothing playing: if a paired device has been playing
        // lately, ask first so the music is taken over at the same second; otherwise play
        // here and look at whether another has newer music as it plays. (Swift:
        // `claimPlay`.)
        // Playing to another device: the music goes there, no handoff. (Swift: `claimPlay`'s
        // `player.remote == nil`.)
        if self.remote.as_ref().is_some_and(|r| r.session().is_some()) {
            let source = source.to_string();
            self.engine
                .send(move |e| e.playback.play_songs(songs, index, &source, shuffled, 0.0, None));
            return;
        }
        let has_peers = !crate::handoff::paired_peers(&self.app).is_empty();
        let take = {
            let mut state = self.handoff.lock().unwrap();
            state.claim(has_peers, false)
        };
        if take {
            // What "Play Here Separately" would play, until the question is answered or
            // the next press replaces it. (Swift: `pendingPlay`.)
            {
                let mut state = self.handoff.lock().unwrap();
                state.set_pending(songs.clone(), index, source.to_string(), shuffled);
            }
            let (app, engine) = (self.app.clone(), self.engine.clone());
            let (volume, set_volume, state) = (
                self.remote_volume.clone(),
                self.volume_mirror.clone(),
                self.handoff.clone(),
            );
            let (songs, source, shuffled) = (songs.clone(), source.to_string(), shuffled);
            // The future holds its own clone: `app` itself stays out of the move, so the
            // runtime it spawns on is not borrowed and moved at once.
            let inside = app.clone();
            app.runtime.spawn(async move {
                let pressed = crate::handoff::Pressed {
                    songs,
                    index,
                    source,
                    shuffled,
                };
                crate::handoff::press(&inside, engine, volume, set_volume, state, pressed).await;
            });
        } else {
            let source = source.to_string();
            self.engine
                .send(move |e| e.playback.play_songs(songs, index, &source, shuffled, 0.0, None));
            let (app, engine) = (self.app.clone(), self.engine.clone());
            let (volume, set_volume, state) = (
                self.remote_volume.clone(),
                self.volume_mirror.clone(),
                self.handoff.clone(),
            );
            let inside = app.clone();
            app.runtime.spawn(async move {
                // The queue the press put on, once it is in place: the carry waits for it.
                let list_id: String = inside
                    .engine_ask(|e| e.playback.queue().list_id())
                    .await
                    .unwrap_or_default();
                crate::handoff::look(&inside, engine, volume, set_volume, state, Some(list_id)).await;
            });
        }
    }

    pub fn command(&self, f: impl FnOnce(&mut PlaybackController) + Send + 'static) {
        self.engine.send(move |e| f(&mut e.playback));
    }

    /// The question's answer: true moves the music here and pauses the other device;
    /// false plays here separately, with what the press carried. (Swift:
    /// `handoff.answer(moveHere:)`.)
    pub fn answer_question(&self, move_here: bool) {
        let (songs, index, source, shuffled) = self
            .handoff
            .lock()
            .unwrap()
            .take_pending()
            .unwrap_or_else(|| (Vec::new(), 0, String::new(), false));
        let (engine, volume, set_volume, state) = (
            self.engine.clone(),
            self.remote_volume.clone(),
            self.volume_mirror.clone(),
            self.handoff.clone(),
        );
        let inside = self.app.clone();
        self.app.runtime.spawn(async move {
            let pressed = crate::handoff::Pressed {
                songs,
                index,
                source,
                shuffled,
            };
            crate::handoff::answer(&inside, engine, volume, set_volume, state, move_here, pressed).await;
        });
    }

    /// Neither: the question goes, nothing changes. (Swift: `dismissQuestion`.)
    pub fn dismiss_question(&self) {
        crate::handoff::dismiss(&self.handoff);
    }
}
