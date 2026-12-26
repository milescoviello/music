use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_player::backend::{Backend, ManualBackend};
use music_player::dsp::DspChain;
use music_player::output::{AudioOutput, Fade, PlayerEvent, Policy};
use music_player::queue_output::QueueOutput;
use music_player::track::MediaLocation;

const RATE: u32 = 48_000;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("music-player-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wav(path: &Path, frames: usize, value: impl Fn(usize) -> f32) {
    wav_at(RATE, path, frames, value);
}

fn wav_at(rate: u32, path: &Path, frames: usize, value: impl Fn(usize) -> f32) {
    let mut data = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let v = (value(i).clamp(-1.0, 1.0) * 32767.0) as i16;
        data.extend_from_slice(&v.to_le_bytes());
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + data.len() as u32).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&rate.to_le_bytes()).unwrap();
    f.write_all(&(rate * 4).to_le_bytes()).unwrap();
    f.write_all(&4u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
    f.write_all(&data).unwrap();
}

fn song(id: &str, seconds: i64) -> Song {
    Song {
        id: id.into(),
        title: format!("Test {id}"),
        duration: Some(seconds),
        ..Default::default()
    }
}

struct TestPolicy {
    paths: HashMap<String, PathBuf>,
    fallbacks: HashMap<String, PathBuf>,
    fades: Mutex<HashMap<(String, String), f64>>,
}

fn file(path: &Path) -> MediaLocation {
    MediaLocation {
        url: path.to_string_lossy().into_owned(),
        mime_type: None,
        is_local: true,
        fallback: None,
    }
}

impl Policy for TestPolicy {
    fn locate(&self, song: &Song) -> Option<MediaLocation> {
        self.paths.get(&song.id).map(|p| MediaLocation {
            fallback: self.fallbacks.get(&song.id).map(|f| Box::new(file(f))),
            ..file(p)
        })
    }
    fn make_chain(&self, _song: &Song) -> Option<DspChain> {
        None
    }
    fn transition(&self, from: &Song, to: &Song) -> Option<Fade> {
        self.fades
            .lock()
            .unwrap()
            .get(&(from.id.clone(), to.id.clone()))
            .map(|&overlap| Fade {
                overlap,
                beats: None,
                plain_because: None,
            })
    }
}

struct Rig {
    backend: Arc<ManualBackend>,
    output: QueueOutput,
    events: Receiver<PlayerEvent>,
}

fn rig(paths: &[(&str, PathBuf)], fades: &[(&str, &str, f64)]) -> Rig {
    rig_with(paths, &[], fades)
}

fn rig_with(paths: &[(&str, PathBuf)], fallbacks: &[(&str, PathBuf)], fades: &[(&str, &str, f64)]) -> Rig {
    let backend = Arc::new(ManualBackend::new(RATE));
    let policy = Arc::new(TestPolicy {
        paths: paths.iter().map(|(id, p)| (id.to_string(), p.clone())).collect(),
        fallbacks: fallbacks.iter().map(|(id, p)| (id.to_string(), p.clone())).collect(),
        fades: Mutex::new(
            fades
                .iter()
                .map(|(a, b, o)| ((a.to_string(), b.to_string()), *o))
                .collect(),
        ),
    });
    let (tx, rx) = channel();
    let output = QueueOutput::new(backend.clone() as Arc<dyn Backend>, policy, tx);
    Rig {
        backend,
        output,
        events: rx,
    }
}

fn pull(rig: &Rig, n: usize, skip_leading_silence: bool) -> Vec<f32> {
    let mut out = Vec::with_capacity(n);
    let deadline = Instant::now() + Duration::from_secs(5);
    while out.len() < n {
        let buffer = rig.backend.pull(1024);
        let left: Vec<f32> = buffer.as_chunks::<2>().0.iter().map(|p| p[0]).collect();
        if skip_leading_silence && out.is_empty() && left.iter().all(|v| *v == 0.0) {
            assert!(Instant::now() < deadline, "no sound within 5 s");
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        out.extend(left);
    }
    out.truncate(n);
    out
}

fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}

#[test]
fn a_track_plays_exactly_as_decoded() {
    let d = dir();
    let a = d.join("ramp.wav");
    wav(&a, RATE as usize, |i| 0.1 + 0.8 * i as f32 / RATE as f32);
    let mut rig = rig(&[("a", a)], &[]);
    rig.output.load(&[song("a", 1)], 0.0);
    settle();
    rig.output.play();
    let got = pull(&rig, 48_000, true);
    for (i, v) in got.iter().enumerate().step_by(997) {
        let expected = 0.1 + 0.8 * i as f32 / RATE as f32;
        assert!((v - expected).abs() < 2e-4, "frame {i}: {v} vs {expected}");
    }
}

#[test]
fn an_album_split_in_two_joins_without_a_gap() {
    let d = dir();
    let total = 2 * RATE as usize;
    let cut = 70_001;
    let value = |i: usize| -0.9 + 1.8 * i as f32 / total as f32;
    let (a, b) = (d.join("half-a.wav"), d.join("half-b.wav"));
    wav(&a, cut, value);
    wav(&b, total - cut, |i| value(i + cut));
    let mut rig = rig(&[("a", a), ("b", b)], &[]);
    rig.output.load(&[song("a", 1), song("b", 1)], 0.0);
    settle();
    rig.output.play();
    settle();
    let got = pull(&rig, total, true);
    let worst = got
        .iter()
        .enumerate()
        .map(|(i, v)| (v - value(i)).abs())
        .fold(0f32, f32::max);
    assert!(worst < 2e-4, "the join is off by {worst}");
    let step = (got[cut] - got[cut - 1]).abs();
    assert!(step < 1e-3, "step at the join {step}");
}

#[test]
fn a_crossfade_starts_its_overlap_before_the_end() {
    let d = dir();
    let (a, b) = (d.join("fade-a.wav"), d.join("fade-b.wav"));
    // A steady 0.5 for 3 s, then a track that is a steady 0.5 too: across an equal-power fade
    // the sum dips no lower than 0.5 * (sin + cos) >= 0.5 and rises no higher than ~0.71.
    wav(&a, 3 * RATE as usize, |_| 0.5);
    wav(&b, 3 * RATE as usize, |i| if i == 0 { 0.0 } else { 0.5 });
    let mut rig = rig(&[("a", a), ("b", b)], &[("a", "b", 1.0)]);
    rig.output.load(&[song("a", 3), song("b", 3)], 0.0);
    settle();
    rig.output.play();
    settle();
    let got = pull(&rig, 5 * RATE as usize, true);
    assert!((got[RATE as usize] - 0.5).abs() < 1e-3);
    let mid = (2.5 * RATE as f64) as usize;
    assert!(got[mid] > 0.6 && got[mid] < 0.75, "mid-fade {}", got[mid]);
    assert!((got[(3.5 * RATE as f64) as usize] - 0.5).abs() < 1e-3);
}

#[test]
fn a_skip_to_the_waiting_next_song_is_heard_at_once() {
    let d = dir();
    let (a, b, c) = (d.join("skip-a.wav"), d.join("skip-b.wav"), d.join("skip-c.wav"));
    wav(&a, 10 * RATE as usize, |_| 0.2);
    wav(&b, 10 * RATE as usize, |_| 0.6);
    wav(&c, 10 * RATE as usize, |_| 0.9);
    let mut rig = rig(&[("a", a), ("b", b), ("c", c)], &[]);
    rig.output.load(&[song("a", 10), song("b", 10), song("c", 10)], 0.0);
    rig.output.play();
    let _ = pull(&rig, RATE as usize / 2, true);
    settle();
    let pressed = Instant::now();
    rig.output.load(&[song("b", 10), song("c", 10)], 0.0);
    assert!(
        rig.output.reused_waiting(),
        "the waiting source was played, not rebuilt"
    );
    let first = rig.backend.pull(1024);
    let latency = pressed.elapsed();
    assert!((first[0] - 0.6).abs() < 1e-3, "the very next buffer is b: {}", first[0]);
    assert!(latency < Duration::from_millis(20), "press to sound took {latency:?}");
}

#[test]
fn moving_on_by_itself_is_reported() {
    let d = dir();
    let (a, b) = (d.join("adv-a.wav"), d.join("adv-b.wav"));
    wav(&a, RATE as usize / 2, |_| 0.3);
    wav(&b, RATE as usize * 2, |_| 0.3);
    let mut rig = rig(&[("a", a), ("b", b)], &[]);
    rig.output.load(&[song("a", 1), song("b", 2)], 0.0);
    settle();
    rig.output.play();
    settle();
    let _ = pull(&rig, RATE as usize, true);
    rig.output.tick();
    let mut advanced = None;
    while let Ok(event) = rig.events.try_recv() {
        if let PlayerEvent::Advanced(id) = event {
            advanced = id;
        }
    }
    assert_eq!(advanced.as_deref(), Some("b"));
    assert!(
        (rig.output.elapsed() - 0.5).abs() < 0.05,
        "elapsed {}",
        rig.output.elapsed()
    );
}

#[test]
fn a_seek_lands_on_the_exact_sample() {
    let d = dir();
    let a = d.join("seek-click.wav");
    let click = (2.5 * RATE as f64) as usize;
    wav(&a, 4 * RATE as usize, |i| if i == click { 0.9 } else { 0.0 });
    let mut rig = rig(&[("a", a)], &[]);
    rig.output.load(&[song("a", 4)], 0.0);
    settle();
    rig.output.play();
    rig.output.seek(2.0);
    settle();
    let got = pull(&rig, RATE as usize, false);
    let at = got.iter().position(|v| *v > 0.5).expect("the click is heard");
    assert_eq!(at, (0.5 * RATE as f64) as usize);
}

#[test]
fn a_track_that_will_not_open_is_joined_past_and_reported() {
    let d = dir();
    let broken = d.join("broken.wav");
    std::fs::write(&broken, b"not audio at all").unwrap();
    let good = d.join("good.wav");
    wav(&good, RATE as usize, |_| 0.4);
    let mut rig = rig(&[("x", broken), ("g", good)], &[]);
    rig.output.load(&[song("x", 1), song("g", 1)], 0.0);
    settle();
    rig.output.play();
    settle();
    let got = pull(&rig, 1024, true);
    assert!((got[0] - 0.4).abs() < 1e-3);
    rig.output.tick();
    let events: Vec<PlayerEvent> = rig.events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, PlayerEvent::CouldNotOpen(id, true) if id == "x")),
        "{events:?}"
    );
}

#[test]
fn a_track_whose_bytes_will_not_decode_plays_its_fallback_instead() {
    let d = dir();
    let unreadable = d.join("unreadable.opus");
    std::fs::write(&unreadable, b"OggS but nothing this player can decode").unwrap();
    let converted = d.join("converted.wav");
    wav(&converted, RATE as usize, |_| 0.3);
    let after = d.join("after.wav");
    wav(&after, RATE as usize, |_| 0.6);
    let mut rig = rig_with(&[("x", unreadable), ("a", after)], &[("x", converted)], &[]);
    rig.output.load(&[song("x", 1), song("a", 1)], 0.0);
    settle();
    rig.output.play();
    settle();
    let got = pull(&rig, 1024, true);
    assert!(
        (got[0] - 0.3).abs() < 1e-3,
        "heard {} rather than the conversion",
        got[0]
    );
    rig.output.tick();
    let events: Vec<PlayerEvent> = rig.events.try_iter().collect();
    assert!(
        !events.iter().any(|e| matches!(e, PlayerEvent::CouldNotOpen(..))),
        "{events:?}"
    );
}

#[test]
fn a_track_whose_fallback_fails_too_is_still_joined_past() {
    let d = dir();
    let unreadable = d.join("unreadable-too.opus");
    std::fs::write(&unreadable, b"not audio").unwrap();
    let broken_conversion = d.join("broken-conversion.mp3");
    std::fs::write(&broken_conversion, b"not audio either").unwrap();
    let good = d.join("next.wav");
    wav(&good, RATE as usize, |_| 0.4);
    let mut rig = rig_with(&[("x", unreadable), ("g", good)], &[("x", broken_conversion)], &[]);
    rig.output.load(&[song("x", 1), song("g", 1)], 0.0);
    settle();
    rig.output.play();
    settle();
    let got = pull(&rig, 1024, true);
    assert!((got[0] - 0.4).abs() < 1e-3);
    rig.output.tick();
    let events: Vec<PlayerEvent> = rig.events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, PlayerEvent::CouldNotOpen(id, true) if id == "x")),
        "{events:?}"
    );
}

struct DeadOutput {
    inner: ManualBackend,
    restarts: std::sync::atomic::AtomicUsize,
}

impl Backend for DeadOutput {
    fn rate(&self) -> u32 {
        self.inner.rate()
    }
    fn set_render(&self, render: music_player::backend::RenderFn) {
        self.inner.set_render(render);
    }
    fn set_playing(&self, playing: bool) {
        self.inner.set_playing(playing);
    }
    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        self.inner.with_rendering_held(flush, body);
    }
    fn latency(&self) -> f64 {
        0.0
    }
    fn restart(&self) {
        self.restarts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn an_output_that_stops_asking_is_opened_again_only_while_playing() {
    let path = dir().join("dead-output.wav");
    wav(&path, RATE as usize * 2, |_| 0.25);
    let backend = Arc::new(DeadOutput {
        inner: ManualBackend::new(RATE),
        restarts: Default::default(),
    });
    let policy = Arc::new(TestPolicy {
        paths: HashMap::from([("dead".to_string(), path)]),
        fallbacks: HashMap::new(),
        fades: Mutex::default(),
    });
    let (tx, _events) = channel();
    let mut output = QueueOutput::new(backend.clone() as Arc<dyn Backend>, policy, tx);
    let restarts = || backend.restarts.load(std::sync::atomic::Ordering::SeqCst);
    output.load(&[song("dead", 2)], 0.0);
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    output.tick_at(start);
    output.tick_at(start + Duration::from_secs(60));
    assert_eq!(restarts(), 0, "paused");

    output.play();
    output.tick_at(start + Duration::from_secs(140));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(restarts(), 0, "just resumed after a long pause");
    for quarter in 1..=44 {
        output.tick_at(start + Duration::from_secs(140) + Duration::from_millis(quarter * 250));
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while restarts() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(restarts(), 1);
}

struct BeatMatched {
    paths: HashMap<String, PathBuf>,
}

impl Policy for BeatMatched {
    fn locate(&self, song: &Song) -> Option<MediaLocation> {
        self.paths.get(&song.id).map(|p| file(p))
    }
    fn make_chain(&self, _song: &Song) -> Option<DspChain> {
        None
    }
    fn transition(&self, _from: &Song, _to: &Song) -> Option<Fade> {
        Some(Fade {
            overlap: 2.0,
            beats: Some(music_player::beatmatch::Plan {
                start: 2.0,
                outgoing_duration: 4.0,
                rate: 1.0,
                ease_out: 0.5,
                beats: 4,
                cut: 0.0,
                at_section_start: false,
                on_the_bar: false,
            }),
            plain_because: None,
        })
    }
}

fn beat_matched(a: PathBuf, b: PathBuf) -> (Arc<ManualBackend>, QueueOutput) {
    let backend = Arc::new(ManualBackend::new(RATE));
    let policy = Arc::new(BeatMatched {
        paths: HashMap::from([("a".to_string(), a), ("b".to_string(), b)]),
    });
    let (tx, _events) = channel();
    let mut output = QueueOutput::new(backend.clone() as Arc<dyn Backend>, policy, tx);
    output.load(&[song("a", 4), song("b", 4)], 0.0);
    output.play();
    output.tick();
    std::thread::sleep(Duration::from_millis(400));
    (backend, output)
}

fn bass_note(hertz: f32) -> impl Fn(usize) -> f32 {
    move |i| (i as f32 * hertz * std::f32::consts::TAU / RATE as f32).sin() * 0.5
}

fn left(backend: &ManualBackend, seconds: f64) -> Vec<f32> {
    let samples = backend.pull((seconds * RATE as f64) as usize);
    samples.as_chunks::<2>().0.iter().map(|p| p[0]).collect()
}

fn loudest(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn the_bass_changes_hands_once_and_the_next_track_is_left_untouched() {
    let (a, b) = (dir().join("bass-a.wav"), dir().join("bass-b.wav"));
    wav(&a, RATE as usize * 4, bass_note(50.0));
    wav(&b, RATE as usize * 4, bass_note(60.0));
    let (backend, _output) = beat_matched(a, b);
    left(&backend, 2.0);
    let fade = left(&backend, 2.0);
    let one = RATE as usize / 2..RATE as usize;
    assert!((loudest(&fade[one]) - 0.5).abs() < 0.03, "one bass, at its full level");
    let after = left(&backend, 1.0);
    let wanted = bass_note(60.0);
    for (i, sample) in after.iter().enumerate() {
        assert!(
            (sample - wanted(RATE as usize * 2 + i)).abs() < 1e-3,
            "frame {i}: {sample}"
        );
    }
}

#[test]
fn a_seek_in_the_middle_of_the_fade_leaves_the_bass_on() {
    let (a, b) = (dir().join("seek-a.wav"), dir().join("seek-b.wav"));
    wav(&a, RATE as usize * 4, bass_note(50.0));
    wav(&b, RATE as usize * 4, bass_note(60.0));
    let (backend, mut output) = beat_matched(a, b);
    left(&backend, 2.5);
    output.tick();
    output.seek(1.0);
    std::thread::sleep(Duration::from_millis(200));
    left(&backend, 1.0);
    assert!(loudest(&left(&backend, 0.5)) > 0.45);
}

#[test]
fn a_beat_matched_fade_says_so_only_while_it_is_heard() {
    let (a, b) = (dir().join("matched-a.wav"), dir().join("matched-b.wav"));
    wav(&a, RATE as usize * 4, |_| 0.25);
    wav(&b, RATE as usize * 4, |_| 0.25);
    let (backend, output) = beat_matched(a, b);
    let heard_after = |seconds: f64| {
        backend.pull((seconds * RATE as f64) as usize);
        output.tick();
        output.is_beat_matching()
    };
    assert!(!heard_after(1.0), "before the fade");
    assert!(heard_after(2.0), "in the fade");
    assert!(!heard_after(1.5), "after it");
}

#[test]
fn a_card_played_to_alone_runs_at_each_tracks_own_rate() {
    let paths: Vec<PathBuf> = ["r1", "r2", "r3"]
        .iter()
        .map(|n| dir().join(format!("{n}.wav")))
        .collect();
    let ramp = |scale: f32| move |i: usize| ((i * 37 % 20_000) as f32 - 10_000.0) * scale / 32_768.0;
    wav_at(44_100, &paths[0], 44_100, ramp(1.0));
    wav_at(44_100, &paths[1], 44_100, ramp(0.5));
    wav_at(96_000, &paths[2], 96_000, ramp(1.0));
    let backend = Arc::new(ManualBackend::following_tracks());
    let policy = Arc::new(TestPolicy {
        paths: ["a", "b", "c"].iter().map(|s| s.to_string()).zip(paths).collect(),
        fallbacks: HashMap::new(),
        fades: Mutex::new(HashMap::from([(("b".into(), "c".into()), 0.5)])),
    });
    let (tx, events) = channel();
    let mut output = QueueOutput::new(backend.clone() as Arc<dyn Backend>, policy, tx);
    let at = |id: &str, rate: i64| Song {
        sampling_rate: Some(rate),
        ..song(id, 1)
    };
    let list = [at("a", 44_100), at("b", 44_100), at("c", 96_000)];
    output.load(&list, 0.0);
    output.play();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((backend.rate(), output.rate()), (44_100, 44_100));
    let mut both = Vec::new();
    for _ in 0..4 {
        both.extend(left(&backend, 22_050.0 / RATE as f64));
        output.tick();
    }
    let rounded = |x: f32| (x * 32_767.0) as i16 as f32 / 32_768.0;
    let same = |heard: &[f32], scale: f32| {
        for (i, sample) in heard.iter().enumerate() {
            assert_eq!(*sample, rounded(ramp(scale)(i)), "frame {i}");
        }
    };
    same(&both[..44_100], 1.0);
    same(&both[44_100..], 0.5);

    left(&backend, 0.1);
    output.tick();
    output.tick();
    let advanced: Vec<Option<String>> = events
        .try_iter()
        .filter_map(|e| match e {
            PlayerEvent::Advanced(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(advanced.last(), Some(&None), "the other rate is put on afresh");
    output.load(&list[2..], 0.0);
    assert!(output.reused_waiting(), "it was decoded while it waited");
    assert_eq!(backend.rate(), 96_000);
    std::thread::sleep(Duration::from_millis(300));
    let next = left(&backend, 1.0);
    same(&next, 1.0);
}
