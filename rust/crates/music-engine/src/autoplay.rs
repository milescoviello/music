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
pub mod rules {
    use super::*;

    /// Autoplay is only offered with fewer than this many tracks up next.
    pub const MAXIMUM_UP_NEXT: usize = 30;

    /// Repeat off, a short enough queue, and not something that keeps itself going: a
    /// station or a mix extends on its own and must not be capped by a carousel.
    pub fn is_active(repeat: RepeatMode, up_next: usize, self_extending: bool) -> bool {
        repeat == RepeatMode::Off && up_next < MAXIMUM_UP_NEXT && !self_extending
    }

    fn tail(queue: &PlaybackQueue) -> Vec<&Song> {
        let start = queue.order.len().saturating_sub(2);
        queue.order[start..]
            .iter()
            .filter_map(|i| queue.tracks.get(*i))
            .collect()
    }

    /// Plexamp's test for "the queue ends with an album": its last two tracks share one.
    pub fn ends_with_album(queue: &PlaybackQueue) -> bool {
        let tail = tail(queue);
        tail.len() == 2 && tail[0].album_id.is_some() && tail[1].album_id == tail[0].album_id
    }

    /// The end of the queue, which the options are worked out for: its last two song ids.
    pub fn queue_key(queue: &PlaybackQueue) -> String {
        tail(queue).iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join("-")
    }

    /// The carousel, in Plexamp's order. After an album there are album-shaped things to
    /// go to next -- the next album or the previous one, whichever Album Direction says;
    /// otherwise only the mixes.
    pub fn choices(ended_with_album: bool, direction: AutoplayChoice) -> Vec<AutoplayChoice> {
        use AutoplayChoice::*;
        let neighbour = if direction == PreviousAlbum {
            PreviousAlbum
        } else {
            NextAlbum
        };
        if ended_with_album {
            vec![
                Silence,
                neighbour,
                SimilarAlbum,
                ArtistMix,
                ArtistRadio,
                TrackRadio,
                PlaylistRadio,
                SimilarArtists,
                Decade,
                LibraryRadio,
            ]
        } else {
            vec![Silence, PlaylistRadio, SimilarArtists, TrackRadio, Decade, LibraryRadio]
        }
    }

    /// Plexamp's defaults: the album in the chosen direction after an album, similar
    /// artists otherwise.
    pub fn default_choice(ended_with_album: bool, direction: AutoplayChoice) -> AutoplayChoice {
        if !ended_with_album {
            AutoplayChoice::SimilarArtists
        } else if direction == AutoplayChoice::PreviousAlbum {
            AutoplayChoice::PreviousAlbum
        } else {
            AutoplayChoice::NextAlbum
        }
    }

    /// The remembered choice if it is on offer, else the first that is not silence, so a
    /// choice that cannot be made here (no next album) does not quietly turn into stopping.
    /// Playlist Radio, not on offer for a queue of a song or two, falls back to Track Radio.
    pub fn selection(preferred: AutoplayChoice, available: &[AutoplayChoice]) -> Option<AutoplayChoice> {
        if available.contains(&preferred) {
            return Some(preferred);
        }
        if preferred == AutoplayChoice::PlaylistRadio && available.contains(&AutoplayChoice::TrackRadio) {
            return Some(AutoplayChoice::TrackRadio);
        }
        available.iter().copied().find(|c| *c != AutoplayChoice::Silence)
    }

    /// What an option's songs add: those not already queued and not skipped early lately
    /// -- unless it is an album, kept whole -- up to its count. `recent`, what Autoplay
    /// added lately, goes last rather than not at all. With `queued_recordings`, a song
    /// queued under one library's id is queued, and its copy in the other is not added.
    pub fn fresh(
        songs: &[Song],
        queued: &HashSet<String>,
        avoided: &HashSet<String>,
        recent: &HashSet<String>,
        queued_recordings: Option<&HashSet<String>>,
        limit: usize,
    ) -> Vec<Song> {
        let mut seen = queued.clone();
        let mut seen_recordings = queued_recordings.cloned().unwrap_or_default();
        let mut kept = Vec::new();
        let mut held_back = Vec::new();
        for song in songs {
            if kept.len() >= limit {
                break;
            }
            let identity = song_identity(song);
            if avoided.contains(&identity) {
                continue;
            }
            if !seen.insert(song.id.clone()) {
                continue;
            }
            if queued_recordings.is_some() && !seen_recordings.insert(identity.clone()) {
                continue;
            }
            if recent.contains(&identity) {
                held_back.push(song.clone());
            } else {
                kept.push(song.clone());
            }
        }
        let room = limit.saturating_sub(kept.len());
        kept.extend(held_back.into_iter().take(room));
        kept
    }

    /// What to try, in order, when the queue runs out: the selection, then every other
    /// choice on offer, then Library Radio, which always has something. Silence, chosen,
    /// is the one way to stop, and is honoured.
    pub fn attempts(selected: Option<AutoplayChoice>, available: &[AutoplayChoice]) -> Vec<AutoplayChoice> {
        if selected == Some(AutoplayChoice::Silence) {
            return Vec::new();
        }
        let mut order = Vec::new();
        for choice in selected
            .into_iter()
            .chain(available.iter().copied())
            .chain([AutoplayChoice::LibraryRadio])
        {
            if choice != AutoplayChoice::Silence && !order.contains(&choice) {
                order.push(choice);
            }
        }
        order
    }

    /// The album after (or before) `album_id` in an artist's discography, oldest first by
    /// year then name. None at either end.
    pub fn neighbour(album_id: &str, albums: &[Album], direction: AutoplayChoice) -> Option<Album> {
        let mut ordered: Vec<&Album> = albums.iter().collect();
        ordered.sort_by(|a, b| {
            (a.year.unwrap_or(0), a.name.to_lowercase()).cmp(&(b.year.unwrap_or(0), b.name.to_lowercase()))
        });
        let index = ordered.iter().position(|a| a.id == album_id)?;
        let target = if direction == AutoplayChoice::PreviousAlbum {
            index.checked_sub(1)?
        } else {
            index + 1
        };
        ordered.get(target).map(|a| (*a).clone())
    }

    /// 1994 -> 1990.
    pub fn decade_start(year: i64) -> i64 {
        year - year.rem_euclid(10)
    }
}

/// Playlist Radio: what comes after a playlist, from the whole of it rather than its last
/// song. Each time a few of its songs are drawn -- the later in the play order the likelier
/// -- and a radio around each is taken in turn. Around each separately: the sonic service
/// blends several seeds into their average, and the average of a playlist that is half one
/// thing and half another sounds like neither half.
pub mod playlist_radio {
    use super::*;

    pub const MINIMUM_SONGS: usize = 4;
    pub const SEED_COUNT: usize = 5;
    /// How much likelier the last song in the play order is to be drawn than the first.
    pub const RECENT_WEIGHT: f64 = 3.0;
    /// Songs asked for around each seed.
    pub const PER_SEED: usize = 8;

    /// The queue as it was started, in play order, one copy of each recording. None with
    /// too few songs, or when they are one album, which has the album cards.
    pub fn pool(queue: &PlaybackQueue) -> Option<Vec<Song>> {
        let base = queue.base_count.unwrap_or(queue.tracks.len());
        let mut seen = HashSet::new();
        let mut songs = Vec::new();
        for &index in &queue.order {
            if index >= base {
                continue;
            }
            let Some(song) = queue.tracks.get(index) else {
                continue;
            };
            if seen.insert(song_identity(song)) {
                songs.push(song.clone());
            }
        }
        let albums: HashSet<&str> = songs.iter().map(|s| s.album_id.as_deref().unwrap_or(&s.id)).collect();
        (songs.len() >= MINIMUM_SONGS && albums.len() > 1).then_some(songs)
    }

    /// `count` of the pool, none twice, the later ones likelier, the most recent first.
    /// All of it, most recent first, when it has no more than `count`.
    pub fn seeds(pool: &[Song], count: usize, rng: &mut impl Rng) -> Vec<Song> {
        if pool.len() <= count {
            return pool.iter().rev().cloned().collect();
        }
        let last = (pool.len() - 1) as f64;
        // Weighted sampling without replacement (Efraimidis and Spirakis): each song gets
        // a key u^(1/weight), and the largest keys win.
        let mut keyed: Vec<(f64, usize)> = (0..pool.len())
            .map(|index| {
                let weight = 1.0 + (RECENT_WEIGHT - 1.0) * index as f64 / last;
                let u: f64 = rng.random_range(f64::MIN_POSITIVE..1.0);
                (u.powf(1.0 / weight), index)
            })
            .collect();
        keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut chosen: Vec<usize> = keyed.into_iter().take(count).map(|k| k.1).collect();
        chosen.sort_by(|a, b| b.cmp(a));
        chosen.into_iter().map(|i| pool[i].clone()).collect()
    }

    /// One from each seed's radio in turn, the first seed's first. Nothing twice, by id or
    /// by recording.
    pub fn interleave(radios: &[Vec<Song>], limit: usize) -> Vec<Song> {
        let mut ids = HashSet::new();
        let mut recordings = HashSet::new();
        let mut result = Vec::new();
        let longest = radios.iter().map(Vec::len).max().unwrap_or(0);
        for row in 0..longest {
            for radio in radios {
                let Some(song) = radio.get(row) else { continue };
                if result.len() >= limit {
                    return result;
                }
                if ids.contains(&song.id) || !recordings.insert(song_identity(song)) {
                    continue;
                }
                ids.insert(song.id.clone());
                result.push(song.clone());
            }
        }
        result
    }
}

/// What Autoplay puts on when there is no server to ask: songs on this device, nearest the
/// last song first -- its artist, then its genre, then anything -- each group shuffled, one
/// copy of a recording, none already queued. Songs put on lately go last rather than out.
pub fn offline_picks(
    here: &[Song],
    last: Option<&Song>,
    queued: &HashSet<String>,
    recent: &HashSet<String>,
    limit: usize,
    rng: &mut impl Rng,
) -> Vec<Song> {
    let mut seen = HashSet::new();
    let candidates: Vec<&Song> = here
        .iter()
        .filter(|s| !queued.contains(&s.id) && seen.insert(song_identity(s)))
        .collect();
    let last_genre = last.and_then(music_core::genre::song_main_genre);
    let rank = |song: &Song| -> usize {
        // By recording, as the memory keeps it (Swift compared song ids with recordings
        // here, so nothing was ever held back offline).
        let late = if recent.contains(&song_identity(song)) { 3 } else { 0 };
        let Some(last) = last else { return late + 2 };
        if song.artist.is_some() && song.artist == last.artist {
            return late;
        }
        if let Some(genre) = music_core::genre::song_main_genre(song)
            && Some(&genre) == last_genre.as_ref()
        {
            return late + 1;
        }
        late + 2
    };
    let mut grouped: HashMap<usize, Vec<Song>> = HashMap::new();
    for song in candidates {
        grouped.entry(rank(song)).or_default().push(song.clone());
    }
    let mut tiers: Vec<usize> = grouped.keys().copied().collect();
    tiers.sort();
    let mut picked = Vec::new();
    for tier in tiers {
        let mut group = grouped.remove(&tier).unwrap_or_default();
        group.shuffle(rng);
        picked.extend(group);
        if picked.len() >= limit {
            break;
        }
    }
    picked.truncate(limit);
    picked
}

/// The songs Autoplay added, and when, for two weeks: what `rules::fresh` holds back. By
/// recording, so the other library's copy of a song is the same song.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoplayMemory {
    /// Recording identity to when Autoplay last added it, seconds since 1970.
    pub added: HashMap<String, f64>,
}

impl AutoplayMemory {
    pub const SPAN: f64 = 14.0 * 86_400.0;

    pub fn note(&mut self, songs: &[Song], now: f64) {
        for song in songs {
            self.added.insert(song_identity(song), now);
        }
        self.forget(now);
    }

    pub fn recent(&self, now: f64) -> HashSet<String> {
        let since = now - Self::SPAN;
        self.added
            .iter()
            .filter(|(_, at)| **at >= since)
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub fn forget(&mut self, now: f64) {
        let since = now - Self::SPAN;
        self.added.retain(|_, at| *at >= since);
    }

    fn load(settings: &Settings) -> AutoplayMemory {
        let mut added = HashMap::new();
        if let Some(Value::Dictionary(dict)) = settings.value(keys::MEMORY) {
            for (key, value) in dict {
                let at = value.as_real().or_else(|| value.as_signed_integer().map(|i| i as f64));
                if let Some(at) = at {
                    added.insert(key, at);
                }
            }
        }
        AutoplayMemory { added }
    }

    fn save(&self, settings: &Settings) {
        let dict: music_core::settings::Dictionary =
            self.added.iter().map(|(k, v)| (k.clone(), Value::Real(*v))).collect();
        settings.set(keys::MEMORY, Value::Dictionary(dict));
    }
}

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

    async fn compute(app: &Arc<App>, ticket: u64) {
        // Every option asks the server; with none, the one option is the songs on this device.
        if app.is_server_unreachable() {
            Self::offline_preview(app);
            return;
        }
        let me = &app.autoplay;
        let queue = me.state.lock().unwrap().queue.clone();
        let Some(last) = queue.order.last().and_then(|i| queue.tracks.get(*i)).cloned() else {
            return;
        };
        let client = app.tasks_client();
        let album_ending = rules::ends_with_album(&queue);

        // The two lookups most options need, made once.
        let mut artist: Option<ArtistDetail> = None;
        let mut similar: Vec<Artist> = Vec::new();
        if let Some(artist_id) = last.primary_artist_id() {
            let (detail, info) = tokio::join!(client.artist_detail(artist_id), client.artist_info(artist_id, 10));
            if let Ok(detail) = detail {
                artist = Some(crate::station_service::artist_in_scope(app, detail, &app.library_scope()).await);
            }
            similar = info.ok().and_then(|i| i.similar_artist).unwrap_or_default();
        }

        let mut built = Vec::new();
        for choice in rules::choices(album_ending, me.album_direction()) {
            if me.compute_ticket.load(Ordering::SeqCst) != ticket {
                return;
            }
            if let Some(option) = Self::option(app, choice, &queue, &last, artist.as_ref(), &similar).await {
                built.push(option);
            }
        }
        if me.compute_ticket.load(Ordering::SeqCst) != ticket {
            return;
        }
        let available: Vec<AutoplayChoice> = built.iter().map(|o| o.choice).collect();
        let selected = rules::selection(me.preferred(album_ending), &available);
        app.log(
            "autoplay",
            &format!(
                "after “{}”: {}; chose {}",
                last.title,
                available.iter().map(|c| c.title()).collect::<Vec<_>>().join(", "),
                selected.map(|c| c.title()).unwrap_or("nothing")
            ),
        );
        {
            let mut state = me.state.lock().unwrap();
            state.ended_with_album = album_ending;
            state.options = built;
            state.selected = selected;
        }
        app.emit(Event::Autoplay);
        Self::preview(app);
    }

    async fn option(
        app: &Arc<App>,
        choice: AutoplayChoice,
        queue: &PlaybackQueue,
        last: &Song,
        artist: Option<&ArtistDetail>,
        similar: &[Artist],
    ) -> Option<AutoplayOption> {
        use AutoplayChoice::*;
        let artist_name = artist
            .map(|a| a.name.clone())
            .or_else(|| last.artist.clone())
            .unwrap_or_else(|| "Artist".into());
        match choice {
            Silence => Some(AutoplayOption::new(
                choice,
                "Silence",
                "The party is over.",
                None,
                Plan::Nothing,
            )),
            NextAlbum | PreviousAlbum => {
                let album_id = last.album_id.as_deref()?;
                let album = rules::neighbour(album_id, &artist?.albums(), choice)?;
                Some(AutoplayOption::new(
                    choice,
                    album.name.clone(),
                    choice.title(),
                    album.cover_art.clone(),
                    Plan::Album { id: album.id },
                ))
            }
            SimilarAlbum => {
                // The sonically nearest album by someone else, when the analysis has it.
                if let Some(album_id) = &last.album_id
                    && let Some(near) = app.sonic.similar_albums_with_singles(app, album_id, 5).await
                    && let Some(album) = crate::station_service::keeping_albums(
                        app,
                        near.into_iter().map(|(album, _)| album).collect(),
                        &app.library_scope(),
                    )
                    .await
                    .into_iter()
                    .next()
                {
                    let subtitle = format!("Similar Album · {}", album.artist.clone().unwrap_or_default());
                    return Some(AutoplayOption::new(
                        choice,
                        album.name.clone(),
                        subtitle,
                        album.cover_art.clone(),
                        Plan::Album { id: album.id },
                    ));
                }
                let client = app.tasks_client();
                for candidate in similar.iter().take(3) {
                    let Ok(detail) = client.artist_detail(&candidate.id).await else {
                        continue;
                    };
                    let detail = crate::station_service::artist_in_scope(app, detail, &app.library_scope()).await;
                    let Some(album) = detail.albums().into_iter().max_by_key(crate::play_counts::album) else {
                        continue;
                    };
                    let subtitle = format!("Similar Album · {}", detail.name);
                    return Some(AutoplayOption::new(
                        choice,
                        album.name.clone(),
                        subtitle,
                        album.cover_art.clone(),
                        Plan::Album { id: album.id },
                    ));
                }
                None
            }
            ArtistMix => {
                let id = last.primary_artist_id()?.to_string();
                Some(AutoplayOption::new(
                    choice,
                    format!("{artist_name} Mix"),
                    choice.title(),
                    last.cover_art.clone(),
                    Plan::ArtistMix { id, name: artist_name },
                ))
            }
            ArtistRadio => {
                let id = last.primary_artist_id()?.to_string();
                Some(AutoplayOption::new(
                    choice,
                    format!("{artist_name} Radio"),
                    choice.title(),
                    last.cover_art.clone(),
                    Plan::ArtistRadio {
                        artist_id: id,
                        seed: last.clone(),
                    },
                ))
            }
            TrackRadio => Some(AutoplayOption::new(
                choice,
                format!("{} Radio", last.title),
                choice.title(),
                last.cover_art.clone(),
                Plan::TrackRadio(last.clone()),
            )),
            PlaylistRadio => {
                let pool = playlist_radio::pool(queue)?;
                let source = &queue.source_description;
                // Not the last song's cover, which Track Radio's card has.
                let cover = pool
                    .iter()
                    .find(|s| s.cover_art.is_some() && s.cover_art != last.cover_art)
                    .and_then(|s| s.cover_art.clone())
                    .or_else(|| pool.first().and_then(|s| s.cover_art.clone()));
                let (title, subtitle) = if source.is_empty() {
                    (choice.title().to_string(), "From the whole queue".to_string())
                } else {
                    (format!("{source} Radio"), choice.title().to_string())
                };
                Some(AutoplayOption::new(
                    choice,
                    title,
                    subtitle,
                    cover,
                    Plan::PlaylistRadio { pool },
                ))
            }
            SimilarArtists => {
                let names: Vec<&str> = similar.iter().take(3).map(|a| a.name.as_str()).collect();
                let subtitle = if names.is_empty() {
                    format!("Like {artist_name}")
                } else {
                    names.join(", ")
                };
                Some(AutoplayOption::new(
                    choice,
                    choice.title(),
                    subtitle,
                    similar.first().and_then(|a| a.cover_art.clone()),
                    Plan::SimilarArtists { seed: last.clone() },
                ))
            }
            Decade => {
                let year = last.year.filter(|y| *y > 0)?;
                let start = rules::decade_start(year);
                Some(AutoplayOption::new(
                    choice,
                    format!("The {start}s"),
                    choice.title(),
                    None,
                    Plan::Decade { start },
                ))
            }
            LibraryRadio => Some(AutoplayOption::library()),
        }
    }

    // MARK: What comes next

    fn offline_preview(app: &Arc<App>) {
        let me = &app.autoplay;
        let songs = Self::offline_songs(app);
        {
            let mut state = me.state.lock().unwrap();
            state.options = vec![AutoplayOption::offline()];
            state.selected = Some(AutoplayChoice::LibraryRadio);
            state.upcoming_option = (!songs.is_empty()).then(AutoplayOption::offline);
            state.upcoming = songs;
            state.upcoming_key = state.queue_key.clone();
        }
        app.emit(Event::Autoplay);
    }

    fn offline_songs(app: &Arc<App>) -> Vec<Song> {
        let here: Vec<Song> = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .entries
            .values()
            .map(|e| e.song.clone())
            .collect();
        let queue = app.autoplay.state.lock().unwrap().queue.clone();
        let queued: HashSet<String> = queue.tracks.iter().map(|s| s.id.clone()).collect();
        let recent = app.autoplay.memory.lock().unwrap().recent(now());
        offline_picks(&here, queue.tracks.last(), &queued, &recent, 10, &mut rand::rng())
    }

    /// Works out `upcoming` for the selection, replacing whatever it was.
    fn preview(app: &Arc<App>) {
        if app.is_server_unreachable() {
            Self::offline_preview(app);
            return;
        }
        let me = &app.autoplay;
        let mut state = me.state.lock().unwrap();
        me.clear_upcoming(&mut state);
        if !me.active_for(&state) || state.options.is_empty() {
            drop(state);
            app.emit(Event::Autoplay);
            return;
        }
        let ticket = me.preview_ticket.load(Ordering::SeqCst);
        let key = state.queue_key.clone();
        let task = {
            let app = app.clone();
            app.runtime.handle().clone().spawn(async move {
                let picked = Self::pick(&app).await;
                let me = &app.autoplay;
                let mut state = me.state.lock().unwrap();
                if me.preview_ticket.load(Ordering::SeqCst) != ticket || state.queue_key != key {
                    return;
                }
                if let Some((option, songs)) = picked {
                    state.upcoming = songs;
                    state.upcoming_option = Some(option);
                    state.upcoming_key = key;
                }
                drop(state);
                app.emit(Event::Autoplay);
            })
        };
        state.previewing = Some(task.map(|_| ()).boxed().shared());
        drop(state);
        app.emit(Event::Autoplay);
    }

    /// The selection's songs, or -- when it has nothing new to give -- the next option's,
    /// down to Library Radio. None with Silence chosen, or when nothing has anything.
    async fn pick(app: &Arc<App>) -> Option<(AutoplayOption, Vec<Song>)> {
        let me = &app.autoplay;
        let (selected, options) = {
            let state = me.state.lock().unwrap();
            (state.selected, state.options.clone())
        };
        let ticket = me.preview_ticket.load(Ordering::SeqCst);
        let available: Vec<AutoplayChoice> = options.iter().map(|o| o.choice).collect();
        for choice in rules::attempts(selected, &available) {
            // The server stopped answering part-way: each option left would wait out its
            // own timeout, one after another.
            if app.is_server_unreachable() {
                return None;
            }
            let option = options
                .iter()
                .find(|o| o.choice == choice)
                .cloned()
                .unwrap_or_else(AutoplayOption::library);
            let songs = Self::songs_for(app, &option).await;
            let queue = me.state.lock().unwrap().queue.clone();
            let queued: HashSet<String> = queue.tracks.iter().map(|s| s.id.clone()).collect();
            // Songs skipped early lately stay out of radio; an album is kept whole.
            let album = option.choice.is_album();
            let avoided = if album { HashSet::new() } else { app.skips_avoided() };
            let recent = if album {
                HashSet::new()
            } else {
                me.memory.lock().unwrap().recent(now())
            };
            let recordings: Option<HashSet<String>> =
                (!album).then(|| queue.tracks.iter().map(song_identity).collect());
            let fresh = rules::fresh(
                &songs,
                &queued,
                &avoided,
                &recent,
                recordings.as_ref(),
                option.choice.track_count(),
            );
            if !fresh.is_empty() {
                return Some((option, fresh));
            }
            app.log(
                "autoplay",
                &format!("{} had nothing new ({} found)", option.choice.title(), songs.len()),
            );
            let _ = ticket;
        }
        None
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
mod tests {
    use super::*;

    fn song(id: &str, album: Option<&str>, artist: &str) -> Song {
        Song {
            id: id.into(),
            title: format!("Song {id}"),
            album_id: album.map(Into::into),
            artist: Some(artist.into()),
            ..Default::default()
        }
    }

    fn queue(songs: Vec<Song>) -> PlaybackQueue {
        let order = (0..songs.len()).collect();
        PlaybackQueue {
            tracks: songs,
            order,
            ..Default::default()
        }
    }

    #[test]
    fn an_album_ending_offers_its_neighbour() {
        let q = queue(vec![song("1", Some("a"), "X"), song("2", Some("a"), "X")]);
        assert!(rules::ends_with_album(&q));
        let choices = rules::choices(true, AutoplayChoice::NextAlbum);
        assert_eq!(choices[1], AutoplayChoice::NextAlbum);
        assert_eq!(
            rules::choices(true, AutoplayChoice::PreviousAlbum)[1],
            AutoplayChoice::PreviousAlbum
        );
        assert_eq!(
            rules::default_choice(false, AutoplayChoice::NextAlbum),
            AutoplayChoice::SimilarArtists
        );
        let mixed = queue(vec![song("1", Some("a"), "X"), song("2", Some("b"), "X")]);
        assert!(!rules::ends_with_album(&mixed));
        assert_eq!(rules::queue_key(&mixed), "1-2");
    }

    #[test]
    fn selection_falls_back_without_stopping() {
        use AutoplayChoice::*;
        assert_eq!(
            rules::selection(NextAlbum, &[Silence, SimilarArtists]),
            Some(SimilarArtists)
        );
        assert_eq!(
            rules::selection(PlaylistRadio, &[Silence, TrackRadio, Decade]),
            Some(TrackRadio)
        );
        assert_eq!(rules::attempts(Some(Silence), &[Silence, Decade]), vec![]);
        assert_eq!(
            rules::attempts(Some(Decade), &[Silence, TrackRadio, Decade]),
            vec![Decade, TrackRadio, LibraryRadio]
        );
        assert_eq!(AutoplayChoice::from_raw(7), Some(SimilarArtists));
        assert_eq!(AutoplayChoice::from_raw(100), Some(PlaylistRadio));
        assert_eq!(rules::decade_start(1994), 1990);
    }

    #[test]
    fn fresh_holds_back_recent_and_skips_queued() {
        let songs = vec![
            song("1", None, "A"),
            song("2", None, "B"),
            song("3", None, "C"),
            song("4", None, "D"),
        ];
        let queued = HashSet::from(["1".to_string()]);
        let recent = HashSet::from([song_identity(&songs[1])]);
        let picked = rules::fresh(&songs, &queued, &HashSet::new(), &recent, Some(&HashSet::new()), 3);
        assert_eq!(
            picked.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["3", "4", "2"]
        );
        let avoided = HashSet::from([song_identity(&songs[2])]);
        let picked = rules::fresh(&songs, &queued, &avoided, &HashSet::new(), None, 10);
        assert_eq!(picked.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["2", "4"]);
    }

    #[test]
    fn neighbours_go_by_year_then_name() {
        let album = |id: &str, name: &str, year: i64| Album {
            id: id.into(),
            name: name.into(),
            year: Some(year),
            ..Default::default()
        };
        let albums = vec![
            album("c", "Third", 2010),
            album("a", "First", 2001),
            album("b", "second", 2001),
        ];
        assert_eq!(
            rules::neighbour("a", &albums, AutoplayChoice::NextAlbum).map(|a| a.id),
            Some("b".into())
        );
        assert_eq!(rules::neighbour("c", &albums, AutoplayChoice::NextAlbum), None);
        assert_eq!(rules::neighbour("a", &albums, AutoplayChoice::PreviousAlbum), None);
        assert_eq!(
            rules::neighbour("c", &albums, AutoplayChoice::PreviousAlbum).map(|a| a.id),
            Some("b".into())
        );
    }

    #[test]
    fn playlist_radio_draws_from_the_queue_as_started() {
        let mut q = queue(vec![
            song("1", Some("a"), "A"),
            song("2", Some("b"), "B"),
            song("3", Some("c"), "C"),
            song("4", Some("d"), "D"),
            song("5", Some("e"), "E"),
        ]);
        q.base_count = Some(4);
        let pool = playlist_radio::pool(&q).unwrap();
        assert_eq!(pool.len(), 4);
        let seeds = playlist_radio::seeds(&pool, 5, &mut rand::rng());
        assert_eq!(
            seeds.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["4", "3", "2", "1"]
        );
        let seeds = playlist_radio::seeds(&pool, 2, &mut rand::rng());
        assert_eq!(seeds.len(), 2);
        assert!(seeds[0].id > seeds[1].id, "most recent first");
        let one_album = queue((1..=5).map(|i| song(&i.to_string(), Some("a"), "A")).collect());
        assert!(playlist_radio::pool(&one_album).is_none());
        let radios = vec![
            vec![song("x", None, "X"), song("y", None, "Y")],
            vec![song("z", None, "Z"), song("x", None, "X")],
        ];
        let mixed = playlist_radio::interleave(&radios, 10);
        assert_eq!(mixed.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["x", "z", "y"]);
    }

    #[test]
    fn offline_picks_go_nearest_first() {
        let last = song("0", None, "A");
        let here = vec![song("1", None, "B"), song("2", None, "A"), song("3", None, "C")];
        let picked = offline_picks(
            &here,
            Some(&last),
            &HashSet::new(),
            &HashSet::new(),
            10,
            &mut rand::rng(),
        );
        assert_eq!(picked[0].id, "2");
        assert_eq!(picked.len(), 3);
    }

    #[test]
    fn memory_forgets_after_two_weeks() {
        let mut memory = AutoplayMemory::default();
        memory.note(&[song("1", None, "A")], 1000.0);
        assert_eq!(memory.recent(1000.0).len(), 1);
        assert!(memory.recent(1000.0 + AutoplayMemory::SPAN + 1.0).is_empty());
        let settings = Settings::memory();
        memory.save(&settings);
        assert_eq!(AutoplayMemory::load(&settings), memory);
    }
}
