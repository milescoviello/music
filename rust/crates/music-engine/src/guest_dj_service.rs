use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rand::seq::SliceRandom;

use music_core::models::Song;
use music_core::settings::Settings;

use crate::app::{App, Event};
use crate::guest_dj::{self, GuestDJ};

mod keys {
    pub const DJ: &str = "guestDJ.mode";
    pub const GENERATED: &str = "guestDJ.generated";
    pub const PROCESSED: &str = "guestDJ.processed";
}

pub fn chosen(settings: &Settings) -> Option<GuestDJ> {
    settings.string(keys::DJ).as_deref().and_then(GuestDJ::from_raw)
}

#[derive(Default)]
struct State {
    dj: Option<GuestDJ>,
    generated: HashSet<String>,
    processed: HashSet<String>,
    pool: Vec<Song>,
    pool_drawn: bool,
}

pub struct GuestDJService {
    settings: Settings,
    state: Mutex<State>,
    processing: AtomicBool,
    debounce: AtomicU64,
    /// A discography is a request per album.
    artist_songs: Mutex<HashMap<String, Vec<Song>>>,
}

struct Moment {
    current: Song,
    next: Option<Song>,
    point: usize,
    tracks: Vec<Song>,
}

impl GuestDJService {
    pub fn new(settings: &Settings) -> GuestDJService {
        let state = State {
            dj: chosen(settings),
            generated: settings
                .strings(keys::GENERATED)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            processed: settings
                .strings(keys::PROCESSED)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            ..Default::default()
        };
        GuestDJService {
            settings: settings.clone(),
            state: Mutex::new(state),
            processing: AtomicBool::new(false),
            debounce: AtomicU64::new(0),
            artist_songs: Mutex::new(HashMap::new()),
        }
    }

    pub fn dj(&self) -> Option<GuestDJ> {
        self.state.lock().unwrap().dj
    }

    pub fn is_pick(&self, song_id: &str) -> bool {
        self.state.lock().unwrap().generated.contains(song_id)
    }

    pub fn generated(&self) -> HashSet<String> {
        self.state.lock().unwrap().generated.clone()
    }

    pub fn set_dj(app: &Arc<App>, new: Option<GuestDJ>) {
        let me = &app.guest_dj;
        let (former, outgoing) = {
            let mut state = me.state.lock().unwrap();
            if state.dj == new {
                return;
            }
            (
                std::mem::replace(&mut state.dj, new),
                std::mem::take(&mut state.generated),
            )
        };
        match new {
            Some(dj) => me.settings.set(keys::DJ, dj.raw()),
            None => me.settings.remove(keys::DJ),
        }
        app.log("guest dj", &format!("now {}", new.map(|d| d.name()).unwrap_or("none")));
        if !outgoing.is_empty() {
            app.engine_send(move |e| e.playback.remove_upcoming(&outgoing));
        }
        if former == Some(GuestDJ::Flow) || new == Some(GuestDJ::Flow) {
            app.engine_send(|e| e.playback.flow_switched());
        }
        me.reset();
        app.emit(Event::GuestDJ);
        Self::queue_changed(app);
    }

    /// Not where the app runs its own DJ: with two, each took the other's picks for the listener's and
    /// kept adding until both pools ran out.
    pub fn runs_here(app: &App) -> bool {
        !app.play_hooks
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|h| h.has_guest_dj())
    }

    pub fn queue_replaced(app: &App) {
        if Self::runs_here(app) {
            app.guest_dj.reset();
        }
    }

    fn reset(&self) {
        let mut state = self.state.lock().unwrap();
        state.generated.clear();
        state.processed.clear();
        state.pool.clear();
        state.pool_drawn = false;
        self.save(&state);
    }

    fn save(&self, state: &State) {
        let mut generated: Vec<String> = state.generated.iter().cloned().collect();
        let mut processed: Vec<String> = state.processed.iter().cloned().collect();
        generated.sort();
        processed.sort();
        self.settings.set_strings(keys::GENERATED, &generated);
        self.settings.set_strings(keys::PROCESSED, &processed);
    }

    pub fn queue_changed(app: &Arc<App>) {
        if app.guest_dj.dj().is_none() || !Self::runs_here(app) {
            return;
        }
        let ticket = app.guest_dj.debounce.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        app.runtime.spawn({
            let app = app.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                if app.guest_dj.debounce.load(Ordering::SeqCst) == ticket {
                    Self::process(&app).await;
                }
            }
        });
    }

    async fn moment(app: &Arc<App>, dj: GuestDJ) -> Option<Moment> {
        let (generated, processed) = {
            let state = app.guest_dj.state.lock().unwrap();
            (state.generated.clone(), state.processed.clone())
        };
        app.engine_ask(move |e| {
            let queue = e.playback.queue();
            let current = queue.current()?.clone();
            let point = guest_dj::insertion_point(dj, queue, &generated, &processed)?;
            Some(Moment {
                current,
                next: queue.upcoming(1).into_iter().next(),
                point,
                tracks: queue.tracks.clone(),
            })
        })
        .await
        .flatten()
    }

    async fn process(app: &Arc<App>) {
        let me = &app.guest_dj;
        let Some(dj) = me.dj() else { return };
        if me.processing.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(moment) = Self::moment(app, dj).await {
            let picks = Self::pick(app, dj, &moment).await;
            Self::insert(app, dj, moment, picks).await;
        }
        me.processing.store(false, Ordering::SeqCst);
    }

    async fn insert(app: &Arc<App>, dj: GuestDJ, moment: Moment, picks: Vec<Song>) {
        let title = moment.current.title.clone();
        let for_engine = app.clone();
        let inserted = app
            .engine_ask(move |e| {
                let me = &for_engine.guest_dj;
                {
                    let mut state = me.state.lock().unwrap();
                    let queue = e.playback.queue();
                    let same = state.dj == Some(dj)
                        && queue.current().map(|s| s.id.as_str()) == Some(moment.current.id.as_str())
                        && guest_dj::insertion_point(dj, queue, &state.generated, &state.processed)
                            == Some(moment.point);
                    if !same {
                        return None;
                    }
                    state.processed.insert(moment.current.id.clone());
                    state.generated.extend(picks.iter().map(|s| s.id.clone()));
                    let done = dj.keeps_the_next_two() && state.pool_drawn && state.pool.is_empty() && picks.is_empty();
                    if done {
                        state.dj = None;
                        me.settings.remove(keys::DJ);
                    }
                    me.save(&state);
                }
                // The state is let go first: the insert tells the DJ the queue changed.
                let count = picks.len();
                if count > 0 {
                    e.playback.insert_picks(picks, moment.point);
                }
                Some(count)
            })
            .await
            .flatten();
        if let Some(count) = inserted {
            if count > 0 {
                app.log("guest dj", &format!("{} added {} after “{}”", dj.name(), count, title));
            }
            app.emit(Event::GuestDJ);
        }
    }

    async fn pick(app: &Arc<App>, dj: GuestDJ, moment: &Moment) -> Vec<Song> {
        let me = &app.guest_dj;
        let client = app.tasks_client();
        let current = &moment.current;
        let filter = |songs: &[Song]| {
            let generated: Vec<String> = me.state.lock().unwrap().generated.iter().cloned().collect();
            guest_dj::filter(songs, &moment.tracks, &generated)
        };
        match dj {
            GuestDJ::Gemini => {
                // Plexamp's own query: the ten nearest by other artists within 0.175.
                if let Some(twins) = app.sonic.similar_songs(app, current, 10, true, Some(0.175)).await
                    && let Some(twin) = filter(&scoped(app, twins).await).into_iter().next()
                {
                    return vec![twin];
                }
                let similar = scoped(app, client.similar_songs(&current.id, 20).await.unwrap_or_default()).await;
                let others: Vec<Song> = similar
                    .into_iter()
                    .filter(|s| s.primary_artist_id() != current.primary_artist_id())
                    .collect();
                filter(&others).into_iter().take(1).collect()
            }
            GuestDJ::Twofer => {
                let Some(artist) = current.primary_artist_id() else {
                    return Vec::new();
                };
                let mut theirs: Vec<Song> = scoped(app, Self::songs_by_artist(app, artist).await)
                    .await
                    .into_iter()
                    .filter(|s| s.id != current.id)
                    .collect();
                theirs.shuffle(&mut rand::rng());
                filter(&theirs).into_iter().take(1).collect()
            }
            GuestDJ::Stretch => {
                let Some(next) = &moment.next else {
                    return Vec::new();
                };
                // Plexamp's: three steps at random of a short path from this track to the next, in order.
                if let Some(path) = app.sonic.path(app, current, next, 8).await {
                    let steps = filter(&scoped(app, path).await);
                    if !steps.is_empty() {
                        let mut shuffled = steps.clone();
                        shuffled.shuffle(&mut rand::rng());
                        let chosen: HashSet<String> =
                            shuffled.into_iter().take(dj.insert_count()).map(|s| s.id).collect();
                        return steps.into_iter().filter(|s| chosen.contains(&s.id)).collect();
                    }
                }
                let (from, to) = tokio::join!(
                    client.similar_songs(&current.id, 20),
                    client.similar_songs(&next.id, 20)
                );
                let outgoing = filter(&scoped(app, from.unwrap_or_default()).await);
                let incoming = filter(&scoped(app, to.unwrap_or_default()).await);
                guest_dj::bridge(&outgoing, &incoming, dj.insert_count())
            }
            GuestDJ::Flow => Vec::new(),
            GuestDJ::Freeze | GuestDJ::Contempo | GuestDJ::Groupie => {
                let drawn = me.state.lock().unwrap().pool_drawn;
                if !drawn {
                    let Some(pool) = Self::draw_pool(app, dj, current).await else {
                        return Vec::new();
                    };
                    let pool = filter(&scoped(app, pool).await);
                    let mut state = me.state.lock().unwrap();
                    state.pool = pool;
                    state.pool_drawn = true;
                }
                let pool = me.state.lock().unwrap().pool.clone();
                let mut pool = filter(&pool);
                let taken: Vec<Song> = pool.drain(..pool.len().min(dj.insert_count())).collect();
                me.state.lock().unwrap().pool = pool;
                taken
            }
        }
    }

    async fn draw_pool(app: &Arc<App>, dj: GuestDJ, seed: &Song) -> Option<Vec<Song>> {
        let client = app.tasks_client();
        let scope = app.library_scope();
        match dj {
            GuestDJ::Freeze => {
                if let Some(sonic) = app
                    .sonic
                    .radio(app, std::slice::from_ref(&seed.id), &[], dj.pool_size(), false)
                    .await
                {
                    return Some(sonic);
                }
                Some(
                    client
                        .similar_songs(&seed.id, dj.pool_size() as i64)
                        .await
                        .unwrap_or_default(),
                )
            }
            GuestDJ::Contempo => {
                let year = seed.year.filter(|y| *y > 0)?;
                Some(
                    client
                        .random_songs(dj.pool_size() as i64, None, Some(year - 2), Some(year + 2), &scope)
                        .await
                        .unwrap_or_default(),
                )
            }
            GuestDJ::Groupie => {
                let artist = seed.primary_artist_id()?;
                let mut songs: Vec<Song> = Self::songs_by_artist(app, artist)
                    .await
                    .into_iter()
                    .filter(|s| s.id != seed.id)
                    .collect();
                songs.shuffle(&mut rand::rng());
                songs.truncate(dj.pool_size());
                Some(songs)
            }
            GuestDJ::Stretch | GuestDJ::Gemini | GuestDJ::Twofer | GuestDJ::Flow => None,
        }
    }

    async fn songs_by_artist(app: &Arc<App>, id: &str) -> Vec<Song> {
        if let Some(known) = app.guest_dj.artist_songs.lock().unwrap().get(id) {
            return known.clone();
        }
        let client = app.tasks_client();
        let fetched = client.artist_songs(id).await.unwrap_or_default();
        app.guest_dj
            .artist_songs
            .lock()
            .unwrap()
            .insert(id.to_string(), fetched.clone());
        fetched
    }
}

async fn scoped(app: &App, songs: Vec<Song>) -> Vec<Song> {
    crate::station_service::keeping(app, songs, &app.library_scope()).await
}
