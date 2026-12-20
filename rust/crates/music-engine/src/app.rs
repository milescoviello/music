//! The app's services, shared by every screen and the engine. (Swift: `AppState`.)
//!
//! What the Swift hub held as forty `let`s, built once at launch and wired together. The
//! services here are the ones ported so far; each new one joins this struct. Everything is
//! safe to use from any thread: network work runs on the hub's own async runtime, and the
//! playback controller (on the engine thread) reaches the rest of the app through this
//! hub's `AppContext`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use music_core::cache::{LibraryCache, LibraryScope, LibraryScopeStore};
use music_core::download_catalog::{DownloadCatalogStore, SwiftDate};
use music_core::keychain::{FileSecrets, Keychain, StoredCredentials};
use music_core::models::Song;
use music_core::navidrome::NavidromeClient;
use music_core::outbox::ServerOutbox;
use music_core::paths::Paths;
use music_core::server_route::{ServerRoute, SettingsStore};
use music_core::settings::Settings;
use music_core::stream_cache::{Request as CacheRequest, StreamCache};
use music_core::streaming::{NetworkKind, StreamVariant, StreamingPolicy};
use music_core::subsonic::{Credentials, SubsonicClient, SubsonicSigner};
use music_player::dsp::DspChain;

use crate::context::{AppContext, Network, NowPlaying, Variant};
use crate::dates::Date;
use crate::history::ListeningHistory;
use crate::library_index::LibraryIndex;
use crate::queue::PlaybackQueue;
use crate::recent_plays::{PlayOrigin, RecentPlays};
use crate::resume::BookmarkWrite;
use crate::stations::Station;

mod engine_context;
mod signing_in;
mod silence;
pub use engine_context::EngineContext;

/// Where the app is: still loading, waiting to be signed in, or ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Loading,
    NeedsSetup,
    Ready,
}

/// The hub's settings, as the server route's own small trait reads them.
struct RouteSettings(Settings);

impl SettingsStore for RouteSettings {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.string(key)
    }
    fn set_string(&self, key: &str, value: Option<&str>) {
        match value {
            Some(v) => self.0.set(key, v.to_string()),
            None => self.0.remove(key),
        }
    }
    fn get_string_list(&self, key: &str) -> Vec<String> {
        self.0.strings(key).unwrap_or_default()
    }
    fn set_string_list(&self, key: &str, value: &[String]) {
        self.0.set_strings(key, value);
    }
}

type Hook<T> = Mutex<Option<Box<dyn Fn(T) + Send + Sync>>>;

/// What changed in the hub, for screens to follow (Swift's observation of `AppState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The server answers again after a silence: screens showing saved copies load again.
    ServerReturned,
    /// It stopped answering.
    ServerSilent,
    /// Another library was chosen.
    Scope,
    RecentPlays,
    /// Plays were relinked or revised: charts built from them are built again.
    HistoryRelinked,
    /// Whether what is shown came from the saved copies.
    CachedData,
    Playlists,
    /// A station started or finished being fetched.
    Stations,
    /// The day's mixes changed, or started or stopped building.
    Mixes,
    /// A love or rating changed.
    UserState,
    /// The playlist store has something to say (a toast).
    PlaylistMessage,
    /// A download started, moved on, finished or was removed.
    Downloads,
    /// Scores, notes or picks changed.
    Opinions,
    RecentSearches,
    /// Autoplay's carousel or the songs under it changed.
    Autoplay,
    /// The guest DJ changed, or put songs in.
    GuestDJ,
    /// A player setting changed.
    PlayerSettings,
    /// The sleep timer was set, went off, or its minutes moved on.
    SleepTimer,
    /// A track's seekbar shape arrived.
    SeekbarLevels,
    /// A track's analysis arrived (or the server said it has none yet).
    TrackAnalysis,
    /// Leveling, Sweet Fades or the equaliser changed.
    AudioSettings,
    /// Offline playlists: a choice, or a sync starting or finishing.
    PlaylistSync,
    /// A streaming or caching setting changed.
    Streaming,
    /// The radar's or the shows' answer arrived: Home's discovery shelves.
    Discovery,
    /// A request was asked for, moved on or landed; or the Soulseek monitor changed.
    Requests,
    /// A song's video was found, chosen or reset.
    Video,
    /// The network came or went, or became metered.
    Network,
}

/// The player's plays and skips, for a side that keeps its own history (the phone's).
pub trait PlayHooks: Send + Sync {
    /// A play counted, at `at_unix`.
    fn played(&self, song: &Song, at_unix: f64);
    /// A skip by hand, `position` seconds into the song.
    fn skipped(&self, song: &Song, position: f64);
    /// The sleep timer's end of track (or album) came, and the player stopped.
    fn sleep_stopped(&self) {}
    /// Whether the app has its own Autoplay (the phone's), which works out and shows what
    /// comes after the queue: the engine's own then stays out of it.
    fn has_autoplay(&self) -> bool {
        false
    }
    /// That Autoplay's songs for the end of the queue, for the engine to add: what it shows
    /// is what goes on. Asked from a worker thread, and waits for the answer.
    fn autoplay_songs(&self) -> Vec<Song> {
        Vec::new()
    }
    /// Whether the app runs its own Guest DJ (the phone's, which its menu drives): the
    /// engine's own then never acts, and leaves the DJ's saved settings to it.
    fn has_guest_dj(&self) -> bool {
        false
    }
}

/// Whether this engine runs the app's background syncs itself: Taste sync, opinions, the
/// download center, playlist sync, the downloads' lyrics sweep, history repair. The desktop's
/// does. On the phone the Swift side still runs its own (its stores, its URLSession
/// downloads, its Taste sync) and the engine only plays: with both, the phone sent its whole
/// play history every fifteen minutes and two sides wrote the same files.
pub const RUNS_BACKGROUND_SYNC: bool = !cfg!(target_os = "ios");

/// A panic on any thread, into the log as well as onto stderr: a thread that dies (the
/// engine's, a ticker's) stops what it was doing with nothing else to say why, and the log is
/// what reaches the server. Once per process; the default report still follows.
fn record_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
            let payload = info.payload();
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "(no message)".to_string());
            let place = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default();
            music_core::diagnostics::record_shared(
                "crash",
                &format!("panic on the {thread} thread at {place}: {message}"),
            );
            previous(info);
        }));
    });
}

pub struct App {
    pub paths: Paths,
    pub settings: Settings,
    pub keychain: Keychain,
    pub route: Arc<ServerRoute>,
    pub client: Arc<RwLock<SubsonicClient>>,
    signer: RwLock<Option<SubsonicSigner>>,
    credentials: RwLock<Option<StoredCredentials>>,
    pub phase: RwLock<Phase>,
    pub downloads: Mutex<DownloadCatalogStore>,
    pub stream_cache: Arc<StreamCache>,
    pub outbox: Arc<ServerOutbox>,
    pub diagnostics: Arc<music_core::diagnostics::Diagnostics>,
    pub runtime: tokio::runtime::Runtime,
    pub(crate) network: RwLock<Network>,
    server_silent_since: Mutex<Option<Instant>>,
    /// When the server went silent, on the wall clock: for a Send Logs report's "since".
    server_silent_at: Mutex<Option<chrono::DateTime<chrono::Utc>>>,
    test_copy: bool,
    now_playing_hook: Hook<Option<NowPlaying>>,
    pub on_phase: Hook<Phase>,
    flushing: AtomicBool,
    /// Last-known copies of what the screens show, used when the server answers nothing.
    pub cache: LibraryCache,
    pub scope: LibraryScopeStore,
    /// Navidrome's own API, for what Subsonic cannot ask.
    pub native: NavidromeClient,
    pub history: Arc<ListeningHistory>,
    pub recent_plays: Mutex<RecentPlays>,
    pub library_index: LibraryIndex,
    /// The playlists as last fetched (the sidebar's, Jump Back In's).
    pub playlists: RwLock<Vec<music_core::models::Playlist>>,
    /// When what is shown started coming from the saved copies.
    cached_data_since: Mutex<Option<Instant>>,
    /// How many times the server came back after a silence.
    pub server_returns: std::sync::atomic::AtomicU64,
    silence_check: AtomicBool,
    probing: AtomicBool,
    rerouting: tokio::sync::Mutex<()>,
    subscribers: Mutex<Vec<Subscriber>>,
    pub sonic: crate::sonic_service::SonicService,
    /// Home's New Releases shelf. (Swift: `AppState.radar`.)
    pub radar: Arc<crate::discovery::ReleaseRadar>,
    /// Home's Shows Near You shelf. (Swift: `AppState.shows`.)
    pub shows: Arc<crate::discovery::Shows>,
    /// Early skips by hand, `skips.json`.
    pub skips: Mutex<crate::skip::SkipLog>,
    skips_saving: std::sync::atomic::AtomicU64,
    pub mixes: crate::daily_mixes::DailyMixes,
    pub user_state: crate::user_state::UserStateStore,
    pub playlist_store: crate::playlists::PlaylistStore,
    pub downloads_center: crate::downloads::DownloadCenter,
    pub download_extras: crate::download_extras::DownloadExtras,
    pub most_played: crate::most_played::MostPlayed,
    pub taste_sync: crate::taste_sync::TasteSync,
    pub opinions: crate::opinion_store::OpinionStore,
    pub download_folders: crate::download_folders::DownloadFolderStore,
    /// Bumped with every change to the downloads, for what is built from them.
    pub downloads_generation: std::sync::atomic::AtomicU64,
    pub search: crate::search_service::SearchService,
    pub stations: crate::station_service::StationService,
    pub autoplay: crate::autoplay::AutoplayService,
    pub guest_dj: crate::guest_dj_service::GuestDJService,
    pub lyrics: crate::lyrics_service::LyricsService,
    /// Music asked for from the app, watched until it lands (`GrabService`).
    pub grab: crate::grab_service::GrabService,
    /// The music videos: each song's video as far as it is known, the hand pick, and
    /// YouTube's results (`VideoService`).
    pub video: crate::video_service::VideoService,
    /// Where the player's video hooks go instead of `video`: the phone's own video side
    /// (AVPlayer, in Swift), set through the bridge. Unset on the desktop.
    pub video_hooks: RwLock<Option<Box<dyn crate::video_service::VideoHooks>>>,
    /// Where the plays and skips the player counts go instead of this engine's own history
    /// and skip log: the phone's Swift side, whose stores its Stats, mixes and Taste sync
    /// read and which owns those files there. Unset on the desktop.
    pub play_hooks: RwLock<Option<Box<dyn PlayHooks>>>,
    pub about_flags: crate::about::AboutFlags,
    pub seekbar_levels: crate::seekbar_levels::SeekbarLevels,
    pub track_analyses: crate::track_analyses::TrackAnalyses,
    pub spectrum_checks: crate::spectrum_checks::SpectrumChecks,
    /// Settings > Updates: this build and the newest, and one press to install it.
    pub updater: crate::updater::Updater,
    pub audio: crate::audio_settings::AudioSettings,
    pub queue_sync: crate::queue_sync::QueueSync,
    pub playlist_sync: crate::playlist_sync::PlaylistSync,
    pub sleep_timer: Mutex<crate::sleep_timer::SleepTimer>,
    sleep_generation: std::sync::atomic::AtomicU64,
    /// The playback engine, once started.
    engine: std::sync::OnceLock<crate::runtime::EngineHandle>,
}

impl App {
    /// The app as the desktop has it: the user's folders, the settings file, the keychain files.
    pub fn new() -> Arc<Self> {
        Self::with(Paths::new(None, None), Settings::standard())
    }

    pub fn with(paths: Paths, settings: Settings) -> Arc<Self> {
        let _ = paths.bootstrap();
        let diagnostics = Arc::new(music_core::diagnostics::Diagnostics::new(&paths.root));
        music_core::diagnostics::set_shared(diagnostics.clone());
        let for_player = diagnostics.clone();
        music_player::log::set_sink(move |area, line| for_player.record(area, line));
        record_panics();
        let keychain = Keychain::new(
            Arc::new(FileSecrets {
                root: paths.root.clone(),
            }),
            settings.clone(),
        );
        let route = Arc::new(ServerRoute::new(Arc::new(RouteSettings(settings.clone()))));
        let client = SubsonicClient::with_route(Some(route.clone()));
        let for_outbox = diagnostics.clone();
        let outbox = Arc::new(ServerOutbox::new(paths.outbox.clone(), move |line| {
            for_outbox.record("outbox", line)
        }));
        let stream_cache = StreamCache::new(paths.clone());
        let for_cache = diagnostics.clone();
        stream_cache.set_log(move |line| for_cache.record("cache", line));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("Music network")
            .enable_all()
            .build()
            .expect("an async runtime");
        let native = NavidromeClient::new(Some(route.clone()));
        let history = ListeningHistory::new(&paths.root);
        let recent_plays = RecentPlays::load(&settings);
        let app = Arc::new(App {
            cache: LibraryCache::new(&paths.metadata),
            scope: LibraryScopeStore::new(settings.clone()),
            native,
            history,
            recent_plays: Mutex::new(recent_plays),
            library_index: LibraryIndex::default(),
            playlists: RwLock::new(Vec::new()),
            cached_data_since: Mutex::new(None),
            server_returns: Default::default(),
            silence_check: AtomicBool::new(false),
            probing: AtomicBool::new(false),
            rerouting: tokio::sync::Mutex::new(()),
            subscribers: Mutex::new(Vec::new()),
            sonic: crate::sonic_service::SonicService::new(&settings),
            radar: Arc::new(crate::discovery::ReleaseRadar::new(&settings)),
            shows: Arc::new(crate::discovery::Shows::new()),
            skips: Mutex::new({
                let mut log = crate::skip::SkipLog::new(paths.root.join("skips.json"));
                log.load();
                log.set_shapes_what_plays(settings.bool_or("skips.shapeWhatPlays", false));
                log
            }),
            skips_saving: Default::default(),
            mixes: Default::default(),
            user_state: Default::default(),
            playlist_store: Default::default(),
            downloads_center: Default::default(),
            download_extras: Default::default(),
            most_played: Default::default(),
            taste_sync: Default::default(),
            opinions: Default::default(),
            download_folders: Default::default(),
            downloads_generation: Default::default(),
            search: Default::default(),
            stations: Default::default(),
            autoplay: crate::autoplay::AutoplayService::new(&settings),
            guest_dj: crate::guest_dj_service::GuestDJService::new(&settings),
            lyrics: Default::default(),
            grab: Default::default(),
            video: crate::video_service::VideoService::new(&settings),
            about_flags: Default::default(),
            seekbar_levels: Default::default(),
            track_analyses: Default::default(),
            spectrum_checks: Default::default(),
            updater: crate::updater::Updater::new(&paths.root),
            audio: crate::audio_settings::AudioSettings::new(&settings),
            queue_sync: Default::default(),
            playlist_sync: crate::playlist_sync::PlaylistSync::new(&settings),
            sleep_timer: Mutex::new(crate::sleep_timer::SleepTimer::new()),
            sleep_generation: Default::default(),
            engine: std::sync::OnceLock::new(),
            downloads: Mutex::new(DownloadCatalogStore::new(paths.clone())),
            paths,
            settings,
            keychain,
            route,
            client: Arc::new(RwLock::new(client)),
            signer: RwLock::new(None),
            credentials: RwLock::new(None),
            phase: RwLock::new(Phase::Loading),
            stream_cache,
            outbox,
            diagnostics,
            runtime,
            network: RwLock::new(Network::Wifi),
            server_silent_since: Mutex::new(None),
            server_silent_at: Mutex::new(None),
            test_copy: std::env::var_os("MUSIC_TEST_COPY").is_some(),
            now_playing_hook: Mutex::new(None),
            on_phase: Mutex::new(None),
            video_hooks: RwLock::new(None),
            play_hooks: RwLock::new(None),
            flushing: AtomicBool::new(false),
        });
        {
            // A song the stream cache just took: its lyrics, translation and word timing
            // kept in Caches with it, ahead of playing it (Swift's `onSongCached`).
            let weak = Arc::downgrade(&app);
            app.stream_cache.set_on_cached(move |song, _| {
                if let Some(app) = weak.upgrade() {
                    crate::download_extras::DownloadExtras::keep_cached(&app, song);
                }
            });
            // And taken out to make room: its analysis kept in Caches goes with it.
            let weak = Arc::downgrade(&app);
            app.stream_cache.set_on_evicted(move |song_id| {
                if let Some(app) = weak.upgrade() {
                    app.sonic.forget_cached_analysis(&app, song_id);
                }
            });
        }
        {
            let client = app.client.read().unwrap();
            let weak = Arc::downgrade(&app);
            client.set_on_answer(move |sent| {
                if let Some(app) = weak.upgrade() {
                    app.server_answered_request(sent);
                }
            });
            let weak = Arc::downgrade(&app);
            client.set_on_silence(move |confirmed| {
                if let Some(app) = weak.upgrade() {
                    app.request_unanswered(confirmed);
                }
            });
        }
        {
            // The server went silent or came back: Autoplay works its options out again, from
            // this device or from the server. Spawned: subscribers run inside `emit`.
            let weak = Arc::downgrade(&app);
            app.subscribe(move |event| {
                if matches!(event, Event::ServerReturned | Event::ServerSilent)
                    && let Some(app) = weak.upgrade()
                {
                    let a = app.clone();
                    app.runtime
                        .spawn(async move { crate::autoplay::AutoplayService::server_changed(&a) });
                    // Back: what moved on meanwhile (Swift's `catchUp`), and what the
                    // downloads' sweep held up while the server said nothing.
                    if event == Event::ServerReturned {
                        if RUNS_BACKGROUND_SYNC {
                            crate::playlist_sync::PlaylistSync::sync_soon(&app, 0);
                            crate::download_extras::DownloadExtras::server_answered(&app);
                        }
                        // The queue as it is now, which waited (`QueueSync.isHeld`).
                        app.engine_send(|e| e.playback.catch_up());
                    }
                }
            });
        }
        app.restore();
        // The switch-over's cancellation, once the catalog is there (Swift:
        // `DownloadCenter` -> `PlaylistSync.catalogLoaded`).
        if RUNS_BACKGROUND_SYNC {
            crate::playlist_sync::PlaylistSync::catalog_loaded(&app);
        }
        let a = app.clone();
        app.runtime.spawn(async move { a.sonic.refresh_status(&a, true).await });
        // Once signed in and settled, the launch's catching up (Swift's `finishLaunch`).
        let a = app.clone();
        app.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            if RUNS_BACKGROUND_SYNC && a.phase() == Phase::Ready && !a.is_server_silent() {
                // Before any sync: files a lost catalog left behind come back as downloads.
                crate::downloads::DownloadCenter::readopt_untracked(&a).await;
                // What downloads still lack -- lyrics, a translation, covers -- once there
                // is a server to ask; returns at once, as it runs on its own.
                crate::download_extras::DownloadExtras::sweep(&a, false).await;
                crate::playlist_sync::PlaylistSync::sync(&a).await;
                // After the syncs, which may bring in other devices' plays under old ids too.
                crate::history_repair::run_if_due(&a).await;
            }
        });
        if RUNS_BACKGROUND_SYNC {
            crate::downloads::DownloadCenter::start(&app);
            crate::opinion_store::OpinionStore::start(&app);
            // Besides launch and coming back: a desktop app stays open for days.
            crate::taste_sync::TasteSync::start(&app);
        }
        app
    }

    /// The account's name and password, for the sonic service to check with Navidrome
    /// before it writes into the library.
    pub fn sign_in_secret(&self) -> Option<(String, String)> {
        self.credentials
            .read()
            .unwrap()
            .as_ref()
            .map(|c| (c.username.clone(), c.password.clone()))
    }

    /// "FLAC · 96 / 24", "MP3 · 320 kbps": for lossless the rate and depth, in Plexamp's
    /// order; for a converted stream, that it was converted. (Swift: `NowPlaying.quality`.)
    pub fn quality(&self, song: &Song) -> String {
        use music_core::streaming::StreamVariant;
        if !self.downloads_center.is_downloaded_id(self, &song.id)
            && let StreamVariant::Mp3(kbps) = self
                .streaming_policy()
                .variant(song, Self::network_kind(self.network()))
            && self.stream_cache.file(&song.id, &StreamVariant::Original).is_none()
        {
            return format!("MP3 · {kbps} kbps · converted");
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(suffix) = &song.suffix {
            parts.push(suffix.to_uppercase());
        }
        let lossless = ["flac", "wav", "aiff", "aif", "alac", "wv", "ape"]
            .contains(&song.suffix.as_deref().unwrap_or("").to_lowercase().as_str());
        let kilohertz = |hertz: i64| {
            let value = hertz as f64 / 1000.0;
            if value == value.round() {
                format!("{}", value as i64)
            } else {
                format!("{value:.1}")
            }
        };
        if lossless {
            match (song.bit_depth, song.sampling_rate.filter(|r| *r > 0)) {
                (Some(depth), Some(rate)) => parts.push(format!("{} / {depth}", kilohertz(rate))),
                (None, Some(rate)) => parts.push(format!("{} kHz", kilohertz(rate))),
                _ => {}
            }
        } else if let Some(rate) = song.bit_rate.filter(|r| *r > 0) {
            parts.push(format!("{rate} kbps"));
        }
        if song.channel_count == Some(1) {
            parts.push("mono".into());
        }
        if parts.is_empty() {
            "Streaming".into()
        } else {
            parts.join(" · ")
        }
    }

    /// A copy of the music server's client for one task. The lock is let go before the copy
    /// is used: read in the same statement as an `.await`, its guard was held for the whole
    /// request, and a sign-in waiting to swap the client waited on the network.
    pub fn tasks_client(&self) -> SubsonicClient {
        self.client.read().unwrap().clone_for_tasks()
    }

    /// What other devices see this one called: `remote.name`, else the host's name.
    pub fn device_name(&self) -> String {
        self.settings
            .string("remote.name")
            .filter(|n| !n.is_empty())
            .unwrap_or_else(host_name)
    }

    /// The phones paired to control this computer, with their tokens. (Swift:
    /// `Keychain.loadRemoteDevices`.)
    pub fn remote_devices(&self) -> Vec<crate::remote::server::Device> {
        self.keychain
            .read(music_core::keychain::REMOTE_DEVICES)
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    pub fn save_remote_devices(&self, devices: &[crate::remote::server::Device]) {
        if let Ok(data) = serde_json::to_vec(devices) {
            self.keychain.write(music_core::keychain::REMOTE_DEVICES, Some(&data));
        }
    }

    /// A phone forgotten here has to pair again before it can control this computer.
    pub fn forget_remote_device(&self, device: &crate::remote::server::Device) {
        let mut devices = self.remote_devices();
        devices.retain(|kept| kept.id != device.id);
        self.save_remote_devices(&devices);
    }

    /// This installation's stable id (Swift's `remote.id`): made on the first read, so
    /// pairing survives restarts and the mDNS TXT record keeps its meaning.
    pub fn remote_id(&self) -> String {
        if let Some(id) = self.settings.string("remote.id").filter(|id| !id.is_empty()) {
            return id;
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.settings.set("remote.id", id.clone());
        id
    }

    /// Whether other devices may reach this engine at all (Swift's `remote.enabled`).
    pub fn remote_enabled(&self) -> bool {
        self.settings.bool_or("remote.enabled", true)
    }

    // MARK: Player settings and the sleep timer

    pub fn player_settings(&self) -> crate::player_settings::PlayerSettings {
        crate::player_settings::PlayerSettings::load(&self.settings)
    }

    pub fn change_player_setting(&self, change: crate::player_settings::Change) {
        crate::player_settings::PlayerSettings::write(&self.settings, &change);
        self.emit(Event::PlayerSettings);
    }

    pub fn sleep_label(&self) -> Option<String> {
        self.sleep_timer.lock().unwrap().label()
    }

    /// After `minutes`, the music fades out over six seconds and pauses. The label moves on
    /// each minute.
    pub fn arm_sleep(self: &Arc<Self>, minutes: i64) {
        self.sleep_timer.lock().unwrap().arm(minutes);
        let generation = self.sleep_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.log("sleep", &format!("in {minutes} minutes"));
        self.emit(Event::SleepTimer);
        let app = self.clone();
        self.runtime.spawn(async move {
            loop {
                let remaining = app.sleep_timer.lock().unwrap().remaining();
                let Some(remaining) = remaining else { return };
                tokio::time::sleep(std::time::Duration::from_secs_f64(remaining.clamp(0.05, 60.0))).await;
                if app.sleep_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let fired = app.sleep_timer.lock().unwrap().check(Date::now());
                app.emit(Event::SleepTimer);
                if fired {
                    app.log("sleep", "time: fading out");
                    app.engine_send(|e| e.playback.fade_out_and_pause(6.0));
                    return;
                }
            }
        });
    }

    pub fn arm_sleep_end_of_track(&self) {
        self.sleep_generation.fetch_add(1, Ordering::SeqCst);
        self.sleep_timer.lock().unwrap().arm_end_of_track();
        self.emit(Event::SleepTimer);
    }

    pub fn arm_sleep_end_of_album(&self, album_id: &str) {
        self.sleep_generation.fetch_add(1, Ordering::SeqCst);
        self.sleep_timer.lock().unwrap().arm_end_of_album(album_id);
        self.emit(Event::SleepTimer);
    }

    pub fn cancel_sleep(&self) {
        self.sleep_generation.fetch_add(1, Ordering::SeqCst);
        self.sleep_timer.lock().unwrap().cancel();
        self.emit(Event::SleepTimer);
    }

    // MARK: The engine

    pub fn attach_engine(&self, engine: crate::runtime::EngineHandle) {
        let _ = self.engine.set(engine);
    }

    pub fn engine(&self) -> Option<&crate::runtime::EngineHandle> {
        self.engine.get()
    }

    pub fn engine_send(&self, job: impl FnOnce(&mut crate::runtime::Engine) + Send + 'static) {
        if let Some(engine) = self.engine.get() {
            engine.send(job);
        }
    }

    /// A question for the engine thread, answered without blocking the caller's thread.
    pub async fn engine_ask<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut crate::runtime::Engine) -> R + Send + 'static,
    ) -> Option<R> {
        let engine = self.engine.get()?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        engine.send(move |e| {
            let _ = tx.send(job(e));
        });
        rx.await.ok()
    }

    // MARK: Events

    /// Called with every change, from whichever thread made it.
    pub fn subscribe(&self, f: impl Fn(Event) + Send + Sync + 'static) {
        self.subscribers.lock().unwrap().push(Box::new(f));
    }

    pub fn emit(&self, event: Event) {
        if event == Event::Downloads {
            self.downloads_generation.fetch_add(1, Ordering::SeqCst);
        }
        for f in self.subscribers.lock().unwrap().iter() {
            f(event);
        }
    }

    pub fn log(&self, area: &str, line: &str) {
        self.diagnostics.record(area, line);
    }

    pub fn is_test_copy(&self) -> bool {
        self.test_copy
    }

    // MARK: Streaming

    pub fn streaming_policy(&self) -> StreamingPolicy {
        self.settings
            .json::<StreamingPolicy>("streaming.policy")
            .unwrap_or_default()
    }

    /// One change to Quality and Caching, kept as Swift keeps it; the cache is planned again.
    pub fn change_streaming(&self, change: impl FnOnce(&mut StreamingPolicy)) {
        let mut policy = self.streaming_policy();
        let was = policy.clone();
        change(&mut policy);
        if policy == was {
            return;
        }
        self.settings.set_json("streaming.policy", &policy);
        music_core::settings_log::changed("Streaming", &format!("{was:?}"), &format!("{policy:?}"));
        self.emit(Event::Streaming);
        self.engine_send(|e| e.playback.streaming_settings_changed());
    }

    fn network_kind(network: Network) -> NetworkKind {
        match network {
            Network::Wifi | Network::Wired => NetworkKind::Wifi,
            Network::Cellular => NetworkKind::Cellular,
            Network::Offline => NetworkKind::Offline,
        }
    }

    fn core_variant(variant: Variant, song: &Song, policy: &StreamingPolicy, network: Network) -> StreamVariant {
        match variant {
            Variant::Original => StreamVariant::Original,
            Variant::Mp3 => policy.variant(song, Self::network_kind(network)),
        }
    }

    /// Where the cache fetches a variant from: the original from `download.view` (the stored
    /// file, with a length), a conversion from `stream.view`.
    fn cache_url(&self, song: &Song, variant: &StreamVariant) -> Option<String> {
        match variant {
            StreamVariant::Original => self.signed_url("download.view", &[("id".into(), song.id.clone())]),
            StreamVariant::Mp3(_) => self.signed_url("stream.view", &StreamingPolicy::stream_query(song, variant)),
        }
    }

    pub fn set_now_playing_hook(&self, hook: impl Fn(Option<NowPlaying>) + Send + Sync + 'static) {
        *self.now_playing_hook.lock().unwrap() = Some(Box::new(hook));
    }

    /// The local file of a downloaded song.
    pub fn download_path_of(&self, song_id: &str) -> Option<PathBuf> {
        self.downloads
            .lock()
            .unwrap()
            .local_path(song_id)
            .filter(|p| p.exists())
    }
}

/// Told of every engine event (`App::subscribe`).
type Subscriber = Box<dyn Fn(Event) + Send + Sync>;

/// This computer's name, as the phone shows it: the host name before its first dot. On the
/// phone, which has no host name to read, "iPhone" (its app names it in `remote.name`
/// before the engine starts): a phone that called itself "Desktop" saved its queue as
/// another device's, and every device, itself included, took it for a handoff.
fn host_name() -> String {
    if cfg!(target_os = "ios") {
        return "iPhone".into();
    }
    let raw = std::fs::read_to_string("/etc/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default();
    let host = raw.trim().split('.').next().unwrap_or("").to_string();
    if host.is_empty() || host == "localhost" {
        "Desktop".into()
    } else {
        host
    }
}
