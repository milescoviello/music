use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_player::backend::ahead::AheadSink;
use music_player::backend::switched::SwitchedOutput;
use music_player::backend::{Backend, ManualBackend};
use music_player::dsp::DspChain;
use music_player::output::{AudioOutput, Fade, PlayerEvent, Policy};
use music_player::queue_output::QueueOutput;
use music_player::track::MediaLocation;

const RATE: u32 = 48_000;
const SONG_SECONDS: f64 = 4.0;

#[derive(Default)]
struct Speaker {
    clock: AtomicI64,
    sent: Mutex<Vec<(i64, f32)>>,
}

impl Speaker {
    fn hear(&self, seconds: f64) {
        self.clock.fetch_add((seconds * RATE as f64) as i64, Ordering::SeqCst);
    }

    fn seconds_sent(&self) -> f64 {
        self.sent.lock().unwrap().len() as f64 / RATE as f64
    }

    fn silence_first(&self) -> usize {
        let sent = self.sent.lock().unwrap();
        sent.iter().take_while(|(_, sample)| *sample == 0.0).count()
    }

    /// Past the few milliseconds in which a song that starts in the middle fades in.
    fn sound_after(&self, seconds: f64) -> Option<f32> {
        let at = self.silence_first() + (seconds * RATE as f64) as usize;
        self.sent.lock().unwrap().get(at).map(|(_, sample)| *sample)
    }
}

impl AheadSink for Speaker {
    fn wants_more(&self) -> bool {
        true
    }
    fn enqueue(&self, interleaved: &[f32], first_frame: i64, _rate: u32) {
        let frames = interleaved.as_chunks::<2>().0.iter().enumerate();
        self.sent
            .lock()
            .unwrap()
            .extend(frames.map(|(index, pair)| (first_frame + index as i64, pair[0])));
    }
    fn set_playing(&self, _playing: bool) {}
    fn set_gain(&self, _gain: f32) {}
    fn flush_until(&self, next_frame: i64, _rate: u32) {
        self.sent.lock().unwrap().clear();
        self.clock.store(next_frame, Ordering::SeqCst);
    }
    fn heard_frame(&self, _rate: u32) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }
}

struct Files(PathBuf);

impl Policy for Files {
    fn locate(&self, song: &Song) -> Option<MediaLocation> {
        let file = self.0.join(format!("{}.wav", song.id));
        Some(MediaLocation {
            url: file.to_string_lossy().into_owned(),
            mime_type: None,
            is_local: true,
            fallback: None,
        })
    }
    fn make_chain(&self, _song: &Song) -> Option<DspChain> {
        None
    }
    fn transition(&self, _from: &Song, _to: &Song) -> Option<Fade> {
        None
    }
}

struct Rig {
    speaker: Arc<Speaker>,
    live: Arc<ManualBackend>,
    backend: Arc<SwitchedOutput>,
    output: QueueOutput,
    events: Receiver<PlayerEvent>,
    _folder: tempfile::TempDir,
}

fn level(id: &str, seconds: f64) -> f32 {
    let song = (id.as_bytes()[0] - b'a') as f32;
    0.1 + song * 0.2 + (seconds / SONG_SECONDS * 0.1) as f32
}

fn song(id: &str) -> Song {
    Song {
        id: id.into(),
        title: id.to_uppercase(),
        duration: Some(SONG_SECONDS as i64),
        ..Song::default()
    }
}

fn write_wav(path: &Path, id: &str) {
    let frames = (SONG_SECONDS * RATE as f64) as u32;
    let bytes = frames * 4;
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + bytes).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend([1, 0, 2, 0]);
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend([4, 0, 16, 0]);
    file.extend(b"data");
    file.extend(bytes.to_le_bytes());
    for frame in 0..frames {
        let sample = (level(id, frame as f64 / RATE as f64) * 32_767.0) as i16;
        file.extend(sample.to_le_bytes());
        file.extend(sample.to_le_bytes());
    }
    std::fs::write(path, file).unwrap();
}

fn playing(ids: &[&str]) -> Rig {
    let folder = tempfile::tempdir().unwrap();
    for id in ["a", "b", "c"] {
        write_wav(&folder.path().join(format!("{id}.wav")), id);
    }
    let live = Arc::new(ManualBackend::new(RATE));
    let backend = Arc::new(SwitchedOutput::new(live.clone()));
    let speaker = Arc::new(Speaker::default());
    backend.set_ahead_sink(speaker.clone());
    let (tx, events) = channel();
    let mut output = QueueOutput::new(backend.clone(), Arc::new(Files(folder.path().into())), tx);
    assert!(backend.send_ahead(true));
    let songs: Vec<Song> = ids.iter().map(|id| song(id)).collect();
    output.load(&songs, 0.0);
    output.play();
    Rig {
        speaker,
        live,
        backend,
        output,
        events,
        _folder: folder,
    }
}

fn soon(what: &str, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(5), "not within 5 s: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hear_the_first_song(rig: &Rig, seconds: f64) {
    soon("both songs sent", || rig.speaker.seconds_sent() > 2.0 * SONG_SECONDS);
    let silence = rig.speaker.silence_first() as f64 / RATE as f64;
    rig.speaker.hear(silence + seconds);
    soon("that far in", || (rig.output.elapsed() - seconds).abs() < 0.01);
}

fn moved_on(rig: &Rig) -> Vec<Option<String>> {
    rig.events
        .try_iter()
        .filter_map(|event| match event {
            PlayerEvent::Advanced(id) => Some(id),
            _ => None,
        })
        .collect()
}

#[test]
fn the_player_follows_what_is_heard_not_what_was_sent() {
    let rig = playing(&["a", "b"]);
    hear_the_first_song(&rig, 1.0);
    assert_eq!(moved_on(&rig), []);
    rig.speaker.hear(SONG_SECONDS);
    let mut moved = Vec::new();
    let began = Instant::now();
    while moved.is_empty() && began.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
        moved = moved_on(&rig);
    }
    assert_eq!(moved, [Some("b".to_string())]);
    soon("a second into the next", || (rig.output.elapsed() - 1.0).abs() < 0.01);
}

#[test]
fn a_seek_is_in_the_song_heard_though_the_next_was_sent() {
    let mut rig = playing(&["a", "b"]);
    hear_the_first_song(&rig, 3.0);
    rig.output.seek(2.0);
    assert_eq!(rig.output.elapsed(), 2.0);
    soon("sound again", || rig.speaker.sound_after(0.1).is_some());
    let sound = rig.speaker.sound_after(0.1).unwrap();
    assert!((sound - level("a", 2.1)).abs() < 0.001, "{sound}");
}

#[test]
fn a_song_put_next_takes_the_place_of_the_one_sent() {
    let mut rig = playing(&["a", "b"]);
    hear_the_first_song(&rig, 3.0);
    rig.output.update_upcoming(&[song("c"), song("b")]);
    soon("sent again", || rig.speaker.sound_after(1.5).is_some());
    let sound = rig.speaker.sound_after(0.1).unwrap();
    assert!((sound - level("a", 3.1)).abs() < 0.001, "{sound}");
    let next = rig.speaker.sound_after(1.5).unwrap();
    assert!((next - level("c", 0.5)).abs() < 0.001, "{next}");
}

#[test]
fn a_switch_of_output_keeps_the_place() {
    let mut rig = playing(&["a", "b"]);
    hear_the_first_song(&rig, 1.5);
    assert!(rig.backend.send_ahead(false));
    std::thread::sleep(Duration::from_millis(300));
    assert!((rig.output.elapsed() - 1.5).abs() < 0.01);
    assert!(!rig.live.is_playing());
    let at = rig.output.elapsed();
    rig.output.load(&[song("a"), song("b")], at);
    rig.output.play();
    assert!(rig.live.is_playing());
    soon("sound from the other output", || {
        rig.live.pull(480).iter().any(|s| *s != 0.0)
    });
}

#[test]
fn the_volume_is_the_outputs_own_while_sound_is_sent_ahead() {
    let mut rig = playing(&["a"]);
    rig.output.set_volume(0.5);
    rig.output.seek(1.0);
    soon("sound again", || rig.speaker.sound_after(0.1).is_some());
    let sound = rig.speaker.sound_after(0.1).unwrap();
    assert!((sound - level("a", 1.1)).abs() < 0.001, "{sound}");
}
