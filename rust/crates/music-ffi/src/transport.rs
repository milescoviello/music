use super::*;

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

#[uniffi::export]
pub fn set_volume(level: f64) {
    let level = level.clamp(0.0, 1.0);
    volume_bits().store(level.to_bits(), Ordering::SeqCst);
    if let Some(backend) = backend_slot().get() {
        backend.set_volume(level);
    }
}

#[uniffi::export]
pub fn get_volume() -> f64 {
    f64::from_bits(volume_bits().load(Ordering::SeqCst))
}

/// The system's media services restarted, and the stream from before plays to nothing.
#[uniffi::export]
pub fn restart_audio_output() {
    if let Some(backend) = backend_slot().get() {
        backend.restart();
    }
    crate::sound_ahead::sound_sent_was_lost();
}

pub(crate) fn songs_of(songs_json: &str) -> Vec<music_core::models::Song> {
    serde_json::from_str(songs_json).unwrap_or_default()
}

pub(crate) fn station_of(station_json: Option<&str>) -> Option<music_engine::stations::Station> {
    station_json.and_then(|s| serde_json::from_str(s).ok())
}

/// `station_json` is a `Station`'s wire JSON (`{"library":{}}`, `{"decade":{"_0":1997}}`) or nil.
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

/// `uploading` is false when the queue came from another device or the server, which already have it.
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

#[derive(Debug, uniffi::Record)]
pub struct QueueRead {
    pub list_id: String,
    pub position: i64,
    pub repeat_mode: String,
    /// `None` when the reader's `known` list is still the one.
    pub list_json: Option<String>,
}

#[uniffi::export]
pub fn read_queue(known: String) -> Option<QueueRead> {
    engine_slot()
        .get()?
        .ask(move |engine| read_of(engine.playback.queue(), &known))
}

fn read_of(queue: &music_engine::queue::PlaybackQueue, known: &str) -> QueueRead {
    let list_id = queue.list_id();
    let is_known = known.eq_ignore_ascii_case(&list_id);
    let repeat_mode = serde_json::to_value(queue.repeat_mode).ok();
    QueueRead {
        position: queue.position as i64,
        repeat_mode: repeat_mode
            .and_then(|mode| mode.as_str().map(str::to_string))
            .unwrap_or_default(),
        list_json: (!is_known).then(|| serde_json::to_string(queue).unwrap_or_default()),
        list_id,
    }
}

#[uniffi::export]
pub fn append_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.append(songs)));
}

#[uniffi::export]
pub fn play_next_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.play_next(songs)));
}

#[uniffi::export]
pub fn add_to_up_next_songs(songs_json: String) {
    let songs = songs_of(&songs_json);
    with_engine(move |e| e.send(move |g| g.playback.add_to_up_next(songs)));
}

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

#[uniffi::export]
pub fn remove_upcoming(ids: Vec<String>) {
    let ids: std::collections::HashSet<String> = ids.into_iter().collect();
    with_engine(move |e| e.send(move |g| g.playback.remove_upcoming(&ids)));
}

#[uniffi::export]
pub fn flow_switched() {
    with_engine(|e| e.send(|g| g.playback.flow_switched()));
}

#[uniffi::export]
pub fn start_over() {
    with_engine(|e| e.send(|g| g.playback.start_over()));
}

#[uniffi::export]
pub fn clear_queue() {
    with_engine(|e| e.send(|g| g.playback.clear_queue()));
}

#[uniffi::export]
pub fn skip(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.skip_by(seconds)));
}

#[uniffi::export]
pub fn jump(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.jump(usize::try_from(index).unwrap_or(0))));
}

#[uniffi::export]
pub fn remove_from_queue(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.remove_from_queue(usize::try_from(index).unwrap_or(0))));
}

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

#[uniffi::export]
pub fn move_to_end(index: i64) {
    with_engine(move |e| e.send(move |g| g.playback.move_to_end(usize::try_from(index).unwrap_or(0))));
}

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

#[uniffi::export]
pub fn note_press_step(step: String) {
    with_engine(move |e| e.send(move |g| g.playback.note_press_step(&step)));
}

/// While two songs are compared, moving between them is not a verdict on either.
#[uniffi::export]
pub fn set_comparing(playing: bool) {
    with_engine(move |e| e.send(move |g| g.playback.is_comparing = playing));
}

#[uniffi::export]
pub fn release(device: Option<String>) {
    with_engine(move |e| e.send(move |g| g.playback.release(device.as_deref())));
}

#[uniffi::export]
pub fn follow(index: i64, seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.follow(usize::try_from(index).unwrap_or(0), seconds)));
}

#[uniffi::export]
pub fn show_followed(seconds: f64, playing: bool) {
    with_engine(move |e| e.send(move |g| g.playback.show_followed(seconds, playing)));
}

#[uniffi::export]
pub fn end_following() {
    with_engine(|e| e.send(|g| g.playback.end_following()));
}

#[uniffi::export]
pub fn persist_now(uploading: bool) {
    with_engine(move |e| e.send(move |g| g.playback.persist_now(uploading)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_engine::queue::PlaybackQueue;

    #[test]
    fn a_queue_already_read_gives_its_place_and_not_its_songs() {
        let songs: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|id| music_engine::models::song(id, "Song"))
            .collect();
        let mut queue = PlaybackQueue {
            order: (0..songs.len()).collect(),
            tracks: songs,
            ..PlaybackQueue::default()
        };
        let first = read_of(&queue, "");
        assert!(first.list_json.is_some());
        queue.position = 2;
        let moved = read_of(&queue, &first.list_id.to_uppercase());
        assert_eq!((moved.position, moved.list_json), (2, None));
        assert_eq!(moved.list_id, first.list_id);
        queue.tracks.pop();
        queue.order.pop();
        assert!(read_of(&queue, &first.list_id).list_json.is_some());
    }
}
