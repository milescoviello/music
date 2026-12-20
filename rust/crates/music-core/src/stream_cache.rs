//! Whole copies of what plays next, fetched ahead so a skip, a fade or a lost signal finds
//! the song already here. (Swift: `StreamCache`.)
//!
//! The controller plans it (`prefetch`): the current song and the next ones, at the quality
//! this network asks for. One file at a time, in that order; a plan that changes cancels a
//! fetch no longer wanted, but never refetches the one on its way. Least recently used
//! files go when the cache passes its size; what the plan wants is never evicted. A cache
//! must never be what fills the disk: nothing is fetched with less than 512 MB free.

use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::download_catalog::SwiftDate;
use crate::facets::{CacheEntry, StreamCacheIndex};
use crate::fetch_retry::FetchRetry;
use crate::models::Song;
use crate::paths::Paths;
use crate::streaming::StreamVariant;

/// One song to have here, at a quality, from an address.
#[derive(Debug, Clone)]
pub struct Request {
    pub song: Song,
    pub variant: StreamVariant,
    pub url: String,
}

type Cached = Arc<dyn Fn(&Song, &PathBuf) + Send + Sync>;
type Log = Arc<dyn Fn(&str) + Send + Sync>;
type Evicted = Arc<dyn Fn(&str) + Send + Sync>;

struct State {
    index: StreamCacheIndex,
    plan: Vec<Request>,
    protected: HashSet<String>,
    failed: HashSet<String>,
    retries: FetchRetry,
    last_requests: Vec<Request>,
    fetching: Option<(String, StreamVariant, Arc<AtomicBool>)>,
    max_bytes: i64,
    dirty: bool,
}

pub struct StreamCache {
    directory: PathBuf,
    paths: Paths,
    state: Mutex<State>,
    on_cached: Mutex<Option<Cached>>,
    log: Mutex<Option<Log>>,
    on_evicted: Mutex<Option<Evicted>>,
}

impl StreamCache {
    /// The song being fetched right now, if any (Swift's `fetchingSongID`).
    pub fn fetching_song_id(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .fetching
            .as_ref()
            .map(|(id, _, _)| id.clone())
    }
}

impl StreamCache {
    pub fn new(paths: Paths) -> Arc<Self> {
        let directory = paths.stream_cache.clone();
        let _ = std::fs::create_dir_all(&directory);
        let cache = Arc::new(StreamCache {
            directory,
            paths,
            state: Mutex::new(State {
                index: StreamCacheIndex::default(),
                plan: Vec::new(),
                protected: HashSet::new(),
                failed: HashSet::new(),
                retries: FetchRetry::new(),
                last_requests: Vec::new(),
                fetching: None,
                max_bytes: 1 << 30,
                dirty: false,
            }),
            on_cached: Mutex::new(None),
            log: Mutex::new(None),
            on_evicted: Mutex::new(None),
        });
        cache.load();
        cache
    }

    /// Told when a song lands: the player swaps a waiting stream for the file.
    pub fn set_on_cached(&self, callback: impl Fn(&Song, &PathBuf) + Send + Sync + 'static) {
        *self.on_cached.lock().unwrap() = Some(Arc::new(callback));
    }

    /// Told the song id of each copy taken out to make room, for what is kept beside it.
    pub fn set_on_evicted(&self, callback: impl Fn(&str) + Send + Sync + 'static) {
        *self.on_evicted.lock().unwrap() = Some(Arc::new(callback));
    }

    pub fn set_log(&self, log: impl Fn(&str) + Send + Sync + 'static) {
        *self.log.lock().unwrap() = Some(Arc::new(log));
    }

    fn note(&self, line: &str) {
        if let Some(log) = self.log.lock().unwrap().clone() {
            log(line);
        }
    }

    fn index_path(&self) -> PathBuf {
        self.directory.join("index.json")
    }

    // MARK: Reading

    pub fn total_bytes(&self) -> i64 {
        self.state.lock().unwrap().index.total_bytes()
    }

    pub fn max_bytes(&self) -> i64 {
        self.state.lock().unwrap().max_bytes
    }

    pub fn set_max_bytes(&self, bytes: i64) {
        let mut state = self.state.lock().unwrap();
        let lower = bytes < state.max_bytes;
        state.max_bytes = bytes;
        let evicted = if lower { self.evict(&mut state) } else { Vec::new() };
        drop(state);
        self.tell_evicted(&evicted);
    }

    /// The copy of a song at least as good as `wanted`, if here.
    pub fn file(&self, song_id: &str, wanted: &StreamVariant) -> Option<PathBuf> {
        let mut state = self.state.lock().unwrap();
        let entry = state.index.entry(song_id, wanted)?.clone();
        self.verified(&mut state, &entry)
    }

    /// Any copy, whatever its quality.
    pub fn any_file(&self, song_id: &str) -> Option<PathBuf> {
        let mut state = self.state.lock().unwrap();
        let entry = state.index.get(song_id)?.clone();
        self.verified(&mut state, &entry)
    }

    /// Whether there is a copy good enough, without touching the bookkeeping.
    pub fn has(&self, song_id: &str, wanted: &StreamVariant) -> bool {
        self.state.lock().unwrap().index.entry(song_id, wanted).is_some()
    }

    fn verified(&self, state: &mut State, entry: &CacheEntry) -> Option<PathBuf> {
        let path = self.directory.join(&entry.file_name);
        if !path.exists() {
            // Purged behind the index's back.
            state.index.remove(&entry.song_id);
            state.dirty = true;
            return None;
        }
        state.index.touch(&entry.song_id, SwiftDate::now().0);
        state.dirty = true;
        Some(path)
    }

    // MARK: Planning

    /// What will be needed, in order. Anything already here, refused, or waiting out a retry
    /// is skipped.
    pub fn prefetch(self: &Arc<Self>, requests: Vec<Request>) {
        let mut state = self.state.lock().unwrap();
        state.protected = requests.iter().map(|r| r.song.id.clone()).collect();
        state.last_requests = requests.clone();
        let now = SystemTime::now();
        let wanted: Vec<Request> = requests
            .into_iter()
            .filter(|r| {
                state.index.entry(&r.song.id, &r.variant).is_none()
                    && !state.failed.contains(&r.song.id)
                    && !state.retries.is_waiting(&r.song.id, now)
            })
            .collect();
        if let Some((id, _, cancel)) = &state.fetching
            && !wanted.iter().any(|r| &r.song.id == id)
        {
            cancel.store(true, Ordering::Relaxed);
        }
        let fetching = state.fetching.as_ref().map(|(id, v, _)| (id.clone(), v.clone()));
        state.plan = wanted
            .into_iter()
            .filter(|r| {
                !fetching
                    .as_ref()
                    .is_some_and(|(id, v)| *id == r.song.id && v.satisfies(&r.variant))
            })
            .collect();
        drop(state);
        self.start_next();
    }

    pub fn pause(&self) {
        let mut state = self.state.lock().unwrap();
        state.plan.clear();
        if let Some((_, _, cancel)) = &state.fetching {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn network_returned(&self) {
        self.state.lock().unwrap().retries.network_returned(SystemTime::now());
    }

    /// The next retry, if one is waiting: the owner calls `retry_due` then.
    pub fn next_retry(&self) -> Option<SystemTime> {
        let state = self.state.lock().unwrap();
        let ids: Vec<String> = state.last_requests.iter().map(|r| r.song.id.clone()).collect();
        state
            .retries
            .next_try(ids.iter().map(|s| s.as_str()), SystemTime::now())
    }

    pub fn retry_due(self: &Arc<Self>) {
        let requests = self.state.lock().unwrap().last_requests.clone();
        self.prefetch(requests);
    }

    pub fn remove_all(&self) {
        self.pause();
        let _ = std::fs::remove_dir_all(&self.directory);
        let _ = std::fs::create_dir_all(&self.directory);
        let mut state = self.state.lock().unwrap();
        state.index.remove_all();
        state.dirty = true;
        drop(state);
        self.save();
    }

    // MARK: Fetching

    fn start_next(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        if state.fetching.is_some() || state.plan.is_empty() {
            return;
        }
        let free = self.paths.available_bytes();
        if free != 0 && free <= 512 * 1024 * 1024 {
            state.plan.clear();
            return;
        }
        let request = state.plan.remove(0);
        let cancel = Arc::new(AtomicBool::new(false));
        state.fetching = Some((request.song.id.clone(), request.variant.clone(), cancel.clone()));
        drop(state);
        let cache = self.clone();
        let _ = std::thread::Builder::new().name("stream cache".into()).spawn(move || {
            cache.fetch(&request, &cancel);
            cache.state.lock().unwrap().fetching = None;
            cache.save_if_dirty();
            cache.start_next();
        });
    }

    fn file_name(song: &Song, variant: &StreamVariant) -> String {
        let safe = song.id.replace('/', "_");
        match variant {
            StreamVariant::Original => format!("{safe}.{}", song.suffix.clone().unwrap_or_else(|| "audio".into())),
            StreamVariant::Mp3(kbps) => format!("{safe}-{kbps}.mp3"),
        }
    }

    fn fetch(&self, request: &Request, cancel: &AtomicBool) {
        let id = &request.song.id;
        let started = Instant::now();
        let note = |what: &str| {
            self.note(&format!(
                "\u{201c}{}\u{201d} ({id}, {}) {what} after {:.1} s",
                request.song.title,
                request.variant.label(),
                started.elapsed().as_secs_f64()
            ))
        };
        let name = Self::file_name(&request.song, &request.variant);
        let destination = self.directory.join(&name);
        let temporary = self.directory.join(format!(".{name}.part"));
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .timeout_per_read(Some(Duration::from_secs(30)))
                .build(),
        );
        let result: Result<u64, (bool, String)> = (|| {
            let response = agent.get(&request.url).call().map_err(|e| (true, e.to_string()))?;
            let status = response.status().as_u16();
            let kind = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            // A Subsonic error is a 200 with a JSON body: never filed as music.
            if !(200..300).contains(&status) || kind.contains("json") || kind.contains("xml") {
                let transient = status >= 500;
                return Err((
                    transient,
                    format!(
                        "refused: HTTP {status}, {}",
                        if kind.is_empty() { "no type" } else { &kind }
                    ),
                ));
            }
            let mut reader = response.into_body().into_reader();
            let mut file = std::fs::File::create(&temporary).map_err(|e| (false, e.to_string()))?;
            let mut buffer = vec![0u8; 256 * 1024];
            let mut total = 0u64;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err((false, "cancelled".into()));
                }
                let n = reader.read(&mut buffer).map_err(|e| (true, e.to_string()))?;
                if n == 0 {
                    break;
                }
                std::io::Write::write_all(&mut file, &buffer[..n]).map_err(|e| (false, e.to_string()))?;
                total += n as u64;
            }
            Ok(total)
        })();
        match result {
            Ok(size) => {
                if std::fs::rename(&temporary, &destination).is_err() {
                    let _ = std::fs::remove_file(&temporary);
                    return;
                }
                let mut state = self.state.lock().unwrap();
                state.retries.succeeded(id);
                note(&format!(
                    "cached, {:.1} MB{}",
                    size as f64 / 1e6,
                    if started.elapsed() > Duration::from_secs(60) {
                        ", slowly"
                    } else {
                        ""
                    }
                ));
                let previous = state.index.insert(CacheEntry {
                    song_id: id.clone(),
                    variant: request.variant.clone(),
                    file_name: name.clone(),
                    bytes: size as i64,
                    last_used: SwiftDate::now().0,
                });
                if let Some(previous) = previous
                    && previous.file_name != name
                {
                    let _ = std::fs::remove_file(self.directory.join(previous.file_name));
                }
                state.dirty = true;
                let evicted = self.evict(&mut state);
                drop(state);
                self.tell_evicted(&evicted);
                if let Some(callback) = self.on_cached.lock().unwrap().clone() {
                    callback(&request.song, &destination);
                }
            }
            Err((transient, why)) => {
                let _ = std::fs::remove_file(&temporary);
                if why == "cancelled" {
                    return;
                }
                let mut state = self.state.lock().unwrap();
                if transient {
                    let delay = state.retries.failed(id, SystemTime::now());
                    drop(state);
                    note(&format!("failed: {why}; trying again in {:.0} s", delay.as_secs_f64()));
                } else {
                    state.failed.insert(id.clone());
                    drop(state);
                    note(&format!("failed: {why}"));
                }
            }
        }
    }

    fn evict(&self, state: &mut State) -> Vec<String> {
        let evictions = state.index.evictions(state.max_bytes, &state.protected);
        evictions
            .into_iter()
            .map(|entry| {
                let _ = std::fs::remove_file(self.directory.join(&entry.file_name));
                state.index.remove(&entry.song_id);
                state.dirty = true;
                entry.song_id
            })
            .collect()
    }

    fn tell_evicted(&self, evicted: &[String]) {
        if evicted.is_empty() {
            return;
        }
        let told = self.on_evicted.lock().unwrap().clone();
        if let Some(told) = told {
            for song_id in evicted {
                told(song_id);
            }
        }
    }

    // MARK: Persistence

    fn load(&self) {
        let mut state = self.state.lock().unwrap();
        if let Some(index) = std::fs::read(self.index_path())
            .ok()
            .and_then(|d| serde_json::from_slice::<StreamCacheIndex>(&d).ok())
        {
            state.index = index;
        }
        let present: HashSet<String> = std::fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let gone: Vec<String> = state
            .index
            .entries()
            .values()
            .filter(|e| !present.contains(&e.file_name))
            .map(|e| e.song_id.clone())
            .collect();
        for id in gone {
            state.index.remove(&id);
        }
        let claimed: HashSet<String> = state.index.entries().values().map(|e| e.file_name.clone()).collect();
        for name in present {
            if name != "index.json" && !claimed.contains(&name) {
                let _ = std::fs::remove_file(self.directory.join(name));
            }
        }
    }

    fn save_if_dirty(&self) {
        if self.state.lock().unwrap().dirty {
            self.save();
        }
    }

    /// Writes the index (atomically). Called after changes and on quit.
    pub fn save(&self) {
        let mut state = self.state.lock().unwrap();
        state.dirty = false;
        let Ok(data) = serde_json::to_vec(&state.index) else {
            return;
        };
        drop(state);
        let temporary = self.directory.join("index.json.new");
        if std::fs::write(&temporary, data).is_ok() {
            let _ = std::fs::rename(&temporary, self.index_path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_copy_taken_out_to_make_room_is_told() {
        let dir = std::env::temp_dir().join(format!("stream-cache-evicted-{}", std::process::id()));
        let paths = Paths::new(Some(dir.join("data")), Some(dir.join("caches")));
        std::fs::create_dir_all(&paths.stream_cache).unwrap();
        let mut index = StreamCacheIndex::default();
        for (n, id) in ["s1", "s2", "s3"].iter().enumerate() {
            let name = format!("{id}.flac");
            std::fs::write(paths.stream_cache.join(&name), vec![0u8; 100]).unwrap();
            index.insert(CacheEntry {
                song_id: id.to_string(),
                variant: StreamVariant::Original,
                file_name: name,
                bytes: 100,
                last_used: n as f64,
            });
        }
        std::fs::write(
            paths.stream_cache.join("index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        let cache = StreamCache::new(paths);
        let told = Arc::new(Mutex::new(Vec::new()));
        let (t, weak) = (told.clone(), Arc::downgrade(&cache));
        cache.set_on_evicted(move |id| {
            let size = weak.upgrade().map(|cache| cache.max_bytes());
            t.lock().unwrap().push((id.to_string(), size));
        });
        cache.set_max_bytes(150);
        assert_eq!(
            *told.lock().unwrap(),
            [("s1".to_string(), Some(150)), ("s2".to_string(), Some(150))]
        );
        assert!(cache.any_file("s3").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
