//! Plexamp's Autoplay: when the queue is about to run out, what plays next. (Swift:
//! `AutoplayChoice`, `AutoplayRules`, `PlaylistRadio`, `OfflinePicks`, `AutoplayMemory`,
//! `AutoplayService`.)
//!
//! A few seconds after the end of the queue changes, every choice that makes sense for it
//! is worked out concretely -- not "Next Album" but the album itself, with its cover -- and
//! shown as a carousel at the bottom of Up Next, with the songs the selected one will add
//! listed under it. Those songs are added when the last track is nearly over, or at once
//! when next is pressed on it or one of them is tapped.
//!
//! The selection is remembered separately for a queue that ended with an album and one
//! that did not, as Plexamp does: after an album you usually want the next one, after a
//! playlist you do not.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::{BoxFuture, FutureExt, Shared};
use rand::Rng;
use rand::seq::SliceRandom;

use music_core::models::{Album, Artist, ArtistDetail, Song};
use music_core::settings::{Settings, Value};

use crate::app::{App, Event};
use crate::mix::song_identity;
use crate::models::RepeatMode;
use crate::queue::PlaybackQueue;

/// What Autoplay can put on when the queue runs out. The numbers are Plexamp's own ids, so
/// the two stored settings mean what they do there -- except Playlist Radio, which Plexamp
/// does not have, numbered well clear of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AutoplayChoice {
    Silence = 0,
    PreviousAlbum = 1,
    NextAlbum = 2,
    SimilarAlbum = 3,
    ArtistMix = 4,
    ArtistRadio = 5,
    SimilarArtists = 7,
    Decade = 9,
    LibraryRadio = 10,
    TrackRadio = 11,
    PlaylistRadio = 100,
}

impl AutoplayChoice {
    pub const ALL: [AutoplayChoice; 11] = [
        Self::Silence,
        Self::PreviousAlbum,
        Self::NextAlbum,
        Self::SimilarAlbum,
        Self::ArtistMix,
        Self::ArtistRadio,
        Self::SimilarArtists,
        Self::Decade,
        Self::LibraryRadio,
        Self::TrackRadio,
        Self::PlaylistRadio,
    ];

    pub fn raw(self) -> i64 {
        self as i64
    }

    pub fn from_raw(raw: i64) -> Option<AutoplayChoice> {
        Self::ALL.into_iter().find(|c| c.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Silence => "Silence",
            Self::PreviousAlbum => "Previous Album",
            Self::NextAlbum => "Next Album",
            Self::SimilarAlbum => "Similar Album",
            Self::ArtistMix => "Artist Mix",
            Self::ArtistRadio => "Artist Radio",
            Self::SimilarArtists => "Similar Artists",
            Self::Decade => "Decade",
            Self::LibraryRadio => "Library Radio",
            Self::TrackRadio => "Track Radio",
            Self::PlaylistRadio => "Playlist Radio",
        }
    }

    /// The SF Symbol Swift shows; the desktop maps it to its own icon.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Silence => "moon.zzz",
            Self::PreviousAlbum => "backward.end",
            Self::NextAlbum => "forward.end",
            Self::SimilarAlbum => "square.stack",
            Self::ArtistMix => "person.wave.2",
            Self::ArtistRadio | Self::TrackRadio | Self::LibraryRadio => "dot.radiowaves.left.and.right",
            Self::SimilarArtists => "person.2",
            Self::Decade => "calendar",
            Self::PlaylistRadio => "music.note.list",
        }
    }

    /// Plexamp adds 20 tracks of a radio and 30 of anything else.
    pub fn track_count(self) -> usize {
        match self {
            Self::ArtistRadio | Self::TrackRadio | Self::LibraryRadio | Self::PlaylistRadio => 20,
            _ => 30,
        }
    }

    /// Whether it plays its tracks in their own order -- an album -- rather than shuffled.
    pub fn is_album(self) -> bool {
        matches!(self, Self::PreviousAlbum | Self::NextAlbum | Self::SimilarAlbum)
    }
}

/// Plexamp's Autoplay rules, apart from the fetching so they are tested.
pub mod rules;

/// Playlist Radio: what comes after a playlist, from the whole of it rather than its last
/// song. Each time a few of its songs are drawn -- the later in the play order the likelier
/// -- and a radio around each is taken in turn. Around each separately: the sonic service
/// blends several seeds into their average, and the average of a playlist that is half one
/// thing and half another sounds like neither half.
pub mod playlist_radio;

mod offline;
pub use offline::offline_picks;

mod choosing;
mod memory;
pub use memory::AutoplayMemory;

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

mod keys {
    pub const ENABLED: &str = "autoplay.enabled";
    pub const ALBUM_CHOICE: &str = "autoplay.albumChoice";
    pub const OTHER_CHOICE: &str = "autoplay.otherChoice";
    pub const ALBUM_DIRECTION: &str = "autoplay.albumDirection";
    pub const MEMORY: &str = "autoplay.recentlyAdded";
}

/// What to fetch when an option is chosen, worked out with the option.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    Nothing,
    Album {
        id: String,
    },
    ArtistMix {
        id: String,
        name: String,
    },
    ArtistRadio {
        artist_id: String,
        seed: Song,
    },
    TrackRadio(Song),
    /// The playlist, in play order: a few are drawn from it each time.
    PlaylistRadio {
        pool: Vec<Song>,
    },
    SimilarArtists {
        seed: Song,
    },
    Decade {
        start: i64,
    },
    Library,
}

/// One card of the carousel.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoplayOption {
    pub choice: AutoplayChoice,
    pub title: String,
    pub subtitle: String,
    pub cover_art: Option<String>,
    pub plan: Plan,
}

impl AutoplayOption {
    fn new(
        choice: AutoplayChoice,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        cover_art: Option<String>,
        plan: Plan,
    ) -> Self {
        AutoplayOption {
            choice,
            title: title.into(),
            subtitle: subtitle.into(),
            cover_art,
            plan,
        }
    }

    /// The one option there is with no server: songs on this device.
    fn offline() -> Self {
        Self::new(
            AutoplayChoice::LibraryRadio,
            "On This Device",
            "Songs downloaded here",
            None,
            Plan::Nothing,
        )
    }

    fn library() -> Self {
        Self::new(
            AutoplayChoice::LibraryRadio,
            AutoplayChoice::LibraryRadio.title(),
            "Anything from your library",
            None,
            Plan::Library,
        )
    }
}

/// What the controller says about the queue with each change.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct QueueAbout {
    pub remote: bool,
    pub self_extending: bool,
    pub generation: u64,
}

#[derive(Default)]
struct State {
    queue: Arc<PlaybackQueue>,
    about: QueueAbout,
    queue_key: Option<String>,
    options: Vec<AutoplayOption>,
    selected: Option<AutoplayChoice>,
    ended_with_album: bool,
    is_adding: bool,
    upcoming: Vec<Song>,
    upcoming_option: Option<AutoplayOption>,
    upcoming_key: Option<String>,
    previewing: Option<Shared<BoxFuture<'static, ()>>>,
}

/// What the screens show of Autoplay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoplayView {
    pub is_active: bool,
    pub options: Vec<AutoplayOption>,
    pub selected: Option<AutoplayChoice>,
    pub ended_with_album: bool,
    pub is_adding: bool,
    pub upcoming: Vec<Song>,
    pub upcoming_option: Option<AutoplayOption>,
}

pub struct AutoplayService {
    settings: Settings,
    state: Mutex<State>,
    memory: Mutex<AutoplayMemory>,
    /// Bumped to cancel the options being worked out.
    compute_ticket: AtomicU64,
    preview_ticket: AtomicU64,
    adding: tokio::sync::Mutex<()>,
}

impl AutoplayService {
    pub fn new(settings: &Settings) -> AutoplayService {
        AutoplayService {
            settings: settings.clone(),
            state: Mutex::new(State::default()),
            memory: Mutex::new(AutoplayMemory::load(settings)),
            compute_ticket: AtomicU64::new(0),
            preview_ticket: AtomicU64::new(0),
            adding: tokio::sync::Mutex::new(()),
        }
    }

    // MARK: Settings

    pub fn is_enabled(&self) -> bool {
        self.settings.bool_or(keys::ENABLED, true)
    }

    pub fn set_enabled(app: &Arc<App>, on: bool) {
        let me = &app.autoplay;
        let was = me.is_enabled();
        me.settings.set(keys::ENABLED, on);
        music_core::settings_log::changed_bool("Autoplay", was, on);
        me.state.lock().unwrap().queue_key = None;
        Self::recompute(app);
    }

    /// Plexamp's Album Direction: after an album, offer the next one or the previous one.
    pub fn album_direction(&self) -> AutoplayChoice {
        self.settings
            .int(keys::ALBUM_DIRECTION)
            .and_then(AutoplayChoice::from_raw)
            .unwrap_or(AutoplayChoice::NextAlbum)
    }

    pub fn set_album_direction(app: &Arc<App>, direction: AutoplayChoice) {
        app.autoplay.settings.set(keys::ALBUM_DIRECTION, direction.raw());
        app.autoplay.state.lock().unwrap().queue_key = None;
        Self::recompute(app);
    }

    fn preferred(&self, ended_with_album: bool) -> AutoplayChoice {
        let key = if ended_with_album {
            keys::ALBUM_CHOICE
        } else {
            keys::OTHER_CHOICE
        };
        self.settings
            .int(key)
            .and_then(AutoplayChoice::from_raw)
            .unwrap_or_else(|| rules::default_choice(ended_with_album, self.album_direction()))
    }

    // MARK: What the screens read

    fn active_for(&self, state: &State) -> bool {
        self.is_enabled()
            && !state.about.remote
            && rules::is_active(
                state.queue.repeat_mode,
                state.queue.up_next_count(),
                state.about.self_extending,
            )
    }

    pub fn is_active(&self) -> bool {
        self.active_for(&self.state.lock().unwrap())
    }

    pub fn view(&self) -> AutoplayView {
        let state = self.state.lock().unwrap();
        AutoplayView {
            is_active: self.active_for(&state),
            options: state.options.clone(),
            selected: state.selected,
            ended_with_album: state.ended_with_album,
            is_adding: state.is_adding,
            upcoming: state.upcoming.clone(),
            upcoming_option: state.upcoming_option.clone(),
        }
    }

    // MARK: Choosing

    pub fn select(app: &Arc<App>, choice: AutoplayChoice) {
        let me = &app.autoplay;
        let (changed, ended_with_album) = {
            let mut state = me.state.lock().unwrap();
            let changed = state.selected != Some(choice);
            state.selected = Some(choice);
            (changed, state.ended_with_album)
        };
        // Offline there is one card, which is not a choice to remember.
        if !app.is_server_unreachable() {
            me.settings.set(
                if ended_with_album {
                    keys::ALBUM_CHOICE
                } else {
                    keys::OTHER_CHOICE
                },
                choice.raw(),
            );
        }
        app.emit(Event::Autoplay);
        if changed {
            Self::preview(app);
        }
    }

    /// The server went silent or came back: the options are worked out again.
    pub fn server_changed(app: &Arc<App>) {
        app.autoplay.state.lock().unwrap().queue_key = None;
        Self::recompute(app);
    }

    fn recompute(app: &Arc<App>) {
        let (queue, about) = {
            let state = app.autoplay.state.lock().unwrap();
            (state.queue.clone(), state.about)
        };
        Self::queue_changed(app, &queue, about);
    }

    // MARK: Working out the options

    /// From the engine thread, on every queue change. Cheap unless the end of the queue
    /// moved, and even then it waits three seconds -- Plexamp's delay -- so a run of edits
    /// costs one pass.
    pub fn queue_changed(app: &Arc<App>, queue: &PlaybackQueue, about: QueueAbout) {
        let me = &app.autoplay;
        let mut state = me.state.lock().unwrap();
        if !std::ptr::eq(&*state.queue, queue) {
            state.queue = Arc::new(queue.clone());
        }
        state.about = about;
        if !me.active_for(&state) {
            me.compute_ticket.fetch_add(1, Ordering::SeqCst);
            let had = !state.options.is_empty() || state.queue_key.is_some() || !state.upcoming.is_empty();
            state.options.clear();
            state.queue_key = None;
            me.clear_upcoming(&mut state);
            drop(state);
            if had {
                app.emit(Event::Autoplay);
            }
            return;
        }
        let key = rules::queue_key(queue);
        if state.queue_key.as_deref() == Some(key.as_str()) {
            return;
        }
        state.queue_key = Some(key);
        state.options.clear();
        me.clear_upcoming(&mut state);
        drop(state);
        app.emit(Event::Autoplay);
        let ticket = me.compute_ticket.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        app.runtime.spawn({
            let app = app.clone();
            async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if app.autoplay.compute_ticket.load(Ordering::SeqCst) == ticket {
                    Self::compute(&app, ticket).await;
                }
            }
        });
    }

    fn clear_upcoming(&self, state: &mut State) {
        self.preview_ticket.fetch_add(1, Ordering::SeqCst);
        state.previewing = None;
        state.upcoming.clear();
        state.upcoming_option = None;
        state.upcoming_key = None;
    }

    /// Songs Autoplay put on, remembered for two weeks. An album is the album, not a pick.
    fn remember(&self, songs: &[Song], option: &AutoplayOption) {
        if option.choice.is_album() {
            return;
        }
        let mut memory = self.memory.lock().unwrap();
        memory.note(songs, now());
        memory.save(&self.settings);
    }

    /// One of the songs under the carousel, tapped: Autoplay's songs go on now, and play
    /// from that one.
    pub fn play_from_upcoming(app: &Arc<App>, index: usize) {
        let me = &app.autoplay;
        let (songs, option) = {
            let state = me.state.lock().unwrap();
            if state.about.remote || index >= state.upcoming.len() {
                return;
            }
            let Some(option) = state.upcoming_option.clone() else {
                return;
            };
            (state.upcoming.clone(), option)
        };
        me.remember(&songs, &option);
        app.log(
            "autoplay",
            &format!(
                "added {} from {}, playing from #{}",
                songs.len(),
                option.title,
                index + 1
            ),
        );
        app.engine_send(move |e| {
            let first = e.playback.queue().order.len();
            e.playback.append(songs);
            e.playback.jump(first + index);
        });
    }

    // MARK: Adding

    /// The songs to add to the end of the queue: those shown under the carousel, or --
    /// when those are not ready or no longer fit -- the selected option's, falling back to
    /// the next option's down to Library Radio. Empty for nothing. The options are worked
    /// out here if they are not ready yet, so a last track that ends first still goes on.
    pub async fn extend(app: &Arc<App>, generation: u64) -> Vec<Song> {
        let me = &app.autoplay;
        let _one_at_a_time = me.adding.lock().await;
        {
            let state = me.state.lock().unwrap();
            if !me.active_for(&state) {
                return Vec::new();
            }
            // A call that waited for the one before finds the queue already topped up.
            if state.queue.up_next_count() > 0 {
                return Vec::new();
            }
        }
        me.set_adding(app, true);
        let songs = Self::extend_now(app, generation).await;
        me.set_adding(app, false);
        songs
    }

    fn set_adding(&self, app: &App, on: bool) {
        self.state.lock().unwrap().is_adding = on;
        app.emit(Event::Autoplay);
    }

    async fn extend_now(app: &Arc<App>, generation: u64) -> Vec<Song> {
        let me = &app.autoplay;
        // No server to ask: songs on this device, the last one's artist and genre first.
        if app.is_server_unreachable() {
            let previewed = {
                let state = me.state.lock().unwrap();
                let queued: HashSet<&str> = state.queue.tracks.iter().map(|s| s.id.as_str()).collect();
                let matches = state
                    .upcoming_option
                    .as_ref()
                    .is_some_and(|o| o.title == AutoplayOption::offline().title)
                    && state.upcoming_key == state.queue_key;
                if matches {
                    state
                        .upcoming
                        .iter()
                        .filter(|s| !queued.contains(s.id.as_str()))
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                }
            };
            let songs = if previewed.is_empty() {
                Self::offline_songs(app)
            } else {
                previewed
            };
            if songs.is_empty() {
                app.log("autoplay", "no server, and nothing on this device to add");
                return Vec::new();
            }
            {
                let mut memory = me.memory.lock().unwrap();
                memory.note(&songs, now());
                memory.save(&me.settings);
            }
            app.log(
                "autoplay",
                &format!("no server: added {} songs on this device", songs.len()),
            );
            return songs;
        }
        if me.state.lock().unwrap().options.is_empty() {
            let ticket = me.compute_ticket.fetch_add(1, Ordering::SeqCst) + 1;
            Self::compute(app, ticket).await;
        }
        let (selected, available) = {
            let state = me.state.lock().unwrap();
            (
                state.selected,
                state.options.iter().map(|o| o.choice).collect::<Vec<_>>(),
            )
        };
        if rules::attempts(selected, &available).is_empty() {
            app.log("autoplay", "Silence chosen: stopping");
            return Vec::new();
        }
        // What Up Next is showing, once it is ready, is what goes on.
        let previewing = me.state.lock().unwrap().previewing.clone();
        if let Some(previewing) = previewing {
            previewing.await;
        }
        let shown = {
            let state = me.state.lock().unwrap();
            match &state.upcoming_option {
                Some(option) if state.upcoming_key == state.queue_key => {
                    let queued: HashSet<&str> = state.queue.tracks.iter().map(|s| s.id.as_str()).collect();
                    let songs: Vec<Song> = state
                        .upcoming
                        .iter()
                        .filter(|s| !queued.contains(s.id.as_str()))
                        .cloned()
                        .collect();
                    (!songs.is_empty()).then(|| (option.clone(), songs))
                }
                _ => None,
            }
        };
        let picked = match shown {
            Some(picked) => Some(picked),
            None => Self::pick(app).await,
        };
        let (now_generation, remote) = app
            .engine_ask(|e| (e.playback.play_generation, e.playback.remote.is_some()))
            .await
            .unwrap_or((generation, false));
        if now_generation != generation || remote {
            app.log("autoplay", "another queue was started meanwhile: adding nothing");
            return Vec::new();
        }
        let Some((option, songs)) = picked else {
            app.log("autoplay", "nothing to add from any option");
            return Vec::new();
        };
        me.remember(&songs, &option);
        app.log("autoplay", &format!("added {} from {}", songs.len(), option.title));
        songs
    }

    /// An option's songs, from the library chosen: most of the server's answers behind them
    /// span every library.
    async fn songs_for(app: &Arc<App>, option: &AutoplayOption) -> Vec<Song> {
        let songs = Self::songs_anywhere(app, option).await;
        crate::station_service::keeping(app, songs, &app.library_scope()).await
    }

    async fn songs_anywhere(app: &Arc<App>, option: &AutoplayOption) -> Vec<Song> {
        let client = app.tasks_client();
        let scope = app.library_scope();
        let count = option.choice.track_count();
        let queued = || -> Vec<String> {
            app.autoplay
                .state
                .lock()
                .unwrap()
                .queue
                .tracks
                .iter()
                .map(|s| s.id.clone())
                .collect()
        };
        match &option.plan {
            Plan::Nothing => Vec::new(),
            Plan::Album { id } => client
                .album_detail(id)
                .await
                .ok()
                .and_then(|d| d.song)
                .unwrap_or_default(),
            Plan::ArtistMix { id, .. } => crate::station_service::artist_radio(app, id, &scope, count).await,
            Plan::ArtistRadio { artist_id, seed } => {
                // The artist and those like them, mixed: Navidrome's similar songs for an
                // artist id come back empty, so this is assembled from both halves.
                let (own, like) = tokio::join!(
                    client.artist_songs(artist_id),
                    client.similar_songs(&seed.id, count as i64)
                );
                let mut mine = own.unwrap_or_default();
                mine.shuffle(&mut rand::rng());
                mine.truncate(count / 3);
                mine.extend(like.unwrap_or_default());
                mine.shuffle(&mut rand::rng());
                mine.truncate(count);
                mine
            }
            Plan::TrackRadio(seed) => {
                if let Some(sonic) = app
                    .sonic
                    .radio(app, std::slice::from_ref(&seed.id), &queued(), count, true)
                    .await
                {
                    return sonic;
                }
                crate::station_service::mix(app, seed, &scope, count + 1)
                    .await
                    .into_iter()
                    .skip(1)
                    .collect()
            }
            Plan::PlaylistRadio { pool } => {
                let seeds = playlist_radio::seeds(pool, playlist_radio::SEED_COUNT, &mut rand::rng());
                let queued = queued();
                let radios = futures::future::join_all(seeds.iter().map(|seed| {
                    let queued = &queued;
                    let scope = &scope;
                    async move {
                        if let Some(found) = app
                            .sonic
                            .radio(
                                app,
                                std::slice::from_ref(&seed.id),
                                queued,
                                playlist_radio::PER_SEED,
                                true,
                            )
                            .await
                        {
                            return found;
                        }
                        crate::station_service::mix(app, seed, scope, playlist_radio::PER_SEED + 1)
                            .await
                            .into_iter()
                            .skip(1)
                            .collect()
                    }
                }))
                .await;
                app.log(
                    "autoplay",
                    &format!(
                        "Playlist Radio around {} of {}",
                        seeds
                            .iter()
                            .map(|s| format!("“{}”", s.title))
                            .collect::<Vec<_>>()
                            .join(", "),
                        pool.len()
                    ),
                );
                // Twice the count: the queued and the lately skipped come out after.
                playlist_radio::interleave(&radios, count * 2)
            }
            Plan::SimilarArtists { seed } => {
                // `getSimilarSongs2` is exactly this: tracks by artists similar to the seed's.
                let artist = seed.primary_artist_id();
                let similar = client
                    .similar_songs(&seed.id, (count * 2) as i64)
                    .await
                    .unwrap_or_default();
                let others: Vec<Song> = similar
                    .iter()
                    .filter(|s| s.primary_artist_id() != artist)
                    .cloned()
                    .collect();
                let mut chosen = if others.is_empty() { similar } else { others };
                chosen.truncate(count);
                chosen
            }
            Plan::Decade { start } => client
                .random_songs(count as i64, None, Some(*start), Some(start + 9), &scope)
                .await
                .unwrap_or_default(),
            Plan::Library => client
                .random_songs(count as i64, None, None, None, &scope)
                .await
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests;
