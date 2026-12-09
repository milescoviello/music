//! Made for You: the day's mixes, built a few at a time from what is played, kept for the
//! day, and grown while one plays to its end. (Swift: `DailyMixes`.)
//!
//! Kept in the cache as `daily-mixes-2-<scope>`, `{"day":<start of day>,"scope":..,
//! "mixes":[..],"nextRecipe":..}`, as Swift kept it, so both apps show the same mixes on
//! a day.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

use music_core::cache::LibraryScope;
use music_core::download_catalog::{REFERENCE_OFFSET, SwiftDate};
use music_core::models::Song;
use music_core::subsonic::SubsonicClient;

use crate::app::{App, Event};
use crate::dates::Date;
use crate::mix::{self, Counted, DayRandom, Played, Sample};
use crate::station_service::{keeping, mix as radio_mix};

pub const MINIMUM_TRACKS: usize = 12;
pub const MAXIMUM_MIXES: usize = 40;
const EXTENSION_SIZE: usize = 50;
const FIRST_PAGE_SIZE: usize = 4;
const PAGE_SIZE: usize = 2;
const WHILE_LISTENING_TARGET: usize = 10;
const PLAYED_FOR_HEAVY: usize = 40;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mix {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub songs: Vec<Song>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_index: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_exhausted: Option<bool>,
}

impl Mix {
    pub fn covers(&self) -> Vec<String> {
        mix::covers(&self.songs, 4)
    }

    fn new(id: &str, title: &str, subtitle: &str, songs: Vec<Song>) -> Mix {
        Mix {
            id: id.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            songs,
            recipe_index: None,
            is_exhausted: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    day: SwiftDate,
    scope: String,
    mixes: Vec<Mix>,
    #[serde(default)]
    next_recipe: Option<i64>,
}

struct Context {
    samples: Vec<Sample>,
    artists: Vec<String>,
    genres: Vec<String>,
    recent: HashSet<String>,
    artist_candidates: Vec<Song>,
    played: Vec<Played>,
    affinity: HashMap<String, f64>,
}

#[derive(Default)]
struct Inner {
    mixes: Vec<Mix>,
    is_building: bool,
    building: bool,
    can_load_more: bool,
    built_day: Option<f64>,
    built_scope: Option<String>,
    generation: u64,
    context: Option<Arc<Context>>,
    requested_scope: Option<LibraryScope>,
    used: HashSet<String>,
    identities: HashSet<String>,
    next_recipe: i64,
    extending: bool,
}

pub struct DailyMixes {
    inner: Mutex<Inner>,
}

impl Default for DailyMixes {
    fn default() -> Self {
        DailyMixes {
            inner: Mutex::new(Inner {
                can_load_more: true,
                ..Default::default()
            }),
        }
    }
}

enum Recipe {
    Heavy,
    DeepCuts,
    NewToYou,
    Fresh,
    Genre(usize),
    ArtistRadio(usize),
    Decade(usize),
    UnheardGenre(usize),
}

fn recipe(index: i64) -> Recipe {
    match index {
        0 => Recipe::Heavy,
        1 => Recipe::Genre(0),
        2 => Recipe::DeepCuts,
        3 => Recipe::NewToYou,
        4 => Recipe::Genre(1),
        5 => Recipe::Fresh,
        _ => {
            let step = (index - 6) as usize;
            let round = step / 4;
            match step % 4 {
                0 => Recipe::ArtistRadio(round),
                1 => Recipe::Genre(2 + round),
                2 => Recipe::Decade(round),
                _ => Recipe::UnheardGenre(round),
            }
        }
    }
}

fn cache_key(scope_key: &str) -> String {
    format!("daily-mixes-2-{scope_key}")
}

/// The start of today, local, in seconds since 2001 (Swift's `startOfDay`).
fn today() -> f64 {
    use chrono::TimeZone;
    let midnight = chrono::Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap();
    let unix = chrono::Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|d| d.timestamp())
        .unwrap_or(0) as f64;
    unix - REFERENCE_OFFSET
}

fn api(app: &App) -> SubsonicClient {
    let client = app.client.read().unwrap();
    client.clone_for_tasks()
}

async fn songs_of_albums(client: &SubsonicClient, ids: Vec<String>) -> Vec<Vec<Song>> {
    futures::future::join_all(ids.into_iter().map(|id| {
        let client = client.clone_for_tasks();
        async move {
            client
                .album_detail(&id)
                .await
                .ok()
                .and_then(|d| d.song)
                .unwrap_or_default()
        }
    }))
    .await
}

impl DailyMixes {
    pub fn mixes(&self) -> Vec<Mix> {
        self.inner.lock().unwrap().mixes.clone()
    }

    pub fn mix(&self, id: &str) -> Option<Mix> {
        self.inner.lock().unwrap().mixes.iter().find(|m| m.id == id).cloned()
    }

    pub fn is_building(&self) -> bool {
        self.inner.lock().unwrap().is_building
    }

    pub fn can_load_more(&self) -> bool {
        self.inner.lock().unwrap().can_load_more
    }

    /// Whether a mix of this title is playing and can still grow.
    pub fn extends(&self, title: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .mixes
            .iter()
            .any(|m| m.title == title && m.is_exhausted != Some(true))
    }

    pub fn forget_today(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.generation += 1;
        inner.building = false;
        inner.built_day = None;
        inner.built_scope = None;
        inner.context = None;
        inner.used.clear();
        inner.identities.clear();
        inner.next_recipe = 0;
        inner.can_load_more = true;
        inner.mixes.clear();
    }

    pub fn load(app: &Arc<App>, scope: LibraryScope) {
        Self::start(app, scope, FIRST_PAGE_SIZE);
    }

    pub fn load_more(app: &Arc<App>, scope: LibraryScope) {
        if app.mixes.can_load_more() {
            Self::start(app, scope, PAGE_SIZE);
        }
    }

    pub fn top_up_while_listening(app: &Arc<App>, scope: LibraryScope) {
        let (more, count) = {
            let inner = app.mixes.inner.lock().unwrap();
            (inner.can_load_more, inner.mixes.len())
        };
        if more && count < WHILE_LISTENING_TARGET {
            Self::start(app, scope, PAGE_SIZE);
        }
    }

    fn start(app: &Arc<App>, scope: LibraryScope, wanted: usize) {
        let day = today();
        let generation = {
            let mut inner = app.mixes.inner.lock().unwrap();
            if let Some(previous) = &inner.requested_scope {
                if previous.cache_key() != scope.cache_key() {
                    music_core::settings_log::changed("Made for You", &previous.log_name(), &scope.log_name());
                }
            }
            inner.requested_scope = Some(scope.clone());
            let stale = inner.built_day.is_some()
                && (inner.built_day != Some(day) || inner.built_scope.as_deref() != Some(scope.cache_key().as_str()));
            drop(inner);
            if stale {
                app.mixes.forget_today();
            }
            let mut inner = app.mixes.inner.lock().unwrap();
            if inner.building || inner.mixes.len() >= MAXIMUM_MIXES {
                return;
            }
            inner.building = true;
            inner.generation
        };
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            app.mixes.page(&app, &scope, day, wanted, generation).await;
            let mut inner = app.mixes.inner.lock().unwrap();
            if inner.generation == generation {
                inner.building = false;
            }
        });
    }

    fn is_current(&self, generation: u64) -> bool {
        self.inner.lock().unwrap().generation == generation
    }

    fn set_building(&self, app: &App, on: bool) {
        self.inner.lock().unwrap().is_building = on;
        app.emit(Event::Mixes);
    }

    async fn page(&self, app: &Arc<App>, scope: &LibraryScope, day: f64, wanted: usize, generation: u64) {
        let scope_key = scope.cache_key();
        let key = cache_key(&scope_key);
        let fresh_start = {
            let inner = self.inner.lock().unwrap();
            inner.mixes.is_empty() && inner.built_day.is_none()
        };
        if fresh_start {
            if let Some(stored) = app.cache.load::<Stored>(&key) {
                if self.is_current(generation) && (stored.day.0 - day).abs() < 1.0 && stored.scope == scope_key {
                    let enough = {
                        let mut inner = self.inner.lock().unwrap();
                        inner.next_recipe = stored.next_recipe.unwrap_or(stored.mixes.len() as i64);
                        inner.built_day = Some(day);
                        inner.built_scope = Some(scope_key.clone());
                        for m in &stored.mixes {
                            for s in &m.songs {
                                inner.used.insert(s.id.clone());
                                inner.identities.insert(mix::song_identity(s));
                            }
                        }
                        inner.mixes = stored.mixes;
                        inner.mixes.len() >= wanted
                    };
                    app.emit(Event::Mixes);
                    if enough {
                        return;
                    }
                }
            }
        }
        if self.is_building() {
            return;
        }
        self.set_building(app, true);
        let Some(context) = self.ensure_context(app, scope, generation).await else {
            self.set_building(app, false);
            return;
        };
        if !self.is_current(generation) {
            self.set_building(app, false);
            return;
        }
        let mut added = 0;
        let mut attempts = 0;
        loop {
            let (count, index) = {
                let mut inner = self.inner.lock().unwrap();
                if added >= wanted
                    || attempts >= 10
                    || inner.mixes.len() >= MAXIMUM_MIXES
                    || inner.generation != generation
                {
                    break;
                }
                let index = inner.next_recipe;
                inner.next_recipe += 1;
                (inner.mixes.len(), index)
            };
            let _ = count;
            attempts += 1;
            let Some(mut built) = self.build(app, recipe(index), index, &context, scope, day).await else {
                continue;
            };
            if !self.is_current(generation) {
                continue;
            }
            built.recipe_index = Some(index);
            {
                let mut inner = self.inner.lock().unwrap();
                for s in &built.songs {
                    inner.used.insert(s.id.clone());
                    inner.identities.insert(mix::song_identity(s));
                }
                inner.mixes.push(built);
            }
            app.emit(Event::Mixes);
            added += 1;
            attempts = 0;
        }
        if !self.is_current(generation) {
            self.set_building(app, false);
            return;
        }
        {
            let mut inner = self.inner.lock().unwrap();
            if added == 0 && attempts >= 10 {
                inner.can_load_more = false;
                drop(inner);
                app.log("mixes", "no more recipes could be filled");
                inner = self.inner.lock().unwrap();
            }
            if inner.mixes.len() >= MAXIMUM_MIXES {
                inner.can_load_more = false;
            }
        }
        if self.inner.lock().unwrap().mixes.is_empty() {
            app.log("mixes", "built nothing — see the stage lines above");
            self.set_building(app, false);
            return;
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.built_day = Some(day);
            inner.built_scope = Some(scope_key.clone());
        }
        self.persist(app, &scope_key);
        self.set_building(app, false);
    }

    fn persist(&self, app: &App, scope_key: &str) {
        let inner = self.inner.lock().unwrap();
        let Some(day) = inner.built_day else { return };
        let stored = Stored {
            day: SwiftDate(day),
            scope: scope_key.to_string(),
            mixes: inner.mixes.clone(),
            next_recipe: Some(inner.next_recipe),
        };
        drop(inner);
        app.cache.store(&stored, &cache_key(scope_key));
    }

    // MARK: Growing a mix as it plays

    /// From the engine thread when a mix playing has few songs left: more, appended to the
    /// queue if it is still that mix.
    pub fn extend(app: &Arc<App>, title: &str, scope: LibraryScope) {
        let Some(found) = ({
            let mut inner = app.mixes.inner.lock().unwrap();
            if inner.extending {
                None
            } else {
                let m = inner
                    .mixes
                    .iter()
                    .find(|m| m.title == title && m.is_exhausted != Some(true))
                    .cloned();
                if m.is_some() {
                    inner.extending = true;
                }
                m
            }
        }) else {
            return;
        };
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            app.mixes.run_extension(&app, found, &scope).await;
            app.mixes.inner.lock().unwrap().extending = false;
        });
    }

    async fn run_extension(&self, app: &Arc<App>, found: Mix, scope: &LibraryScope) {
        let before = found.songs.len();
        let built_day = self.inner.lock().unwrap().built_day.unwrap_or_else(today);
        let seed_day = built_day + (before / EXTENSION_SIZE) as f64 * 86_400.0;
        let mut seeds: Vec<Song> = if found.id == "heavy" {
            Vec::new()
        } else {
            found.songs.iter().rev().take(8).cloned().collect()
        };
        seeds.shuffle(&mut rand::rng());
        seeds.truncate(3);
        let seed_ids: HashSet<String> = seeds.iter().map(|s| s.id.clone()).collect();
        let context = self.inner.lock().unwrap().context.clone();
        let from_recipe = async {
            match (found.recipe_index, &context) {
                (Some(index), Some(context)) => self
                    .build(app, recipe(index), index, context, scope, seed_day)
                    .await
                    .map(|m| m.songs)
                    .unwrap_or_default(),
                _ => Vec::new(),
            }
        };
        let from_radio = async {
            let Some(first) = seeds.first() else { return Vec::new() };
            let ids: Vec<String> = seeds.iter().map(|s| s.id.clone()).collect();
            if let Some(sonic) = app.sonic.radio(app, &ids, &[], 150, false).await {
                return keeping(app, sonic, scope).await;
            }
            radio_mix(app, first, scope, 80).await
        };
        let (mut addition, radio) = tokio::join!(from_recipe, from_radio);
        if addition.len() < EXTENSION_SIZE && !radio.is_empty() {
            let mut generator = DayRandom::new(Date(seed_day), before as u64);
            let (used, identities) = {
                let inner = self.inner.lock().unwrap();
                (inner.used.clone(), inner.identities.clone())
            };
            let mut excluding = used;
            excluding.extend(addition.iter().map(|s| s.id.clone()));
            let mut used_identities = identities;
            used_identities.extend(addition.iter().map(mix::song_identity));
            used_identities.extend(app.skips_avoided());
            let affinity = context.as_ref().map(|c| c.affinity.clone()).unwrap_or_default();
            let candidates: Vec<Song> = radio.into_iter().filter(|s| !seed_ids.contains(&s.id)).collect();
            addition.extend(mix::pick_radio(
                &candidates,
                &affinity,
                EXTENSION_SIZE - addition.len(),
                3,
                1.0 / 3.0,
                &excluding,
                &used_identities,
                &mut generator,
            ));
        }
        let scope_key = scope.cache_key();
        {
            let mut inner = self.inner.lock().unwrap();
            let Some(position) = inner.mixes.iter().position(|m| m.id == found.id) else {
                return;
            };
            if addition.is_empty() {
                inner.mixes[position].is_exhausted = Some(true);
                drop(inner);
                app.log("mixes", &format!("“{}” had nothing more to add", found.title));
                return;
            }
            for s in &addition {
                inner.used.insert(s.id.clone());
                inner.identities.insert(mix::song_identity(s));
            }
            inner.mixes[position].songs.extend(addition.clone());
            let grown = inner.mixes[position].songs.len();
            drop(inner);
            app.log("mixes", &format!("“{}” grew from {before} to {grown}", found.title));
        }
        let title = found.title.clone();
        app.engine_send(move |e| {
            if e.playback.queue().source_description == title {
                e.playback.append(addition);
            }
        });
        app.emit(Event::Mixes);
        self.persist(app, &scope_key);
    }

    // MARK: Building

    async fn build(
        &self,
        app: &Arc<App>,
        recipe: Recipe,
        index: i64,
        context: &Context,
        scope: &LibraryScope,
        day: f64,
    ) -> Option<Mix> {
        let (used, mut identities) = {
            let inner = self.inner.lock().unwrap();
            (inner.used.clone(), inner.identities.clone())
        };
        identities.extend(app.skips_avoided());
        let day = Date(day);
        match recipe {
            Recipe::Heavy => {
                if context.played.len() >= PLAYED_FOR_HEAVY {
                    heavy_rotation(app, &context.played, scope, day, &used, &identities).await
                } else {
                    chart_rotation(
                        app,
                        &context.artists,
                        &context.recent,
                        &context.artist_candidates,
                        day,
                        &used,
                        &identities,
                    )
                }
            }
            Recipe::DeepCuts => deep_cuts(app, &context.artists, scope, day, &used, &identities).await,
            Recipe::NewToYou => new_to_you(app, &context.samples, scope, day, &used, &identities).await,
            Recipe::Fresh => fresh_additions(app, scope, day, &used, &identities).await,
            Recipe::Genre(p) => {
                genre_mix(
                    app,
                    context.genres.get(p)?,
                    index,
                    false,
                    scope,
                    day,
                    &used,
                    &identities,
                )
                .await
            }
            Recipe::UnheardGenre(p) => {
                genre_mix(app, context.genres.get(p)?, index, true, scope, day, &used, &identities).await
            }
            Recipe::ArtistRadio(p) => {
                artist_radio(
                    app,
                    context.artists.get(p)?,
                    index,
                    context,
                    scope,
                    day,
                    &used,
                    &identities,
                )
                .await
            }
            Recipe::Decade(p) => {
                let decades = [2020, 2010, 2000, 1990, 1980, 1970, 1960];
                decade_mix(app, *decades.get(p)?, index, scope, day, &used, &identities).await
            }
        }
    }

    async fn ensure_context(&self, app: &Arc<App>, scope: &LibraryScope, generation: u64) -> Option<Arc<Context>> {
        if let Some(context) = self.inner.lock().unwrap().context.clone() {
            return Some(context);
        }
        let samples = samples(app).await;
        if samples.is_empty() {
            app.log("mixes", "no history and no server play counts — nothing to build from");
            return None;
        }
        app.log(
            "mixes",
            &format!(
                "{} samples ({} local plays), from {}",
                samples.len(),
                app.history.count(),
                scope.log_name()
            ),
        );
        let now = Date::now();
        let artists = mix::ranked(&mix::artist_scores(&samples, now), 16);
        let recent = mix::song_ids(&samples, 7, now);
        let candidates = artist_candidates(app, &artists.iter().take(8).cloned().collect::<Vec<_>>(), scope).await;
        let genres = top_genres(app, &samples, &candidates, scope, 16).await;
        let played = rank_plays(app).await;
        let affinity = mix::affinity(&samples, &played, &app.skip_penalties(), now);
        let built = Arc::new(Context {
            samples,
            artists,
            genres,
            recent,
            artist_candidates: candidates,
            played,
            affinity,
        });
        let mut inner = self.inner.lock().unwrap();
        if inner.generation != generation {
            return None;
        }
        inner.context = Some(built.clone());
        Some(built)
    }
}

async fn samples(app: &App) -> Vec<Sample> {
    let history = app.history.clone();
    let mut samples = tokio::task::spawn_blocking(move || {
        history.wait_loaded();
        history
            .plays()
            .iter()
            .map(|p| Sample {
                song_id: p.song_id.clone(),
                artist: p.artist.clone(),
                genre: p.genre.clone(),
                at: Date(p.at.0),
                weight: 1.0,
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    if samples.len() >= 40 {
        return samples;
    }
    for song in app.native.most_played(200).await.unwrap_or_default() {
        let (Some(artist), Some(count)) = (song.artist.clone(), song.play_count) else {
            continue;
        };
        if count <= 0 {
            continue;
        }
        let at = song
            .play_date
            .map(|d| Date(d.timestamp() as f64 - REFERENCE_OFFSET))
            .unwrap_or_else(Date::now);
        samples.push(Sample {
            song_id: song.id.clone(),
            artist,
            genre: None,
            at,
            weight: count as f64,
        });
    }
    samples
}

/// Songs played, ranked for Heavy Rotation: the server's counts with the local plays.
pub async fn rank_plays(app: &App) -> Vec<Played> {
    let (most, recent) = tokio::join!(app.native.most_played(500), app.native.recently_played(500));
    let counted: Vec<_> = most
        .unwrap_or_default()
        .into_iter()
        .chain(recent.unwrap_or_default())
        .collect();
    if counted.is_empty() {
        return Vec::new();
    }
    let history = app.history.clone();
    let skipped = app.skip_penalties();
    let total = counted.len();
    let ranked = tokio::task::spawn_blocking(move || {
        history.wait_loaded();
        let local: Vec<Sample> = history
            .plays()
            .iter()
            .map(|p| Sample {
                song_id: p.song_id.clone(),
                artist: p.artist.clone(),
                genre: p.genre.clone(),
                at: Date(p.at.0),
                weight: 1.0,
            })
            .collect();
        let counted: Vec<Counted> = counted
            .iter()
            .map(|s| Counted {
                id: s.id.clone(),
                title: s.title.clone(),
                artist: s.artist.clone(),
                plays: s.play_count.unwrap_or(0),
                last_played: s.play_date.map(|d| Date(d.timestamp() as f64 - REFERENCE_OFFSET)),
            })
            .collect();
        mix::heavy_rotation(&counted, &local, &skipped, Date::now())
    })
    .await
    .unwrap_or_default();
    app.log(
        "mixes",
        &format!("played: {total} counted copies, {} songs ranked", ranked.len()),
    );
    ranked
}

async fn artist_candidates(app: &App, artists: &[String], scope: &LibraryScope) -> Vec<Song> {
    let client = api(app);
    let lists = futures::future::join_all(artists.iter().map(|artist| {
        let client = client.clone_for_tasks();
        let artist = artist.clone();
        let scope = scope.clone();
        async move {
            let mut songs = keeping(app, client.top_songs(&artist, 8).await.unwrap_or_default(), &scope).await;
            if songs.len() < 3 {
                let extra = client
                    .search_in(&artist, 8, 12, 12, &scope)
                    .await
                    .ok()
                    .and_then(|r| r.song)
                    .unwrap_or_default();
                songs.extend(
                    extra
                        .into_iter()
                        .filter(|s| s.artist.as_deref() == Some(artist.as_str())),
                );
            }
            songs
        }
    }))
    .await;
    lists.into_iter().flatten().collect()
}

async fn top_genres(
    app: &App,
    samples: &[Sample],
    candidates: &[Song],
    scope: &LibraryScope,
    limit: usize,
) -> Vec<String> {
    let scored = mix::ranked(&mix::genre_scores(samples, Date::now()), limit);
    if !scored.is_empty() {
        return scored;
    }
    let mut counts: HashMap<String, i64> = HashMap::new();
    for genre in candidates
        .iter()
        .filter_map(music_core::genre::song_main_genre)
        .filter(|g| !g.is_empty())
    {
        *counts.entry(genre).or_insert(0) += 1;
    }
    let mut from_candidates: Vec<(String, i64)> = counts.into_iter().collect();
    from_candidates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if !from_candidates.is_empty() {
        return from_candidates.into_iter().take(limit).map(|(g, _)| g).collect();
    }
    let mut genres = api(app).genres(scope).await.unwrap_or_default();
    genres.sort_by(|a, b| b.song_count.unwrap_or(0).cmp(&a.song_count.unwrap_or(0)));
    genres.into_iter().take(limit).map(|g| g.value).collect()
}

async fn heavy_rotation(
    app: &App,
    played: &[Played],
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let mut generator = DayRandom::new(day, 1);
    let picked = mix::pick_played(played, 30, 60, 3, used, identities, &mut generator);
    let chosen: Vec<Song> = songs_for(app, &picked, scope).await.into_iter().take(25).collect();
    app.log(
        "mixes",
        &format!(
            "heavy: {} played songs ranked, {} picked, {} chosen",
            played.len(),
            picked.len(),
            chosen.len()
        ),
    );
    if !(chosen.len() >= MINIMUM_TRACKS || (!used.is_empty() && !chosen.is_empty())) {
        return None;
    }
    Some(Mix::new("heavy", "Heavy Rotation", &first_artists(&chosen), chosen))
}

fn first_artists(songs: &[Song]) -> String {
    let mut artists: Vec<&str> = Vec::new();
    for a in songs.iter().filter_map(|s| s.artist.as_deref()) {
        if !artists.contains(&a) {
            artists.push(a);
        }
    }
    artists.into_iter().take(3).collect::<Vec<_>>().join(", ")
}

/// The songs for picked recordings: the copy in the library browsed, else found by name.
async fn songs_for(app: &App, picked: &[Played], scope: &LibraryScope) -> Vec<Song> {
    let mut copies: Vec<Option<String>> = picked.iter().map(|p| p.ids.first().cloned()).collect();
    if let Some(library_id) = scope.folder_id() {
        let all: Vec<String> = picked.iter().flat_map(|p| p.ids.clone()).collect();
        let inside = app
            .native
            .song_ids_in_library(&all, library_id)
            .await
            .unwrap_or_default();
        copies = picked
            .iter()
            .map(|p| p.ids.iter().find(|id| inside.contains(*id)).cloned())
            .collect();
    }
    let client = api(app);
    let found = futures::future::join_all(picked.iter().zip(copies).map(|(entry, id)| {
        let client = client.clone_for_tasks();
        let scope = scope.clone();
        let entry = entry.clone();
        async move {
            if let Some(id) = id {
                return client.song(&id).await.ok();
            }
            let query = format!("{} {}", entry.title, entry.artist.clone().unwrap_or_default());
            let results = client.search_in(&query, 0, 0, 8, &scope).await.ok()?;
            results
                .song
                .unwrap_or_default()
                .into_iter()
                .find(|s| mix::song_identity(s) == entry.identity())
        }
    }))
    .await;
    found.into_iter().flatten().collect()
}

fn chart_rotation(
    app: &App,
    artists: &[String],
    recent: &HashSet<String>,
    candidates: &[Song],
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    if artists.is_empty() || candidates.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 1);
    let ordered: Vec<Song> = candidates
        .iter()
        .filter(|s| !recent.contains(&s.id))
        .chain(candidates.iter().filter(|s| recent.contains(&s.id)))
        .cloned()
        .collect();
    let chosen = mix::choose(&ordered, 25, 3, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!(
            "heavy: {} artists, {} candidates, {} chosen",
            artists.len(),
            candidates.len(),
            chosen.len()
        ),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    let subtitle = artists.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    Some(Mix::new("heavy", "Heavy Rotation", &subtitle, chosen))
}

async fn deep_cuts(
    app: &App,
    artists: &[String],
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let client = api(app);
    let lists = futures::future::join_all(artists.iter().take(4).map(|artist| {
        let client = client.clone_for_tasks();
        let scope = scope.clone();
        let artist = artist.clone();
        async move {
            let found = client
                .search_in(&artist, 0, 0, 60, &scope)
                .await
                .ok()
                .and_then(|r| r.song)
                .unwrap_or_default();
            let needle = artist.to_lowercase();
            found
                .into_iter()
                .filter(|s| {
                    s.play_count.unwrap_or(0) == 0
                        && s.artist.as_deref().is_some_and(|a| a.to_lowercase().contains(&needle))
                })
                .collect::<Vec<_>>()
        }
    }))
    .await;
    let pool: Vec<Song> = lists.into_iter().flatten().collect();
    if pool.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 4);
    let chosen = mix::choose(&pool, 25, 4, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("deep cuts: {} candidates, {} chosen", pool.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new("deep", "Deep Cuts", "Unplayed, by artists you know", chosen))
}

#[allow(clippy::too_many_arguments)]
async fn artist_radio(
    app: &Arc<App>,
    artist: &str,
    index: i64,
    context: &Context,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let key = mix::artist_key(Some(artist));
    let seeds: Vec<String> = context
        .played
        .iter()
        .filter(|p| mix::artist_key(p.artist.as_deref()) == key)
        .take(3)
        .filter_map(|p| p.ids.first().cloned())
        .collect();
    if !seeds.is_empty() {
        if let Some(sonic) = app.sonic.radio(app, &seeds, &[], 150, false).await {
            let pool = keeping(app, sonic, scope).await;
            let mut generator = DayRandom::new(day, 400 + index as u64);
            let chosen = mix::pick_radio(
                &pool,
                &context.affinity,
                25,
                3,
                1.0 / 3.0,
                used,
                identities,
                &mut generator,
            );
            app.log(
                "mixes",
                &format!(
                    "radio “{artist}”: sonic, {} candidates, {} chosen",
                    pool.len(),
                    chosen.len()
                ),
            );
            if chosen.len() >= MINIMUM_TRACKS {
                return Some(Mix::new(
                    &format!("radio-{index}"),
                    &format!("{artist} Radio"),
                    "Sounds like them, from what you play",
                    chosen,
                ));
            }
        }
    }
    let client = api(app);
    let top = client.top_songs(artist, 4).await.unwrap_or_default();
    let seed = top.first()?.clone();
    let mut pool = top;
    pool.extend(client.similar_songs(&seed.id, 60).await.unwrap_or_default());
    let pool = keeping(app, pool, scope).await;
    if pool.len() <= 4 {
        return None;
    }
    let mut generator = DayRandom::new(day, 400 + index as u64);
    let chosen = mix::choose(&pool, 25, 3, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("radio “{artist}”: {} candidates, {} chosen", pool.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        &format!("radio-{index}"),
        &format!("{artist} Radio"),
        "And artists like them",
        chosen,
    ))
}

async fn decade_mix(
    app: &App,
    decade: i64,
    index: i64,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let client = api(app);
    let albums = client
        .albums_by_year(decade, decade + 9, 40, 0, scope)
        .await
        .unwrap_or_default();
    if albums.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 600 + index as u64);
    let mut ids: Vec<String> = albums.iter().map(|a| a.id.clone()).collect();
    generator.shuffle(&mut ids);
    ids.truncate(8);
    let pool: Vec<Song> = songs_of_albums(&client, ids).await.into_iter().flatten().collect();
    if pool.is_empty() {
        return None;
    }
    let chosen = mix::choose(&pool, 25, 2, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("decade {decade}s: {} albums, {} chosen", albums.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        &format!("decade-{index}"),
        &format!("{decade}s Mix"),
        &format!("From your {decade}s records"),
        chosen,
    ))
}

async fn fresh_additions(
    app: &App,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let client = api(app);
    let albums = client.albums_in("newest", 10, 0, scope, None).await.unwrap_or_default();
    let ids: Vec<String> = albums.iter().take(6).map(|a| a.id.clone()).collect();
    let pool: Vec<Song> = songs_of_albums(&client, ids)
        .await
        .into_iter()
        .flatten()
        .filter(|s| s.play_count.unwrap_or(0) == 0)
        .collect();
    if pool.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 5);
    let chosen = mix::choose(&pool, 25, 6, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!(
            "fresh: {} new albums, {} unplayed, {} chosen",
            albums.len(),
            pool.len(),
            chosen.len()
        ),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        "fresh",
        "Fresh Additions",
        "Recently added, not yet played",
        chosen,
    ))
}

#[allow(clippy::too_many_arguments)]
async fn genre_mix(
    app: &App,
    genre: &str,
    index: i64,
    unplayed_only: bool,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let mut pool = api(app).songs_by_genre(genre, 300, 0, scope).await.unwrap_or_default();
    if pool.is_empty() {
        app.log("mixes", &format!("genre: “{genre}” returned nothing"));
        return None;
    }
    if unplayed_only {
        pool.retain(|s| s.play_count.unwrap_or(0) == 0);
    }
    let mut generator = DayRandom::new(day, 200 + index as u64);
    let chosen = mix::choose(&pool, 25, 2, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!(
            "genre “{genre}”{}: {} candidates, {} chosen",
            if unplayed_only { " (unheard)" } else { "" },
            pool.len(),
            chosen.len()
        ),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        &format!("genre-{index}"),
        &format!("{genre} Mix"),
        &format!("From your {} corner", genre.to_lowercase()),
        chosen,
    ))
}

async fn new_to_you(
    app: &App,
    samples: &[Sample],
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let mut weights: HashMap<String, f64> = HashMap::new();
    for s in samples.iter().filter(|s| !s.song_id.is_empty()) {
        *weights.entry(s.song_id.clone()).or_insert(0.0) += s.weight;
    }
    let seeds = mix::ranked(&weights, 3);
    let client = api(app);
    // The three asked at once (Swift asked one after another: about 16 of the 20 seconds
    // the first page took). The pool keeps the seeds' order, so the mix is the same.
    let lists = futures::future::join_all(seeds.iter().map(|seed| {
        let client = client.clone_for_tasks();
        let seed = seed.clone();
        async move { client.similar_songs(&seed, 50).await.unwrap_or_default() }
    }))
    .await;
    let pool: Vec<Song> = lists.into_iter().flatten().collect();
    let mut pool = keeping(
        app,
        pool.into_iter().filter(|s| s.play_count.unwrap_or(0) == 0).collect(),
        scope,
    )
    .await;
    if pool.len() < 25 {
        pool.extend(
            client
                .random_songs(200, None, None, None, scope)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.play_count.unwrap_or(0) == 0),
        );
    }
    if pool.is_empty() {
        app.log("mixes", "new: no never-played candidates came back");
        return None;
    }
    let mut generator = DayRandom::new(day, 3);
    let chosen = mix::choose(&pool, 25, 2, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("new: {} unplayed candidates, {} chosen", pool.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        "new",
        "New to You",
        "Never played, from your own library",
        chosen,
    ))
}
