//! The opinions kept, shared and asked about. (Swift: `OpinionStore`, `OpinionClient`.)
//!
//! `opinions.json` beside the app's data, as Swift wrote it: `{"events":[..],"unsent":[..],
//! "seq":..,"rated":[..],"ratedAt":<since 2001>}`. Events go to the sonic service under this
//! install's taste device, and the other devices' come back from it; the server's stars are
//! read every half hour as anchors.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use music_core::download_catalog::SwiftDate;
use music_core::models::Song;

use crate::app::{App, Event as AppEvent};
use crate::opinions::{self, About, Event, Item, Ledger, Listening, Outcome, Ranking, Score, Source, Subject, Summary};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RatedItem {
    pub about: About,
    pub id: String,
    pub stars: i64,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(rename = "albumID", default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(rename = "artistID", default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
}

impl RatedItem {
    pub fn item(&self) -> Item {
        Item {
            about: self.about,
            id: self.id.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            album_id: self.album_id.clone(),
            artist_id: self.artist_id.clone(),
            cover_art: self.cover_art.clone(),
            duration: self.duration,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Saved {
    events: Vec<Event>,
    unsent: Vec<String>,
    seq: i64,
    rated: Vec<RatedItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rated_at: Option<SwiftDate>,
}

#[derive(Default)]
struct State {
    events: Vec<Event>,
    unsent: HashSet<String>,
    seq: i64,
    rated: Vec<RatedItem>,
    rated_at: Option<SwiftDate>,
    listening: HashMap<Subject, Listening>,
    heard: HashMap<Subject, Item>,
    listened_at: Option<std::time::Instant>,
    listened_from: (usize, usize),
}

/// What the screens read, rebuilt after each change.
#[derive(Default)]
pub struct Built {
    pub ledger: Ledger,
    pub ranking: Ranking,
    pub stars: HashMap<Subject, (i64, Item)>,
    pub heard: HashMap<Subject, Item>,
}

pub struct OpinionStore {
    state: Mutex<State>,
    built: RwLock<Arc<Built>>,
    pub generation: AtomicU64,
    loaded: AtomicBool,
    syncing: AtomicBool,
    syncs_again: AtomicBool,
    saves: AtomicU64,
    syncs: AtomicU64,
}

impl Default for OpinionStore {
    fn default() -> Self {
        OpinionStore {
            state: Mutex::new(State {
                listened_from: (usize::MAX, usize::MAX),
                ..Default::default()
            }),
            built: RwLock::new(Arc::new(Built::default())),
            generation: AtomicU64::new(0),
            loaded: AtomicBool::new(false),
            syncing: AtomicBool::new(false),
            syncs_again: AtomicBool::new(false),
            saves: AtomicU64::new(0),
            syncs: AtomicU64::new(0),
        }
    }
}

/// A CSV field: quoted when it holds a comma, a quote or a line break.
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn path(app: &App) -> std::path::PathBuf {
    app.paths.root.join("opinions.json")
}

/// This install's name among the devices sharing plays, skips and opinions.
pub fn taste_device(app: &App) -> String {
    if let Some(saved) = app.settings.string("taste.device") {
        return saved;
    }
    let device = uuid::Uuid::new_v4().to_string().to_uppercase();
    app.settings.set("taste.device", device.clone());
    device
}

impl OpinionStore {
    /// Reads the saved log, at launch; what was made meanwhile is kept.
    pub fn start(app: &Arc<App>) {
        let me = &app.opinions;
        if let Some(saved) = std::fs::read(path(app))
            .ok()
            .and_then(|d| serde_json::from_slice::<Saved>(&d).ok())
        {
            let mut s = me.state.lock().unwrap();
            let known: HashSet<String> = saved.events.iter().map(|e| e.id.clone()).collect();
            let meanwhile: Vec<Event> = s.events.drain(..).filter(|e| !known.contains(&e.id)).collect();
            s.events = saved.events;
            s.events.extend(meanwhile);
            s.unsent.extend(saved.unsent);
            s.seq = saved.seq;
            s.rated = saved.rated;
            s.rated_at = saved.rated_at;
        }
        me.loaded.store(true, Ordering::SeqCst);
        me.rebuild(app);
        Self::sync_soon(app);
    }

    pub fn built(&self) -> Arc<Built> {
        self.built.read().unwrap().clone()
    }

    fn rebuild(&self, app: &App) {
        let s = self.state.lock().unwrap();
        let ledger = Ledger::new(&s.events);
        let mut stars: HashMap<Subject, (i64, Item)> = HashMap::new();
        for entry in &s.rated {
            let item = entry.item();
            let subject = item.subject();
            if entry.stars > stars.get(&subject).map(|x| x.0).unwrap_or(0) {
                stars.insert(subject, (entry.stars, item));
            }
        }
        let mut anchors: HashMap<Subject, (f64, f64)> = HashMap::new();
        for (subject, (count, _)) in &stars {
            if subject.about == About::Song
                && let Some(guess) = opinions::guess_from_stars(*count)
            {
                anchors.insert(subject.clone(), (guess, 1.0));
            }
        }
        for (subject, given) in &ledger.scores {
            if subject.about == About::Song {
                anchors.insert(subject.clone(), (given.value, 3.0));
            }
        }
        let ranking = Ranking::new(&ledger.picks, &anchors, &s.listening);
        let heard = s.heard.clone();
        drop(s);
        *self.built.write().unwrap() = Arc::new(Built {
            ledger,
            ranking,
            stars,
            heard,
        });
        self.generation.fetch_add(1, Ordering::SeqCst);
        app.emit(AppEvent::Opinions);
    }

    pub fn score_of_song(&self, app: &App, song: &Song) -> Option<Score> {
        self.score_of(app, &Item::song(song), song.user_rating.unwrap_or(0))
    }

    pub fn score_of(&self, app: &App, item: &Item, server_stars: i64) -> Option<Score> {
        let b = self.built();
        let subject = item.subject();
        let listed = b.stars.get(&subject).map(|x| x.0).unwrap_or(0);
        let old = app.user_state.rating_of(&item.id, Some(listed.max(server_stars)));
        opinions::score_of(&subject, &b.ledger, &b.ranking, old)
    }

    pub fn given(&self, item: &Item) -> Option<f64> {
        self.built().ledger.scores.get(&item.subject()).map(|g| g.value)
    }

    pub fn note(&self, item: &Item) -> Option<String> {
        self.built().ledger.notes.get(&item.subject()).map(|n| n.text.clone())
    }

    pub fn entry(&self, item: &Item) -> Option<opinions::Entry> {
        self.built().ranking.entry(&item.subject()).cloned()
    }

    pub fn summary(&self) -> Summary {
        let b = self.built();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        opinions::summary(&b.ledger, &b.ranking, &b.stars, &b.heard, now, 25)
    }

    pub fn ranked(&self) -> Vec<(Item, opinions::Entry)> {
        let b = self.built();
        b.ranking
            .order
            .iter()
            .filter_map(|s| Some((b.ledger.items.get(s)?.clone(), b.ranking.entry(s)?.clone())))
            .collect()
    }

    /// A score out of ten, or none; the stars follow on the server.
    pub fn set_score(app: &Arc<App>, value: Option<f64>, item: &Item) {
        Self::record(app, Event::score(value, item));
        let stars = value.map(opinions::stars_for).unwrap_or(0);
        match item.about {
            About::Song => crate::user_state::UserStateStore::set_song_rating(app, &item.as_song(), stars, -1),
            About::Album | About::Artist => crate::user_state::UserStateStore::set_rating_id(app, &item.id, stars, -1),
        }
        let line = value
            .map(|v| format!("scored {} ({stars} stars)", opinions::text(v)))
            .unwrap_or_else(|| "score taken back".into());
        app.log("opinions", &format!("{} {}: {line}", item.about.raw(), item.id));
    }

    pub fn set_note(app: &Arc<App>, text: &str, item: &Item) {
        let text = text.trim();
        if text == app.opinions.note(item).unwrap_or_default() {
            return;
        }
        Self::record(app, Event::note(text, item));
        app.log(
            "opinions",
            &format!(
                "{} {}: note {}",
                item.about.raw(),
                item.id,
                if text.is_empty() {
                    "taken back".into()
                } else {
                    format!("of {} characters", text.chars().count())
                }
            ),
        );
    }

    pub fn pick(app: &Arc<App>, a: &Item, b: &Item, result: Outcome, from: Source) -> String {
        let event = Event::pick(a, b, result, Some(from));
        let id = event.id.clone();
        Self::record(app, event);
        id
    }

    pub fn unpick(app: &Arc<App>, id: &str) {
        Self::record(app, Event::unpick(id));
    }

    fn record(app: &Arc<App>, event: Event) {
        let own_word = matches!(event.kind, opinions::Kind::Score | opinions::Kind::Note);
        {
            let mut s = app.opinions.state.lock().unwrap();
            s.unsent.insert(event.id.clone());
            s.events.push(event);
        }
        app.opinions.rebuild(app);
        if own_word {
            // A score or a note: on disk now and sent now. After two seconds' wait for the
            // save and three for the send, one given just before the app closed was lost.
            Self::save_now(app);
            let app = app.clone();
            let runtime = app.runtime.handle().clone();
            runtime.spawn(async move { Self::sync(&app, false).await });
        } else {
            Self::schedule_save(app);
            Self::sync_soon(app);
        }
    }

    /// Every score given, the latest of each song, album and artist, newest first.
    pub fn given_scores(&self) -> Vec<opinions::Given> {
        let mut given: Vec<opinions::Given> = self.built().ledger.scores.values().cloned().collect();
        given.sort_by(|a, b| b.at.total_cmp(&a.at));
        given
    }

    /// Every note left, newest first.
    pub fn given_notes(&self) -> Vec<opinions::Note> {
        let mut notes: Vec<opinions::Note> = self.built().ledger.notes.values().cloned().collect();
        notes.sort_by(|a, b| b.at.total_cmp(&a.at));
        notes
    }

    /// Everything said of `subject`, oldest first: every score or note, those changed and
    /// taken back too. The log keeps them all, so a change never loses what it replaced.
    pub fn said(&self, kind: opinions::Kind, subject: &opinions::Subject) -> Vec<Event> {
        let s = self.state.lock().unwrap();
        let mut said: Vec<Event> = s
            .events
            .iter()
            .filter(|e| e.kind == kind && e.item.as_ref().is_some_and(|i| &i.subject() == subject))
            .cloned()
            .collect();
        said.sort_by(|a, b| a.at.total_cmp(&b.at));
        said
    }

    /// The scores and notes as CSV, one line for each thing, newest first.
    pub fn export_csv(&self) -> String {
        let built = self.built();
        let ledger = &built.ledger;
        let mut subjects: Vec<&opinions::Subject> = ledger.scores.keys().chain(ledger.notes.keys()).collect();
        subjects.sort_by_key(|subject| (subject.about.raw(), subject.key.clone()));
        subjects.dedup();
        let mut rows: Vec<(f64, String)> = subjects
            .into_iter()
            .filter_map(|subject| {
                let given = ledger.scores.get(subject);
                let note = ledger.notes.get(subject);
                let item = given.map(|g| &g.item).or(note.map(|n| &n.item))?;
                let at = given.map_or(0.0, |g| g.at).max(note.map_or(0.0, |n| n.at));
                let date = chrono::DateTime::from_timestamp(at as i64, 0)
                    .map(|d| d.to_rfc3339())
                    .unwrap_or_default();
                let fields = [
                    item.about.raw().to_string(),
                    item.title.clone(),
                    item.artist.clone().unwrap_or_default(),
                    item.album.clone().unwrap_or_default(),
                    given.map(|g| opinions::text(g.value)).unwrap_or_default(),
                    note.map(|n| n.text.clone()).unwrap_or_default(),
                    date,
                ];
                Some((at, fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(",")))
            })
            .collect();
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out = String::from("kind,title,artist,album,score,note,date\n");
        for (_, row) in rows {
            out.push_str(&row);
            out.push('\n');
        }
        out
    }

    /// The songs Rank Songs asks about.
    pub fn pool(&self, app: &App, source: Source, songs: &[Song]) -> Vec<Item> {
        match source {
            Source::Close => {
                let b = self.built();
                let mut items: Vec<Item> = b
                    .ledger
                    .items
                    .values()
                    .filter(|i| i.about == About::Song)
                    .cloned()
                    .collect();
                items.extend(b.stars.values().map(|x| x.1.clone()).filter(|i| i.about == About::Song));
                items.extend(b.heard.values().cloned());
                items
            }
            Source::Played => most_played(app, 300),
            Source::Album | Source::Artist | Source::Queue => songs.iter().map(Item::song).collect(),
        }
    }

    pub fn next_pair(&self, app: &App, pool: &[Item], first: Option<&Item>) -> Option<(Item, Item)> {
        let mut scores = HashMap::new();
        for item in pool {
            if let Some(score) = self.score_of(app, item, 0) {
                scores.insert(item.subject(), score.value);
            }
        }
        let b = self.built();
        let mut random = || rand::Rng::random::<f64>(&mut rand::rng());
        opinions::pair(pool, first, &b.ranking, &scores, &b.ledger.picks, &mut random)
    }

    fn schedule_save(app: &Arc<App>) {
        let ticket = app.opinions.saves.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if app.opinions.saves.load(Ordering::SeqCst) != ticket || !app.opinions.loaded.load(Ordering::SeqCst) {
                return;
            }
            Self::write(&app);
        });
    }

    /// Written now, on the caller's thread; one still waiting is not needed after it.
    fn save_now(app: &Arc<App>) {
        if !app.opinions.loaded.load(Ordering::SeqCst) {
            // Before the file is read, a save would write it without what it holds.
            Self::schedule_save(app);
            return;
        }
        app.opinions.saves.fetch_add(1, Ordering::SeqCst);
        Self::write(app);
    }

    fn write(app: &App) {
        let saved = {
            let s = app.opinions.state.lock().unwrap();
            Saved {
                events: s.events.clone(),
                unsent: s.unsent.iter().cloned().collect(),
                seq: s.seq,
                rated: s.rated.clone(),
                rated_at: s.rated_at,
            }
        };
        if let Ok(data) = serde_json::to_vec(&saved) {
            let p = path(app);
            let temporary = p.with_extension("json.new");
            if std::fs::write(&temporary, data).is_ok() {
                let _ = std::fs::rename(&temporary, &p);
            }
        }
    }

    pub fn sync_soon(app: &Arc<App>) {
        let ticket = app.opinions.syncs.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if app.opinions.syncs.load(Ordering::SeqCst) == ticket {
                Self::sync(&app, false).await;
            }
        });
    }

    /// Sends what this device made, takes in the others', and now and then the stars.
    pub async fn sync(app: &Arc<App>, read_rated: bool) {
        app.opinions.read_listening(app).await;
        let me = &app.opinions;
        if !me.loaded.load(Ordering::SeqCst) || app.is_server_unreachable() || app.phase() != crate::app::Phase::Ready {
            return;
        }
        if me.syncing.swap(true, Ordering::SeqCst) {
            me.syncs_again.store(true, Ordering::SeqCst);
            return;
        }
        let client = app.sonic.client(app);
        let device = taste_device(app);
        let outgoing: Vec<Event> = {
            let s = me.state.lock().unwrap();
            s.events.iter().filter(|e| s.unsent.contains(&e.id)).cloned().collect()
        };
        // A test copy never writes to the server: kept unsent, as Swift's guard keeps it.
        if !outgoing.is_empty() && !music_core::models::test_copy::is_on() {
            let mut sent = true;
            for chunk in outgoing.chunks(1000) {
                #[derive(Serialize)]
                struct Batch<'a> {
                    device: &'a str,
                    events: &'a [Event],
                }
                match client
                    .post(
                        "v1/opinions",
                        &Batch {
                            device: &device,
                            events: chunk,
                        },
                        std::time::Duration::from_secs(30),
                    )
                    .await
                {
                    Ok((_, status)) if (200..300).contains(&status) => {}
                    Ok((_, status)) => {
                        app.log(
                            "opinions",
                            &format!("could not send {}: the service replied {status}", outgoing.len()),
                        );
                        sent = false;
                        break;
                    }
                    Err(e) => {
                        app.log("opinions", &format!("could not send {}: {e}", outgoing.len()));
                        sent = false;
                        break;
                    }
                }
            }
            if sent {
                let mut s = me.state.lock().unwrap();
                for e in &outgoing {
                    s.unsent.remove(&e.id);
                }
                drop(s);
                Self::schedule_save(app);
            }
        }
        let mut incoming: Vec<Event> = Vec::new();
        loop {
            let since = me.state.lock().unwrap().seq;
            #[derive(Deserialize)]
            struct Page {
                events: Vec<serde_json::Value>,
                seq: i64,
            }
            match client
                .get_if_present::<Page>(
                    "v1/opinions",
                    &[("device".into(), device.clone()), ("since".into(), since.to_string())],
                    std::time::Duration::from_secs(30),
                )
                .await
            {
                Ok(Some(page)) => {
                    let advanced = page.seq > since;
                    let empty = page.events.is_empty();
                    incoming.extend(
                        page.events
                            .into_iter()
                            .filter_map(|v| serde_json::from_value::<Event>(v).ok()),
                    );
                    me.state.lock().unwrap().seq = page.seq;
                    if empty || !advanced {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    app.log("opinions", &format!("could not read the other devices': {e}"));
                    break;
                }
            }
        }
        let fresh: Vec<Event> = {
            let s = me.state.lock().unwrap();
            let known: HashSet<&str> = s.events.iter().map(|e| e.id.as_str()).collect();
            incoming
                .into_iter()
                .filter(|e| !known.contains(e.id.as_str()))
                .collect()
        };
        let stale = me
            .state
            .lock()
            .unwrap()
            .rated_at
            .is_none_or(|at| SwiftDate::now().0 - at.0 > 1800.0);
        let mut read_stars = false;
        if read_rated || stale {
            #[derive(Deserialize)]
            struct Rated {
                items: Vec<serde_json::Value>,
            }
            let user = app.username().unwrap_or_default();
            match client
                .get_if_present::<Rated>(
                    "v1/opinions/rated",
                    &[("user".into(), user)],
                    std::time::Duration::from_secs(30),
                )
                .await
            {
                Ok(list) => {
                    let mut s = me.state.lock().unwrap();
                    s.rated = list
                        .map(|l| {
                            l.items
                                .into_iter()
                                .filter_map(|v| serde_json::from_value::<RatedItem>(v).ok())
                                .collect()
                        })
                        .unwrap_or_default();
                    s.rated_at = Some(SwiftDate::now());
                    read_stars = true;
                }
                Err(e) => app.log("opinions", &format!("could not read what has stars: {e}")),
            }
        }
        let took_in = !fresh.is_empty();
        if took_in {
            let count = fresh.len();
            me.state.lock().unwrap().events.extend(fresh);
            app.log("opinions", &format!("took in {count} from other devices"));
        }
        if took_in || read_stars {
            me.rebuild(app);
        }
        Self::schedule_save(app);
        me.syncing.store(false, Ordering::SeqCst);
        if me.syncs_again.swap(false, Ordering::SeqCst) {
            Self::sync_soon(app);
        }
    }

    /// How much each song was heard and skipped this past year, faded by age: where the
    /// ranking starts a song before it is picked. Read again after fifteen minutes or a
    /// change in the logs.
    async fn read_listening(&self, app: &Arc<App>) {
        if !self.loaded.load(Ordering::SeqCst) {
            return;
        }
        let skips: Vec<crate::skip::Skip> = app.skips.lock().unwrap().skips().to_vec();
        let plays_count = app.history.count();
        {
            let s = self.state.lock().unwrap();
            if s.listened_from == (plays_count, skips.len())
                && s.listened_at.is_some_and(|at| at.elapsed().as_secs() < 900)
            {
                return;
            }
        }
        let history = app.history.clone();
        let (heard, items) = tokio::task::spawn_blocking(move || {
            history.wait_loaded();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let cutoff = now - 365.0 * 86_400.0;
            let mut heard: HashMap<Subject, Listening> = HashMap::new();
            let mut latest: HashMap<Subject, crate::history::Play> = HashMap::new();
            for play in history.plays().iter().filter(|p| p.unix() > cutoff) {
                let subject = Subject {
                    about: About::Song,
                    key: crate::mix::identity(&play.title, Some(&play.artist)),
                };
                heard.entry(subject.clone()).or_default().plays += opinions::listening_weight(play.unix(), now);
                if !play.song_id.is_empty() && latest.get(&subject).is_none_or(|l| play.unix() > l.unix()) {
                    latest.insert(subject, play.clone());
                }
            }
            for skip in skips.iter() {
                let at = skip.at.0 + music_core::download_catalog::REFERENCE_OFFSET;
                if at <= cutoff {
                    continue;
                }
                let subject = Subject {
                    about: About::Song,
                    key: crate::mix::identity(&skip.title, Some(&skip.artist)),
                };
                heard.entry(subject).or_default().skips += opinions::listening_weight(at, now);
            }
            let mut items = HashMap::new();
            for (subject, play) in latest {
                if heard.get(&subject).map(|h| h.plays).unwrap_or(0.0) >= opinions::HEARD_LATELY {
                    items.insert(
                        subject,
                        Item {
                            about: About::Song,
                            id: play.song_id.clone(),
                            title: play.title.clone(),
                            artist: Some(play.artist.clone()),
                            album: Some(play.album.clone()),
                            album_id: play.album_id.clone(),
                            artist_id: play.artist_id.clone(),
                            cover_art: play.cover_art.clone(),
                            duration: (play.duration > 0).then_some(play.duration),
                        },
                    );
                }
            }
            (heard, items)
        })
        .await
        .unwrap_or_default();
        {
            let mut s = self.state.lock().unwrap();
            s.listened_from = (plays_count, app.skips.lock().unwrap().skips().len());
            s.listened_at = Some(std::time::Instant::now());
            s.listening = heard;
            s.heard = items;
        }
        self.rebuild(app);
    }
}

fn most_played(app: &App, limit: usize) -> Vec<Item> {
    let plays = app.history.plays();
    let mut counts: HashMap<String, (usize, crate::history::Play)> = HashMap::new();
    for play in plays.iter().filter(|p| !p.song_id.is_empty()) {
        let key = crate::mix::identity(&play.title, Some(&play.artist));
        let e = counts.entry(key).or_insert((0, play.clone()));
        e.0 += 1;
    }
    let mut ranked: Vec<(usize, crate::history::Play)> = counts.into_values().collect();
    ranked.sort_by_key(|item| std::cmp::Reverse(item.0));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, play)| Item {
            about: About::Song,
            id: play.song_id.clone(),
            title: play.title.clone(),
            artist: Some(play.artist.clone()),
            album: Some(play.album.clone()),
            album_id: play.album_id.clone(),
            artist_id: play.artist_id.clone(),
            cover_art: play.cover_art.clone(),
            duration: (play.duration > 0).then_some(play.duration),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_core::paths::Paths;
    use music_core::settings::Settings;

    fn app() -> Arc<App> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "music-opinion-store-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let app = App::with(Paths::new(Some(dir), None), Settings::memory());
        for _ in 0..100 {
            if app.opinions.loaded.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.opinions.loaded.store(true, Ordering::SeqCst);
        app
    }

    fn item() -> Item {
        Item::song(&Song {
            id: "a".into(),
            title: "Song A".into(),
            artist: Some("Test Artist".into()),
            ..Default::default()
        })
    }

    #[test]
    fn a_score_is_on_disk_the_moment_it_is_given() {
        let app = app();
        OpinionStore::set_score(&app, Some(8.5), &item());
        let saved: Saved = serde_json::from_slice(&std::fs::read(path(&app)).expect("written at once")).unwrap();
        assert!(
            saved
                .events
                .iter()
                .any(|e| e.kind == opinions::Kind::Score && e.score == Some(8.5))
        );
        assert!(saved.unsent.len() == 1, "and waiting to be sent");
    }

    #[test]
    fn a_changed_score_keeps_what_it_was_and_notes_are_listed() {
        let app = app();
        OpinionStore::set_score(&app, Some(7.0), &item());
        OpinionStore::set_score(&app, Some(8.0), &item());
        OpinionStore::set_note(&app, "Good, with a comma", &item());
        let given = app.opinions.given_scores();
        assert_eq!(given.len(), 1);
        assert_eq!(given[0].value, 8.0);
        let said = app.opinions.said(opinions::Kind::Score, &item().subject());
        assert_eq!(
            said.iter().map(|e| e.score).collect::<Vec<_>>(),
            vec![Some(7.0), Some(8.0)]
        );
        assert_eq!(app.opinions.given_notes()[0].text, "Good, with a comma");
        let csv = app.opinions.export_csv();
        assert!(csv.starts_with("kind,title,artist,album,score,note,date\n"));
        assert!(csv.contains("song,Song A,Test Artist,,8.0,\"Good, with a comma\","));
    }
}
