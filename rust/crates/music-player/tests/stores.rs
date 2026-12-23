//! Ports of `SeekbarLevelsTests` and `RhythmStoreTests`.

use std::sync::{Arc, Mutex};

use music_player::beatmatch::Rhythm;
use music_player::stores::{
    CAPACITY, Clock, LevelsFetch, Measured, NOT_ANALYSED_RETRY, RhythmFetch, RhythmStore, SeekbarLevelsStore,
    StoreError, UNREACHABLE_RETRY,
};

/// A stand-in for the sonic service: answers per song, and a record of what was asked.
type Answers = std::collections::HashMap<String, Result<Option<Vec<f32>>, StoreError>>;

struct LevelsService {
    answers: Mutex<Answers>,
    asked: Mutex<Vec<String>>,
}

impl LevelsService {
    fn new() -> Arc<LevelsService> {
        Arc::new(LevelsService {
            answers: Mutex::new(std::collections::HashMap::new()),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn answer(&self, song_id: &str, result: Result<Option<Vec<f32>>, StoreError>) {
        self.answers.lock().unwrap().insert(song_id.to_string(), result);
    }
}

fn levels_fetch(service: Arc<LevelsService>) -> LevelsFetch {
    Arc::new(move |song_id: &str| {
        service.asked.lock().unwrap().push(song_id.to_string());
        service
            .answers
            .lock()
            .unwrap()
            .get(song_id)
            .cloned()
            .unwrap_or(Ok(None))
    })
}

fn measured(levels: std::collections::HashMap<String, Vec<f32>>) -> Measured {
    let levels = Arc::new(levels);
    Arc::new(move |song_id: &str| levels.get(song_id).cloned())
}

fn clock(start: f64) -> (Clock, Arc<Mutex<f64>>) {
    let time = Arc::new(Mutex::new(start));
    let clock: Clock = {
        let time = time.clone();
        Arc::new(move || *time.lock().unwrap())
    };
    (clock, time)
}

fn temp_directory(tag: &str) -> std::path::PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let directory = std::env::temp_dir().join(format!("seekbar-{tag}-{unique}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

#[test]
fn the_services_levels_are_kept_for_next_time() {
    let service = LevelsService::new();
    service.answer("a", Ok(Some(vec![-20.0, -10.0])));
    let (now, _time) = clock(1_000_000.0);
    let directory = temp_directory("kept");
    let first = SeekbarLevelsStore::new(
        directory.clone(),
        levels_fetch(service.clone()),
        measured(Default::default()),
        now,
    );
    first.load("a");
    assert_eq!(first.levels("a"), Some(vec![-20.0, -10.0]));

    // A later launch reads them from Caches without asking again.
    let (now, _time) = clock(1_000_000.0);
    let second = SeekbarLevelsStore::new(
        directory,
        levels_fetch(service.clone()),
        measured(Default::default()),
        now,
    );
    second.load("a");
    assert_eq!(second.levels("a"), Some(vec![-20.0, -10.0]));
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string()]);
}

#[test]
fn the_service_is_preferred_to_the_measurement() {
    let service = LevelsService::new();
    service.answer("a", Ok(Some(vec![-15.0])));
    let mut measurements = std::collections::HashMap::new();
    measurements.insert("a".to_string(), vec![-30.0]);
    let (now, _time) = clock(1_000_000.0);
    let store = SeekbarLevelsStore::new(
        temp_directory("preferred"),
        levels_fetch(service.clone()),
        measured(measurements),
        now,
    );
    // Before the service has answered, the phone's own shows.
    assert_eq!(store.levels("a"), Some(vec![-30.0]));
    store.load("a");
    assert_eq!(store.levels("a"), Some(vec![-15.0]));
}

#[test]
fn a_track_not_analysed_falls_back_and_is_asked_again_later() {
    let service = LevelsService::new();
    let mut measurements = std::collections::HashMap::new();
    measurements.insert("a".to_string(), vec![-30.0]);
    let (now, time) = clock(1_000_000.0);
    let store = SeekbarLevelsStore::new(
        temp_directory("not-analysed"),
        levels_fetch(service.clone()),
        measured(measurements),
        now,
    );
    store.load("a");
    assert_eq!(store.levels("a"), Some(vec![-30.0]));

    store.load("a");
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string()]);

    // Analysed since.
    service.answer("a", Ok(Some(vec![-12.0])));
    *time.lock().unwrap() += NOT_ANALYSED_RETRY;
    store.load("a");
    assert_eq!(store.levels("a"), Some(vec![-12.0]));
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string(), "a".to_string()]);
}

#[test]
fn an_unreachable_service_is_left_alone_for_a_while() {
    let service = LevelsService::new();
    service.answer("a", Err(StoreError::ServiceWide("503".to_string())));
    let mut measurements = std::collections::HashMap::new();
    measurements.insert("b".to_string(), vec![-25.0]);
    let (now, time) = clock(1_000_000.0);
    let store = SeekbarLevelsStore::new(
        temp_directory("unreachable"),
        levels_fetch(service.clone()),
        measured(measurements),
        now,
    );
    store.load("a");
    assert_eq!(store.levels("a"), None);

    // Not asked about any track until the back-off is over; measurements still show.
    store.load("b");
    assert_eq!(store.levels("b"), Some(vec![-25.0]));
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string()]);

    service.answer("b", Ok(Some(vec![-9.0])));
    *time.lock().unwrap() += UNREACHABLE_RETRY;
    store.load("b");
    assert_eq!(store.levels("b"), Some(vec![-9.0]));
}

#[test]
fn a_reply_that_cannot_be_read_holds_back_only_its_own_track() {
    // As it happened on a phone: one track's reply had NaN in it, and the next track,
    // a second later, was never asked about at all.
    let service = LevelsService::new();
    service.answer(
        "unreadable",
        Err(StoreError::BadReply("Unexpected character 'N'".to_string())),
    );
    service.answer("next", Ok(Some(vec![-11.0, -9.0])));
    let (now, time) = clock(1_000_000.0);
    let store = SeekbarLevelsStore::new(
        temp_directory("unreadable"),
        levels_fetch(service.clone()),
        measured(Default::default()),
        now,
    );
    store.load("unreadable");
    store.load("next");
    assert_eq!(store.levels("next"), Some(vec![-11.0, -9.0]));

    // The unreadable one is asked again later, like a track not analysed yet --
    // by which time the service has analysed it again.
    store.load("unreadable");
    assert_eq!(
        *service.asked.lock().unwrap(),
        vec!["unreadable".to_string(), "next".to_string()]
    );
    service.answer("unreadable", Ok(Some(vec![-14.0, -8.0])));
    *time.lock().unwrap() += NOT_ANALYSED_RETRY;
    store.load("unreadable");
    assert_eq!(store.levels("unreadable"), Some(vec![-14.0, -8.0]));
}

#[test]
fn no_readings_is_no_levels() {
    let service = LevelsService::new();
    service.answer("a", Ok(Some(vec![])));
    let (now, _time) = clock(1_000_000.0);
    let store = SeekbarLevelsStore::new(
        temp_directory("no-readings"),
        levels_fetch(service.clone()),
        measured(Default::default()),
        now,
    );
    store.load("a");
    assert_eq!(store.levels("a"), None);
}

// MARK: - RhythmStore

struct RhythmService {
    answers: Mutex<std::collections::HashMap<String, Result<Option<Rhythm>, StoreError>>>,
    asked: Mutex<Vec<String>>,
}

fn rhythm(song_id: &str) -> Rhythm {
    Rhythm {
        id: song_id.to_string(),
        bpm: Some(120.0),
        confidence: Some(3.0),
        beats: vec![0.5, 1.0, 1.5, 2.0],
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(200.0),
        loudness: None,
        section_starts: Vec::new(),
    }
}

fn rhythm_fetch(service: Arc<RhythmService>) -> RhythmFetch {
    Arc::new(move |song_id: &str| {
        service.asked.lock().unwrap().push(song_id.to_string());
        service
            .answers
            .lock()
            .unwrap()
            .get(song_id)
            .cloned()
            .unwrap_or(Ok(None))
    })
}

fn rhythm_store(service: Arc<RhythmService>, now: Clock) -> RhythmStore {
    RhythmStore::new(rhythm_fetch(service), now)
}

#[test]
fn a_rhythm_is_asked_for_once() {
    let service = Arc::new(RhythmService {
        answers: Mutex::new(std::collections::HashMap::new()),
        asked: Mutex::new(Vec::new()),
    });
    service
        .answers
        .lock()
        .unwrap()
        .insert("a".to_string(), Ok(Some(rhythm("a"))));
    let (now, _time) = clock(1_000_000.0);
    let store = rhythm_store(service.clone(), now);
    assert!(store.load("a"));
    assert_eq!(store.rhythm("a"), Some(rhythm("a")));

    assert!(!store.load("a"));
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string()]);
}

#[test]
fn a_track_not_analysed_is_asked_again_later() {
    let service = Arc::new(RhythmService {
        answers: Mutex::new(std::collections::HashMap::new()),
        asked: Mutex::new(Vec::new()),
    });
    let (now, time) = clock(1_000_000.0);
    let store = rhythm_store(service.clone(), now);
    assert!(!store.load("a"));
    assert_eq!(store.rhythm("a"), None);

    store.load("a");
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string()]);

    // Analysed since.
    service
        .answers
        .lock()
        .unwrap()
        .insert("a".to_string(), Ok(Some(rhythm("a"))));
    *time.lock().unwrap() += NOT_ANALYSED_RETRY;
    assert!(store.load("a"));
    assert_eq!(store.rhythm("a"), Some(rhythm("a")));
}

#[test]
fn an_unreachable_rhythm_service_is_left_alone_for_a_while() {
    let service = Arc::new(RhythmService {
        answers: Mutex::new(std::collections::HashMap::new()),
        asked: Mutex::new(Vec::new()),
    });
    service
        .answers
        .lock()
        .unwrap()
        .insert("a".to_string(), Err(StoreError::ServiceWide("503".to_string())));
    let (now, time) = clock(1_000_000.0);
    let store = rhythm_store(service.clone(), now);
    store.load("a");

    // Not asked about any track until the back-off is over.
    store.load("b");
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string()]);

    service
        .answers
        .lock()
        .unwrap()
        .insert("b".to_string(), Ok(Some(rhythm("b"))));
    *time.lock().unwrap() += UNREACHABLE_RETRY;
    assert!(store.load("b"));
}

#[test]
fn an_unreadable_rhythm_reply_holds_back_only_its_own_track() {
    let service = Arc::new(RhythmService {
        answers: Mutex::new(std::collections::HashMap::new()),
        asked: Mutex::new(Vec::new()),
    });
    service
        .answers
        .lock()
        .unwrap()
        .insert("a".to_string(), Err(StoreError::BadReply("NaN".to_string())));
    service
        .answers
        .lock()
        .unwrap()
        .insert("b".to_string(), Ok(Some(rhythm("b"))));
    let (now, time) = clock(1_000_000.0);
    let store = rhythm_store(service.clone(), now);
    assert!(!store.load("a"));
    assert!(store.load("b"));

    assert!(!store.load("a"));
    assert_eq!(*service.asked.lock().unwrap(), vec!["a".to_string(), "b".to_string()]);
    service
        .answers
        .lock()
        .unwrap()
        .insert("a".to_string(), Ok(Some(rhythm("a"))));
    *time.lock().unwrap() += NOT_ANALYSED_RETRY;
    assert!(store.load("a"));
}

#[test]
fn only_the_latest_tracks_are_kept() {
    let service = Arc::new(RhythmService {
        answers: Mutex::new(std::collections::HashMap::new()),
        asked: Mutex::new(Vec::new()),
    });
    let (now, _time) = clock(1_000_000.0);
    let store = rhythm_store(service.clone(), now);
    let ids: Vec<String> = (0..=CAPACITY).map(|index| format!("song{index}")).collect();
    for id in &ids {
        service.answers.lock().unwrap().insert(id.clone(), Ok(Some(rhythm(id))));
        store.load(id);
    }
    assert_eq!(store.rhythm(&ids[0]), None);
    assert!(store.rhythm(&ids[1]).is_some());
    assert!(store.rhythm(&ids[CAPACITY]).is_some());
}

#[test]
fn arrivals_are_announced() {
    let service = Arc::new(RhythmService {
        answers: Mutex::new(std::collections::HashMap::new()),
        asked: Mutex::new(Vec::new()),
    });
    service
        .answers
        .lock()
        .unwrap()
        .insert("a".to_string(), Ok(Some(rhythm("a"))));
    let (now, _time) = clock(1_000_000.0);
    let store = rhythm_store(service.clone(), now);
    let mut announced: Vec<String> = Vec::new();
    store.request(&["a".to_string()].map(String::from), |song_id| {
        announced.push(song_id.to_string())
    });
    assert_eq!(announced, vec!["a".to_string()]);
}
