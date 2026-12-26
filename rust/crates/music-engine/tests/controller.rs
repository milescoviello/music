use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use music_core::models::Song;
use music_engine::app::{App, EngineContext, PlayHooks};
use music_engine::context::{AppContext, no_app};
use music_engine::controller::{Job, PlayTrouble, PlaybackController, PlaybackPolicy, RemoteLink, TroubleStep};
use music_engine::guest_dj_service::GuestDJService;
use music_engine::queue_store::PlaybackQueueStore;
use music_engine::remote::{Action, RemoteCommand};
use music_player::output::{AudioOutput, PlayerEvent, Unopened};
use music_player::sample_buffer::SampleBuffer;

#[derive(Default)]
struct Fake {
    elapsed: f64,
    duration: f64,
    holds_current: bool,
    loads: Vec<(Vec<String>, f64)>,
    upcoming: Vec<Vec<String>>,
    plays: usize,
    pauses: usize,
    stops: usize,
    seeks: Vec<f64>,
    replacements: usize,
}

struct FakeOutput(Arc<Mutex<Fake>>);

impl AudioOutput for FakeOutput {
    fn elapsed(&self) -> f64 {
        self.0.lock().unwrap().elapsed
    }
    fn duration(&self) -> f64 {
        self.0.lock().unwrap().duration
    }
    fn is_buffering(&self) -> bool {
        false
    }
    fn holds_current(&self) -> bool {
        self.0.lock().unwrap().holds_current
    }
    fn unopened(&self) -> Option<Unopened> {
        None
    }
    fn set_volume(&mut self, _volume: f32) {}
    fn set_rate(&mut self, _rate: f32) {}
    fn load(&mut self, window: &[Song], start_at: f64) {
        let mut f = self.0.lock().unwrap();
        f.loads.push((window.iter().map(|s| s.id.clone()).collect(), start_at));
        f.holds_current = !window.is_empty();
        f.elapsed = start_at;
    }
    fn update_upcoming(&mut self, songs: &[Song]) {
        self.0
            .lock()
            .unwrap()
            .upcoming
            .push(songs.iter().map(|s| s.id.clone()).collect());
    }
    fn refresh_transitions(&mut self) {}
    fn source_changed(&mut self, _song_id: &str) {}
    fn play(&mut self) {
        self.0.lock().unwrap().plays += 1;
    }
    fn pause(&mut self) {
        self.0.lock().unwrap().pauses += 1;
    }
    fn seek(&mut self, seconds: f64) {
        let mut f = self.0.lock().unwrap();
        f.seeks.push(seconds);
        f.elapsed = seconds;
    }
    fn stop(&mut self) {
        let mut f = self.0.lock().unwrap();
        f.stops += 1;
        f.holds_current = false;
    }
    fn replace_players(&mut self) {
        self.0.lock().unwrap().replacements += 1;
    }
    fn set_spectrum_sink(&mut self, _sink: Option<Arc<Mutex<SampleBuffer>>>) {}
}

fn songs(ids: &[&str]) -> Vec<Song> {
    ids.iter()
        .map(|id| Song {
            id: id.to_string(),
            title: format!("Track {id}"),
            artist: Some(format!("Artist {id}")),
            duration: Some(200),
            ..Default::default()
        })
        .collect()
}

struct Rig {
    player: PlaybackController,
    output: Arc<Mutex<Fake>>,
    jobs: Receiver<Job>,
    _dir: std::path::PathBuf,
}

fn make() -> Rig {
    make_with(no_app())
}

fn make_with(app: Arc<dyn AppContext>) -> Rig {
    let dir = std::env::temp_dir().join(format!("controller-tests-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let output = Arc::new(Mutex::new(Fake::default()));
    let (tx, rx) = channel();
    let player = PlaybackController::new(
        Box::new(FakeOutput(output.clone())),
        app.clone(),
        PlaybackPolicy::new(app),
        PlaybackQueueStore::new(&dir, None),
        tx,
    );
    Rig {
        player,
        output,
        jobs: rx,
        _dir: dir,
    }
}

impl Rig {
    fn event(&mut self, event: PlayerEvent) {
        self.player.handle(event);
        self.answer();
    }
    fn answer(&mut self) {
        while let Ok(job) = self.jobs.recv_timeout(Duration::from_millis(300)) {
            job(&mut self.player);
        }
    }
    fn out(&self) -> std::sync::MutexGuard<'_, Fake> {
        self.output.lock().unwrap()
    }
    fn up_next(&self) -> String {
        let ids: Vec<String> = self.player.queue().up_next().into_iter().map(|s| s.id).collect();
        ids.join(" ")
    }
    fn current(&self) -> Option<String> {
        self.player.current_song.as_ref().map(|s| s.id.clone())
    }
}

#[test]
fn play_starts_at_the_chosen_track() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c"]), 1, "test", false, 0.0, None);
    assert_eq!(r.current().as_deref(), Some("b"));
    assert_eq!(r.out().loads.last().unwrap().0[0], "b");
    assert!(r.player.is_playing);
    assert!(r.out().plays > 0);
}

#[test]
fn next_loads_the_following_track() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None);
    r.player.next();
    assert_eq!(r.current().as_deref(), Some("b"));
    let last = r.out().loads.last().unwrap().clone();
    assert_eq!(last.0[0], "b");
    assert_eq!(last.1, 0.0);
}

#[test]
fn previous_rewinds_first_then_goes_back() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c"]), 1, "test", false, 0.0, None);
    r.event(PlayerEvent::Tick(42.0, true));
    r.player.previous();
    assert_eq!(
        r.current().as_deref(),
        Some("b"),
        "past 3 s, previous restarts the track"
    );
    assert_eq!(r.out().seeks.last(), Some(&0.0));
    r.event(PlayerEvent::Tick(1.0, true));
    r.player.previous();
    assert_eq!(r.current().as_deref(), Some("a"), "at the start, previous goes back");
}

#[test]
fn the_player_moving_on_by_itself_moves_the_queue_without_reloading() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None);
    let loads = r.out().loads.len();
    r.event(PlayerEvent::Advanced(Some("b".into())));
    assert_eq!(r.current().as_deref(), Some("b"));
    assert_eq!(r.player.elapsed(), 0.0);
    assert_eq!(r.out().loads.len(), loads);
}

#[test]
fn next_on_the_last_track_pauses_without_autoplay() {
    let mut r = make();
    r.player.play_songs(songs(&["a"]), 0, "test", false, 0.0, None);
    r.player.next();
    assert_eq!(r.current().as_deref(), Some("a"));
    assert!(!r.player.is_playing);
    assert!(r.out().pauses > 0);
}

#[test]
fn running_off_the_end_of_the_queue_stops() {
    let mut r = make();
    r.player.play_songs(songs(&["a"]), 0, "test", false, 0.0, None);
    assert!(r.player.is_playing);
    r.event(PlayerEvent::Advanced(None));
    assert!(!r.player.is_playing);
    assert_eq!(r.current().as_deref(), Some("a"));
}

#[test]
fn an_unreachable_track_is_held_and_paused() {
    let mut r = make();
    r.player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    r.event(PlayerEvent::Unreachable("a".into()));
    assert_eq!(r.current().as_deref(), Some("a"));
    assert_eq!(r.player.unreachable_song_id.as_deref(), Some("a"));
    assert!(!r.player.is_playing);
    assert!(r.out().pauses > 0);
}

#[test]
fn unreachable_for_another_track_is_ignored() {
    let mut r = make();
    r.player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    r.event(PlayerEvent::Unreachable("b".into()));
    assert_eq!(r.player.unreachable_song_id, None);
    assert!(r.player.is_playing);
}

#[test]
fn play_after_a_failed_load_loads_the_track_again() {
    let mut r = make();
    r.player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    r.event(PlayerEvent::Unreachable("a".into()));
    r.out().holds_current = false;
    let loads = r.out().loads.len();
    r.player.play(true);
    assert!(r.out().loads.len() > loads);
    assert_eq!(r.out().loads.last().unwrap().0[0], "a");
}

#[test]
fn a_song_that_will_not_open_is_tried_again_then_skipped() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None);
    let loads = r.out().loads.len();
    let replaced = r.out().replacements;
    r.event(PlayerEvent::CouldNotOpen("a".into(), false));
    assert_eq!(r.out().loads.len(), loads + 1, "asked for once more");
    assert_eq!(r.out().replacements, replaced + 1, "on new players");
    assert_eq!(r.out().loads.last().unwrap().0[0], "a");
    assert_eq!(r.player.play_trouble().map(|t| t.step), Some(TroubleStep::Retrying));
    assert!(r.player.is_playing);
    r.event(PlayerEvent::CouldNotOpen("a".into(), false));
    assert_eq!(r.current().as_deref(), Some("b"), "then on to the next");
    assert_eq!(
        r.player.play_trouble(),
        Some(&PlayTrouble {
            song_id: "a".into(),
            title: "Track a".into(),
            step: TroubleStep::Skipped
        })
    );
    assert!(r.player.is_playing);
}

#[test]
fn three_songs_in_a_row_that_will_not_play_stop() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c", "d", "e"]), 0, "test", false, 0.0, None);
    for id in ["a", "b", "c"] {
        r.event(PlayerEvent::CouldNotOpen(id.into(), false));
        r.event(PlayerEvent::CouldNotOpen(id.into(), false));
    }
    assert_eq!(r.current().as_deref(), Some("c"));
    assert_eq!(r.player.play_trouble().map(|t| t.step), Some(TroubleStep::Stopped));
    assert!(!r.player.is_playing);
}

#[test]
fn a_song_that_plays_starts_the_count_again() {
    let mut r = make();
    r.player
        .play_songs(songs(&["a", "b", "c", "d", "e"]), 0, "test", false, 0.0, None);
    r.event(PlayerEvent::CouldNotOpen("a".into(), false));
    r.event(PlayerEvent::CouldNotOpen("a".into(), false));
    r.event(PlayerEvent::CouldNotOpen("b".into(), false));
    r.event(PlayerEvent::CouldNotOpen("b".into(), false));
    r.event(PlayerEvent::Tick(1.0, true));
    r.event(PlayerEvent::CouldNotOpen("c".into(), false));
    r.event(PlayerEvent::CouldNotOpen("c".into(), false));
    assert_eq!(r.current().as_deref(), Some("d"));
    assert!(r.player.is_playing);
}

#[test]
fn one_the_output_went_past_is_only_named() {
    let mut r = make();
    r.player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    let loads = r.out().loads.len();
    r.event(PlayerEvent::CouldNotOpen("a".into(), true));
    assert_eq!(r.out().loads.len(), loads);
    assert_eq!(r.player.play_trouble().map(|t| t.step), Some(TroubleStep::Skipped));
    assert_eq!(
        r.player.play_trouble().unwrap().line(Some("b")).as_deref(),
        Some("Skipped \u{201c}Track a\u{201d}: it wouldn't play")
    );
}

#[test]
fn a_tick_adopts_the_players_real_duration() {
    let mut r = make();
    r.player.play_songs(songs(&["a"]), 0, "test", false, 0.0, None);
    r.out().duration = 321.0;
    r.event(PlayerEvent::Tick(5.0, true));
    assert_eq!(r.player.duration, 321.0);
    assert_eq!(r.player.elapsed(), 5.0);
}

#[test]
fn play_after_a_failed_load_uses_new_players() {
    let mut r = make();
    r.player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    r.player.pause();
    r.out().holds_current = false;
    let replaced = r.out().replacements;
    r.player.play(true);
    assert_eq!(r.out().replacements, replaced + 1);
    assert_eq!(r.out().loads.last().unwrap().0[0], "a");
    assert!(r.player.is_playing);
}

#[test]
fn the_systems_reset_notice_is_never_taken_for_a_repeat() {
    let mut r = make();
    r.player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    let replaced = r.out().replacements;
    r.event(PlayerEvent::MediaServicesReset);
    r.event(PlayerEvent::MediaServicesReset);
    assert_eq!(
        r.out().replacements,
        replaced + 1,
        "one restart, however many tracks say so"
    );
    r.player.system_media_reset();
    assert_eq!(
        r.out().replacements,
        replaced + 2,
        "the system's notice makes them again"
    );
    assert_eq!(r.out().loads.last().unwrap().0[0], "a");
    assert!(r.player.is_playing);
}

#[test]
fn the_queue_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("controller-restore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = no_app();
    {
        let (tx, _rx) = channel();
        let output = Arc::new(Mutex::new(Fake::default()));
        let mut player = PlaybackController::new(
            Box::new(FakeOutput(output)),
            app.clone(),
            PlaybackPolicy::new(app.clone()),
            PlaybackQueueStore::new(&dir, None),
            tx,
        );
        player.play_songs(songs(&["a", "b", "c"]), 1, "Album", false, 0.0, None);
        player.handle(PlayerEvent::Tick(12.5, true));
        player.persist_now(false);
    }
    let (tx, _rx) = channel();
    let output = Arc::new(Mutex::new(Fake::default()));
    let mut player = PlaybackController::new(
        Box::new(FakeOutput(output.clone())),
        app.clone(),
        PlaybackPolicy::new(app),
        PlaybackQueueStore::new(&dir, None),
        tx,
    );
    player.restore();
    assert_eq!(player.current_song.as_ref().map(|s| s.id.as_str()), Some("b"));
    assert!(!player.is_playing, "restored paused");
    assert_eq!(output.lock().unwrap().loads.last().unwrap().1, 12.5);
}

#[test]
fn a_restored_track_with_nothing_to_play_it_from_stays_put() {
    let dir = std::env::temp_dir().join(format!("controller-restore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = no_app();
    {
        let (tx, _rx) = channel();
        let output = Arc::new(Mutex::new(Fake::default()));
        let mut player = PlaybackController::new(
            Box::new(FakeOutput(output)),
            app.clone(),
            PlaybackPolicy::new(app.clone()),
            PlaybackQueueStore::new(&dir, None),
            tx,
        );
        player.play_songs(songs(&["a", "b", "c"]), 1, "Album", false, 0.0, None);
        player.persist_now(false);
    }
    let (tx, _rx) = channel();
    let output = Arc::new(Mutex::new(Fake::default()));
    let mut player = PlaybackController::new(
        Box::new(FakeOutput(output.clone())),
        app.clone(),
        PlaybackPolicy::new(app),
        PlaybackQueueStore::new(&dir, None),
        tx,
    );
    player.restore();
    output.lock().unwrap().holds_current = false;
    player.handle(PlayerEvent::Advanced(None));
    assert_eq!(
        player.current_song.as_ref().map(|s| s.id.as_str()),
        Some("b"),
        "the restored track stays"
    );
    assert!(!player.is_playing, "nothing starts on its own");
    assert_eq!(output.lock().unwrap().plays, 0);
    let loads = output.lock().unwrap().loads.len();
    player.play(true);
    assert!(output.lock().unwrap().loads.len() > loads, "play loads it again");
    assert_eq!(output.lock().unwrap().loads.last().unwrap().0[0], "b");
}

struct PhoneHooks {
    plays: Arc<Mutex<Vec<String>>>,
    autoplay: Vec<Song>,
}

impl PlayHooks for PhoneHooks {
    fn played(&self, song: &Song, _at_unix: f64) {
        self.plays.lock().unwrap().push(song.id.clone());
    }
    fn skipped(&self, _song: &Song, _position: f64) {}
    fn has_autoplay(&self) -> bool {
        true
    }
    fn autoplay_songs(&self) -> Vec<Song> {
        self.autoplay.clone()
    }
    fn has_guest_dj(&self) -> bool {
        true
    }
}

fn phone() -> (Arc<App>, Arc<Mutex<Vec<String>>>) {
    let dir = std::env::temp_dir().join(format!("controller-phone-{}", uuid::Uuid::new_v4()));
    let app = App::with(
        music_core::paths::Paths::new(Some(dir), None),
        music_core::settings::Settings::memory(),
    );
    let plays = Arc::new(Mutex::new(Vec::new()));
    *app.play_hooks.write().unwrap() = Some(Box::new(PhoneHooks {
        plays: plays.clone(),
        autoplay: songs(&["x", "y"]),
    }));
    (app, plays)
}

#[test]
fn the_end_of_the_queue_gets_the_songs_the_phones_up_next_showed() {
    let (app, _) = phone();
    let added = EngineContext(app).autoplay_extend(0);
    assert_eq!(added.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["x", "y"]);
}

#[test]
fn a_track_played_to_its_end_is_counted_once_and_by_the_phone() {
    let (app, plays) = phone();
    let before = app.history.count();
    let context: Arc<dyn AppContext> = Arc::new(EngineContext(app.clone()));
    let dir = std::env::temp_dir().join(format!("controller-phone-queue-{}", uuid::Uuid::new_v4()));
    let (tx, _rx) = channel();
    let output = Arc::new(Mutex::new(Fake::default()));
    let mut player = PlaybackController::new(
        Box::new(FakeOutput(output)),
        context.clone(),
        PlaybackPolicy::new(context),
        PlaybackQueueStore::new(&dir, None),
        tx,
    );
    player.play_songs(songs(&["a", "b"]), 0, "test", false, 0.0, None);
    for second in 0..=200 {
        player.handle(PlayerEvent::Tick(second as f64, true));
    }
    player.handle(PlayerEvent::Advanced(Some("b".into())));
    assert_eq!(*plays.lock().unwrap(), ["a"], "counted once");
    assert_eq!(
        app.history.count(),
        before,
        "the phone keeps the history, not the engine"
    );
}

#[test]
fn the_engines_guest_dj_stays_out_of_the_phones() {
    let settings = music_core::settings::Settings::memory();
    settings.set("guestDJ.mode", "freeze");
    settings.set_strings("guestDJ.generated", &["pick".to_string()]);
    let dir = std::env::temp_dir().join(format!("controller-phone-dj-{}", uuid::Uuid::new_v4()));
    let app = App::with(music_core::paths::Paths::new(Some(dir), None), settings.clone());
    assert!(
        GuestDJService::runs_here(&app),
        "on its own (the desktop), the engine's DJ runs"
    );
    *app.play_hooks.write().unwrap() = Some(Box::new(PhoneHooks {
        plays: Arc::new(Mutex::new(Vec::new())),
        autoplay: Vec::new(),
    }));
    assert!(!GuestDJService::runs_here(&app), "beside the phone's DJ, it does not");
    EngineContext(app).queue_replaced();
    assert_eq!(
        settings.strings("guestDJ.generated"),
        Some(vec!["pick".to_string()]),
        "the phone's DJ still knows its picks"
    );
}

#[test]
fn removing_the_last_song_while_it_plays_does_not_play_the_one_before_again() {
    let mut rig = make();
    rig.player.play_songs(songs(&["a", "b"]), 1, "test", false, 0.0, None);
    let plays = rig.out().plays;
    rig.player.remove_from_queue(1);
    assert!(!rig.player.is_playing, "the queue is done");
    assert_eq!(rig.out().plays, plays, "nothing starts");
    assert_eq!(rig.current().as_deref(), Some("a"), "the queue holds what is left");
}

#[test]
fn removing_the_song_playing_plays_the_next() {
    let mut rig = make();
    rig.player
        .play_songs(songs(&["a", "b", "c"]), 1, "test", false, 0.0, None);
    rig.player.remove_from_queue(1);
    assert!(rig.player.is_playing);
    assert_eq!(rig.current().as_deref(), Some("c"));
}

#[derive(Default)]
struct Logged(Mutex<Vec<String>>);

impl AppContext for Logged {
    fn log(&self, area: &str, line: &str) {
        self.0.lock().unwrap().push(format!("{area}: {line}"));
    }
}

struct Sent(Arc<Mutex<Vec<Action>>>);

impl RemoteLink for Sent {
    fn send(&self, command: RemoteCommand) {
        self.0.lock().unwrap().push(command.action);
    }
}

#[test]
fn skips_sent_to_another_device_are_logged() {
    let app = Arc::new(Logged::default());
    let mut rig = make_with(app.clone());
    let sent = Arc::new(Mutex::new(Vec::new()));
    rig.player.control(Box::new(Sent(sent.clone())));
    rig.player.next();
    rig.player.previous();
    assert_eq!(*sent.lock().unwrap(), vec![Action::Next, Action::Previous]);
    let lines = app.0.lock().unwrap();
    for wanted in [
        "controls: next (to the device being controlled)",
        "controls: previous (to the device being controlled)",
    ] {
        assert!(lines.iter().any(|l| l == wanted), "{wanted} not in {lines:?}");
    }
}

#[test]
fn a_skip_here_is_logged_as_a_command() {
    let app = Arc::new(Logged::default());
    let mut rig = make_with(app.clone());
    rig.player
        .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None);
    rig.player.next();
    assert_eq!(rig.current().as_deref(), Some("b"));
    assert!(app.0.lock().unwrap().iter().any(|l| l == "controls: next"));
}

#[derive(Default)]
struct Flowing {
    on: AtomicBool,
    asked: Mutex<Vec<Vec<String>>>,
}

impl AppContext for Flowing {
    fn flows(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }
    fn smooth_order(&self, ids: &[String], start: &str) -> Option<Vec<String>> {
        self.asked.lock().unwrap().push(ids.to_vec());
        let rest = ids[1..].iter().rev().cloned();
        Some(std::iter::once(start.to_string()).chain(rest).collect())
    }
}

#[test]
fn dj_flow_orders_what_is_coming_up_once() {
    let app = Arc::new(Flowing::default());
    let mut rig = make_with(app.clone());
    rig.player
        .play_songs(songs(&["a", "b", "c", "d"]), 0, "test", false, 0.0, None);
    app.on.store(true, Ordering::SeqCst);
    rig.player.flow_switched();
    rig.answer();
    assert_eq!(rig.up_next(), "d c b");
    assert_eq!(
        rig.out().upcoming.last().unwrap(),
        &["d", "c"],
        "the player preloads them"
    );

    rig.player.play_next(songs(&["mine"]));
    rig.player.next();
    rig.answer();
    assert_eq!(rig.current().as_deref(), Some("mine"));
    assert_eq!(rig.up_next(), "d c b");
    assert_eq!(app.asked.lock().unwrap().len(), 1, "nothing new to put in order");

    app.on.store(false, Ordering::SeqCst);
    rig.player.flow_switched();
    assert_eq!(rig.up_next(), "b c d", "the list's own order");
}

#[test]
fn dj_flow_orders_a_list_as_it_starts_and_again_after_a_shuffle() {
    let app = Arc::new(Flowing::default());
    app.on.store(true, Ordering::SeqCst);
    let mut rig = make_with(app.clone());
    rig.player
        .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None);
    rig.answer();
    assert_eq!(rig.up_next(), "c b");
    rig.player.toggle_shuffle();
    rig.answer();
    assert_eq!(app.asked.lock().unwrap().len(), 2);
}

#[test]
fn a_queue_from_another_device_keeps_its_order_under_dj_flow() {
    let app = Arc::new(Flowing::default());
    app.on.store(true, Ordering::SeqCst);
    let mut rig = make_with(app.clone());
    rig.player.adopt(songs(&["a", "b", "c"]), 0, 12.0, "test", None, false);
    rig.answer();
    assert_eq!(rig.up_next(), "b c");
    assert!(app.asked.lock().unwrap().is_empty());
}

#[derive(Default)]
struct Measuring(Mutex<Vec<Vec<String>>>);

impl AppContext for Measuring {
    fn plan_cache(&self, window: &[Song], _upcoming: &[Song], _hold: bool) {
        let ids = window.iter().map(|s| s.id.clone()).collect();
        self.0.lock().unwrap().push(ids);
    }
}

#[test]
fn switching_a_fade_on_measures_the_songs_already_lined_up() {
    let app = Arc::new(Measuring::default());
    let mut rig = make_with(app.clone());
    rig.player
        .play_songs(songs(&["a", "b", "c", "d"]), 0, "test", false, 0.0, None);
    app.0.lock().unwrap().clear();
    rig.player.transition_settings_changed();
    assert_eq!(*app.0.lock().unwrap(), [["a", "b", "c"]]);
}

#[test]
fn the_transitions_to_share_are_the_one_just_heard_and_the_one_to_come() {
    let named = |pair: Option<(Song, Song)>| pair.map(|(from, into)| format!("{} {}", from.id, into.id));
    let mut rig = make();
    rig.player
        .play_songs(songs(&["a", "b", "c"]), 0, "test", false, 0.0, None);
    assert_eq!(named(rig.player.last_transition()), None);
    assert_eq!(named(rig.player.coming_transition()).as_deref(), Some("a b"));
    rig.event(PlayerEvent::Advanced(Some("b".into())));
    assert_eq!(named(rig.player.last_transition()).as_deref(), Some("a b"));
    assert_eq!(named(rig.player.coming_transition()).as_deref(), Some("b c"));
    rig.player.next();
    assert_eq!(
        named(rig.player.last_transition()).as_deref(),
        Some("a b"),
        "a skip is not one"
    );
    assert_eq!(named(rig.player.coming_transition()), None);
}
