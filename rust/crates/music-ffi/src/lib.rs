//! UniFFI bridge that the iPhone app's Swift layer calls. See AGENTS.md.
//!
//! The minimal working interface first: what the Swift layer checks at launch, and the
//! lyrics language it decides for itself. Every export here is pure -- the engine, the
//! player and the observable snapshots come next, behind the same scaffolding.

uniffi::setup_scaffolding!();

/// The core's version, for the Swift layer's launch check.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The reader's preferred language, as Foundation's first preferred language has it.
#[uniffi::export]
pub fn preferred_lyrics_language() -> Option<String> {
    music_core::lyrics::preferred_language()
}

/// The lyrics' language, from the lines and the site's tag (Swift: `LyricsLanguage.detect`).
#[uniffi::export]
pub fn lyrics_language(lines: Vec<String>, tag: Option<String>) -> Option<String> {
    music_core::lyrics::language::detect(&lines, tag.as_deref())
}

/// The phone's playback listener, registered once: every changed engine snapshot arrives
/// on it as JSON. The engine's own dedup is the only dedup.
#[uniffi::export(with_foreign)]
pub trait PlaybackListener: Send + Sync {
    fn on_playback(&self, snapshot_json: String);
}

fn listener_slot() -> &'static std::sync::Mutex<Option<std::sync::Arc<dyn PlaybackListener>>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<std::sync::Arc<dyn PlaybackListener>>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// Register the phone's playback listener, or take it back with `nil`. The snapshot's JSON
/// keeps the contract stable while it grows; Swift decodes it into its own state.
#[uniffi::export]
pub fn register_playback_listener(listener: Option<std::sync::Arc<dyn PlaybackListener>>) {
    *listener_slot().lock().unwrap() = listener;
    music_engine::runtime::set_snapshot_sink(Some(std::sync::Arc::new(|snapshot| {
        let Ok(json) = serde_json::to_string(snapshot) else {
            return;
        };
        if let Some(listener) = listener_slot().lock().unwrap().as_ref() {
            listener.on_playback(json);
        }
    })));
}

/// The listening-insights batch as one JSON (Swift: the Listening panels): the focus for
/// the subject Swift passes, the movers (On the Rise / Cooling Off), On Repeat, New to You
/// and the decades (with the library's albums for the years). `plays_json` is the play
/// log as `Play` JSON -- `at` in seconds since 2001, not unix.
#[uniffi::export]
pub fn insights_json(
    plays_json: String,
    subject_json: Option<String>,
    albums_json: Option<String>,
    days: i64,
    minimum: i64,
    limit: i64,
) -> String {
    let plays: Vec<music_engine::history::Play> = serde_json::from_str(&plays_json).unwrap_or_default();
    let subject: Option<music_engine::insights::ListeningSubject> =
        subject_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
    let (rise, cooling) = music_engine::insights::movers(&plays, days, minimum as usize, limit as usize);
    let on_repeat = music_engine::insights::on_repeat(&plays, days, minimum as usize, limit as usize);
    let (new_to_you, count) = music_engine::insights::new_artists(&plays, days, limit as usize);
    let (decades, undated): (Vec<music_engine::insights::Decade>, usize) = match albums_json {
        Some(json) => {
            let albums: Vec<music_core::models::Album> = serde_json::from_str(&json).unwrap_or_default();
            music_engine::insights::decades(&plays, &albums)
        }
        None => (Vec::new(), 0),
    };
    let focus = subject.as_ref().map(|s| music_engine::insights::focus(s, &plays));
    let out = serde_json::json!({
        "focus": focus,
        "movers": { "rise": rise, "cooling": cooling },
        "onRepeat": on_repeat,
        "newToYou": { "artists": new_to_you, "count": count },
        "decades": decades,
        "undated": undated,
    });
    serde_json::to_string(&out).unwrap_or_else(|_| "{}".to_string())
}

/// The biggest day of the play log, as one JSON, by ISO date.
#[uniffi::export]
pub fn biggest_day_json(plays_json: String, date: String) -> String {
    let plays: Vec<music_engine::history::Play> = serde_json::from_str(&plays_json).unwrap_or_default();
    music_engine::insights::biggest_day(&plays, &date)
        .and_then(|day| serde_json::to_string(&day).ok())
        .unwrap_or_else(|| "{}".to_string())
}

/// Library Explored: what the play log has touched of the library, and what it has not.
#[uniffi::export]
pub fn explored_json(plays_json: String, albums_json: String, favourites: i64, limit: i64) -> String {
    let plays: Vec<music_engine::history::Play> = serde_json::from_str(&plays_json).unwrap_or_default();
    let albums: Vec<music_core::models::Album> = serde_json::from_str(&albums_json).unwrap_or_default();
    serde_json::to_string(&music_engine::insights::explored(
        &plays,
        &albums,
        favourites as usize,
        limit as usize,
    ))
    .unwrap_or_else(|_| "{}".to_string())
}

// MARK: - The visualiser's ring

fn spectrum_slot() -> &'static Mutex<Option<Arc<Mutex<music_player::sample_buffer::SampleBuffer>>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<Mutex<music_player::sample_buffer::SampleBuffer>>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// The spectrum ring, oldest first: the visualiser's FFT reads the newest 512 of it.
/// (Swift: `VisualizerFeed`'s per-frame read -- the engine's ring is the only source,
/// the mixer writing it on the audio thread as the track plays.)
#[uniffi::export]
pub fn spectrum_snapshot() -> Vec<f32> {
    let mut out = vec![0.0f32; music_player::sample_buffer::CAPACITY];
    if let Some(buffer) = spectrum_slot().lock().unwrap().as_ref()
        && let Ok(buffer) = buffer.lock()
    {
        buffer.snapshot(&mut out);
    }
    out
}

/// The ring's sample rate -- the band mapping's denominator.
#[uniffi::export]
pub fn spectrum_sample_rate() -> f64 {
    spectrum_slot()
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|buffer| buffer.lock().ok())
        .map(|buffer| buffer.sample_rate)
        .unwrap_or(48_000.0)
}

/// Whether the ring is receiving: silent versus not running.
#[uniffi::export]
pub fn spectrum_receiving() -> bool {
    spectrum_slot()
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|buffer| buffer.lock().ok())
        .map(|buffer| buffer.is_receiving())
        .unwrap_or(false)
}

/// The song position, in seconds, of the newest sample written (-1 before any).
#[uniffi::export]
pub fn spectrum_media_time() -> f64 {
    spectrum_slot()
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|buffer| buffer.lock().ok())
        .map(|buffer| buffer.newest_media_time())
        .unwrap_or(-1.0)
}

// MARK: The app and its engine

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use music_core::paths::Paths;
use music_core::settings::Settings;
use music_engine::app::{App, EngineContext};
use music_engine::context::{AppContext, Network};
use music_engine::controller::{PlayTrouble, PlaybackController, PlaybackPolicy, TroubleStep};
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::runtime::{Engine, EngineHandle};
use music_player::backend::Backend;
use music_player::output::PlayerEvent;
use music_player::queue_output::QueueOutput;

fn engine_slot() -> &'static Mutex<Option<EngineHandle>> {
    static SLOT: OnceLock<Mutex<Option<EngineHandle>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// The whole library searched on the phone (`library_search`), as JSON:
/// `{"artist": [..], "album": [..], "song": [..], "top": {"kind": "song", "id": ".."}}`,
/// best first. Nil until the library's listing has been fetched, which this starts when it
/// is missing or old; the server is asked meanwhile.
#[uniffi::export]
pub fn search_library_json(query: String) -> Option<String> {
    let app = app_slot().lock().unwrap().clone()?;
    music_engine::search_service::SearchService::prepare(&app);
    let found = app.search.search_library(&query)?;
    let top = found.top.map(|top| match top {
        music_core::search::TopResult::Artist(a) => serde_json::json!({"kind": "artist", "id": a.id}),
        music_core::search::TopResult::Album(a) => serde_json::json!({"kind": "album", "id": a.id}),
        music_core::search::TopResult::Song(s) => serde_json::json!({"kind": "song", "id": s.id}),
    });
    serde_json::to_string(&serde_json::json!({
        "artist": found.results.artist.unwrap_or_default(),
        "album": found.results.album.unwrap_or_default(),
        "song": found.results.song.unwrap_or_default(),
        "top": top,
    }))
    .ok()
}

/// The library's whole listing, as JSON: `{"songs": [..], "albums": [..], "artists": [..],
/// "built_at": ..}`, lean Subsonic objects. Nil until it has been fetched, which this starts
/// when it is missing or old.
#[uniffi::export]
pub fn library_listing_json() -> Option<String> {
    let app = app_slot().lock().unwrap().clone()?;
    music_engine::search_service::SearchService::listing_json(&app)
}

fn app_slot() -> &'static Mutex<Option<Arc<App>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<App>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// A sign-in handed over before the engine started: applied as it starts.
fn pending_credentials() -> &'static Mutex<Option<Option<music_core::keychain::StoredCredentials>>> {
    static SLOT: OnceLock<Mutex<Option<Option<music_core::keychain::StoredCredentials>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// The phone's sign-in, from its Keychain, whenever it changes (at launch, signing in,
/// signing out): the engine builds its stream addresses and reaches the server with it.
/// Not saved by the engine. A nil or empty `base_url` signs out.
#[uniffi::export]
pub fn use_credentials(base_url: Option<String>, username: String, password: String) {
    let saved = base_url
        .filter(|b| !b.is_empty())
        .map(|base_url| music_core::keychain::StoredCredentials {
            base_url,
            username,
            password,
        });
    let app = app_slot().lock().unwrap().clone();
    match app {
        Some(app) => app.use_credentials(saved),
        None => *pending_credentials().lock().unwrap() = Some(saved),
    }
}

fn backend_slot() -> &'static Mutex<Option<Arc<dyn Backend>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<dyn Backend>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

fn volume_bits() -> &'static AtomicU64 {
    static BITS: OnceLock<AtomicU64> = OnceLock::new();
    BITS.get_or_init(|| AtomicU64::new(1f64.to_bits()))
}

// MARK: - The settings, as the phone keeps them

/// The phone's settings: the engine reads and writes what Swift's `UserDefaults` holds,
/// one value at a time as JSON -- `{"v": <value>}`, the value a Foundation object encodes
/// to. A Codable `Data` crosses as its UTF-8 text in a JSON string, so the engine's typed
/// reads (`json`, `data`) still see the bytes they expect.
#[uniffi::export(with_foreign)]
pub trait SettingsBridge: Send + Sync {
    fn get(&self, key: String) -> Option<String>;
    fn set(&self, key: String, value: Option<String>);
    fn keys(&self) -> Vec<String>;
}

fn plist_to_json(value: &music_core::settings::Value) -> Option<serde_json::Value> {
    use music_core::settings::Value;
    match value {
        Value::Boolean(b) => Some(serde_json::json!(b)),
        Value::Integer(i) => i
            .as_signed()
            .map(|n| serde_json::json!(n))
            .or_else(|| i.as_unsigned().map(|u| serde_json::json!(u))),
        Value::Real(r) => serde_json::Number::from_f64(*r).map(serde_json::Value::Number),
        Value::String(s) => Some(serde_json::json!(s)),
        Value::Array(items) => Some(serde_json::Value::Array(
            items.iter().filter_map(plist_to_json).collect(),
        )),
        Value::Dictionary(dict) => {
            let mut map = serde_json::Map::new();
            for (key, item) in dict {
                map.insert(key.clone(), plist_to_json(item)?);
            }
            Some(serde_json::Value::Object(map))
        }
        _ => None,
    }
}

fn json_to_plist(value: &serde_json::Value) -> Option<music_core::settings::Value> {
    use music_core::settings::Value;
    match value {
        serde_json::Value::Bool(b) => Some(Value::Boolean(*b)),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(|i| Value::Integer(i.into()))
            .or_else(|| n.as_u64().map(|u| Value::Integer(u.into())))
            .or_else(|| n.as_f64().map(Value::Real)),
        serde_json::Value::String(s) => Some(Value::String(s.clone())),
        serde_json::Value::Array(items) => Some(Value::Array(items.iter().filter_map(json_to_plist).collect())),
        serde_json::Value::Object(map) => {
            let mut dict = music_core::settings::Dictionary::new();
            for (key, item) in map {
                dict.insert(key.clone(), json_to_plist(item)?);
            }
            Some(Value::Dictionary(dict))
        }
        serde_json::Value::Null => None,
    }
}

/// The engine's typed view of the phone's defaults.
struct PhoneSettings(Arc<dyn SettingsBridge>);

impl music_core::settings::SettingsBackend for PhoneSettings {
    fn get(&self, key: &str) -> Option<music_core::settings::Value> {
        let json = self.0.get(key.to_string())?;
        let parsed: serde_json::Value = serde_json::from_str(&json).ok()?;
        json_to_plist(parsed.get("v")?)
    }

    fn set(&self, key: &str, value: Option<music_core::settings::Value>) {
        // A Codable blob crosses as its UTF-8 text: Swift keeps it as a string, and the
        // engine's `data` read hands the bytes straight back.
        use music_core::settings::Value;
        let value = value.map(|v| match v {
            Value::Data(bytes) => Value::String(String::from_utf8_lossy(&bytes).into_owned()),
            other => other,
        });
        let json = value
            .and_then(|v| plist_to_json(&v))
            .and_then(|v| serde_json::to_string(&v).ok());
        let json = json.map(|v| format!("{{\"v\":{v}}}"));
        self.0.set(key.to_string(), json);
    }

    fn keys(&self) -> Vec<String> {
        self.0.keys()
    }
}

/// The app and its engine, started: the queue restored, paused. `data_dir` and `cache_dir`
/// are where the Swift layer keeps its data and its caches (its container on the phone, so
/// the two roots meet the Swift `Paths` exactly); nil takes the platform's own resolution.
/// `settings` is the phone's `UserDefaults` behind a [`SettingsBridge`]; nil takes the
/// platform's own store (the plist file on Linux).
#[uniffi::export]
pub fn start_engine(data_dir: Option<String>, cache_dir: Option<String>, settings: Option<Arc<dyn SettingsBridge>>) {
    let paths = Paths::new(
        data_dir.map(std::path::PathBuf::from),
        cache_dir.map(std::path::PathBuf::from),
    );
    let settings = settings.map(|bridge| Settings::new(Arc::new(PhoneSettings(bridge))));
    let settings = settings.unwrap_or_else(Settings::standard);
    let app = App::with(paths, settings);
    // The phone's own history and skip log, before anything plays.
    if let Some(hooks) = phone_hooks_slot().lock().unwrap().clone() {
        *app.play_hooks.write().unwrap() = Some(Box::new(PhonePlays(hooks)));
    }
    // Before the engine restores the queue, so the track it loads has its stream address.
    if let Some(saved) = pending_credentials().lock().unwrap().take() {
        app.use_credentials(saved);
    }
    let context: Arc<dyn AppContext> = Arc::new(EngineContext(app.clone()));
    let backend = music_player::backend::system();
    *backend_slot().lock().unwrap() = Some(backend.clone());
    let (events_tx, events_rx) = std::sync::mpsc::channel::<PlayerEvent>();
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
    // The visualiser's ring: the mixer fills it as the track plays; Swift reads it once
    // a frame while the visualiser is up.
    let spectrum = Arc::new(Mutex::new(music_player::sample_buffer::SampleBuffer::new()));
    output.set_spectrum(Some(spectrum.clone()));
    *spectrum_slot().lock().unwrap() = Some(spectrum);
    let store = PlaybackQueueStore::new(&app.paths.root, Some(app.paths.queue.clone()));
    let engine = music_engine::runtime::start(bridge_rx, move |jobs| {
        let mut controller = PlaybackController::new(Box::new(output), context, policy, store, jobs);
        controller.restore();
        Engine::new(controller)
    });
    app.attach_engine(engine.clone());
    *engine_slot().lock().unwrap() = Some(engine);
    *app_slot().lock().unwrap() = Some(app);
}

fn with_engine(action: impl FnOnce(&EngineHandle) + Send + 'static) {
    if let Some(engine) = engine_slot().lock().unwrap().as_ref() {
        action(engine);
    }
}

/// The transport, as the desktop's MPRIS object drives it: the same jobs on the engine
/// thread, no new engine surface.
#[uniffi::export]
pub fn play() {
    with_engine(|e| e.send(|g| g.playback.play(false)));
}

#[uniffi::export]
pub fn pause() {
    with_engine(|e| e.send(|g| g.playback.pause()));
}

#[uniffi::export]
pub fn toggle_play_pause() {
    with_engine(|e| e.send(|g| g.playback.toggle_play_pause()));
}

#[uniffi::export]
pub fn next_track() {
    with_engine(|e| e.send(|g| g.playback.next()));
}

#[uniffi::export]
pub fn previous_track() {
    with_engine(|e| e.send(|g| g.playback.previous()));
}

#[uniffi::export]
pub fn seek(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.seek(seconds)));
}

#[uniffi::export]
pub fn set_speed(speed: f32) {
    with_engine(move |e| e.send(move |g| g.playback.set_speed(speed)));
}

#[uniffi::export]
pub fn toggle_shuffle() {
    with_engine(|e| e.send(|g| g.playback.toggle_shuffle()));
}

#[uniffi::export]
pub fn cycle_repeat() {
    with_engine(|e| e.send(|g| g.playback.cycle_repeat()));
}

/// The stream's volume, 0...1: the app's audio backend, not the platform's own.
#[uniffi::export]
pub fn set_volume(level: f64) {
    let level = level.clamp(0.0, 1.0);
    volume_bits().store(level.to_bits(), Ordering::SeqCst);
    if let Some(backend) = backend_slot().lock().unwrap().as_ref() {
        backend.set_volume(level);
    }
}

#[uniffi::export]
pub fn get_volume() -> f64 {
    f64::from_bits(volume_bits().load(Ordering::SeqCst))
}

fn songs_of(songs_json: &str) -> Vec<music_core::models::Song> {
    serde_json::from_str(songs_json).unwrap_or_default()
}

fn station_of(station_json: Option<&str>) -> Option<music_engine::stations::Station> {
    station_json.and_then(|s| serde_json::from_str(s).ok())
}

/// Puts a list on to play: the songs as `Song` JSON (camelCase; only `id` and `title`
/// are required, the rest defaults), the 0-based track to start at, where the list came
/// from, shuffled or not, and seconds into the first track. `station_json` is a
/// `Station`'s wire JSON (`{"library":{}}`, `{"decade":{"_0":1997}}`, ...) or nil.
/// (Swift: `PlaybackController.play(songs:startingAt:source:shuffled:startAt:station:)`.)
#[uniffi::export]
pub fn play_songs(
    songs_json: String,
    index: i64,
    source: String,
    shuffled: bool,
    start_at: f64,
    station_json: Option<String>,
) {
    let songs = songs_of(&songs_json);
    let station = station_of(station_json.as_deref());
    let index = usize::try_from(index).unwrap_or(0);
    with_engine(move |e| {
        e.send(move |g| {
            g.playback
                .play_songs(songs, index, &source, shuffled, start_at, station)
        })
    });
}

/// Another device's queue, loaded here paused: `current_id` picks the track (nil takes
/// `index`, 0-based), `uploading` is false when the queue came from that device or the
/// server, which already have it -- this device's copy goes up once it plays.
/// (Swift: `PlaybackController.adopt(songs:currentID:positionSeconds:source:)`.)
#[uniffi::export]
pub fn adopt(
    songs_json: String,
    current_id: Option<String>,
    index: i64,
    position_seconds: f64,
    source: String,
    station_json: Option<String>,
    uploading: bool,
) {
    let songs = songs_of(&songs_json);
    let station = station_of(station_json.as_deref());
    with_engine(move |e| {
        e.send(move |g| {
            let index = current_id
                .as_deref()
                .and_then(|id| songs.iter().position(|s| s.id == id))
                .unwrap_or_else(|| usize::try_from(index).unwrap_or(0));
            g.playback
                .adopt(songs, index, position_seconds, &source, station, uploading);
        });
    });
}

/// The queue as JSON -- the tracks, their order, the position, shuffle, repeat and the
/// source's description -- for the Swift screens to mirror. Read it when the snapshot's
/// queue version changes. (Swift: the player's `queue`.)
#[uniffi::export]
pub fn queue_json() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    with_engine(move |e| {
        let _ = tx.send(e.ask(|g| serde_json::to_string(&g.playback.queue()).ok()).flatten());
    });
    rx.recv().ok().flatten().unwrap_or_else(|| "{}".to_string())
}

/// Puts songs at the end of the queue, right after the track playing (Swift:
/// `PlaybackController.append`). The songs as `Song` JSON, as for `play_songs`.
#[uniffi::export]
pub fn append_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.append(songs)));
}

/// The next tracks, in order, whatever is playing now (Swift: `playNext`).
#[uniffi::export]
pub fn play_next_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.play_next(songs)));
}

/// After the last "Play Next", where "Add to Up Next" puts them (Swift:
/// `addToUpNext`).
#[uniffi::export]
pub fn add_to_up_next_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.add_to_up_next(songs)));
}

/// The picks a carousel offers, put in after one track (Swift:
/// `PlaybackController.insertPicks`).
#[uniffi::export]
pub fn insert_picks(songs_json: String, after_order_index: i64) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| {
        e.send(move |g| {
            g.playback
                .insert_picks(songs, usize::try_from(after_order_index).unwrap_or(0))
        })
    });
}

/// The upcoming tracks a carousel's picks replaced, out of the queue (Swift:
/// `PlaybackController.removeUpcoming`).
#[uniffi::export]
pub fn remove_upcoming(ids: Vec<String>) {
    let ids: std::collections::HashSet<String> = ids.into_iter().collect();
    with_engine(move |e| e.send(move |g| g.playback.remove_upcoming(&ids)));
}

/// Discards the resume position and starts the current track again (Swift:
/// `startOver`).
#[uniffi::export]
pub fn start_over() {
    with_engine(|e| e.send(|g| g.playback.start_over()));
}

/// The queue emptied (Swift: `clearQueue`).
#[uniffi::export]
pub fn clear_queue() {
    with_engine(|e| e.send(|g| g.playback.clear_queue()));
}

/// Plexamp's quick skip: a relative seek within the track, clamped to it (Swift:
/// `PlaybackController.skip(by:)`).
#[uniffi::export]
pub fn skip(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.skip_by(seconds)));
}

/// To another track of the queue, 0-based (Swift: `PlaybackController.jump(toOrderIndex:)`).
#[uniffi::export]
pub fn jump(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.jump(usize::try_from(index).unwrap_or(0))));
}

/// A track out of the queue, 0-based (Swift: `PlaybackController.removeFromQueue(orderIndex:)`).
#[uniffi::export]
pub fn remove_from_queue(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.remove_from_queue(usize::try_from(index).unwrap_or(0))));
}

/// A track to another place in the queue (Swift: `PlaybackController.moveInQueue(from:to:)`).
#[uniffi::export]
pub fn move_in_queue(source: i64, destination: i64) {
    with_engine(move |e| {
        e.send(move |g| {
            g.playback.move_in_queue(
                usize::try_from(source).unwrap_or(0),
                usize::try_from(destination).unwrap_or(0),
            )
        })
    });
}

/// A track to the very end of the queue (Swift: `PlaybackController.moveToEnd(fromOrderIndex:)`).
#[uniffi::export]
pub fn move_to_end(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.move_to_end(usize::try_from(index).unwrap_or(0))));
}

/// The "Couldn't play" strip cleared, for the trouble the engine is still showing
/// (Swift: `PlaybackController.dismissTrouble`).
#[uniffi::export]
pub fn dismiss_trouble(song_id: String, title: String, step: String) {
    let step = match step.as_str() {
        "retrying" => TroubleStep::Retrying,
        "skipped" => TroubleStep::Skipped,
        "stopped" => TroubleStep::Stopped,
        _ => return,
    };
    with_engine(move |e| e.send(move |g| g.playback.dismiss_trouble(&PlayTrouble { song_id, title, step })));
}

/// Something the press waited on, by whoever did the waiting: the handoff asking the
/// paired devices, say (Swift: `PlaybackController.notePressStep`).
#[uniffi::export]
pub fn note_press_step(step: String) {
    with_engine(move |e| e.send(move |g| g.playback.note_press_step(&step)));
}

/// Set while two songs are being compared: moving between them is listening, not a
/// verdict on either (Swift: `CompareView` setting `isComparing`).
#[uniffi::export]
pub fn set_comparing(playing: bool) {
    with_engine(move |e| e.send(move |g| g.playback.is_comparing = playing));
}

/// Let go of the music to another device (Swift: `PlaybackController.release(to:)`).
#[uniffi::export]
pub fn release(device: Option<String>) {
    with_engine(move |e| e.send(move |g| g.playback.release(device.as_deref())));
}

/// Following another device on to another place in the queue both hold (Swift:
/// `PlaybackController.follow(to:at:)`).
#[uniffi::export]
pub fn follow(index: i64, seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.follow(usize::try_from(index).unwrap_or(0), seconds)));
}

/// The followed device's time, shown as this one's while it waits (Swift:
/// `PlaybackController.showFollowed(elapsed:playing:)`).
#[uniffi::export]
pub fn show_followed(seconds: f64, playing: bool) {
    with_engine(move |e| e.send(move |g| g.playback.show_followed(seconds, playing)));
}

/// No longer following: the time stands still again unless this device plays (Swift:
/// `PlaybackController.endFollowing`).
#[uniffi::export]
pub fn end_following() {
    with_engine(|e| e.send(|g| g.playback.end_following()));
}

/// The local queue written to disk now, not at the debounce (Swift:
/// `PlaybackController.persistNow`).
#[uniffi::export]
pub fn persist_now(uploading: bool) {
    with_engine(move |e| e.send(move |g| g.playback.persist_now(uploading)));
}

// MARK: - Playing to another device

/// The phone's side of a device it plays to: each command as its wire JSON, the same
/// camelCase shape the desktop reads.
#[uniffi::export(with_foreign)]
pub trait RemoteLink: Send + Sync {
    fn send(&self, command_json: String);
}

struct RemoteBridge(std::sync::Arc<dyn RemoteLink>);

impl music_engine::controller::RemoteLink for RemoteBridge {
    fn send(&self, command: music_engine::remote::RemoteCommand) {
        if let Ok(json) = serde_json::to_string(&command) {
            self.0.send(json);
        }
    }
}

/// Plays to another device from now on (Swift: `RemotePlayers` handing the session over).
#[uniffi::export]
pub fn control(link: std::sync::Arc<dyn RemoteLink>) {
    with_engine(move |e| e.send(move |g| g.playback.control(Box::new(RemoteBridge(link)))));
}

/// Back to this device: its own queue from disk, paused (Swift: `controlLocally`).
#[uniffi::export]
pub fn control_locally() {
    with_engine(|e| e.send(|g| g.playback.control_locally()));
}

/// What the device being controlled says it is doing (Swift: `PlaybackController.mirror`).
#[uniffi::export]
pub fn mirror(
    queue_json: String,
    is_playing: bool,
    is_buffering: bool,
    can_add_to_up_next: bool,
    duration: f64,
    speed: f32,
    elapsed: f64,
) {
    let Ok(queue) = serde_json::from_str::<music_engine::queue::PlaybackQueue>(&queue_json) else {
        return;
    };
    with_engine(move |e| {
        e.send(move |g| {
            g.playback.mirror(
                queue,
                is_playing,
                is_buffering,
                can_add_to_up_next,
                duration,
                speed,
                elapsed,
            )
        })
    });
}

// MARK: - A video in the track's place

/// The phone's video stand-in: the transport goes to it while it stands in.
#[uniffi::export(with_foreign)]
pub trait VideoStandInLink: Send + Sync {
    fn play(&self);
    fn pause(&self);
    fn seek(&self, seconds: f64);
}

struct VideoBridge(std::sync::Mutex<std::sync::Arc<dyn VideoStandInLink>>);

impl music_engine::controller::VideoStandIn for VideoBridge {
    fn play(&mut self) {
        self.0.lock().unwrap().play();
    }
    fn pause(&mut self) {
        self.0.lock().unwrap().pause();
    }
    fn seek(&mut self, seconds: f64) {
        self.0.lock().unwrap().seek(seconds);
    }
}

/// The phone's Swift side, for what it keeps itself: the log (it shows and sends it), and the
/// plays and skips the player counts (its history and skip log, which its Stats, mixes and
/// Taste sync read). Register before `start_engine`, so the first lines go there too.
#[uniffi::export(with_foreign)]
pub trait PhoneHooks: Send + Sync {
    fn log(&self, area: String, message: String);
    /// `song_json` played, counted at `at_unix`.
    fn played(&self, song_json: String, at_unix: f64);
    /// `song_json` skipped by hand, `position` seconds in.
    fn skipped(&self, song_json: String, position: f64);
    /// The sleep timer's end of track (or album) came, and the player stopped.
    fn sleep_stopped(&self);
    /// Autoplay's songs for the end of the queue, as a JSON array: the ones the phone shows
    /// under the queue, for the engine to add. `[]` when Autoplay is off or found nothing.
    /// Asked from a worker thread, never the main one, and waited for.
    fn autoplay_songs(&self) -> String;
}

fn phone_hooks_slot() -> &'static Mutex<Option<std::sync::Arc<dyn PhoneHooks>>> {
    static SLOT: OnceLock<Mutex<Option<std::sync::Arc<dyn PhoneHooks>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

struct PhonePlays(std::sync::Arc<dyn PhoneHooks>);

impl music_engine::app::PlayHooks for PhonePlays {
    fn played(&self, song: &music_core::models::Song, at_unix: f64) {
        if let Ok(json) = serde_json::to_string(song) {
            self.0.played(json, at_unix);
        }
    }

    fn skipped(&self, song: &music_core::models::Song, position: f64) {
        if let Ok(json) = serde_json::to_string(song) {
            self.0.skipped(json, position);
        }
    }

    fn sleep_stopped(&self) {
        self.0.sleep_stopped();
    }

    fn has_autoplay(&self) -> bool {
        true
    }

    fn has_guest_dj(&self) -> bool {
        true
    }

    fn autoplay_songs(&self) -> Vec<music_core::models::Song> {
        songs_of(&self.0.autoplay_songs())
    }
}

/// The phone's sleep timer, set to stop at a track's end: the player, which knows when a
/// track ends, stops there. `mode` is "track", "album" (with `album_id`) or "off". A timer
/// with a deadline stays the Swift side's, which fades the player out itself.
#[uniffi::export]
pub fn set_sleep_at_track_end(mode: String, album_id: Option<String>) {
    let Some(app) = app_slot().lock().unwrap().clone() else {
        return;
    };
    let mut timer = app.sleep_timer.lock().unwrap();
    match (mode.as_str(), album_id) {
        ("track", _) => timer.arm_end_of_track(),
        ("album", Some(id)) => timer.arm_end_of_album(&id),
        _ => timer.cancel(),
    }
}

#[uniffi::export]
pub fn register_phone_hooks(hooks: std::sync::Arc<dyn PhoneHooks>) {
    let for_log = hooks.clone();
    music_core::diagnostics::forward_to(move |area, message| for_log.log(area.to_string(), message.to_string()));
    *phone_hooks_slot().lock().unwrap() = Some(hooks.clone());
    if let Some(app) = app_slot().lock().unwrap().clone() {
        *app.play_hooks.write().unwrap() = Some(Box::new(PhonePlays(hooks)));
    }
}

/// The phone's video side, told when the song changes or play is pressed with Video
/// chosen: it shows the song's video (`begin_video`) or hands back the track (`end_video`).
/// While video mode is on, a new song waits silent for that answer.
#[uniffi::export(with_foreign)]
pub trait VideoFollower: Send + Sync {
    /// `song_json` is the song now playing, or nil; `changed` for a change of song (from
    /// 0), else play pressed at `at`.
    fn follow(&self, song_json: Option<String>, at: f64, playing: bool, changed: bool);
    /// Another device is being played to: the video stops.
    fn went_remote(&self);
}

struct FollowerHooks {
    follower: std::sync::Arc<dyn VideoFollower>,
}

impl music_engine::video_service::VideoHooks for FollowerHooks {
    fn mode(&self) -> bool {
        video_mode_slot().load(std::sync::atomic::Ordering::SeqCst)
    }

    fn follow(&self, song: Option<music_core::models::Song>, at: f64, playing: bool, changed: bool) {
        let json = song.and_then(|s| serde_json::to_string(&s).ok());
        self.follower.follow(json, at, playing, changed);
    }

    fn went_remote(&self) {
        self.follower.went_remote();
    }
}

fn video_mode_slot() -> &'static std::sync::atomic::AtomicBool {
    static MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &MODE
}

/// The phone's video side, for the player to tell. Registered once the engine has started.
#[uniffi::export]
pub fn register_video_follower(follower: std::sync::Arc<dyn VideoFollower>) {
    let Some(app) = app_slot().lock().unwrap().clone() else {
        return;
    };
    *app.video_hooks.write().unwrap() = Some(Box::new(FollowerHooks { follower }));
}

/// Video chosen on the switch and the video service answering (Swift: `wantsVideo &&
/// isAvailable`): while it is, a new song waits silent for its video.
#[uniffi::export]
pub fn set_video_mode(on: bool) {
    video_mode_slot().store(on, std::sync::atomic::Ordering::SeqCst);
}

/// The video takes over: the track pauses where it is (Swift: `VideoService` opening it).
#[uniffi::export]
pub fn begin_video(stand_in: std::sync::Arc<dyn VideoStandInLink>, showing_json: Option<String>) {
    let showing: Option<music_core::models::Song> = showing_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
    with_engine(move |e| {
        e.send(move |g| {
            g.playback
                .begin_video(Box::new(VideoBridge(std::sync::Mutex::new(stand_in))), showing)
        })
    });
}

/// The video closed, and the track carries on (Swift: `VideoService`'s `endVideo`).
#[uniffi::export]
pub fn end_video(resuming_at: Option<f64>, play: bool) {
    with_engine(move |e| e.send(move |g| g.playback.end_video(resuming_at, play)));
}

/// The video played to its end: the track carries on (Swift: `VideoService`).
#[uniffi::export]
pub fn video_finished() {
    with_engine(|e| e.send(|g| g.playback.video_finished()));
}

/// The video's own time and state, shown as the player's (Swift: `mirrorVideo`).
#[uniffi::export]
pub fn mirror_video(elapsed: f64, duration: f64, playing: bool, buffering: bool) {
    with_engine(move |e| e.send(move |g| g.playback.mirror_video(elapsed, duration, playing, buffering)));
}

/// The network changed under the player (Swift: `networkChanged`).
#[uniffi::export]
pub fn network_changed() {
    with_engine(|e| e.send(|g| g.playback.network_changed()));
}

/// The network the phone is on now: "wifi", "cellular" (or Low Data Mode, a hotspot) or
/// "offline". The streaming settings follow it, the player plans again, and plays recorded
/// offline go up when it comes back. (Swift: `Reachability.network`.)
#[uniffi::export]
pub fn set_network(network: String) {
    let network = match network.as_str() {
        "cellular" => Network::Cellular,
        "offline" => Network::Offline,
        "wired" => Network::Wired,
        _ => Network::Wifi,
    };
    let app = app_slot().lock().unwrap().clone();
    if let Some(app) = app {
        app.network_changed(network);
    }
}

/// The streaming settings changed, so the next track's plan is made again (Swift:
/// `streamingSettingsChanged`).
#[uniffi::export]
pub fn streaming_settings_changed() {
    with_engine(|e| e.send(|g| g.playback.streaming_settings_changed()));
}

/// Sweet Fades or Beat-Matched Fades was switched (Swift: `transitionSettingsChanged`).
#[uniffi::export]
pub fn transition_settings_changed() {
    with_engine(|e| e.send(|g| g.playback.transition_settings_changed()));
}

/// The track's source changed -- a video was picked for it, say (Swift:
/// `sourceChanged`).
#[uniffi::export]
pub fn source_changed(song_id: String) {
    with_engine(move |e| e.send(move |g| g.playback.source_changed(&song_id)));
}

/// The server went silent: the player holds what it has (Swift: `serverWentSilent`).
#[uniffi::export]
pub fn server_went_silent() {
    with_engine(|e| e.send(|g| g.playback.server_went_silent()));
}

/// Fades out and pauses over `seconds` (Swift: `fadeOutAndPause`).
#[uniffi::export]
pub fn fade_out_and_pause(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.fade_out_and_pause(seconds)));
}

/// A music video as the service knows it (Swift: `VideoClient.Video`).
#[derive(uniffi::Record, Clone, Debug)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: Option<f64>,
    pub verified: Option<bool>,
    pub views: Option<i64>,
    /// The service's reading of what the video is of, for asking the library to get it.
    pub artist: Option<String>,
    pub song: Option<String>,
}

impl From<music_core::video::Video> for Video {
    fn from(video: music_core::video::Video) -> Self {
        Self {
            id: video.id,
            title: video.title,
            channel: video.channel,
            duration: video.duration,
            verified: video.verified,
            views: video.views,
            artist: video.artist,
            song: video.song,
        }
    }
}

/// A song's video: chosen by hand, found by the service, or none.
#[derive(uniffi::Record, Clone, Debug)]
pub struct Match {
    pub video: Option<Video>,
    pub manual: bool,
    pub offset: f64,
}

impl From<music_core::video::Match> for Match {
    fn from(matched: music_core::video::Match) -> Self {
        Self {
            video: matched.video.map(Video::from),
            manual: matched.manual,
            offset: matched.offset,
        }
    }
}

/// What the player opens: the tallest video stream and the best audio, as paths on the
/// service.
#[derive(uniffi::Record, Clone, Debug)]
pub struct Streams {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub video: String,
    pub audio: String,
    pub audio_codec: String,
}

impl From<music_core::video::Streams> for Streams {
    fn from(streams: music_core::video::Streams) -> Self {
        Self {
            id: streams.id,
            title: streams.title,
            channel: streams.channel,
            duration: streams.duration,
            width: streams.width,
            height: streams.height,
            video: streams.video,
            audio: streams.audio,
            audio_codec: streams.audio_codec,
        }
    }
}

/// A video's length as the screens say it: "3:41", or "1:02:05" past the hour.
#[uniffi::export]
pub fn video_duration_text(duration: Option<f64>) -> Option<String> {
    let duration = duration.filter(|duration| *duration > 0.0)?;
    let seconds = duration.round() as i64;
    Some(if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    })
}

/// "Channel · 3:41", for a row's second line.
#[uniffi::export]
pub fn video_subtitle(channel: String, duration: Option<f64>) -> String {
    let channel = if channel.is_empty() { None } else { Some(channel) };
    let parts: Vec<Option<String>> = vec![channel, video_duration_text(duration)];
    parts.iter().flatten().cloned().collect::<Vec<_>>().join(" · ")
}

/// The video id in a YouTube link someone pasted, or nil. Takes watch, share, Shorts,
/// embed and YouTube Music links, and a bare id.
#[uniffi::export]
pub fn video_id_from_link(text: String) -> Option<String> {
    music_core::video::VideoClient::video_id_from_link(&text)
}

// MARK: - Stats and Recap (rs-recap; Swift: `Recap`, the Stats page's Earlier Years)

fn recap_plays_of(json: &str) -> Vec<music_engine::history::Play> {
    serde_json::from_str(json).unwrap_or_default()
}

/// The year's whole Recap as JSON -- the top lists with their monthly receipts and
/// first-played dates, the stories -- one decode into the Swift layer's own snapshot type.
/// `plays_json` is the whole log as `Play` records; `albums_json`, when given, the library's
/// albums, for the release years the Listening Age asks; `skips_json`, the year's early skips
/// as unix seconds. Nil when the log cannot be read.
#[uniffi::export]
pub fn recap_json(
    plays_json: &str,
    albums_json: Option<String>,
    year: i32,
    limit: i64,
    skips_json: Option<String>,
) -> Option<String> {
    use music_engine::history::Play;
    let all = recap_plays_of(plays_json);
    let skips: Vec<music_engine::dates::Date> = skips_json
        .and_then(|s| serde_json::from_str::<Vec<f64>>(&s).ok())
        .map(|times| times.into_iter().map(music_engine::dates::Date).collect())
        .unwrap_or_default();
    let years: Option<music_engine::insights::AlbumYears> = albums_json
        .and_then(|a| serde_json::from_str::<Vec<music_core::models::Album>>(&a).ok())
        .map(|albums| music_engine::insights::AlbumYears::new(&albums));
    let built = match &years {
        Some(years) => music_engine::recap::make(
            &all,
            year,
            limit.max(0) as usize,
            &skips,
            Some(&|play: &Play| years.year_of(play).map(|y| y as i32)),
        ),
        None => music_engine::recap::make(&all, year, limit.max(0) as usize, &skips, None),
    };
    serde_json::to_string(&built).ok()
}

/// The Wrapped years for the Stats page's Earlier Years: the years with a play of their own,
/// newest first, this year kept out by the caller. (Swift: `Recap.years`.)
#[uniffi::export]
pub fn wrapped_years_json(plays_json: &str, this_year: i32) -> String {
    let list = music_engine::recap::years(&music_engine::insights::years(&recap_plays_of(plays_json)), this_year);
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A play at noon on `month day`, in the machine's own time. `Play`'s `at` is a
    /// `SwiftDate`: seconds since 2001-01-01, not since 1970.
    fn recap_play_json(title: &str, year: i32, month: u32, day: u32) -> String {
        use chrono::TimeZone;
        let at = chrono::Local
            .with_ymd_and_hms(year, month, day, 12, 0, 0)
            .unwrap()
            .timestamp() as f64
            - music_engine::dates::REF_EPOCH;
        format!(r#"{{"songID":"s1","title":"{title}","artist":"A","album":"B","duration":180,"at":{at}}}"#)
    }

    #[test]
    fn a_recap_round_trips_through_json() {
        let log = format!(
            "[{},{}]",
            recap_play_json("One", 2001, 1, 1),
            recap_play_json("Two", 2001, 6, 15)
        );
        let json = recap_json(&log, None, 2001, 20, None).expect("a recap");
        let built: music_engine::recap::Recap = serde_json::from_str(&json).expect("readable back");
        assert_eq!(built.plays, 2);
        assert_eq!(built.top_songs.len(), 2);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value["topSongs"][0]["songID"].is_string());
    }

    #[test]
    fn the_wrapped_years_keep_the_played_ones() {
        use chrono::Datelike;
        let this_year = chrono::Local::now().year();
        let log = format!(
            "[{},{},{}]",
            recap_play_json("Old", 2001, 1, 1),
            recap_play_json("Between", 2011, 3, 2),
            recap_play_json("Now", this_year, 5, 9)
        );
        let years: Vec<serde_json::Value> = serde_json::from_str(&wrapped_years_json(&log, this_year)).unwrap();
        assert_eq!(years.len(), 3);
        assert_eq!(years[0]["year"], this_year);
    }

    #[test]
    fn a_video_says_itself() {
        assert_eq!(video_duration_text(Some(241.0)).as_deref(), Some("4:01"));
        assert_eq!(video_duration_text(Some(3725.0)).as_deref(), Some("1:02:05"));
        assert_eq!(video_duration_text(Some(0.0)), None);
        assert_eq!(video_duration_text(None), None);
        assert_eq!(
            video_subtitle("GlassHarborVEVO".into(), Some(241.0)),
            "GlassHarborVEVO · 4:01"
        );
        assert_eq!(video_subtitle(String::new(), Some(61.0)), "1:01");
    }

    #[test]
    fn a_link_gives_its_video() {
        assert_eq!(
            video_id_from_link("https://youtu.be/AbCdEfGhIj0".into()).as_deref(),
            Some("AbCdEfGhIj0")
        );
        assert_eq!(video_id_from_link("glass harbor".into()), None);
    }

    /// Stands in for the phone's `UserDefaults` on the Swift side.
    #[derive(Default)]
    struct MemoryBridge(std::sync::Mutex<HashMap<String, String>>);

    impl SettingsBridge for MemoryBridge {
        fn get(&self, key: String) -> Option<String> {
            self.0.lock().unwrap().get(&key).cloned()
        }
        fn set(&self, key: String, value: Option<String>) {
            let mut map = self.0.lock().unwrap();
            match value {
                Some(v) => {
                    map.insert(key, v);
                }
                None => {
                    map.remove(&key);
                }
            }
        }
        fn keys(&self) -> Vec<String> {
            self.0.lock().unwrap().keys().cloned().collect()
        }
    }

    #[test]
    fn the_engine_reads_and_writes_the_phones_defaults() {
        let bridge = Arc::new(MemoryBridge::default());
        let settings = Settings::new(Arc::new(PhoneSettings(bridge.clone())));

        settings.set("flag", true);
        assert_eq!(settings.bool("flag"), Some(true));
        settings.set("count", 7i64);
        assert_eq!(settings.int("count"), Some(7));
        settings.set("rate", 1.5f64);
        assert_eq!(settings.double("rate"), Some(1.5));
        settings.set("name", "x".to_string());
        assert_eq!(settings.string("name").as_deref(), Some("x"));
        settings.set_strings("ids", &["a".to_string(), "b".to_string()]);
        assert_eq!(settings.strings("ids"), Some(vec!["a".to_string(), "b".to_string()]));

        settings.set("flag", false);
        assert_eq!(settings.bool("flag"), Some(false));
        settings.set("count", 0i64);
        assert_eq!(settings.int("count"), Some(0));
        settings.remove("name");
        assert_eq!(settings.string("name"), None);
        assert!(settings.keys().contains(&"flag".to_string()));
    }

    #[test]
    fn a_codable_blob_crosses_as_its_text() {
        let bridge = Arc::new(MemoryBridge::default());
        let settings = Settings::new(Arc::new(PhoneSettings(bridge.clone())));
        settings.set_json("blob", &vec![1i32, 2, 3]);
        // Swift keeps the text as a string; the engine's read hands the bytes back.
        assert_eq!(settings.json::<Vec<i32>>("blob"), Some(vec![1, 2, 3]));
    }

    #[test]
    fn the_insights_batch_pins_the_keys_the_screens_decode() {
        // Three recent plays as the Swift layer sends them: camelCase keys, the ID keys
        // spelled songID/albumID/artistID, `at` in seconds since 2001.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            - 978_307_200.0;
        let play = |id: &str, at: f64| {
            format!(
                r#"{{"songID":"{id}","title":"Song","artist":"Artist A","album":"Album A","duration":200,"at":{at},"albumID":"al1","artistID":"ar1"}}"#
            )
        };
        let plays = format!(
            "[{}, {}, {}]",
            play("s1", now),
            play("s1", now - 60.0),
            play("s2", now - 120.0)
        );
        let json = insights_json(plays, None, None, 30, 1, 10);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        // The batch's shape: every list present (possibly empty), the count always there.
        assert!(value["movers"]["rise"].is_array());
        assert!(value["movers"]["cooling"].is_array());
        assert!(value["onRepeat"].is_array());
        assert!(value["newToYou"]["artists"].is_array());
        assert!(value["newToYou"]["count"].is_number());
        assert!(value["decades"].is_array());
        assert!(value["undated"].is_number());

        // The ID keys ride the app's spelling through the chart rows, so they cannot drift.
        let repeat = value["onRepeat"].as_array().unwrap();
        assert!(!repeat.is_empty());
        assert!(repeat[0]["songID"].is_string());
        assert!(repeat[0]["albumID"].is_string());
        assert!(repeat[0]["artistID"].is_string());
    }

    #[test]
    fn the_focus_pins_the_keys_the_screen_decodes() {
        // Two plays of one song, and an artist subject that matches them by id.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            - 978_307_200.0;
        let play = |id: &str, at: f64| {
            format!(
                r#"{{"songID":"{id}","title":"Song","artist":"Artist A","album":"Album A","duration":200,"at":{at},"albumID":"al1","artistID":"ar1"}}"#
            )
        };
        let plays = format!("[{}, {}]", play("s1", now), play("s1", now - 60.0));
        let subject = r#"{"kind":"artist","title":"Artist A","artistID":"ar1"}"#;
        let json = insights_json(plays, Some(subject.to_string()), None, 30, 1, 10);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let focus = &value["focus"];

        // The figures the focus page reads, present for a subject that was played.
        assert_eq!(focus["plays"].as_u64(), Some(2));
        assert!(focus["seconds"].is_number());
        assert!(focus["first"].is_number());
        assert!(focus["last"].is_number());
        assert!(focus["firstSong"].is_string());
        assert!(focus["days"].is_number());
        assert!(focus["ofKind"].is_number());
        assert!(focus["share"].is_number());

        // The months and the biggest day cross as ISO dates; the biggest day as [date, plays].
        assert!(focus["byMonth"].is_array());
        if let Some(month) = focus["byMonth"].as_array().and_then(|m| m.first()) {
            assert!(month["month"].is_string());
            assert!(month["plays"].is_number());
        }
        if let Some(day) = focus["biggestDay"].as_array() {
            assert_eq!(day.len(), 2);
            assert!(day[0].is_string());
            assert!(day[1].is_number());
        }

        // The chart rows carry the app's ID spelling, so the focus's lists cannot drift either.
        let songs = focus["topSongs"].as_array().unwrap();
        assert!(!songs.is_empty());
        assert!(songs[0]["songID"].is_string());
        assert!(songs[0]["albumID"].is_string());
        assert!(songs[0]["artistID"].is_string());
    }
}
