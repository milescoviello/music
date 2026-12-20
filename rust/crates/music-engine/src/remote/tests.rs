use super::*;
use crate::models::song;

fn songs(count: usize) -> Vec<Song> {
    (0..count)
        .map(|index| song(&format!("s{}", index), &format!("Track {}", index)))
        .collect()
}

fn json(command: &RemoteCommand) -> serde_json::Value {
    serde_json::to_value(command).unwrap()
}

// MARK: - Commands

#[test]
fn a_command_is_flat_json_with_only_what_it_uses() {
    let object = json(&RemoteCommand::seek(42.0));
    assert_eq!(object.as_object().unwrap().len(), 2);
    assert_eq!(object["action"], "seek");
    assert_eq!(object["seconds"].as_f64(), Some(42.0));
}

#[test]
fn a_typed_command_decodes() {
    let typed = r#"{"action": "move", "index": 3, "to": 7}"#;
    let command: RemoteCommand = serde_json::from_str(typed).unwrap();
    assert_eq!(command, RemoteCommand::at(Action::Move, 3, Some(7)));
}

#[test]
fn playing_songs_carries_the_songs_and_leaves_defaults_out() {
    let command = RemoteCommand::play_songs(songs(3), 1, "Glass Harbor", false, 0.0, None, false);
    let object = json(&command);
    assert!(object.get("shuffled").is_none());
    assert!(object.get("paused").is_none());
    assert!(object.get("seconds").is_none());
    let text = serde_json::to_string(&command).unwrap();
    let decoded: RemoteCommand = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded, command);
    let decoded_songs = decoded.songs.clone().unwrap();
    let ids: Vec<&str> = decoded_songs.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s0", "s1", "s2"]);
}

// MARK: - Window

#[test]
fn a_short_queue_is_sent_whole() {
    assert_eq!(window_range(0, 12), 0..12);
    assert_eq!(window_range(11, 12), 0..12);
}

/// Moved in steps of fifty, so a long queue is re-sent every fifty tracks, and always
/// with at least `behind` tracks of history and a couple of hundred to come.
#[test]
fn a_long_queues_window_moves_in_steps() {
    let count = 28_000;
    assert_eq!(window_range(0, count), 0..300);
    assert_eq!(window_range(74, count), 0..300);
    assert_eq!(window_range(75, count), 50..350);
    assert_eq!(window_range(124, count), 50..350);
    let mut position = 0;
    while position < 5_000 {
        let range = window_range(position, count);
        assert!(range.contains(&position));
        assert!(position.saturating_sub(range.start) >= position.min(25));
        assert!(range.end - position > 200);
        position += 7;
    }
}

#[test]
fn the_end_of_a_long_queue_keeps_a_full_window() {
    assert_eq!(window_range(999, 1_000), 700..1_000);
}

#[test]
fn the_window_is_in_play_order() {
    let mut queue = PlaybackQueue::make(songs(5), 0, false, "Mix", RepeatMode::Off, None, None);
    queue.order = vec![4, 2, 0, 1, 3];
    queue.position = 1;
    let window = RemoteQueue::from_queue(&queue);
    assert_eq!(window.offset, 0);
    assert_eq!(window.count, 5);
    let ids: Vec<&str> = window.songs.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s4", "s2", "s0", "s1", "s3"]);
    assert_eq!(window.source, "Mix");
}

// MARK: - Mirror

fn mirror(count: usize, position: usize) -> RemoteMirror {
    let queue = PlaybackQueue::make(songs(count), position, false, "Library", RepeatMode::Off, None, None);
    let mut mirror = RemoteMirror::default();
    mirror.apply_window(RemoteQueue::from_queue(&queue));
    let state = RemoteState {
        song: queue.current().cloned(),
        position,
        ..Default::default()
    };
    mirror.apply_state(state, Date::now());
    mirror
}

#[test]
fn the_phones_queue_is_the_window_numbered_from_zero() {
    let mirror = mirror(1_000, 130);
    assert_eq!(mirror.window().unwrap().offset, 100);
    assert_eq!(mirror.queue().position, 30);
    assert_eq!(mirror.queue().current().unwrap().id, "s130");
    assert_eq!(mirror.queue().order, (0..300).collect::<Vec<_>>());
}

#[test]
fn places_in_the_window_are_translated_back() {
    let mirror = mirror(1_000, 130);
    assert_eq!(
        mirror.translate(RemoteCommand::at(Action::Jump, 35, None)),
        RemoteCommand::at(Action::Jump, 135, None)
    );
    assert_eq!(
        mirror.translate(RemoteCommand::at(Action::Move, 31, Some(40))),
        RemoteCommand::at(Action::Move, 131, Some(140))
    );
    assert_eq!(mirror.translate(RemoteCommand::seek(10.0)), RemoteCommand::seek(10.0));
}

/// The queue view keys its rows by the queue's list; a track change must not rebuild
/// them.
#[test]
fn a_new_position_keeps_the_list() {
    let mut mirror = mirror(20, 3);
    let list = mirror.queue().list_id();
    let mut state = mirror.state().clone();
    state.position = 4;
    state.song = Some(song("s4", "Track 4"));
    mirror.apply_state(state, Date::now());
    assert_eq!(mirror.queue().list_id(), list);
    assert_eq!(mirror.queue().current().unwrap().id, "s4");
}

#[test]
fn a_seek_shows_at_once() {
    let mut mirror = mirror(5, 0);
    let now = Date::now();
    mirror.anticipate(&RemoteCommand::seek(90.0), now);
    assert_eq!(mirror.elapsed(now), 90.0);
}

// MARK: - Time

#[test]
fn time_moves_only_while_playing() {
    let mut state = RemoteState {
        elapsed: 10.0,
        duration: 100.0,
        ..Default::default()
    };
    assert_eq!(state.elapsed_after(5.0), 10.0);
    state.is_playing = true;
    assert_eq!(state.elapsed_after(5.0), 15.0);
    state.speed = 1.5;
    assert_eq!(state.elapsed_after(4.0), 16.0);
    assert_eq!(state.elapsed_after(500.0), 100.0);
    state.is_buffering = true;
    assert_eq!(state.elapsed_after(5.0), 10.0);
}

#[test]
fn only_what_extrapolation_misses_is_news() {
    let previous = RemoteState {
        is_playing: true,
        elapsed: 10.0,
        duration: 200.0,
        ..Default::default()
    };

    let mut later = previous.clone();
    later.elapsed = 13.2;
    assert!(!later.differs_from(&previous, 3.0, 1.0));

    let mut seeked = previous.clone();
    seeked.elapsed = 60.0;
    assert!(seeked.differs_from(&previous, 3.0, 1.0));

    let mut paused = later.clone();
    paused.is_playing = false;
    assert!(paused.differs_from(&previous, 3.0, 1.0));

    let mut louder = later.clone();
    louder.volume = 0.5;
    assert!(louder.differs_from(&previous, 3.0, 1.0));
}

/// A device following another for its lyrics is told of a smaller slip than a remote.
#[test]
fn a_tighter_tolerance_hears_a_smaller_slip() {
    let previous = RemoteState {
        is_playing: true,
        elapsed: 10.0,
        duration: 200.0,
        ..Default::default()
    };

    let mut slipped = previous.clone();
    slipped.elapsed = 13.5;
    assert!(!slipped.differs_from(&previous, 3.0, 1.0));
    assert!(slipped.differs_from(&previous, 3.0, 0.3));

    let mut on_time = previous.clone();
    on_time.elapsed = 13.1;
    assert!(!on_time.differs_from(&previous, 3.0, 0.3));

    // Its time following yet another device: only what changes here is news.
    let mut paused = previous.clone();
    paused.is_playing = false;
    let mut moved = paused.clone();
    moved.elapsed = 40.0;
    assert!(!moved.differs_from(&paused, 3.0, f64::INFINITY));
    moved.position = 1;
    assert!(moved.differs_from(&paused, 3.0, f64::INFINITY));
}

// MARK: - Event stream

#[test]
fn events_are_read_at_their_data_line() {
    let mut parser = events::Parser::new();
    let lines = [
        ": ping",
        "event: state",
        r#"data: {"isPlaying":true}"#,
        // URLSession's line reader drops the blank line that ends an event.
        "event: queue\r",
        "data:{}",
        "",
        "data: bare",
    ];
    let collected: Vec<events::Event> = lines.iter().filter_map(|line| parser.feed(line)).collect();
    assert_eq!(
        collected,
        vec![
            events::Event {
                name: "state".into(),
                data: r#"{"isPlaying":true}"#.into()
            },
            events::Event {
                name: "queue".into(),
                data: "{}".into()
            },
            events::Event {
                name: "message".into(),
                data: "bare".into()
            },
        ]
    );
}

#[test]
fn a_frame_parses_back() {
    let data = serde_json::to_string(&RemoteState::default()).unwrap();
    let mut parser = events::Parser::new();
    let collected: Vec<events::Event> = events::frame("state", &data)
        .split('\n')
        .filter_map(|line| parser.feed(line))
        .collect();
    assert_eq!(
        collected,
        vec![events::Event {
            name: "state".into(),
            data
        }]
    );
}

// MARK: - Handoff choice

fn peer(id: &str, playing: bool, saved_at: Option<Date>, count: usize) -> RemoteNow {
    let state = RemoteState {
        is_playing: playing,
        ..Default::default()
    };
    RemoteNow {
        id: id.into(),
        name: id.into(),
        list_id: format!("L-{}", id),
        count,
        state,
        saved_at,
    }
}

#[test]
fn a_device_playing_is_taken_over_whatever_the_times() {
    let t0 = Date::from_unix(1_800_000_000.0);
    let choice = choose(
        &[
            peer("phone", true, Some(t0), 10),
            peer("framework", false, Some(t0.adding(60.0)), 10),
        ],
        Some(t0.adding(120.0)),
        Some(t0.adding(300.0)),
    );
    assert_eq!(choice, HandoffChoice::TakeOver { peer: "phone".into() });
}

#[test]
fn a_paused_device_listened_to_more_recently_is_carried_on_from() {
    let t0 = Date::from_unix(1_800_000_000.0);
    let choice = choose(&[peer("phone", false, Some(t0.adding(30.0)), 10)], None, Some(t0));
    assert_eq!(choice, HandoffChoice::ContinueFrom { peer: "phone".into() });
}

#[test]
fn this_devices_own_newer_queue_stays() {
    let t0 = Date::from_unix(1_800_000_000.0);
    let choice = choose(&[peer("phone", false, Some(t0), 10)], Some(t0), Some(t0.adding(30.0)));
    assert_eq!(choice, HandoffChoice::Here);
}

/// Two clocks are never quite the same: half a second newer is not newer.
#[test]
fn a_seconds_difference_is_not_newer() {
    let t0 = Date::from_unix(1_800_000_000.0);
    let choice = choose(&[peer("phone", false, Some(t0.adding(0.5)), 10)], None, Some(t0));
    assert_eq!(choice, HandoffChoice::Here);
}

/// Nobody answered directly: the server's queue, saved by another device since.
#[test]
fn the_server_when_no_device_answers() {
    let t0 = Date::from_unix(1_800_000_000.0);
    assert_eq!(choose(&[], Some(t0.adding(20.0)), Some(t0)), HandoffChoice::Server);
    assert_eq!(choose(&[], Some(t0.adding(20.0)), None), HandoffChoice::Server);
}

/// A pause reaches the server a few seconds after it happens, from the same device:
/// the device itself has the exact place.
#[test]
fn the_device_over_its_own_save_on_the_server() {
    let t0 = Date::from_unix(1_800_000_000.0);
    let choice = choose(
        &[peer("phone", false, Some(t0.adding(10.0)), 10)],
        Some(t0.adding(13.0)),
        Some(t0),
    );
    assert_eq!(choice, HandoffChoice::ContinueFrom { peer: "phone".into() });
}

#[test]
fn a_device_with_nothing_queued_is_no_source() {
    let t0 = Date::from_unix(1_800_000_000.0);
    let choice = choose(&[peer("phone", true, Some(t0), 0)], None, None);
    assert_eq!(choice, HandoffChoice::Here);
}

// MARK: - The pairing link

#[test]
fn now_reads_as_the_swift_apps_write_it() {
    // Swift's `listID`, not `listId`: what every iPhone and Swift desktop sends.
    let text = r#"{"id":"dev-1","name":"Desk","listID":"L-1","count":3,"savedAt":12.5,
        "state":{"isPlaying":true,"isBuffering":false,"elapsed":4.5,"duration":200,"speed":1,"volume":1,
                 "position":1,"repeatMode":"off","canAddToUpNext":true}}"#;
    let now: RemoteNow = serde_json::from_str(text).expect("decodes");
    assert_eq!(now.list_id, "L-1");
    let back = serde_json::to_value(&now).unwrap();
    assert_eq!(back["listID"], "L-1");
    assert!(back.get("listId").is_none());
}

#[test]
fn round_trips() {
    let link = PairingLink {
        id: "A1-B2".into(),
        name: "Studio Laptop & co".into(),
        port: 47823,
        addresses: vec!["192.168.0.20".into(), "100.64.0.7".into()],
        key: "00ff".into(),
    };
    let url = link.url();
    assert!(url.starts_with("music-remote://pair?"));
    let read = PairingLink::parse(&url).expect("parses back");
    assert_eq!(read, link);
    // As `URLComponents` writes it: commas and colons as they are, a space escaped.
    let spaced = PairingLink {
        name: "Desk A&B".into(),
        addresses: vec!["192.0.2.1".into(), "100.64.0.2".into()],
        ..link
    };
    let url = spaced.url();
    assert!(url.contains("&a=192.0.2.1,100.64.0.2&"), "{url}");
    assert!(url.contains("n=Desk%20A%26B"), "{url}");
    assert_eq!(PairingLink::parse(&url).unwrap(), spaced);
}

#[test]
fn refuses_other_links() {
    assert!(PairingLink::parse("https://example.com/pair?id=a&k=b&a=1.2.3.4").is_none());
    assert!(
        PairingLink::parse("music-remote://pair?id=a&a=1.2.3.4").is_none(),
        "no key"
    );
    assert!(
        PairingLink::parse("music-remote://pair?id=a&k=b").is_none(),
        "nowhere to reach it"
    );
}

#[test]
fn port_defaults() {
    let link = PairingLink::parse("music-remote://pair?id=a&k=b&a=10.0.0.2").expect("parses");
    assert_eq!(link.port, DEFAULT_PORT);
    assert_eq!(link.addresses, vec!["10.0.0.2"]);
}

// MARK: - Media ranges

#[test]
fn byte_ranges_come_back_as_asked() {
    assert_eq!(media::range(Some("bytes=0-99"), 1000, 0), Some(0..100));
    assert_eq!(media::range(Some("bytes=100-"), 1000, 0), Some(100..1000));
    assert_eq!(media::range(Some("bytes=-200"), 1000, 0), Some(800..1000));
    assert_eq!(media::range(Some("bytes=950-"), 1000, 50), Some(950..1000));
    assert_eq!(media::range(Some("bytes=0-"), 1000, 100), Some(0..100));
    assert_eq!(media::range(None, 1000, 0), None);
    assert_eq!(media::range(Some("bytes=abc"), 1000, 0), None);
}

#[test]
fn content_types() {
    assert_eq!(media::content_type("flac"), "audio/flac");
    assert_eq!(media::content_type("M4A"), "audio/mp4");
    assert_eq!(media::content_type("opus"), "audio/ogg");
    assert_eq!(media::content_type("xyz"), "application/octet-stream");
}

// MARK: - Signal path

#[test]
fn the_signal_path_goes_with_the_state_in_the_phones_words() {
    use crate::signal_path::{Effect, SignalPath, Step, StepKind, Verdict};
    let state = RemoteState {
        signal_path: Some(SignalPath {
            verdict: Verdict::BitPerfect,
            high_resolution: true,
            summary: "Bit-perfect".into(),
            steps: vec![Step {
                kind: StepKind::Source,
                title: "Source".into(),
                detail: "FLAC, 24-bit, 96 kHz".into(),
                effect: Effect::Keeps,
            }],
        }),
        ..Default::default()
    };
    let json = serde_json::to_value(&state).unwrap();
    assert_eq!(json["signalPath"]["verdict"], "bitPerfect");
    assert_eq!(json["signalPath"]["highResolution"], true);
    assert_eq!(json["signalPath"]["steps"][0]["kind"], "source");
    assert_eq!(json["signalPath"]["steps"][0]["effect"], "keeps");
    let back: RemoteState = serde_json::from_value(json).unwrap();
    assert_eq!(back, state);
    let older: RemoteState = serde_json::from_str(r#"{"isPlaying":true}"#).unwrap();
    assert_eq!(older.signal_path, None);
    assert!(!serde_json::to_string(&older).unwrap().contains("signalPath"));
}
