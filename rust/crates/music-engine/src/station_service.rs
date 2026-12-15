//! Stations played: the first batch fetched and put on, and a new batch added whenever
//! the queue runs low. And the radios the library pages put on. (Swift: `StationService`,
//! `RadioBuilder`.)

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rand::seq::{IndexedRandom, SliceRandom};

use music_core::cache::LibraryScope;
use music_core::models::{Album, ArtistDetail, Song};
use music_core::subsonic::SubsonicClient;

use crate::app::{App, Event};
use crate::queue::PlaybackQueue;
use crate::stations::{Station, rules};

/// The stations offered first, on Home's shelf.
pub const CORE: [Station; 2] = [Station::Library, Station::DeepCuts];

#[derive(Default)]
pub struct StationService {
    starting: Mutex<Option<Station>>,
    refilling: AtomicBool,
    artist_songs: Mutex<HashMap<String, Vec<Song>>>,
    year_span: Mutex<Option<(i64, i64)>>,
}

fn shuffled(mut songs: Vec<Song>) -> Vec<Song> {
    songs.shuffle(&mut rand::rng());
    songs
}

fn fresh(candidates: &[Song], excluding: &[Song]) -> Vec<Song> {
    rules::fresh(candidates.iter(), excluding)
        .into_iter()
        .cloned()
        .collect()
}

impl StationService {
    /// The station being fetched to play, for its tile's spinner.
    pub fn starting(&self) -> Option<Station> {
        self.starting.lock().unwrap().clone()
    }

    fn set_starting(&self, app: &App, station: Option<Station>) {
        *self.starting.lock().unwrap() = station;
        app.emit(Event::Stations);
    }

    /// Fetches a station's first batch and plays it, unless another play came first.
    pub fn play(app: &Arc<App>, station: Station) {
        let me = &app.stations;
        if me.starting.lock().unwrap().is_some() {
            return;
        }
        me.set_starting(app, Some(station.clone()));
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            let generation = app.engine_ask(|e| e.playback.play_generation).await;
            let songs = app.stations.batch(&app, &station, &[]).await;
            let now = app.engine_ask(|e| e.playback.play_generation).await;
            if !songs.is_empty() && now == generation {
                let title = station.title();
                app.engine_send(move |e| e.playback.play_songs(songs, 0, &title, false, 0.0, Some(station)));
            }
            app.stations.set_starting(&app, None);
        });
    }

    /// Plays a way from one song to another: the sonic service's path when it has one,
    /// else a bridge through each end's similar songs.
    pub async fn play_adventure(app: &Arc<App>, start: Song, end: Song) {
        let generation = app.engine_ask(|e| e.playback.play_generation).await;
        let source = format!("{} → {}", start.title, end.title);
        let station = Station::adventure(&start.id, &end.id);
        let path = match app.sonic.path(app, &start, &end, 12).await {
            Some(path) => path,
            None => {
                let client = app.tasks_client();
                let (outgoing, incoming) =
                    tokio::join!(client.similar_songs(&start.id, 30), client.similar_songs(&end.id, 30));
                let queue = vec![start.clone(), end.clone()];
                let from = crate::guest_dj::filter(&outgoing.unwrap_or_default(), &queue, &[]);
                let to = crate::guest_dj::filter(&incoming.unwrap_or_default(), &queue, &[]);
                crate::guest_dj::bridge(&from, &to, 10)
            }
        };
        let path = keeping(app, path, &app.library_scope()).await;
        if app.engine_ask(|e| e.playback.play_generation).await != generation {
            return;
        }
        let mut songs = vec![start];
        songs.extend(path);
        songs.push(end);
        app.engine_send(move |e| e.playback.play_songs(songs, 0, &source, false, 0.0, Some(station)));
    }

    /// From the engine thread, after every change of queue: a station running low is
    /// topped up with a batch after what it has.
    pub fn queue_changed(app: &Arc<App>, queue: &PlaybackQueue) {
        if !rules::needs_refill(queue) {
            return;
        }
        let Some(station) = queue.station.clone() else {
            return;
        };
        if app.stations.refilling.swap(true, Ordering::SeqCst) {
            return;
        }
        let tracks = queue.tracks.clone();
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            let more = app.stations.batch(&app, &station, &tracks).await;
            if !more.is_empty() {
                let wanted = station.clone();
                app.engine_send(move |e| {
                    if e.playback.queue().station.as_ref() == Some(&wanted) {
                        e.playback.append(more);
                    }
                });
            }
            app.stations.refilling.store(false, Ordering::SeqCst);
        });
    }

    /// A station's next songs, from the library chosen (the similar songs, the sonic service
    /// and an artist's songs behind most stations span every library), kept to the
    /// instrumental filter.
    async fn batch(&self, app: &Arc<App>, station: &Station, queue: &[Song]) -> Vec<Song> {
        let songs = self.batch_anywhere(app, station, queue).await;
        let songs = keeping(app, songs, &app.library_scope()).await;
        crate::voices::VoicesService::keep(app, songs).await
    }

    async fn batch_anywhere(&self, app: &Arc<App>, station: &Station, queue: &[Song]) -> Vec<Song> {
        let client = app.tasks_client();
        let scope = app.library_scope();
        let size = rules::BATCH_SIZE;
        let candidates: Vec<Song> = match station {
            Station::Library => client
                .random_songs(size as i64, None, None, None, &scope)
                .await
                .unwrap_or_default(),
            Station::DeepCuts => self.deep_cuts(&client, &scope, size).await,
            Station::TimeTravel => {
                self.time_travel(&client, &scope, queue.last().and_then(|s| s.year), size)
                    .await
            }
            Station::RandomAlbum => {
                let mut album: Vec<Song> = Vec::new();
                for _ in 0..3 {
                    if !album.is_empty() {
                        break;
                    }
                    let Some(pick) = client
                        .albums_in("random", 1, 0, &scope, None)
                        .await
                        .ok()
                        .and_then(|a| a.into_iter().next())
                    else {
                        break;
                    };
                    let songs = client
                        .album_detail(&pick.id)
                        .await
                        .ok()
                        .and_then(|d| d.song)
                        .unwrap_or_default();
                    if !songs.iter().any(|s| queue.iter().any(|q| q.id == s.id)) {
                        album = songs;
                    }
                }
                return album;
            }
            Station::Decade { value0: start } => client
                .random_songs(size as i64, None, Some(*start), Some(start + 9), &scope)
                .await
                .unwrap_or_default(),
            Station::Genre { value0: name } => genre_mix(&client, name, &scope, size).await,
            Station::ArtistMix { value0: ids, .. } => self.artist_mix(&client, ids, size, queue.is_empty()).await,
            Station::AlbumMix { value0: ids, .. } => {
                return album_mix(&client, ids, size, queue).await;
            }
            Station::Radio { value0: seeds, .. } => radio(app, &client, &scope, seeds, queue, size).await,
            Station::Mood { value0: tag } => {
                let ranked = app.sonic.tagged(app, tag, 400).await.unwrap_or_default();
                let mut pool: Vec<Song> = fresh(&ranked, queue).into_iter().take(150).collect();
                pool.shuffle(&mut rand::rng());
                pool.truncate(size);
                pool
            }
            Station::Adventure { .. } => return Vec::new(),
        };
        fresh(&candidates, queue)
    }

    async fn songs_by_artist(&self, client: &SubsonicClient, id: &str) -> Vec<Song> {
        if let Some(known) = self.artist_songs.lock().unwrap().get(id) {
            return known.clone();
        }
        let fetched = client.artist_songs(id).await.unwrap_or_default();
        self.artist_songs
            .lock()
            .unwrap()
            .insert(id.to_string(), fetched.clone());
        fetched
    }

    /// The least-played songs of five artists among the most played albums'.
    async fn deep_cuts(&self, client: &SubsonicClient, scope: &LibraryScope, size: usize) -> Vec<Song> {
        let frequent = client
            .albums_in("frequent", 40, 0, scope, None)
            .await
            .unwrap_or_default();
        let mut artists: Vec<String> = Vec::new();
        for album in &frequent {
            if let Some(id) = &album.artist_id
                && !artists.contains(id)
            {
                artists.push(id.clone());
            }
        }
        if artists.is_empty() {
            let random = shuffled(
                client
                    .random_songs((size * 4) as i64, None, None, None, scope)
                    .await
                    .unwrap_or_default(),
            );
            return rules::deep_cuts(&random, size).into_iter().cloned().collect();
        }
        artists.shuffle(&mut rand::rng());
        let mut lists = Vec::new();
        for id in artists.iter().take(5) {
            let theirs = shuffled(self.songs_by_artist(client, id).await);
            lists.push(rules::deep_cuts(&theirs, size / 5 + 1).into_iter().cloned().collect());
        }
        rules::interleave(lists).into_iter().take(size).collect()
    }

    /// Five years at a time from the library's oldest, in order of year.
    async fn time_travel(
        &self,
        client: &SubsonicClient,
        scope: &LibraryScope,
        after: Option<i64>,
        size: usize,
    ) -> Vec<Song> {
        use chrono::Datelike;
        let known = *self.year_span.lock().unwrap();
        let span = match known {
            Some(span) => span,
            None => {
                let latest = chrono::Local::now().year() as i64;
                let oldest = client
                    .albums_by_year(1, latest, 1, 0, scope)
                    .await
                    .ok()
                    .and_then(|a| a.first().and_then(|a| a.year));
                let span = (oldest.unwrap_or(1950), latest);
                *self.year_span.lock().unwrap() = Some(span);
                span
            }
        };
        let mut cursor = after;
        for _ in 0..12 {
            let (from, to) = rules::next_time_travel_span(cursor, span.0, span.1);
            let songs = client
                .random_songs(size as i64, None, Some(from), Some(to), scope)
                .await
                .unwrap_or_default();
            let ordered = rules::chronological(songs);
            if !ordered.is_empty() {
                return ordered;
            }
            cursor = Some(to);
        }
        Vec::new()
    }

    /// Each artist's own songs with songs like one of theirs, the artists taken in turn.
    async fn artist_mix(&self, client: &SubsonicClient, ids: &[String], size: usize, is_first: bool) -> Vec<Song> {
        let per_artist = (size / ids.len().max(1)).max(2);
        let mut lists = Vec::new();
        for id in ids {
            let own = shuffled(self.songs_by_artist(client, id).await);
            let mut list: Vec<Song> = own
                .iter()
                .take(if is_first { per_artist } else { per_artist / 2 })
                .cloned()
                .collect();
            let seed = own.choose(&mut rand::rng()).cloned();
            if let Some(seed) = seed {
                let similar = shuffled(
                    client
                        .similar_songs(&seed.id, per_artist as i64)
                        .await
                        .unwrap_or_default(),
                );
                list = rules::interleave(vec![list, similar]);
            }
            lists.push(list);
        }
        rules::interleave(lists).into_iter().take(size).collect()
    }
}

/// An album mix: the albums' songs not yet played, then songs like one of them.
async fn album_mix(client: &SubsonicClient, ids: &[String], size: usize, queue: &[Song]) -> Vec<Song> {
    let mut own = Vec::new();
    for id in ids {
        own.extend(
            client
                .album_detail(id)
                .await
                .ok()
                .and_then(|d| d.song)
                .unwrap_or_default(),
        );
    }
    let unplayed = fresh(&shuffled(own.clone()), queue);
    if !unplayed.is_empty() {
        return unplayed;
    }
    let Some(seed) = own.choose(&mut rand::rng()).cloned() else {
        return Vec::new();
    };
    client.similar_songs(&seed.id, size as i64).await.unwrap_or_default()
}

/// The sonic service's radio around the seeds and the last song; else the server's
/// similar songs; else anything.
async fn radio(
    app: &Arc<App>,
    client: &SubsonicClient,
    scope: &LibraryScope,
    seeds: &[String],
    queue: &[Song],
    size: usize,
) -> Vec<Song> {
    let recent: Vec<String> = queue.iter().rev().take(5).rev().map(|s| s.id.clone()).collect();
    let mut sonic_seeds: Vec<String> = seeds.to_vec();
    sonic_seeds.shuffle(&mut rand::rng());
    sonic_seeds.truncate(3);
    sonic_seeds.extend(recent.last().cloned());
    let excluding: Vec<String> = queue.iter().map(|s| s.id.clone()).collect();
    if let Some(sonic) = app.sonic.radio(app, &sonic_seeds, &excluding, size, true).await {
        return sonic;
    }
    let picks: HashSet<String> = [
        seeds.choose(&mut rand::rng()).cloned(),
        recent.choose(&mut rand::rng()).cloned(),
    ]
    .into_iter()
    .flatten()
    .collect();
    if picks.is_empty() {
        return Vec::new();
    }
    let mut lists = Vec::new();
    for id in picks {
        lists.push(shuffled(
            client.similar_songs(&id, size as i64).await.unwrap_or_default(),
        ));
    }
    let mixed = rules::interleave(lists);
    if !mixed.is_empty() {
        return mixed;
    }
    client
        .random_songs(size as i64, None, None, None, scope)
        .await
        .unwrap_or_default()
}

// MARK: Radio builder

/// Only the songs in `scope`'s library: the server's similar songs ignore the library.
pub async fn keeping(app: &App, songs: Vec<Song>, scope: &LibraryScope) -> Vec<Song> {
    let Some(library_id) = scope.folder_id() else {
        return songs;
    };
    if songs.is_empty() {
        return songs;
    }
    let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
    match app.native.song_ids_in_library(&ids, library_id).await {
        Ok(inside) => songs.into_iter().filter(|s| inside.contains(&s.id)).collect(),
        Err(error) => {
            app.log(
                "library",
                &format!("could not check which library songs are in: {}", error.message()),
            );
            songs
        }
    }
}

/// Only the albums in `scope`'s library: an artist's page and the sonic service's similar
/// albums span every library the artist is in.
pub async fn keeping_albums(app: &App, albums: Vec<Album>, scope: &LibraryScope) -> Vec<Album> {
    let Some(library_id) = scope.folder_id() else {
        return albums;
    };
    if albums.is_empty() {
        return albums;
    }
    let ids: Vec<String> = albums.iter().map(|a| a.id.clone()).collect();
    match app.native.album_ids_in_library(&ids, library_id).await {
        Ok(inside) => albums.into_iter().filter(|a| inside.contains(&a.id)).collect(),
        Err(error) => {
            app.log(
                "library",
                &format!("could not check which library albums are in: {}", error.message()),
            );
            albums
        }
    }
}

/// An artist's page as one library holds it: its albums in that library only.
pub async fn artist_in_scope(app: &App, mut artist: ArtistDetail, scope: &LibraryScope) -> ArtistDetail {
    if scope.folder_id().is_some() {
        let albums = artist.album.take().unwrap_or_default();
        artist.album = Some(keeping_albums(app, albums, scope).await);
    }
    artist
}

/// A song and the songs like it; topped up with random ones when there are few.
pub async fn mix(app: &App, seed: &Song, scope: &LibraryScope, size: usize) -> Vec<Song> {
    let client = app.tasks_client();
    let mut songs = vec![seed.clone()];
    let mut seen: HashSet<String> = HashSet::from([seed.id.clone()]);
    let similar = keeping(
        app,
        client.similar_songs(&seed.id, size as i64).await.unwrap_or_default(),
        scope,
    )
    .await;
    for song in similar {
        if seen.insert(song.id.clone()) {
            songs.push(song);
        }
    }
    if songs.len() < size / 2 {
        for song in client
            .random_songs(size as i64, None, None, None, scope)
            .await
            .unwrap_or_default()
        {
            if songs.len() >= size {
                break;
            }
            if seen.insert(song.id.clone()) {
                songs.push(song);
            }
        }
    }
    songs
}

pub async fn genre_mix(client: &SubsonicClient, genre: &str, scope: &LibraryScope, size: usize) -> Vec<Song> {
    let random = client
        .random_songs(size as i64, Some(genre), None, None, scope)
        .await
        .unwrap_or_default();
    if !random.is_empty() {
        return random;
    }
    shuffled(
        client
            .songs_by_genre(genre, size as i64, 0, scope)
            .await
            .unwrap_or_default(),
    )
}

/// All of an artist's songs, shuffled, topped up with songs like one of them.
pub async fn artist_radio(app: &App, artist_id: &str, scope: &LibraryScope, size: usize) -> Vec<Song> {
    let client = app.tasks_client();
    let Ok(detail) = client.artist_detail(artist_id).await else {
        return Vec::new();
    };
    let detail = artist_in_scope(app, detail, scope).await;
    let albums = detail.album.clone().unwrap_or_default();
    let fetched = futures::future::join_all(albums.iter().map(|a| {
        let client = client.clone_for_tasks();
        let id = a.id.clone();
        async move {
            client
                .album_detail(&id)
                .await
                .ok()
                .and_then(|d| d.song)
                .unwrap_or_default()
        }
    }))
    .await;
    let mut seen = HashSet::new();
    let mut songs: Vec<Song> = fetched
        .into_iter()
        .flatten()
        .filter(|s| seen.insert(s.id.clone()))
        .collect();
    songs.shuffle(&mut rand::rng());
    if let Some(seed) = songs.first().cloned()
        && songs.len() < size
    {
        let similar = keeping(
            app,
            client.similar_songs(&seed.id, size as i64).await.unwrap_or_default(),
            scope,
        )
        .await;
        for song in similar {
            if songs.len() >= size {
                break;
            }
            if seen.insert(song.id.clone()) {
                songs.push(song);
            }
        }
    }
    songs
}
