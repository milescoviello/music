//! The player: the queue, the browser's audio element, shuffle and repeat, the media keys, and
//! the plays, sent as the apps send them (now playing when a song starts, the play once half of it
//! or four minutes have been heard).

use std::cell::RefCell;

use serde_json::Value;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use web_sys::HtmlAudioElement;

use crate::api::{self, Session};
use crate::{app, shell};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Repeat {
    Off,
    All,
    One,
}

/// The queue and where in it the player is.
#[derive(Debug, Clone, Default)]
pub struct Queue {
    pub songs: Vec<Value>,
    pub index: usize,
    pub shuffle: bool,
    pub repeat: Option<Repeat>,
}

impl Queue {
    pub fn current(&self) -> Option<&Value> {
        self.songs.get(self.index)
    }

    fn repeat(&self) -> Repeat {
        self.repeat.unwrap_or(Repeat::Off)
    }

    /// Where the player goes after this song ends, or nothing at the end of the queue.
    pub fn after(&self, chosen: bool) -> Option<usize> {
        if self.songs.is_empty() {
            return None;
        }
        if self.repeat() == Repeat::One && !chosen {
            return Some(self.index);
        }
        if self.index + 1 < self.songs.len() {
            Some(self.index + 1)
        } else if self.repeat() == Repeat::All {
            Some(0)
        } else {
            None
        }
    }

    /// The song before this one, staying on the first.
    pub fn before(&self) -> usize {
        self.index.saturating_sub(1)
    }

    /// Shuffles what comes after the playing song, keeping it where it is.
    pub fn shuffled(mut self, random: impl Fn(usize) -> usize) -> Queue {
        let start = self.index + 1;
        for i in (start + 1..self.songs.len()).rev() {
            let j = start + random(i - start + 1);
            self.songs.swap(i, j);
        }
        self.shuffle = true;
        self
    }
}

/// When the play of a song this long counts: half of it, or four minutes.
pub fn counts_after(duration: f64) -> f64 {
    (duration / 2.0).min(240.0)
}

struct State {
    audio: HtmlAudioElement,
    queue: Queue,
    sent: bool,
    started_at: f64,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

pub fn queue() -> Queue {
    with(|s| s.queue.clone()).unwrap_or_default()
}

pub fn playing() -> bool {
    with(|s| !s.audio.paused()).unwrap_or(false)
}

pub fn position() -> (f64, f64) {
    with(|s| (s.audio.current_time(), s.audio.duration())).unwrap_or((0.0, 0.0))
}

/// Makes the audio element and listens to it.
pub fn start() {
    let audio = HtmlAudioElement::new().expect("the browser plays audio");
    let on = |event: &str, f: fn()| {
        let callback = Closure::<dyn FnMut()>::new(f);
        let _ = audio.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref());
        callback.forget();
    };
    on("timeupdate", heard);
    on("ended", ended);
    on("play", shell::show_playing);
    on("pause", shell::show_playing);
    on("loadedmetadata", shell::show_playing);
    STATE.with(|s| *s.borrow_mut() = Some(State { audio, queue: Queue::default(), sent: false, started_at: 0.0 }));
    media_keys();
}

fn media_keys() {
    let Some(session) = web_sys::window().map(|w| w.navigator().media_session()) else {
        return;
    };
    let handle = |action: web_sys::MediaSessionAction, f: fn()| {
        let callback = Closure::<dyn FnMut()>::new(f);
        session.set_action_handler(action, Some(callback.as_ref().unchecked_ref()));
        callback.forget();
    };
    handle(web_sys::MediaSessionAction::Play, toggle);
    handle(web_sys::MediaSessionAction::Pause, toggle);
    handle(web_sys::MediaSessionAction::Nexttrack, next);
    handle(web_sys::MediaSessionAction::Previoustrack, previous);
}

/// Plays these songs, from the one at `index`.
pub fn play(songs: Vec<Value>, index: usize, shuffle: bool) {
    let mut queue = Queue { songs, index, shuffle: false, repeat: with(|s| s.queue.repeat).flatten() };
    if shuffle {
        queue.index = 0;
        queue = queue.shuffled(random);
        let first = random(queue.songs.len());
        queue.songs.swap(0, first);
    }
    with(|s| s.queue = queue);
    load(true);
}

/// Adds songs to play next, or at the end.
pub fn add(songs: Vec<Value>, next: bool) {
    let empty = with(|s| {
        let at = if next { (s.queue.index + 1).min(s.queue.songs.len()) } else { s.queue.songs.len() };
        let was_empty = s.queue.songs.is_empty();
        s.queue.songs.splice(at..at, songs);
        was_empty
    });
    if empty == Some(true) {
        load(true);
    }
    shell::show_queue();
}

fn random(below: usize) -> usize {
    (js_sys::Math::random() * below as f64) as usize % below.max(1)
}

fn load(autoplay: bool) {
    let Some(session) = app::session() else { return };
    let song = with(|s| {
        s.sent = false;
        s.started_at = js_sys::Date::now();
        let song = s.queue.current().cloned();
        if let Some(song) = &song {
            s.audio.set_src(&api::stream(&session, song["id"].as_str().unwrap_or("")));
            if autoplay {
                let _ = s.audio.play();
            }
        }
        song
    })
    .flatten();
    if let Some(song) = song {
        announce(&session, &song);
        scrobble(&session, &song, false);
    }
    shell::show_playing();
    shell::show_queue();
}

fn announce(session: &Session, song: &Value) {
    let Some(media) = web_sys::window().map(|w| w.navigator().media_session()) else {
        return;
    };
    if let Ok(metadata) = web_sys::MediaMetadata::new() {
        metadata.set_title(song["title"].as_str().unwrap_or(""));
        metadata.set_artist(song["artist"].as_str().unwrap_or(""));
        metadata.set_album(song["album"].as_str().unwrap_or(""));
        let art = js_sys::Array::new();
        let image = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &image,
            &"src".into(),
            &api::cover(session, song["coverArt"].as_str().unwrap_or(""), 512).into(),
        );
        art.push(&image);
        metadata.set_artwork(&art);
        media.set_metadata(Some(&metadata));
    }
}

fn scrobble(session: &Session, song: &Value, submission: bool) {
    let (session, id) = (session.clone(), song["id"].as_str().unwrap_or("").to_string());
    let time = format!("{}", js_sys::Date::now() as i64);
    wasm_bindgen_futures::spawn_local(async move {
        let flag = if submission { "true" } else { "false" };
        if let Err(why) = api::call(&session, "scrobble", &[("id", &id), ("submission", flag), ("time", &time)]).await {
            web_sys::console::warn_1(&format!("scrobble {id}: {why}").into());
        }
    });
}

fn heard() {
    let due = with(|s| {
        let duration = s.audio.duration();
        let due = !s.sent && duration.is_finite() && s.audio.current_time() >= counts_after(duration);
        if due {
            s.sent = true;
        }
        due.then(|| s.queue.current().cloned()).flatten()
    })
    .flatten();
    if let (Some(song), Some(session)) = (due, app::session()) {
        scrobble(&session, &song, true);
    }
    shell::show_time();
}

fn ended() {
    match with(|s| s.queue.after(false)).flatten() {
        Some(index) => {
            with(|s| s.queue.index = index);
            load(true);
        }
        None => shell::show_playing(),
    }
}

pub fn toggle() {
    with(|s| {
        if s.audio.paused() {
            let _ = s.audio.play();
        } else {
            let _ = s.audio.pause();
        }
    });
}

pub fn next() {
    if let Some(index) = with(|s| s.queue.after(true)).flatten() {
        with(|s| s.queue.index = index);
        load(true);
    }
}

pub fn previous() {
    let restart = with(|s| s.audio.current_time() > 3.0).unwrap_or(false);
    if restart {
        with(|s| s.audio.set_current_time(0.0));
    } else {
        with(|s| s.queue.index = s.queue.before());
        load(true);
    }
}

/// Plays the song at this place in the queue.
pub fn jump(index: usize) {
    with(|s| s.queue.index = index.min(s.queue.songs.len().saturating_sub(1)));
    load(true);
}

pub fn seek(fraction: f64) {
    with(|s| {
        let duration = s.audio.duration();
        if duration.is_finite() {
            s.audio.set_current_time(duration * fraction.clamp(0.0, 1.0));
        }
    });
}

pub fn set_volume(volume: f64) {
    with(|s| s.audio.set_volume(volume.clamp(0.0, 1.0)));
}

pub fn volume() -> f64 {
    with(|s| s.audio.volume()).unwrap_or(1.0)
}

pub fn toggle_shuffle() {
    with(|s| {
        if s.queue.shuffle {
            s.queue.shuffle = false;
        } else {
            s.queue = s.queue.clone().shuffled(random);
        }
    });
    shell::show_playing();
    shell::show_queue();
}

pub fn cycle_repeat() {
    with(|s| {
        s.queue.repeat = Some(match s.queue.repeat() {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        })
    });
    shell::show_playing();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn queue(count: usize, index: usize, repeat: Repeat) -> Queue {
        Queue { songs: (0..count).map(|i| json!({"id": i.to_string()})).collect(), index, shuffle: false, repeat: Some(repeat) }
    }

    #[test]
    fn the_queue_moves_on_as_repeat_says() {
        assert_eq!(queue(3, 0, Repeat::Off).after(false), Some(1));
        assert_eq!(queue(3, 2, Repeat::Off).after(false), None);
        assert_eq!(queue(3, 2, Repeat::All).after(false), Some(0));
        assert_eq!(queue(3, 1, Repeat::One).after(false), Some(1));
        assert_eq!(queue(3, 1, Repeat::One).after(true), Some(2));
        assert_eq!(queue(3, 0, Repeat::Off).before(), 0);
    }

    #[test]
    fn shuffling_keeps_the_playing_song_and_every_song() {
        let shuffled = queue(6, 2, Repeat::Off).shuffled(|n| n - 1);
        assert_eq!(shuffled.songs[2]["id"], "2");
        let mut ids: Vec<String> = shuffled.songs.iter().map(|s| s["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        assert_eq!(ids, ["0", "1", "2", "3", "4", "5"]);
        assert!(shuffled.shuffle);
    }

    #[test]
    fn a_play_counts_after_half_the_song_or_four_minutes() {
        assert_eq!(counts_after(200.0), 100.0);
        assert_eq!(counts_after(900.0), 240.0);
    }
}
