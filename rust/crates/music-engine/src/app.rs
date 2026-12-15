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

    // MARK: Signing in

    /// The saved sign-in, at launch: ready if there is one, else waiting for setup.
    fn restore(&self) {
        match self.keychain.credentials() {
            Some(saved) => self.adopt_credentials(saved),
            None => self.set_phase(Phase::NeedsSetup),
        }
        let mut downloads = self.downloads.lock().unwrap();
        downloads.load();
        downloads.reconcile();
    }

    fn adopt_credentials(&self, saved: StoredCredentials) {
        let Ok(base_url) = saved.base_url.parse() else {
            self.set_phase(Phase::NeedsSetup);
            return;
        };
        let credentials = Credentials {
            base_url,
            username: saved.username.clone(),
            password: saved.password.clone(),
        };
        self.native.configure(Some(credentials.clone()));
        let mut client = self.client.write().unwrap();
        client.configure(Some(credentials.clone()));
        *self.signer.write().unwrap() = client.make_signer().or_else(|| Some(SubsonicSigner::new(&credentials)));
        drop(client);
        self.sonic.signed_in_to(Some(&saved.base_url));
        *self.credentials.write().unwrap() = Some(saved);
        self.set_phase(Phase::Ready);
    }

    /// The sign-in the phone keeps in its own Keychain, handed over and not saved here: the
    /// Keychain is where it lives, and the engine's streams, scrobbles and syncs need it.
    /// `None` signs out, in memory only. (The desktop signs in through `sign_in`.)
    pub fn use_credentials(&self, saved: Option<StoredCredentials>) {
        if *self.credentials.read().unwrap() == saved && (saved.is_some() == (self.phase() == Phase::Ready)) {
            return;
        }
        match saved {
            Some(saved) => {
                self.adopt_credentials(saved);
                self.log("app", "signed in, from the phone's Keychain");
            }
            None => {
                self.client.write().unwrap().configure(None);
                self.native.configure(None);
                *self.signer.write().unwrap() = None;
                *self.credentials.write().unwrap() = None;
                self.sonic.signed_in_to(None);
                self.queue_sync.reset();
                self.set_phase(Phase::NeedsSetup);
            }
        }
    }

    /// Signs in after asking the server: saved only when it answers.
    pub async fn sign_in(&self, server: &str, username: &str, password: &str) -> Result<(), String> {
        let base_url = server
            .trim()
            .parse()
            .map_err(|_| "That is not a server address.".to_string())?;
        let credentials = Credentials {
            base_url,
            username: username.trim().to_string(),
            password: password.to_string(),
        };
        let mut probe = SubsonicClient::new();
        probe.configure(Some(credentials.clone()));
        probe.ping().await.map_err(|e| e.to_string())?;
        let stored = StoredCredentials {
            base_url: server.trim().to_string(),
            username: username.trim().to_string(),
            password: password.to_string(),
        };
        self.keychain.save_credentials(&stored);
        self.adopt_credentials(stored);
        self.log("app", "signed in");
        Ok(())
    }

    pub fn sign_out(&self) {
        self.keychain.clear_credentials();
        self.client.write().unwrap().configure(None);
        self.native.configure(None);
        *self.signer.write().unwrap() = None;
        *self.credentials.write().unwrap() = None;
        self.sonic.signed_in_to(None);
        // The queue uploads stop with the account (Swift: `AppState` sign-out).
        self.queue_sync.reset();
        self.set_phase(Phase::NeedsSetup);
    }

    /// The downloads as albums and playlists, built again after they change.
    pub fn folders(&self) -> Arc<crate::download_folders::DownloadFolders> {
        self.download_folders
            .folders(self, self.downloads_generation.load(Ordering::SeqCst))
    }

    pub fn username(&self) -> Option<String> {
        self.credentials.read().unwrap().as_ref().map(|c| c.username.clone())
    }

    /// The server's address as set up, for the Settings screen's Server group. Read-only;
    /// the password is never handed out here.
    pub fn base_url(&self) -> Option<String> {
        self.credentials.read().unwrap().as_ref().map(|c| c.base_url.clone())
    }

    /// The host of the server as set up (not the address in use).
    pub fn server_host(&self) -> Option<String> {
        let credentials = self.credentials.read().unwrap();
        let url: url::Url = credentials.as_ref()?.base_url.parse().ok()?;
        url.host_str().map(String::from)
    }

    pub fn phase(&self) -> Phase {
        *self.phase.read().unwrap()
    }

    fn set_phase(&self, phase: Phase) {
        *self.phase.write().unwrap() = phase;
        if let Some(hook) = self.on_phase.lock().unwrap().as_ref() {
            hook(phase);
        }
    }

    /// A signed address for a Subsonic endpoint (streams, downloads, covers).
    pub fn signed_url(&self, endpoint: &str, query: &[(String, String)]) -> Option<String> {
        let signer = self.signer.read().unwrap();
        let query: Vec<(String, Option<String>)> = query.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect();
        signer
            .as_ref()?
            .url(endpoint, &query)
            .map(|u| self.route.resolve(&u).to_string())
    }

    pub fn cover_url(&self, cover_art: &str, size: u32) -> Option<String> {
        self.signed_url(
            "getCoverArt.view",
            &[("id".into(), cover_art.into()), ("size".into(), size.to_string())],
        )
    }

    // MARK: The server's silence

    pub fn network(&self) -> Network {
        *self.network.read().unwrap()
    }

    pub fn is_server_silent(&self) -> bool {
        self.server_silent_since.lock().unwrap().is_some()
    }

    /// When the server went silent, on the wall clock: for a Send Logs report.
    pub fn server_silent_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        *self.server_silent_at.lock().unwrap()
    }

    /// No server to be had: no network at all, or one that reaches nothing.
    pub fn is_server_unreachable(&self) -> bool {
        self.is_server_silent() || *self.network.read().unwrap() == Network::Offline
    }

    pub fn is_showing_cached_data(&self) -> bool {
        self.cached_data_since.lock().unwrap().is_some()
    }

    /// Before a screen begins a round of loads: the "saved copies" flag reflects this pass.
    pub fn begin_load_pass(&self) {
        if self.cached_data_since.lock().unwrap().take().is_some() {
            self.emit(Event::CachedData);
        }
    }

    fn showing_cached(&self) {
        *self.cached_data_since.lock().unwrap() = Some(Instant::now());
        self.emit(Event::CachedData);
    }

    /// The server answered something (no request in hand: a quick question's answer).
    pub fn server_answered(&self) {
        self.server_answered_request(Instant::now());
    }

    /// The server answered a request sent at `sent`. After a silence it is there again;
    /// sent after the saved copies went up, the app stops saying otherwise.
    pub fn server_answered_request(&self, sent: Instant) {
        let was = self.server_silent_since.lock().unwrap().take();
        *self.server_silent_at.lock().unwrap() = None;
        if let Some(silent) = was {
            self.log(
                "network",
                &format!(
                    "the server answers again, after {} without",
                    music_core::diagnostics::duration(silent.elapsed().as_secs_f64())
                ),
            );
            self.server_returns.fetch_add(1, Ordering::SeqCst);
            self.flush_outbox();
            self.emit(Event::ServerReturned);
        }
        let mut since = self.cached_data_since.lock().unwrap();
        if since.is_some_and(|s| sent > s) {
            *since = None;
            drop(since);
            self.emit(Event::CachedData);
        }
    }

    /// A request went unanswered. Silent only when the quick question goes unanswered too:
    /// one request can hang on its own -- the server stuck reading one song's file -- while
    /// it answers everything else, and taking that for silence flipped the whole app into
    /// its offline ways and back every fifteen seconds.
    fn request_unanswered(self: &Arc<Self>, confirmed: bool) {
        if confirmed {
            return self.server_went_silent();
        }
        if self.is_server_silent() || self.silence_check.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.runtime.spawn(async move {
            app.server_answers_quickly().await;
            app.silence_check.store(false, Ordering::SeqCst);
        });
    }

    pub fn server_went_silent(self: &Arc<Self>) {
        {
            let mut since = self.server_silent_since.lock().unwrap();
            if since.is_some() {
                return;
            }
            *since = Some(Instant::now());
            *self.server_silent_at.lock().unwrap() = Some(chrono::Utc::now());
        }
        self.log(
            "network",
            "the server isn't answering: saved copies first until it does",
        );
        self.emit(Event::ServerSilent);
        let app = self.clone();
        self.runtime.spawn(async move {
            if app.try_other_addresses().await {
                let client = app.tasks_client();
                let _ = client.ping_with_timeout(std::time::Duration::from_secs(3)).await;
            }
        });
        self.probe_while_silent();
    }

    /// The smallest request there is, now and then while the server answers nothing: what
    /// waits on it comes back by itself when it does. 15 s, doubling to a minute.
    fn probe_while_silent(self: &Arc<Self>) {
        if self.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.runtime.spawn(async move {
            let mut wait = 15.0f64;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs_f64(wait)).await;
                if !app.is_server_silent() {
                    break;
                }
                let client = app.tasks_client();
                let _ = client.ping().await;
                wait = (wait * 2.0).min(60.0);
            }
            app.probing.store(false, Ordering::SeqCst);
        });
    }

    /// Whether the server answers, asked with a short wait; at another of its machine's
    /// addresses when not at this one.
    pub async fn server_answers_quickly(self: &Arc<Self>) -> bool {
        let client = self.tasks_client();
        if client
            .ping_with_timeout(std::time::Duration::from_secs(3))
            .await
            .is_ok()
        {
            return true;
        }
        if !self.try_other_addresses().await {
            return false;
        }
        client
            .ping_with_timeout(std::time::Duration::from_secs(3))
            .await
            .is_ok()
    }

    /// Another of the server machine's addresses, when the one in use answers nothing: the
    /// first of them to answer is used from now on. True when one answered.
    async fn try_other_addresses(&self) -> bool {
        let _one_at_a_time = self.rerouting.lock().await;
        let client = self.tasks_client();
        let in_use = self.route.away().or_else(|| self.route.set_up());
        for host in self.route.hosts() {
            if Some(&host) == in_use.as_ref() {
                continue;
            }
            if !client.answers_at(&host, std::time::Duration::from_secs(3)).await {
                continue;
            }
            self.route.use_host(Some(&host));
            self.log(
                "network",
                &format!(
                    "{} answers nothing; the server answers at {host}, used from now on",
                    in_use.as_deref().unwrap_or("the server's address")
                ),
            );
            return true;
        }
        false
    }

    /// The server's answer, saved for next time; the saved copy when it answers nothing.
    /// While it is silent, the saved copy at once and the server asked behind it.
    pub async fn cached<T, F, Fut>(self: &Arc<Self>, key: &str, fetch: F) -> Option<T>
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + 'static,
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    {
        if self.is_server_silent()
            && let Some(saved) = self.cache.load::<T>(key)
        {
            let app = self.clone();
            let key = key.to_string();
            self.runtime.spawn(async move {
                let _ = app.cache.value(&key, fetch).await;
            });
            self.showing_cached();
            return Some(saved);
        }
        let (value, is_stale) = self.cache.value(key, fetch).await;
        if is_stale && value.is_some() {
            self.showing_cached();
        }
        value
    }

    /// The library being browsed.
    pub fn library_scope(&self) -> LibraryScope {
        self.scope.scope()
    }

    pub fn set_library_scope(&self, scope: &LibraryScope) {
        let before = self.scope.generation.load(Ordering::SeqCst);
        self.scope.set_scope(scope);
        if self.scope.generation.load(Ordering::SeqCst) != before {
            self.emit(Event::Scope);
        }
    }

    pub fn set_playlists(&self, playlists: Vec<music_core::models::Playlist>) {
        *self.playlists.write().unwrap() = playlists;
        self.emit(Event::Playlists);
    }

    /// The play log as the skip scores read it: each play's recording and time.
    fn play_identities(&self) -> Vec<(String, Date)> {
        self.history
            .plays()
            .iter()
            .map(|p| (crate::mix::identity(&p.title, Some(&p.artist)), Date(p.at.0)))
            .collect()
    }

    /// Skips held against recordings (empty while skips do not shape what plays).
    pub fn skip_penalties(&self) -> std::collections::HashMap<String, f64> {
        let log = self.skips.lock().unwrap();
        if !log.shapes_what_plays() {
            return Default::default();
        }
        log.penalties(&self.play_identities(), Date::now())
    }

    /// The recordings the mixes and radio leave out.
    pub fn skips_avoided(&self) -> std::collections::HashSet<String> {
        crate::skip::avoided(&self.skip_penalties())
    }

    pub fn record_skip(self: &Arc<Self>, song: &Song, position: f64) {
        let shapes = {
            let mut log = self.skips.lock().unwrap();
            log.record(song, position);
            log.shapes_what_plays()
        };
        let mut line = format!(
            "“{}” ({}) skipped at {}",
            song.title,
            song.id,
            crate::controller::clock(position)
        );
        if shapes {
            let avoided = self.skips_avoided().contains(&crate::mix::song_identity(song));
            line += if avoided {
                ": now left out of mixes and radio"
            } else {
                ": counts against it"
            };
        }
        self.log("skips", &line);
        // Saved three seconds after the last skip.
        let ticket = self.skips_saving.fetch_add(1, Ordering::SeqCst) + 1;
        let app = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            if app.skips_saving.load(Ordering::SeqCst) == ticket {
                let _ = app.skips.lock().unwrap().save();
            }
        });
    }

    pub fn record_origin(&self, origin: Option<PlayOrigin>) {
        let Some(origin) = origin else { return };
        let mut recent = self.recent_plays.lock().unwrap();
        recent.record(origin);
        recent.save(&self.settings);
        drop(recent);
        self.emit(Event::RecentPlays);
    }

    pub fn set_network(&self, network: Network) {
        let previous = std::mem::replace(&mut *self.network.write().unwrap(), network);
        if previous != network {
            self.log("network", &format!("now {network}"));
            if network != Network::Offline {
                self.stream_cache.network_returned();
            }
        }
    }

    /// The network changed (GIO's monitor on the desktop, the phone's path monitor): the
    /// streaming settings follow it, the player plans again, and what was done offline goes
    /// up as soon as there is a network. (Swift: `reachability.onNetworkChange` and
    /// `onCameOnline`.)
    pub fn network_changed(self: &Arc<Self>, network: Network) {
        let previous = self.network();
        if previous == network {
            return;
        }
        self.set_network(network);
        self.engine_send(|e| e.playback.network_changed());
        if previous == Network::Offline {
            self.flush_outbox();
        }
        self.emit(Event::Network);
    }

    /// Sends what is owed, once, in the background.
    pub fn flush_outbox(&self) {
        if self.test_copy || self.flushing.swap(true, Ordering::SeqCst) {
            return;
        }
        let client = self.tasks_client();
        let outbox = self.outbox.clone();
        let settings = self.settings.clone();
        let paths = self.paths.clone();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        self.runtime.spawn(async move {
            outbox.flush(&client).await;
            // The reports kept from failed sends go up with this flush, as Swift's does.
            crate::log_report::flush_unsent_logs(&settings, &paths.root).await;
            flag.store(true, Ordering::SeqCst);
        });
        self.flushing.store(false, Ordering::SeqCst);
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

/// The controller's view of the app.
pub struct EngineContext(pub Arc<App>);

impl EngineContext {
    /// Whether the app has its own Autoplay ([`PlayHooks::has_autoplay`]).
    fn phone_autoplay(&self) -> bool {
        self.0
            .play_hooks
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|h| h.has_autoplay())
    }
}

impl AppContext for EngineContext {
    fn network(&self) -> Network {
        *self.0.network.read().unwrap()
    }

    fn download_path(&self, song: &Song) -> Option<String> {
        self.0
            .download_path_of(&song.id)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn download_is_original(&self, song_id: &str) -> bool {
        let mut downloads = self.0.downloads.lock().unwrap();
        downloads
            .catalog()
            .entries
            .get(song_id)
            .is_none_or(|e| e.quality() == music_core::download_catalog::DownloadQuality::Original)
    }

    fn uses_download(&self, network: Network) -> bool {
        self.0.streaming_policy().uses_download(App::network_kind(network))
    }

    fn variant(&self, song: &Song, network: Network) -> Variant {
        match self.0.streaming_policy().variant(song, App::network_kind(network)) {
            StreamVariant::Original => Variant::Original,
            StreamVariant::Mp3(_) => Variant::Mp3,
        }
    }

    fn cached_file(&self, song_id: &str, variant: Variant) -> Option<String> {
        let wanted = match variant {
            Variant::Original => StreamVariant::Original,
            Variant::Mp3 => StreamVariant::Mp3(0),
        };
        self.0
            .stream_cache
            .file(song_id, &wanted)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn any_cached_file(&self, song_id: &str) -> Option<String> {
        self.0
            .stream_cache
            .any_file(song_id)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn stream_url(&self, song: &Song, variant: Variant) -> Option<String> {
        let policy = self.0.streaming_policy();
        let core = App::core_variant(variant, song, &policy, self.network());
        self.0
            .signed_url("stream.view", &StreamingPolicy::stream_query(song, &core))
    }

    fn converted_url(&self, song: &Song) -> Option<String> {
        let conversion = self.0.streaming_policy().conversion(App::network_kind(self.network()));
        self.0
            .signed_url("stream.view", &StreamingPolicy::stream_query(song, &conversion))
    }

    fn is_server_silent(&self) -> bool {
        self.0.is_server_silent()
    }

    fn is_server_unreachable(&self) -> bool {
        self.is_server_silent() || self.network() == Network::Offline
    }

    fn is_playable_here(&self, song: &Song) -> bool {
        self.0.download_path_of(&song.id).is_some() || self.0.stream_cache.any_file(&song.id).is_some()
    }

    /// Smart Shuffle's order (and Smooth Shuffle's first one), from the play log and the
    /// skips as they are now; the plain shuffle for Random. (Swift: `shuffleOrdering`.)
    fn shuffle_ordering(&self) -> Option<crate::context::ShuffleOrdering> {
        if self.0.player_settings().shuffle == crate::player_settings::ShuffleStyle::Random {
            return None;
        }
        let mut last_played: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for play in self.0.history.plays().iter() {
            let key = crate::mix::identity(&play.title, Some(&play.artist));
            let at = play.at.unix();
            let entry = last_played.entry(key).or_insert(at);
            if at > *entry {
                *entry = at;
            }
        }
        let skipped = self.0.skip_penalties();
        Some(Box::new(move |indices: &[usize], tracks: &[Song]| {
            let mut random = || rand::random::<f64>();
            crate::smart_shuffle::order(
                indices,
                tracks,
                &last_played,
                &skipped,
                crate::dates::now_unix(),
                &mut random,
            )
        }))
    }

    fn smooth_shuffle(&self) -> bool {
        self.0.player_settings().shuffle == crate::player_settings::ShuffleStyle::Smooth
    }

    fn smooth_order(&self, ids: &[String], start: &str) -> Option<Vec<String>> {
        let client = self.0.sonic.client(&self.0);
        let ids = ids.to_vec();
        let start = start.to_string();
        self.0
            .runtime
            .block_on(async move { client.smooth(&ids, Some(&start)).await.ok().flatten() })
    }

    fn video_mode(&self) -> bool {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            return hooks.mode();
        }
        self.0.video.mode(&self.0)
    }

    fn video_takes_over(&self, song: &Song) -> bool {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            return hooks.mode();
        }
        self.0.video.takes_over(&self.0, song)
    }

    fn video_follow(&self, song: Option<Song>, at: f64, playing: bool, changed: bool) {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            hooks.follow(song, at, playing, changed);
            return;
        }
        self.0.video.follow(&self.0, song, at, playing, changed);
    }

    fn video_went_remote(&self) {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            hooks.went_remote();
            return;
        }
        self.0.video.player_went_remote();
    }

    fn server_answers_quickly(&self) -> bool {
        let app = self.0.clone();
        self.0
            .runtime
            .block_on(async move { app.server_answers_quickly().await })
    }

    fn record_start(&self, songs: &[Song], source: &str, station: Option<&Station>) {
        let playlists = self.0.playlists.read().unwrap().clone();
        self.0
            .record_origin(PlayOrigin::infer(songs, source, station, &playlists));
    }

    fn mix_extends(&self, source: &str) -> bool {
        self.0.mixes.extends(source)
    }

    fn extend_mix(&self, source: &str) {
        crate::daily_mixes::DailyMixes::extend(&self.0, source, self.0.scope.mix_scope());
    }

    fn top_up_mixes_while_listening(&self) {
        // The phone's mixes are its Swift side's, which grow them itself.
        if RUNS_BACKGROUND_SYNC {
            crate::daily_mixes::DailyMixes::top_up_while_listening(&self.0, self.0.scope.mix_scope());
        }
    }

    fn record_skip(&self, song: &Song, at: f64) {
        if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref() {
            hooks.skipped(song, at);
            return;
        }
        self.0.record_skip(song, at);
    }

    fn queue_changed(&self, queue: &PlaybackQueue, about: crate::autoplay::QueueAbout) {
        crate::station_service::StationService::queue_changed(&self.0, queue);
        // The phone works out its own options, to show them: asking the server twice over
        // for the same thing would be waste, and the two picks would differ.
        if !self.phone_autoplay() {
            crate::autoplay::AutoplayService::queue_changed(&self.0, queue, about);
        }
        crate::guest_dj_service::GuestDJService::queue_changed(&self.0);
    }

    fn queue_replaced(&self) {
        crate::guest_dj_service::GuestDJService::queue_replaced(&self.0);
    }

    fn track_did_finish(&self, next: Option<&Song>) -> bool {
        let stops = self.0.sleep_timer.lock().unwrap().track_did_finish(next);
        if stops {
            self.0.log("sleep", "the track ended: stopping");
            self.0.emit(Event::SleepTimer);
            if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref() {
                hooks.sleep_stopped();
            }
        }
        stops
    }

    fn autoplay_enabled(&self) -> bool {
        self.0.autoplay.is_enabled()
    }

    fn autoplay_extend(&self, generation: u64) -> Vec<Song> {
        if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref().filter(|h| h.has_autoplay()) {
            let songs = hooks.autoplay_songs();
            self.0.log(
                "autoplay",
                &format!(
                    "the phone's Autoplay gave {} songs for the end of the queue",
                    songs.len()
                ),
            );
            return songs;
        }
        let app = self.0.clone();
        self.0
            .runtime
            .block_on(async move { crate::autoplay::AutoplayService::extend(&app, generation).await })
    }

    fn record_play(&self, song: &Song, at: Date) {
        if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref() {
            hooks.played(song, at.unix());
            return;
        }
        self.0.history.record(song, SwiftDate(at.0));
    }

    /// A chain per track: its own ReplayGain, the shared leveling, EQ and limiter.
    fn make_chain(&self, song: &Song) -> Option<DspChain> {
        Some(DspChain::new(song.replay_gain.clone(), self.0.audio.dsp.clone()))
    }

    fn transition_overlap(&self, from: &Song, to: &Song) -> Option<f64> {
        self.0.audio.transition_overlap(from, to)
    }

    fn beat_matched_fades(&self) -> bool {
        self.0.audio.beat_matched_fades()
    }

    fn beat_match(&self, from: &Song, to: &Song, overlap: f64) -> Result<music_player::beatmatch::Plan, String> {
        self.0.audio.beat_match(from, to, overlap)
    }

    fn plan_cache(&self, window: &[Song], upcoming: &[Song], hold: bool) {
        let app = &self.0;
        let near: Vec<Song> = window.iter().chain(upcoming.iter()).take(3).cloned().collect();
        crate::audio_settings::AudioSettings::prepare(app, &near);
        let network = self.network();
        if hold || network == Network::Offline || app.phase() != Phase::Ready {
            app.stream_cache.pause();
            return;
        }
        let policy = app.streaming_policy();
        app.stream_cache.set_max_bytes(policy.cache_bytes());
        let ahead = policy.tracks_ahead(App::network_kind(network)).max(0) as usize;
        let mut wanted: Vec<&Song> = window.iter().take(1).collect();
        wanted.extend(upcoming.iter().take(ahead));
        let mut requests = Vec::new();
        for song in wanted {
            if app.download_path_of(&song.id).is_some() && policy.uses_download(App::network_kind(network)) {
                continue;
            }
            let variant = policy.variant(song, App::network_kind(network));
            if let Some(url) = app.cache_url(song, &variant) {
                requests.push(CacheRequest {
                    song: song.clone(),
                    variant,
                    url,
                });
            }
        }
        app.stream_cache.prefetch(requests);
    }

    fn scrobble(&self, song_id: &str, submission: bool, at: Date) {
        let app = &self.0;
        if app.test_copy {
            return;
        }
        let listened = SwiftDate(at.0);
        if submission && self.is_server_silent() {
            app.outbox.enqueue_play(song_id, listened, false);
            return;
        }
        let client = app.tasks_client();
        let outbox = app.outbox.clone();
        let id = song_id.to_string();
        let ms = (listened.unix() * 1000.0) as i64;
        app.runtime.spawn(async move {
            let result = client
                .scrobble(&id, submission, if submission { Some(ms) } else { None })
                .await;
            if let Err(error) = result
                && submission
            {
                outbox.enqueue_play(&id, listened, error.is_unanswered());
            }
        });
    }

    fn bookmark(&self, write: BookmarkWrite) {
        let app = &self.0;
        if app.test_copy {
            return;
        }
        let client = app.tasks_client();
        let outbox = app.outbox.clone();
        app.runtime.spawn(async move {
            let (id, position) = match &write {
                BookmarkWrite::Set { id, position_ms } => (id.clone(), Some(*position_ms)),
                BookmarkWrite::Delete { id } => (id.clone(), None),
            };
            let result = match position {
                Some(p) => client.create_bookmark(&id, p, None).await,
                None => client.delete_bookmark(&id).await,
            };
            match result {
                Ok(()) => outbox.discard(&id, &[music_core::outbox::Kind::Bookmark]),
                Err(_) => outbox.enqueue_bookmark(&id, position),
            }
        });
    }

    fn now_playing(&self, info: Option<NowPlaying>) {
        if let Some(hook) = self.0.now_playing_hook.lock().unwrap().as_ref() {
            hook(info);
        }
    }

    fn push_queue(&self, queue: &PlaybackQueue, elapsed: f64) {
        crate::queue_sync::QueueSync::push(&self.0, queue, elapsed);
    }

    fn push_queue_now(&self, queue: &PlaybackQueue, elapsed: f64) {
        crate::queue_sync::QueueSync::push_now(&self.0, queue, elapsed);
    }

    fn push_place(&self, queue: &PlaybackQueue, elapsed: f64) {
        crate::queue_sync::QueueSync::push_place(&self.0, queue, elapsed);
    }

    fn hold_uploads(&self, seconds: f64) {
        self.0.queue_sync.hold_uploads(seconds);
    }

    fn log(&self, area: &str, line: &str) {
        self.0.log(area, line);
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
