use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Datelike, Local};
use rusqlite::params_from_iter;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::fetch::Fetch;
use crate::kept::Kept;
use crate::library::live;
use crate::names::key;
use crate::numbers::rounded;
use crate::standing::{API, Standing};
use crate::times::now;

const POOL_ARTISTS: usize = 25;
const CANDIDATES: usize = 24;
const PARTY: usize = 5;
/// About seven hours a day, every day: past it, or with one artist for half of it, a year is a
/// player left looping or a script, not a person.
const MOST_LISTENS: i64 = 60_000;
const FEWEST_ARTISTS: i64 = 20;
const ANSWER_AGE: f64 = 86400.0;
const LISTENER_AGE: f64 = 7.0 * 86400.0;
/// ListenBrainz allows about 30 calls in 10 s.
const BETWEEN_CALLS: Duration = Duration::from_millis(400);
const TOO_FAST: u16 = 429;
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

type Plays = Vec<(String, i64)>;
type Later = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Slot {
    Answer {
        at: f64,
        names: Option<Vec<String>>,
        answer: Value,
    },
    Page {
        at: f64,
        payload: Option<Value>,
    },
}

struct Listener {
    likeness: f64,
    name: String,
    artists: Plays,
    artist_count: i64,
}

struct Copy {
    id: String,
    title: String,
    artist: String,
    cover: Option<String>,
    plays: i64,
}

fn span_for(year: i32, this_year: i32) -> Option<&'static str> {
    match this_year - year {
        0 => Some("this_year"),
        1 => Some("year"),
        _ => None,
    }
}

fn shares(artists: &[(String, i64)]) -> BTreeMap<String, f64> {
    let total = artists.iter().map(|(_, plays)| (*plays).max(0)).sum::<i64>().max(1) as f64;
    let mut shares = BTreeMap::new();
    for (name, plays) in artists.iter().filter(|(_, plays)| *plays > 0) {
        let name = key(name);
        if !name.is_empty() {
            *shares.entry(name).or_insert(0.0) += *plays as f64 / total;
        }
    }
    shares
}

fn cosine(mine: &BTreeMap<String, f64>, theirs: &BTreeMap<String, f64>) -> f64 {
    let size = |shares: &BTreeMap<String, f64>| shares.values().map(|share| share * share).sum::<f64>().sqrt();
    let both: f64 = mine
        .iter()
        .filter_map(|(name, share)| Some(share * theirs.get(name)?))
        .sum();
    let sizes = size(mine) * size(theirs);
    if sizes > 0.0 { both / sizes } else { 0.0 }
}

/// ListenBrainz can list one name twice, as two MusicBrainz artists or two spellings.
fn merged(artists: Plays) -> Plays {
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut rows: Plays = Vec::new();
    for (name, plays) in artists {
        let slot = Some(key(&name))
            .filter(|key| !key.is_empty())
            .unwrap_or_else(|| name.clone());
        let place = *places.entry(slot).or_insert(rows.len());
        match rows.get_mut(place) {
            Some(row) => row.1 += plays,
            None => rows.push((name, plays)),
        }
    }
    rows.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    rows
}

fn is_one_person(artists: &[(String, i64)], artist_count: i64) -> bool {
    let total: i64 = artists.iter().map(|(_, plays)| plays).sum();
    let most = artists.iter().map(|(_, plays)| *plays).max().unwrap_or(0);
    total > 0 && total <= MOST_LISTENS && most * 2 <= total && artist_count >= FEWEST_ARTISTS
}

fn fans(favourites: &[&str]) -> Vec<String> {
    favourites
        .iter()
        .enumerate()
        .map(
            |(at, favourite)| match favourites[..at].iter().filter(|other| *other == favourite).count() {
                0 => format!("The {favourite} fan"),
                1 => format!("The other {favourite} fan"),
                before => format!("{favourite} fan {}", before + 1),
            },
        )
        .collect()
}

fn favourite_weekday(activity: &Value) -> Option<&'static str> {
    let listens = |day: &str| -> i64 {
        let hours = activity[day].as_array().into_iter().flatten();
        hours.filter_map(|hour| hour["listen_count"].as_i64()).sum()
    };
    WEEKDAYS
        .into_iter()
        .map(|day| (day, listens(day)))
        .filter(|(_, listens)| *listens > 0)
        .min_by_key(|(_, listens)| std::cmp::Reverse(*listens))
        .map(|(day, _)| day)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_string()
}

pub struct Twins {
    library: PathBuf,
    standing: Arc<Standing>,
    fetch: Fetch,
    between_calls: Duration,
    later: Later,
    kept: Kept<Slot>,
    refreshing: Mutex<BTreeSet<String>>,
    working: Mutex<()>,
}

struct Asked {
    slot: String,
    span: &'static str,
    mine: Plays,
    names: Vec<String>,
}

impl Twins {
    pub fn new(data: &Path, library: PathBuf, standing: Arc<Standing>, fetch: Fetch) -> Twins {
        Twins {
            library,
            standing,
            fetch,
            between_calls: BETWEEN_CALLS,
            later: Box::new(|work| {
                std::thread::spawn(work);
            }),
            kept: Kept::read(data.join("twins.json")),
            refreshing: Mutex::default(),
            working: Mutex::default(),
        }
    }

    /// Finding a twin reads dozens of pages, so an answer already kept is given at once and worked
    /// out again behind it.
    pub fn answer(self: &Arc<Self>, year: i32, artists: &[(String, i64)]) -> Value {
        let span = span_for(year, Local::now().year());
        let mine: Plays = artists
            .iter()
            .take(100)
            .filter(|(name, _)| !name.is_empty())
            .cloned()
            .collect();
        let Some(span) = span.filter(|_| !mine.is_empty()) else {
            return json!({"range": span, "twin": null, "party": []});
        };
        let asked = Asked {
            slot: format!("latest:{year}:{span}"),
            span,
            names: mine.iter().take(30).map(|(name, _)| name.clone()).collect(),
            mine,
        };
        match self.kept_answer(&asked) {
            Some((answer, true)) => answer,
            Some((answer, false)) => {
                self.refresh_later(asked);
                answer
            }
            None => self.refresh(&asked),
        }
    }

    fn kept_answer(&self, asked: &Asked) -> Option<(Value, bool)> {
        match self.kept.get(&asked.slot) {
            Some(Slot::Answer { at, names, answer }) => {
                let is_current = now() - at < ANSWER_AGE && names.as_ref() == Some(&asked.names);
                Some((answer, is_current))
            }
            _ => None,
        }
    }

    fn refresh(&self, asked: &Asked) -> Value {
        let _one_at_a_time = self.working.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((answer, true)) = self.kept_answer(asked) {
            return answer;
        }
        let answer = self.work(asked.span, &asked.mine);
        self.kept.put(
            asked.slot.clone(),
            Slot::Answer {
                at: now(),
                names: Some(asked.names.clone()),
                answer: answer.clone(),
            },
        );
        self.kept.save();
        answer
    }

    fn refresh_later(self: &Arc<Self>, asked: Asked) {
        let is_new = self
            .refreshing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(asked.slot.clone());
        if !is_new {
            return;
        }
        let twins = self.clone();
        (self.later)(Box::new(move || {
            twins.refresh(&asked);
            twins
                .refreshing
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&asked.slot);
        }));
    }

    fn candidates(&self, span: &str, mine: &[(String, i64)]) -> Vec<String> {
        let mut pool: BTreeMap<String, usize> = BTreeMap::new();
        for (name, _) in mine.iter().take(POOL_ARTISTS) {
            let stats = self.standing.id(name).and_then(|id| self.standing.stats(&id, span));
            let listeners = stats.into_iter().flat_map(|stats| stats.listeners);
            for name in listeners
                .filter_map(|listener| listener.user_name)
                .filter(|name| !name.is_empty())
            {
                *pool.entry(name).or_default() += 1;
            }
        }
        self.standing.save();
        let mut pool: Vec<(String, usize)> = pool.into_iter().collect();
        pool.sort_by_key(|(_, artists)| std::cmp::Reverse(*artists));
        pool.into_iter().take(CANDIDATES).map(|(name, _)| name).collect()
    }

    fn listener(&self, name: String, span: &str, me: &BTreeMap<String, f64>) -> Option<Listener> {
        let year = self.page(&name, "artists", span, "&count=100")?;
        let artists = year["artists"].as_array().into_iter().flatten();
        let artists = merged(
            artists
                .map(|artist| {
                    (
                        text(&artist["artist_name"]),
                        artist["listen_count"].as_i64().unwrap_or(0),
                    )
                })
                .collect(),
        );
        let artist_count = year["total_artist_count"].as_i64().unwrap_or(0);
        is_one_person(&artists, artist_count).then(|| Listener {
            likeness: cosine(me, &shares(&artists)),
            name,
            artists,
            artist_count,
        })
    }

    fn work(&self, span: &str, mine: &[(String, i64)]) -> Value {
        let me = shares(mine);
        let mut near: Vec<Listener> = self
            .candidates(span, mine)
            .into_iter()
            .filter_map(|name| self.listener(name, span, &me))
            .collect();
        near.sort_by(|a, b| b.likeness.total_cmp(&a.likeness).then_with(|| a.name.cmp(&b.name)));
        near.truncate(PARTY);
        let Some(closest) = near.first() else {
            return json!({"range": span, "twin": null, "party": []});
        };
        let my_spelling: HashMap<String, &str> = mine.iter().map(|(name, _)| (key(name), name.as_str())).collect();
        let favourites: Vec<&str> = near.iter().map(|listener| listener.artists[0].0.as_str()).collect();
        let party: Vec<Value> = near
            .iter()
            .zip(fans(&favourites))
            .map(|(listener, alias)| guest(listener, &alias, &me, &my_spelling))
            .collect();
        let mut twin = party[0].clone();
        let known = my_spelling.keys().map(String::as_str).collect();
        twin["gift"] = self.gift(&closest.name, span, &known).unwrap_or(Value::Null);
        let activity = self.page(&closest.name, "daily-activity", span, "");
        twin["weekday"] = json!(activity.and_then(|activity| favourite_weekday(&activity["daily_activity"])));
        twin["allTime"] = json!(self.all_time(&closest.name));
        json!({"range": span, "twin": twin, "party": party})
    }

    fn all_time(&self, name: &str) -> Option<i64> {
        let counted = (self.fetch)(&format!("{API}/user/{}/listen-count", quoted(name))).ok()?;
        counted["payload"]["count"].as_i64().filter(|count| *count > 0)
    }

    fn gift(&self, name: &str, span: &str, known: &BTreeSet<&str>) -> Option<Value> {
        let year = self.page(name, "recordings", span, "&count=100")?;
        let songs: Vec<(String, String)> = year["recordings"]
            .as_array()?
            .iter()
            .map(|song| (text(&song["artist_name"]), text(&song["track_name"])))
            .filter(|(_, title)| !title.is_empty())
            .collect();
        let copies = self.copies(&songs).unwrap_or_else(|error| {
            eprintln!("music-server: could not look for a twin's songs: {error}");
            HashMap::new()
        });
        let copy = |song: &(String, String)| copies.get(&(key(&song.0), key(&song.1)));
        let unplayed: Vec<&(String, String)> = songs
            .iter()
            .filter(|song| copy(song).is_none_or(|copy| copy.plays == 0))
            .collect();
        if let Some(copy) = unplayed.iter().find_map(|song| copy(song)) {
            return Some(
                json!({"title": copy.title, "artist": copy.artist, "songID": copy.id, "coverArt": copy.cover,
                    "inLibrary": true}),
            );
        }
        let (artist, title) = unplayed
            .iter()
            .find(|(artist, _)| known.contains(key(artist).as_str()))
            .or(unplayed.first())?;
        Some(json!({"title": title, "artist": artist, "inLibrary": false}))
    }

    fn copies(&self, songs: &[(String, String)]) -> rusqlite::Result<HashMap<(String, String), Copy>> {
        let titles: BTreeSet<String> = songs.iter().map(|(_, title)| title.to_lowercase()).collect();
        let library = live(&self.library)?;
        let marks = vec!["?"; titles.len()].join(",");
        let mut statement = library.prepare(&format!(
            "select m.id, m.title, m.artist, m.album_id, coalesce(sum(a.play_count), 0)
             from media_file m left join annotation a on a.item_id = m.id and a.item_type = 'media_file'
             where lower(m.title) in ({marks}) and coalesce(m.missing, 0) = 0
             group by m.id"
        ))?;
        let mut rows = statement.query(params_from_iter(titles))?;
        let mut found: HashMap<(String, String), Copy> = HashMap::new();
        while let Some(row) = rows.next()? {
            let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
            let copy = Copy {
                id: text(0)?,
                title: text(1)?,
                artist: text(2)?,
                cover: Some(text(3)?).filter(|id| !id.is_empty()).map(|id| format!("al-{id}")),
                plays: row.get(4)?,
            };
            let plays = copy.plays;
            found
                .entry((key(&copy.artist), key(&copy.title)))
                .and_modify(|known| known.plays += plays)
                .or_insert(copy);
        }
        Ok(found)
    }

    fn page(&self, name: &str, what: &str, span: &str, extra: &str) -> Option<Value> {
        let slot = format!("user:{what}:{span}:{name}");
        let kept = match self.kept.get(&slot) {
            Some(Slot::Page { at, payload }) if now() - at < LISTENER_AGE => return payload,
            Some(Slot::Page { payload, .. }) => payload,
            _ => None,
        };
        std::thread::sleep(self.between_calls);
        let address = format!("{API}/stats/user/{}/{what}?range={span}{extra}", quoted(name));
        let mut answer = (self.fetch)(&address);
        if answer.as_ref().is_err_and(|failed| failed.status == Some(TOO_FAST)) {
            std::thread::sleep(self.between_calls * 25);
            answer = (self.fetch)(&address);
        }
        let payload = match answer {
            Ok(mut answer) => Some(answer["payload"].take()).filter(|payload| !payload.is_null()),
            Err(failed) if failed.status.is_some() => None,
            Err(_) => return kept,
        };
        self.kept.put(
            slot,
            Slot::Page {
                at: now(),
                payload: payload.clone(),
            },
        );
        payload
    }
}

fn quoted(name: &str) -> String {
    percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn guest(listener: &Listener, alias: &str, me: &BTreeMap<String, f64>, my_spelling: &HashMap<String, &str>) -> Value {
    let artists = &listener.artists;
    let total: i64 = artists.iter().map(|(_, plays)| plays).sum();
    let share = |plays: i64| plays as f64 / total as f64;
    let mut shared: Vec<(f64, &str, i64)> = artists
        .iter()
        .filter_map(|(name, plays)| {
            let name = key(name);
            let mine = me.get(&name)?;
            Some((mine.min(share(*plays)), *my_spelling.get(&name)?, *plays))
        })
        .collect();
    shared.sort_by(|a, b| b.0.total_cmp(&a.0));
    let shared: Vec<Value> = shared
        .into_iter()
        .take(12)
        .map(|(_, name, listens)| json!({"name": name, "listens": listens}))
        .collect();
    json!({"alias": alias, "similarity": rounded(listener.likeness, 3), "listens": total,
        "artists": listener.artist_count, "topArtist": artists[0].0, "topShare": rounded(share(artists[0].1), 3),
        "shared": shared})
}

#[cfg(test)]
mod tests;
