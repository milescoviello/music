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
use crate::voices::VoicesService;

mod recipes;
pub use recipes::rank_plays;
use recipes::*;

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
            if let Some(previous) = &inner.requested_scope
                && previous.cache_key() != scope.cache_key()
            {
                music_core::settings_log::changed("Made for You", &previous.log_name(), &scope.log_name());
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
        if fresh_start
            && let Some(stored) = app.cache.load::<Stored>(&key)
            && self.is_current(generation)
            && (stored.day.0 - day).abs() < 1.0
            && stored.scope == scope_key
        {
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
            let Some(first) = seeds.first() else {
                return Vec::new();
            };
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
            let candidates = VoicesService::keep(app, candidates).await;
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
        let built = match recipe {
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
        }?;
        // Kept to the instrumental filter; a mix left with nothing is not offered.
        let songs = VoicesService::keep(app, built.songs).await;
        (!songs.is_empty()).then_some(Mix { songs, ..built })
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
