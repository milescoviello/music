//! Two small stores: the seekbar's per-track loudness readings, and the beats of the
//! tracks about to be faded. (Swift: `SeekbarLevelsStore`, `RhythmStore`.)
//!
//! Both ask the sonic service per track, and both back off the same way: a track not
//! analysed yet is asked again after ten minutes; a reply that could not be read holds
//! back only its own track; a service that cannot be reached is left alone for two
//! minutes rather than asked on every track change. The service's answer for the seekbar
//! is also kept in a small file per track, so a track played again has its shape before
//! it has started.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::beatmatch::Rhythm;

/// The service as a whole is not answering — a transport failure, a 5xx, a refused key:
/// back off on every track. As `SonicError.isServiceWide`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    ServiceWide(String),
    /// A reply about one track that could not be read — a 404, a body with `NaN` in it:
    /// retry that track later, and ask about the rest as usual.
    BadReply(String),
}

/// The service analyses in the background, so a track it did not know may be known
/// soon; not so soon that skipping back and forth asks every time.
pub const NOT_ANALYSED_RETRY: f64 = 10.0 * 60.0;
pub const UNREACHABLE_RETRY: f64 = 2.0 * 60.0;

fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The phone's own measurement of a track, if it has one.
pub type Measured = Arc<dyn Fn(&str) -> Option<Vec<f32>> + Send + Sync>;
/// The service's levels for a song: `Ok(None)` for not analysed, an error for unreachable.
pub type LevelsFetch = Arc<dyn Fn(&str) -> Result<Option<Vec<f32>>, StoreError> + Send + Sync>;
/// The service's rhythm for a song.
pub type RhythmFetch = Arc<dyn Fn(&str) -> Result<Option<Rhythm>, StoreError> + Send + Sync>;
/// The clock, injectable so tests can move time without waiting.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

fn default_clock() -> Clock {
    Arc::new(epoch)
}

fn default_measured() -> Measured {
    Arc::new(|_| None)
}

/// What the seekbar draws for each track: its loudness, start to end, from our sonic
/// service when the service has it, and the phone's own measurement otherwise.
///
/// The service has analysed every track Navidrome has, streamed or not, so it is asked
/// first; the phone can only measure a file it holds. Both are the same readings, so
/// which one drew a track never shows.
#[derive(Clone)]
pub struct SeekbarLevelsStore {
    fetched: Arc<parking_lot::Mutex<HashMap<String, Vec<f32>>>>,
    measured: Measured,
    fetch: LevelsFetch,
    now: Clock,
    directory: PathBuf,
    /// Looked for on disk this session, found or not.
    looked: Arc<parking_lot::Mutex<HashSet<String>>>,
    in_flight: Arc<parking_lot::Mutex<HashSet<String>>>,
    not_analysed: Arc<parking_lot::Mutex<HashMap<String, f64>>>,
    unreachable_until: Arc<parking_lot::Mutex<Option<f64>>>,
}

impl SeekbarLevelsStore {
    pub fn new(directory: PathBuf, fetch: LevelsFetch, measured: Measured, now: Clock) -> SeekbarLevelsStore {
        SeekbarLevelsStore {
            fetched: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            measured,
            fetch,
            now,
            directory,
            looked: Arc::new(parking_lot::Mutex::new(HashSet::new())),
            in_flight: Arc::new(parking_lot::Mutex::new(HashSet::new())),
            not_analysed: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            unreachable_until: Arc::new(parking_lot::Mutex::new(None)),
        }
    }

    pub fn with_fetch(directory: PathBuf, fetch: LevelsFetch) -> SeekbarLevelsStore {
        SeekbarLevelsStore::new(directory, fetch, default_measured(), default_clock())
    }

    /// Whatever is in memory, the service's first.
    pub fn levels(&self, song_id: &str) -> Option<Vec<f32>> {
        self.fetched
            .lock()
            .get(song_id)
            .cloned()
            .or_else(|| (self.measured)(song_id))
    }

    /// Fetches what is not already here. Returns at once for a track already here, being
    /// fetched, or not due to be asked about again.
    pub fn request(&self, song_ids: &[String]) {
        for song_id in song_ids {
            if !self.fetched.lock().contains_key(song_id) {
                self.load(song_id);
            }
        }
    }

    /// From disk, else from the service.
    pub fn load(&self, song_id: &str) {
        if self.fetched.lock().contains_key(song_id) {
            return;
        }
        if !self.looked.lock().contains(song_id) {
            self.looked.lock().insert(song_id.to_string());
            if let Some(stored) = self.read(song_id) {
                self.fetched.lock().insert(song_id.to_string(), stored);
                return;
            }
        }

        let time = (self.now)();
        if self.in_flight.lock().contains(song_id) {
            return;
        }
        if let Some(until) = *self.unreachable_until.lock() {
            if time < until {
                return;
            }
        }
        if let Some(at) = self.not_analysed.lock().get(song_id) {
            if time - at < NOT_ANALYSED_RETRY {
                return;
            }
        }

        self.in_flight.lock().insert(song_id.to_string());
        let result = (self.fetch)(song_id);
        self.in_flight.lock().remove(song_id);
        match result {
            Ok(Some(levels)) if !levels.is_empty() => {
                *self.unreachable_until.lock() = None;
                self.not_analysed.lock().remove(song_id);
                self.fetched.lock().insert(song_id.to_string(), levels);
                self.write(song_id);
            }
            Ok(_) => {
                self.not_analysed.lock().insert(song_id.to_string(), (self.now)());
            }
            Err(StoreError::ServiceWide(_)) => {
                *self.unreachable_until.lock() = Some((self.now)() + UNREACHABLE_RETRY);
            }
            Err(StoreError::BadReply(_)) => {
                self.not_analysed.lock().insert(song_id.to_string(), (self.now)());
            }
        }
    }

    fn file(&self, song_id: &str) -> PathBuf {
        let safe = song_id.replace('/', "_");
        self.directory.join(format!("{safe}.json"))
    }

    fn read(&self, song_id: &str) -> Option<Vec<f32>> {
        let data = std::fs::read(self.file(song_id)).ok()?;
        let levels: Vec<f32> = serde_json::from_slice(&data).ok()?;
        if levels.is_empty() { None } else { Some(levels) }
    }

    fn write(&self, song_id: &str) {
        let Some(levels) = self.fetched.lock().get(song_id).cloned() else {
            return;
        };
        let Ok(data) = serde_json::to_vec(&levels) else {
            return;
        };
        let _ = std::fs::write(self.file(song_id), data);
    }
}

/// The beats of the tracks about to be faded, from our sonic service, for beat-matched
/// fades.
///
/// Asked for only while Beat-Matched Fades is on, and only for the tracks around what is
/// playing, so it is held in memory and no more. A 404 — not analysed yet — is asked
/// again after a while, and a service that cannot be reached is left alone for a couple
/// of minutes, the same as the seekbar's levels; either way the fade is an ordinary
/// Sweet Fade meanwhile.
#[derive(Clone)]
pub struct RhythmStore {
    known: Arc<parking_lot::Mutex<HashMap<String, Rhythm>>>,
    /// Oldest first, so the store can let go of what is long past.
    arrived: Arc<parking_lot::Mutex<Vec<String>>>,
    in_flight: Arc<parking_lot::Mutex<HashSet<String>>>,
    not_analysed: Arc<parking_lot::Mutex<HashMap<String, f64>>>,
    unreachable_until: Arc<parking_lot::Mutex<Option<f64>>>,
    fetch: RhythmFetch,
    now: Clock,
}

/// The window is three tracks; this is enough to come back to the last few queues.
pub const CAPACITY: usize = 24;

impl RhythmStore {
    pub fn new(fetch: RhythmFetch, now: Clock) -> RhythmStore {
        RhythmStore {
            known: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            arrived: Arc::new(parking_lot::Mutex::new(Vec::new())),
            in_flight: Arc::new(parking_lot::Mutex::new(HashSet::new())),
            not_analysed: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            unreachable_until: Arc::new(parking_lot::Mutex::new(None)),
            fetch,
            now,
        }
    }

    pub fn rhythm(&self, song_id: &str) -> Option<Rhythm> {
        self.known.lock().get(song_id).cloned()
    }

    /// Asks for what is not already here, announcing each arrival as it comes in.
    pub fn request(&self, song_ids: &[String], mut on_loaded: impl FnMut(&str)) {
        for song_id in song_ids {
            if self.known.lock().contains_key(song_id) {
                continue;
            }
            if self.load(song_id) {
                on_loaded(song_id);
            }
        }
    }

    /// True when this call brought the song's rhythm in. Returns at once for a song
    /// already here, being fetched, or not due to be asked about again.
    pub fn load(&self, song_id: &str) -> bool {
        let time = (self.now)();
        if self.known.lock().contains_key(song_id) || self.in_flight.lock().contains(song_id) {
            return false;
        }
        if let Some(until) = *self.unreachable_until.lock() {
            if time < until {
                return false;
            }
        }
        if let Some(at) = self.not_analysed.lock().get(song_id) {
            if time - at < NOT_ANALYSED_RETRY {
                return false;
            }
        }

        self.in_flight.lock().insert(song_id.to_string());
        let result = (self.fetch)(song_id);
        self.in_flight.lock().remove(song_id);
        match result {
            Ok(Some(rhythm)) => {
                *self.unreachable_until.lock() = None;
                self.not_analysed.lock().remove(song_id);
                self.known.lock().insert(song_id.to_string(), rhythm);
                self.arrived.lock().push(song_id.to_string());
                if self.arrived.lock().len() > CAPACITY {
                    let evicted = self.arrived.lock().remove(0);
                    self.known.lock().remove(&evicted);
                }
                true
            }
            Ok(None) => {
                self.not_analysed.lock().insert(song_id.to_string(), (self.now)());
                false
            }
            Err(StoreError::ServiceWide(_)) => {
                *self.unreachable_until.lock() = Some((self.now)() + UNREACHABLE_RETRY);
                false
            }
            Err(StoreError::BadReply(_)) => {
                self.not_analysed.lock().insert(song_id.to_string(), (self.now)());
                false
            }
        }
    }
}
