//! The transport and the queue, as the phone drives them: the same jobs on the engine thread.

use super::*;

/// The transport, as the desktop's MPRIS object drives it: the same jobs on the engine
/// thread, no new engine surface.
#[uniffi::export]
pub fn play() {
    with_engine(|e| e.send(|g| g.playback.play(false)));
}

#[uniffi::export]
pub fn pause() {
    with_engine(|e| e.send(|g| g.playback.pause()));
}

#[uniffi::export]
pub fn toggle_play_pause() {
    with_engine(|e| e.send(|g| g.playback.toggle_play_pause()));
}

#[uniffi::export]
pub fn next_track() {
    with_engine(|e| e.send(|g| g.playback.next()));
}

#[uniffi::export]
pub fn previous_track() {
    with_engine(|e| e.send(|g| g.playback.previous()));
}

#[uniffi::export]
pub fn seek(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.seek(seconds)));
}

#[uniffi::export]
pub fn set_speed(speed: f32) {
    with_engine(move |e| e.send(move |g| g.playback.set_speed(speed)));
}

#[uniffi::export]
pub fn toggle_shuffle() {
    with_engine(|e| e.send(|g| g.playback.toggle_shuffle()));
}

#[uniffi::export]
pub fn cycle_repeat() {
    with_engine(|e| e.send(|g| g.playback.cycle_repeat()));
}

/// The stream's volume, 0...1: the app's audio backend, not the platform's own.
#[uniffi::export]
pub fn set_volume(level: f64) {
    let level = level.clamp(0.0, 1.0);
    volume_bits().store(level.to_bits(), Ordering::SeqCst);
    if let Some(backend) = backend_slot().lock().unwrap().as_ref() {
        backend.set_volume(level);
    }
}

#[uniffi::export]
pub fn get_volume() -> f64 {
    f64::from_bits(volume_bits().load(Ordering::SeqCst))
}

/// The output built again, playing if it was (`Backend::restart`): the system's media
/// services restarted, and the stream from before plays to nothing.
#[uniffi::export]
pub fn restart_audio_output() {
    if let Some(backend) = backend_slot().lock().unwrap().as_ref() {
        backend.restart();
    }
}

pub(crate) fn songs_of(songs_json: &str) -> Vec<music_core::models::Song> {
    serde_json::from_str(songs_json).unwrap_or_default()
}

pub(crate) fn station_of(station_json: Option<&str>) -> Option<music_engine::stations::Station> {
    station_json.and_then(|s| serde_json::from_str(s).ok())
}

/// Puts a list on to play: the songs as `Song` JSON (camelCase; only `id` and `title`
/// are required, the rest defaults), the 0-based track to start at, where the list came
/// from, shuffled or not, and seconds into the first track. `station_json` is a
/// `Station`'s wire JSON (`{"library":{}}`, `{"decade":{"_0":1997}}`, ...) or nil.
/// (Swift: `PlaybackController.play(songs:startingAt:source:shuffled:startAt:station:)`.)
#[uniffi::export]
pub fn play_songs(
    songs_json: String,
    index: i64,
    source: String,
    shuffled: bool,
    start_at: f64,
    station_json: Option<String>,
) {
    let songs = songs_of(&songs_json);
    let station = station_of(station_json.as_deref());
    let index = usize::try_from(index).unwrap_or(0);
    with_engine(move |e| {
        e.send(move |g| {
            g.playback
                .play_songs(songs, index, &source, shuffled, start_at, station)
        })
    });
}

/// Another device's queue, loaded here paused: `current_id` picks the track (nil takes
/// `index`, 0-based), `uploading` is false when the queue came from that device or the
/// server, which already have it -- this device's copy goes up once it plays.
/// (Swift: `PlaybackController.adopt(songs:currentID:positionSeconds:source:)`.)
#[uniffi::export]
pub fn adopt(
    songs_json: String,
    current_id: Option<String>,
    index: i64,
    position_seconds: f64,
    source: String,
    station_json: Option<String>,
    uploading: bool,
) {
    let songs = songs_of(&songs_json);
    let station = station_of(station_json.as_deref());
    with_engine(move |e| {
        e.send(move |g| {
            let index = current_id
                .as_deref()
                .and_then(|id| songs.iter().position(|s| s.id == id))
                .unwrap_or_else(|| usize::try_from(index).unwrap_or(0));
            g.playback
                .adopt(songs, index, position_seconds, &source, station, uploading);
        });
    });
}

/// The queue as JSON -- the tracks, their order, the position, shuffle, repeat and the
/// source's description -- for the Swift screens to mirror. Read it when the snapshot's
/// queue version changes. (Swift: the player's `queue`.)
#[uniffi::export]
pub fn queue_json() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    with_engine(move |e| {
        let _ = tx.send(e.ask(|g| serde_json::to_string(&g.playback.queue()).ok()).flatten());
    });
    rx.recv().ok().flatten().unwrap_or_else(|| "{}".to_string())
}

/// Puts songs at the end of the queue, right after the track playing (Swift:
/// `PlaybackController.append`). The songs as `Song` JSON, as for `play_songs`.
#[uniffi::export]
pub fn append_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.append(songs)));
}

/// The next tracks, in order, whatever is playing now (Swift: `playNext`).
#[uniffi::export]
pub fn play_next_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.play_next(songs)));
}

/// After the last "Play Next", where "Add to Up Next" puts them (Swift:
/// `addToUpNext`).
#[uniffi::export]
pub fn add_to_up_next_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.add_to_up_next(songs)));
}

/// The picks a carousel offers, put in after one track (Swift:
/// `PlaybackController.insertPicks`).
#[uniffi::export]
pub fn insert_picks(songs_json: String, after_order_index: i64) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| {
        e.send(move |g| {
            g.playback
                .insert_picks(songs, usize::try_from(after_order_index).unwrap_or(0))
        })
    });
}

/// The upcoming tracks a carousel's picks replaced, out of the queue (Swift:
/// `PlaybackController.removeUpcoming`).
#[uniffi::export]
pub fn remove_upcoming(ids: Vec<String>) {
    let ids: std::collections::HashSet<String> = ids.into_iter().collect();
    with_engine(move |e| e.send(move |g| g.playback.remove_upcoming(&ids)));
}

/// Discards the resume position and starts the current track again (Swift:
/// `startOver`).
#[uniffi::export]
pub fn start_over() {
    with_engine(|e| e.send(|g| g.playback.start_over()));
}

/// The queue emptied (Swift: `clearQueue`).
#[uniffi::export]
pub fn clear_queue() {
    with_engine(|e| e.send(|g| g.playback.clear_queue()));
}

/// Plexamp's quick skip: a relative seek within the track, clamped to it (Swift:
/// `PlaybackController.skip(by:)`).
#[uniffi::export]
pub fn skip(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.skip_by(seconds)));
}

/// To another track of the queue, 0-based (Swift: `PlaybackController.jump(toOrderIndex:)`).
#[uniffi::export]
pub fn jump(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.jump(usize::try_from(index).unwrap_or(0))));
}

/// A track out of the queue, 0-based (Swift: `PlaybackController.removeFromQueue(orderIndex:)`).
#[uniffi::export]
pub fn remove_from_queue(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.remove_from_queue(usize::try_from(index).unwrap_or(0))));
}

/// A track to another place in the queue (Swift: `PlaybackController.moveInQueue(from:to:)`).
#[uniffi::export]
pub fn move_in_queue(source: i64, destination: i64) {
    with_engine(move |e| {
        e.send(move |g| {
            g.playback.move_in_queue(
                usize::try_from(source).unwrap_or(0),
                usize::try_from(destination).unwrap_or(0),
            )
        })
    });
}

/// A track to the very end of the queue (Swift: `PlaybackController.moveToEnd(fromOrderIndex:)`).
#[uniffi::export]
pub fn move_to_end(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.move_to_end(usize::try_from(index).unwrap_or(0))));
}

/// The "Couldn't play" strip cleared, for the trouble the engine is still showing
/// (Swift: `PlaybackController.dismissTrouble`).
#[uniffi::export]
pub fn dismiss_trouble(song_id: String, title: String, step: String) {
    let step = match step.as_str() {
        "retrying" => TroubleStep::Retrying,
        "skipped" => TroubleStep::Skipped,
        "stopped" => TroubleStep::Stopped,
        _ => return,
    };
    with_engine(move |e| e.send(move |g| g.playback.dismiss_trouble(&PlayTrouble { song_id, title, step })));
}

/// Something the press waited on, by whoever did the waiting: the handoff asking the
/// paired devices, say (Swift: `PlaybackController.notePressStep`).
#[uniffi::export]
pub fn note_press_step(step: String) {
    with_engine(move |e| e.send(move |g| g.playback.note_press_step(&step)));
}

/// Set while two songs are being compared: moving between them is listening, not a
/// verdict on either (Swift: `CompareView` setting `isComparing`).
#[uniffi::export]
pub fn set_comparing(playing: bool) {
    with_engine(move |e| e.send(move |g| g.playback.is_comparing = playing));
}

/// Let go of the music to another device (Swift: `PlaybackController.release(to:)`).
#[uniffi::export]
pub fn release(device: Option<String>) {
    with_engine(move |e| e.send(move |g| g.playback.release(device.as_deref())));
}

/// Following another device on to another place in the queue both hold (Swift:
/// `PlaybackController.follow(to:at:)`).
#[uniffi::export]
pub fn follow(index: i64, seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.follow(usize::try_from(index).unwrap_or(0), seconds)));
}

/// The followed device's time, shown as this one's while it waits (Swift:
/// `PlaybackController.showFollowed(elapsed:playing:)`).
#[uniffi::export]
pub fn show_followed(seconds: f64, playing: bool) {
    with_engine(move |e| e.send(move |g| g.playback.show_followed(seconds, playing)));
}

/// No longer following: the time stands still again unless this device plays (Swift:
/// `PlaybackController.endFollowing`).
#[uniffi::export]
pub fn end_following() {
    with_engine(|e| e.send(|g| g.playback.end_following()));
}

/// The local queue written to disk now, not at the debounce (Swift:
/// `PlaybackController.persistNow`).
#[uniffi::export]
pub fn persist_now(uploading: bool) {
    with_engine(move |e| e.send(move |g| g.playback.persist_now(uploading)));
}
