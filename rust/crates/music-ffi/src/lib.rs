uniffi::setup_scaffolding!();

mod analysis;
mod audio_session;
mod faces;
mod local_analysis;
mod phone;
mod signal_path;
mod sound_ahead;
mod transition_clip;
mod transport;
pub use analysis::*;
pub use local_analysis::*;
pub use phone::*;
pub use transport::*;

#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[uniffi::export]
pub fn preferred_lyrics_language() -> Option<String> {
    music_core::lyrics::preferred_language()
}

#[uniffi::export]
pub fn lyrics_language(lines: Vec<String>, tag: Option<String>) -> Option<String> {
    music_core::lyrics::language::detect(&lines, tag.as_deref())
}

#[uniffi::export(with_foreign)]
pub trait PlaybackListener: Send + Sync {
    fn on_playback(&self, snapshot_json: String);
}

pub(crate) fn listener_slot() -> &'static std::sync::Mutex<Option<std::sync::Arc<dyn PlaybackListener>>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<std::sync::Arc<dyn PlaybackListener>>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(Default::default)
}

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

#[uniffi::export]
pub fn biggest_day_json(plays_json: String, date: String) -> String {
    let plays: Vec<music_engine::history::Play> = serde_json::from_str(&plays_json).unwrap_or_default();
    music_engine::insights::biggest_day(&plays, &date)
        .and_then(|day| serde_json::to_string(&day).ok())
        .unwrap_or_else(|| "{}".to_string())
}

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

pub(crate) fn spectrum_slot() -> &'static Mutex<Option<Arc<Mutex<music_player::sample_buffer::SampleBuffer>>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<Mutex<music_player::sample_buffer::SampleBuffer>>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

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

pub(crate) fn engine_slot() -> &'static Mutex<Option<EngineHandle>> {
    static SLOT: OnceLock<Mutex<Option<EngineHandle>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

#[uniffi::export]
pub fn search_library_json(query: String) -> Option<String> {
    let app = app_slot().lock().unwrap().clone()?;
    music_engine::search_service::SearchService::prepare(&app);
    let mut found = app.search.search_library(&query)?;
    music_engine::voices::VoicesService::refresh_soon(&app);
    app.sonic.voices.keep_results(&mut found.results, &mut found.top);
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

#[uniffi::export]
pub fn library_listing_json() -> Option<String> {
    let app = app_slot().lock().unwrap().clone()?;
    music_engine::search_service::SearchService::listing_json(&app)
}

pub(crate) fn app_slot() -> &'static Mutex<Option<Arc<App>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<App>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

fn pending_credentials() -> &'static Mutex<Option<Option<music_core::keychain::StoredCredentials>>> {
    static SLOT: OnceLock<Mutex<Option<Option<music_core::keychain::StoredCredentials>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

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

pub(crate) fn backend_slot() -> &'static Mutex<Option<Arc<dyn Backend>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<dyn Backend>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

pub(crate) fn volume_bits() -> &'static AtomicU64 {
    static BITS: OnceLock<AtomicU64> = OnceLock::new();
    BITS.get_or_init(|| AtomicU64::new(1f64.to_bits()))
}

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
    analysis::follow(&app);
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
    sound_ahead::join(backend.as_ref());
    let output = QueueOutput::new(backend, policy.clone(), events_tx);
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

pub(crate) fn with_engine(action: impl FnOnce(&EngineHandle) + Send + 'static) {
    if let Some(engine) = engine_slot().lock().unwrap().as_ref() {
        action(engine);
    }
}

fn recap_plays_of(json: &str) -> Vec<music_engine::history::Play> {
    serde_json::from_str(json).unwrap_or_default()
}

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

#[uniffi::export]
pub fn wrapped_years_json(plays_json: &str, this_year: i32) -> String {
    let list = music_engine::recap::years(&music_engine::insights::years(&recap_plays_of(plays_json)), this_year);
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The system's media services restarting is answered with the output built again: the
    /// stream from before plays to nothing, and nothing built it again.
    #[test]
    fn restarting_the_audio_output_reaches_the_backend() {
        struct Counting(AtomicU64);
        impl Backend for Counting {
            fn rate(&self) -> u32 {
                48_000
            }
            fn set_render(&self, _render: music_player::backend::RenderFn) {}
            fn set_playing(&self, _playing: bool) {}
            fn with_rendering_held(&self, _flush: bool, body: &mut dyn FnMut()) {
                body();
            }
            fn latency(&self) -> f64 {
                0.0
            }
            fn restart(&self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let backend = Arc::new(Counting(AtomicU64::new(0)));
        *backend_slot().lock().unwrap() = Some(backend.clone());
        restart_audio_output();
        assert_eq!(backend.0.load(Ordering::SeqCst), 1);
        *backend_slot().lock().unwrap() = None;
    }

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

        assert_eq!(focus["plays"].as_u64(), Some(2));
        assert!(focus["seconds"].is_number());
        assert!(focus["first"].is_number());
        assert!(focus["last"].is_number());
        assert!(focus["firstSong"].is_string());
        assert!(focus["days"].is_number());
        assert!(focus["ofKind"].is_number());
        assert!(focus["share"].is_number());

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
