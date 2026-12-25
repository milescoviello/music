use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::about::Web;
use crate::about::flags::Flags;
use crate::about::record::RecordAbout;
use crate::about::song::SongAbout;
use crate::addresses::also_at;
use crate::alike::{self, Alike};
use crate::batch;
use crate::catalog::Catalog;
use crate::config::{ANALYSIS_VERSION, Config, MODEL_NAME};
use crate::duplicate_albums;
use crate::event_log::EventLog;
use crate::fetch::{self, Fetch};
use crate::index::{Index, bucket_levels, stored_levels};
use crate::japanese::Readings;
use crate::library::{Located, Snapshot, Songs, locate};
use crate::lyrics::index::LyricIndex;
use crate::lyrics::word_timing::WordTimings;
use crate::names::Aliases;
use crate::numbers::rounded;
use crate::python_random::PythonRandom;
use crate::radar::{MusicBrainz, Radar};
use crate::reply::Refused;
use crate::requests::Requests;
use crate::search_meanings::SearchMeanings;
use crate::shows::Shows;
use crate::smooth;
use crate::spectrograms::{Spectrograms, unpacked};
use crate::standing::Standing;
use crate::store::Store;
use crate::translation::Translations;
use crate::twin::Twins;
use crate::videos::Videos;

const LOUDNESS_KEPT: Duration = Duration::from_secs(600);
const DUPLICATES_KEPT: Duration = Duration::from_secs(600);

type Raw = Box<RawValue>;
type Found<T> = Result<Option<T>, Refused>;

pub struct Service {
    pub config: Config,
    pub store: Store,
    pub index: RwLock<Arc<Index>>,
    pub songs: RwLock<Arc<Songs>>,
    pub song_about: SongAbout,
    pub record_about: RecordAbout,
    pub flags: Flags,
    pub radar: Arc<Radar>,
    pub shows: Arc<Shows>,
    pub search_meanings: Arc<SearchMeanings>,
    pub videos: Arc<Videos>,
    pub catalog: Catalog,
    pub requests: Requests,
    pub spectrograms: Spectrograms,
    pub analysing: AtomicBool,
    pub last_sync: Mutex<Option<f64>>,
    pub wake: Wake,
    pub plays: EventLog,
    pub opinions: EventLog,
    pub aliases: Aliases,
    pub standing: Arc<Standing>,
    pub twins: Arc<Twins>,
    pub lyrics: RwLock<Arc<LyricIndex>>,
    pub word_timings: WordTimings,
    pub fetch: Fetch,
    readings: OnceLock<Readings>,
    pub translations: Translations,
    pub lrclib: Fetch,
    duplicates: Mutex<Option<(Instant, Value)>>,
    loudness: Mutex<Option<(Instant, Option<f64>)>>,
}

#[derive(Default)]
pub struct Wake {
    asked: Mutex<bool>,
    changed: Condvar,
}

impl Wake {
    pub fn is_asked(&self) -> bool {
        *self.asked.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn wait(&self, most: Duration) {
        let asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        let (mut asked, _) = self
            .changed
            .wait_timeout_while(asked, most, |asked| !*asked)
            .unwrap_or_else(|p| p.into_inner());
        *asked = false;
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Sections {
    sections: Option<Vec<Section>>,
}

#[derive(Deserialize)]
struct Section {
    start: f64,
}

fn seconds(blob: Option<Vec<u8>>) -> Vec<f64> {
    let blob = blob.unwrap_or_default();
    let (beats, _) = blob.as_chunks::<4>();
    beats
        .iter()
        .map(|b| rounded(f32::from_le_bytes(*b) as f64, 3))
        .collect()
}

fn raw(value: &Value) -> Result<Raw, Refused> {
    serde_json::value::to_raw_value(value).map_err(|e| Refused::new(500, e.to_string()))
}

impl Service {
    pub fn open(config: Config) -> Result<Service, String> {
        std::fs::create_dir_all(&config.data).map_err(|e| format!("{}: {e}", config.data.display()))?;
        let store = Store::open(&config.database()).map_err(|e| format!("{}: {e}", config.database().display()))?;
        let index = Index::new(store.index_rows().map_err(|e| e.to_string())?);
        let log = |open: fn(&Path) -> rusqlite::Result<EventLog>, name: &str| {
            open(&config.data.join(name)).map_err(|e| format!("{name}: {e}"))
        };
        let fetch = fetch::client(fetch::AGENT, Duration::from_secs(12));
        let lrclib = fetch::client(fetch::PROJECT, Duration::from_secs(15));
        let library = config.library_db.clone();
        let musicbrainz = Arc::new(MusicBrainz::new(fetch::client(fetch::AGENT, Duration::from_secs(30))));
        let images = fetch::bytes(fetch::AGENT, Duration::from_secs(30));
        let setup = [config.ticketmaster_key.clone(), config.shows_place.clone()];
        let shows = Shows::new(&config.data, library.clone(), setup, config.shows_radius, fetch.clone());
        let standing = Arc::new(Standing::new(&config.data, config.library_db.clone(), fetch.clone()));
        let twins = Twins::new(&config.data, config.library_db.clone(), standing.clone(), fetch.clone());
        Ok(Service {
            plays: log(EventLog::plays, "taste.db")?,
            opinions: log(EventLog::opinions, "opinions.db")?,
            aliases: Aliases::read(&config.data.join("artist-aliases.json"))?,
            standing,
            twins: Arc::new(twins),
            word_timings: WordTimings::open(config.data.join("word-timings.db"), lrclib.clone())
                .map_err(|e| format!("word-timings.db: {e}"))?,
            lyrics: RwLock::default(),
            readings: OnceLock::new(),
            translations: Translations::new(&config.data, &config.ollama, &config.translate_model)
                .map_err(|e| format!("translations: {e}"))?,
            duplicates: Mutex::default(),
            fetch,
            spectrograms: Spectrograms::new(config.data.join("spectrograms"), config.analyser.clone()),
            store,
            index: RwLock::new(Arc::new(index)),
            songs: RwLock::default(),
            song_about: SongAbout::open(&config.data, Web(lrclib.clone()))?,
            record_about: RecordAbout::open(&config.data, Web(lrclib.clone()))?,
            flags: Flags::new(&config.data),
            catalog: Catalog::new(musicbrainz.clone()),
            radar: Arc::new(Radar::new(&config.data, library.clone(), musicbrainz, images)),
            videos: Arc::new(Videos::open(&config.data, config.video_tool.clone())?),
            requests: Requests::new(&config.grab_url),
            shows: Arc::new(shows),
            search_meanings: Arc::new(SearchMeanings::new(&config.data, library)),
            lrclib,
            analysing: AtomicBool::new(false),
            last_sync: Mutex::new(None),
            wake: Wake::default(),
            loudness: Mutex::new(None),
            config,
        })
    }

    pub fn index(&self) -> Arc<Index> {
        self.index.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn lyrics(&self) -> Arc<LyricIndex> {
        self.lyrics.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn readings(&self) -> Result<&Readings, Refused> {
        if let Some(readings) = self.readings.get() {
            return Ok(readings);
        }
        let readings = Readings::open(&self.config.japanese_dictionary)?;
        Ok(self.readings.get_or_init(|| readings))
    }

    pub fn songs(&self) -> Arc<Songs> {
        self.songs.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn song(&self, id: &str) -> Result<Option<Located>, Refused> {
        match self.songs().get(id) {
            Some(track) => Ok(Some(track.located())),
            None => Ok(locate(&self.config, id)?),
        }
    }

    pub fn duplicate_albums(&self) -> Result<Value, Refused> {
        let mut kept = self.duplicates.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, albums)) = &*kept
            && at.elapsed() < DUPLICATES_KEPT
        {
            return Ok(albums.clone());
        }
        let albums = duplicate_albums::find(&Snapshot::of(&self.config.library_db)?.connection)?;
        let answer = json!({"count": albums.len(), "items": albums});
        *kept = Some((Instant::now(), answer.clone()));
        Ok(answer)
    }

    pub fn status(&self) -> Result<Value, Refused> {
        let counts = self.store.counts()?;
        Ok(json!({
            "tracks": counts.tracks,
            "analysed": counts.analysed,
            "failed": counts.failed,
            "indexed": self.index().len(),
            "analysing": self.analysing.load(std::sync::atomic::Ordering::Relaxed),
            "model": MODEL_NAME,
            "version": ANALYSIS_VERSION,
            "lastSync": *self.last_sync.lock().unwrap_or_else(|p| p.into_inner()),
            "alsoAt": also_at(&self.config.also_at),
        }))
    }

    pub fn levels(&self, id: &str, points: usize) -> Found<Value> {
        let levels = self.store.levels(id)?.and_then(|blob| stored_levels(&blob));
        Ok(levels.map(|levels| json!({"id": id, "hop": 0.1, "levels": bucket_levels(&levels, points)})))
    }

    fn document<T: for<'a> Deserialize<'a>>(&self, id: &str) -> Found<T> {
        let Some(packed) = self.store.document(id)? else {
            return Ok(None);
        };
        let plain = unpacked(&packed).map_err(|e| Refused::new(500, e.to_string()))?;
        serde_json::from_slice(&plain)
            .map(Some)
            .map_err(|e| Refused::new(500, e.to_string()))
    }

    pub fn rhythm(&self, id: &str) -> Found<Value> {
        let Some(rhythm) = self.store.rhythm(id)? else {
            return Ok(None);
        };
        let ends: Value = match &rhythm.end_beats {
            Some(stored) => serde_json::from_str(stored).map_err(|e| Refused::new(500, e.to_string()))?,
            None => Value::Null,
        };
        let downbeats = |end: &str| ends[end].get("downbeats").cloned().unwrap_or_else(|| json!([]));
        let sections = self.document::<Sections>(id)?.and_then(|document| document.sections);
        let starts: Vec<f64> = sections
            .iter()
            .flatten()
            .skip(1)
            .map(|section| rounded(section.start, 3))
            .collect();
        Ok(Some(json!({
            "id": id,
            "sectionStarts": starts,
            "startBeats": ends["start"]["beats"],
            "endBeats": ends["end"]["beats"],
            "startDownbeats": downbeats("start"),
            "endDownbeats": downbeats("end"),
            "bpm": rhythm.bpm.map(|bpm| rounded(bpm, 2)),
            "confidence": rhythm.confidence.map(|confidence| rounded(confidence, 3)),
            "beats": seconds(rhythm.beats),
            "key": rhythm.key,
            "scale": rhythm.scale,
            "keyStrength": rhythm.key_strength.map(|strength| rounded(strength, 3)),
            "duration": rhythm.duration,
            "loudness": rhythm.loudness,
        })))
    }

    fn loudness_average(&self) -> Result<Option<f64>, Refused> {
        let mut kept = self.loudness.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, average)) = *kept
            && at.elapsed() < LOUDNESS_KEPT
        {
            return Ok(average);
        }
        let average = self.store.loudness_average()?;
        *kept = Some((Instant::now(), average));
        Ok(average)
    }

    pub fn served_analysis(&self, id: &str, detail: bool) -> Found<HashMap<String, Raw>> {
        let Some(mut document) = self.document::<HashMap<String, Raw>>(id)? else {
            return Ok(None);
        };
        if detail
            && let Some(path) = self.store.path(id)?
            && let Some(picture) = self.spectrograms.detail(id, &path)
        {
            document.insert("spectrogram".into(), picture);
        }
        if !document.contains_key("bandwidth")
            && let Some(check) = self.bandwidth(id)?
        {
            document.insert("bandwidth".into(), raw(&json!({"reach": check["reach"]}))?);
        }
        let copies: Vec<Value> = self
            .store
            .copies(id)?
            .into_iter()
            .map(|copy| {
                let format = Path::new(&copy.path)
                    .extension()
                    .map_or_else(String::new, |suffix| suffix.to_string_lossy().to_uppercase());
                json!({"id": copy.id, "title": copy.title, "artist": copy.artist, "album": copy.album, "format": format})
            })
            .collect();
        let average = self.loudness_average()?.map(|average| rounded(average, 2));
        document.insert(
            "library".into(),
            raw(&json!({"loudnessAverage": average, "copies": copies}))?,
        );
        Ok(Some(document))
    }

    pub fn summaries(&self, body: &Value) -> Result<Value, Refused> {
        let ids = batch::candidates(body).map_err(|why| Refused::new(400, why))?;
        batch::summaries(&ids, |id| self.document(id)).map_err(|refused| {
            eprintln!("music-server: could not read track analyses: {}", refused.message);
            Refused::new(500, "could not read track analyses")
        })
    }

    pub fn voices(&self) -> Result<Value, Refused> {
        let (instrumental, known) = self.store.instrumental()?;
        Ok(json!({"instrumental": instrumental, "known": known}))
    }

    pub fn bandwidth(&self, id: &str) -> Found<Value> {
        let check: Option<Value> = self
            .store
            .bandwidth(id)?
            .map(|stored| serde_json::from_str(&stored))
            .transpose()
            .map_err(|e| Refused::new(500, e.to_string()))?;
        Ok(check
            .and_then(|check| check.get("reach").cloned())
            .map(|reach| json!({"id": id, "reach": reach})))
    }

    pub fn same_recordings(&self) -> Result<Value, Refused> {
        let groups: Vec<Vec<Value>> = self
            .store
            .same_recordings()?
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .map(|(id, title, artist)| json!({"id": id, "title": title, "artist": artist}))
                    .collect()
            })
            .collect();
        Ok(json!({"groups": groups}))
    }

    pub fn cut_short(&self) -> Result<Value, Refused> {
        let items: Vec<Value> = self
            .store
            .cut_short()?
            .into_iter()
            .map(|track| {
                json!({"id": track.id, "title": track.title, "artist": track.artist, "album": track.album,
                       "path": track.path, "listed": track.listed, "heard": rounded(track.heard, 2)})
            })
            .collect();
        Ok(json!({"items": items}))
    }

    pub fn alike(&self, id: &str, limit: usize) -> Found<Vec<Alike>> {
        let Some(near) = self.index().similar(id, 60, false, None) else {
            return Ok(None);
        };
        let ids: Vec<String> = std::iter::once(id.to_string())
            .chain(near.iter().map(|hit| hit.id.clone()))
            .collect();
        let features = self.store.features(&ids)?;
        let mine = features.get(id).cloned().unwrap_or_default();
        Ok(Some(alike::ordered(&mine, near, &features, limit)))
    }

    pub fn smooth(&self, body: &Value) -> Result<Value, Refused> {
        let ids: Vec<String> = match &body["ids"] {
            Value::Null => Vec::new(),
            Value::Array(ids) => ids
                .iter()
                .map(|id| id.as_str().map_or_else(|| id.to_string(), String::from))
                .collect(),
            _ => return Err(Refused::new(400, "ids must be a list")),
        };
        if ids.is_empty() {
            return Err(Refused::new(400, "no ids"));
        }
        let index = self.index();
        let mut features = self.store.features(&ids)?;
        let (mut songs, mut unknown) = (Vec::with_capacity(ids.len()), Vec::new());
        for id in ids {
            match features.get_mut(&id) {
                Some(features) => songs.push(smooth::Song {
                    artist: index.artist_of(&id).map(String::from),
                    features: features.clone(),
                    id,
                }),
                None => unknown.push(id),
            }
        }
        let rng = body["seed"]
            .as_i64()
            .map_or_else(PythonRandom::from_entropy, PythonRandom::seeded);
        let known = songs.len();
        let start = body["start"].as_str();
        Ok(json!({"ids": smooth::order(songs, unknown, start, &index, rng), "known": known}))
    }
}
