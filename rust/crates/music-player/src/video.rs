//! One opened music video: the sound decoded into its own stream, which keeps the time,
//! and the pictures decoded a few frames ahead of it. (Swift: `VideoSession` in
//! `VideoEngine.swift`.)
//!
//! The two streams come from the service on the same network -- the video's H.264 and the
//! song's Opus -- each opened with FFmpeg, the same library the Swift side's decoders use.
//! The sound is the clock: a picture is shown when the audio that goes with it is being
//! heard. Without a sound server -- the headless sandbox -- the wall clock stands in, so
//! the picture still plays.
//!
//! The sound server's own stream (beside the player's, which is paused meanwhile) comes
//! with the next pass; until then the wall clock paces the sound, exactly as the sandbox
//! path does.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ffmpeg::codec;
use ffmpeg::format;
use ffmpeg::media;
use ffmpeg::software::resampling;
use ffmpeg::software::scaling;
use ffmpeg::util::frame;
use ffmpeg_next as ffmpeg;

const RATE: u32 = 48_000;
const QUEUE_LENGTH: usize = 8;
/// A picture is shown when the audio that goes with it is being heard; this is how far
/// ahead of the sound the decoder may run.
const AHEAD: f64 = 1.5;

/// One decoded picture: its time, its pixels as packed RGB, and the stride its rows sit
/// at -- 64-byte aligned, with room after the last row for the scaler's SIMD writes,
/// which run past the end of an exact-size row.
#[derive(Clone)]
pub struct Frame {
    pub time: f64,
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub stride: usize,
}

#[derive(Default)]
struct State {
    playing: bool,
    stopped: bool,
    wants_pictures: bool,
    volume: f32,
    frames: Vec<Frame>,
    /// The first picture after opening is shown at once, even paused: after a seek, the
    /// frame there is a hair past the time asked for, and a paused clock never reaches it.
    shown_first: bool,
    /// Pictures wanted again after none were: the decoder had skipped them, so it goes
    /// back to the time heard now, or a paused video showed black until it was played.
    resync: bool,
    audio_open: bool,
    video_open: bool,
    audio_ended: bool,
    video_ended: bool,
    failure: Option<String>,
    /// The time being heard at `clock_stamp`, and whether it moves on from there.
    clock_at: f64,
    clock_stamp: Option<Instant>,
    clock_moving: bool,
    last_write: Option<Instant>,
}

impl State {
    /// The time being heard now. (Called with the lock held.)
    fn current_clock(&self) -> f64 {
        if self.clock_moving
            && self.playing
            && let Some(stamp) = self.clock_stamp
        {
            return self.clock_at + stamp.elapsed().as_secs_f64();
        }
        self.clock_at
    }
}

/// One opened video. `start` is where the sound was asked to begin; `pictures` whether a
/// surface is showing it (while none is, pictures are decoded and dropped unscaled, and
/// only the sound plays).
pub struct VideoSession {
    state: Arc<Mutex<State>>,
    condition: Arc<Condvar>,
    start: f64,
    cancelled: Arc<AtomicBool>,
    video: String,
    audio: String,
    started: bool,
}

impl VideoSession {
    pub fn new(video: &str, audio: &str, start: f64, playing: bool, pictures: bool, volume: f32) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                playing,
                clock_at: start,
                wants_pictures: pictures,
                volume,
                ..Default::default()
            })),
            condition: Arc::new(Condvar::new()),
            start,
            cancelled: Arc::new(AtomicBool::new(false)),
            video: video.to_string(),
            audio: audio.to_string(),
            started: false,
        }
    }

    /// The two decoding threads, started once.
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        ONCE.get_or_init(|| {
            let _ = ffmpeg::init();
        });
        let (state, condition, cancelled) = (self.state.clone(), self.condition.clone(), self.cancelled.clone());
        let audio = self.audio.clone();
        let start = self.start;
        std::thread::Builder::new()
            .name("video sound".into())
            .spawn(move || run_audio(&audio, start, state, condition, cancelled))
            .expect("a thread");
        let (state, condition, cancelled) = (self.state.clone(), self.condition.clone(), self.cancelled.clone());
        let video = self.video.clone();
        let start = self.start;
        std::thread::Builder::new()
            .name("video pictures".into())
            .spawn(move || run_video(&video, start, state, condition, cancelled))
            .expect("a thread");
    }

    /// Makes every blocking read return, and every later one fail. From any thread.
    pub fn stop(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        self.condition.notify_all();
    }

    // MARK: - Asked from outside

    pub fn failure(&self) -> Option<String> {
        self.state.lock().unwrap().failure.clone()
    }

    pub fn is_open(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.audio_open && state.video_open
    }

    pub fn has_ended(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.audio_ended && (state.video_ended || !state.wants_pictures) && state.frames.is_empty()
    }

    /// Open, asked to play, and no sound written for a while: the network is behind.
    pub fn is_waiting(&self) -> bool {
        let state = self.state.lock().unwrap();
        !(state.audio_open && state.video_open)
            || (state.playing
                && !state.audio_ended
                && state
                    .last_write
                    .map(|last| last.elapsed().as_secs_f64() > 0.6)
                    .unwrap_or(true))
    }

    /// The time being heard now.
    pub fn clock(&self) -> f64 {
        self.state.lock().unwrap().current_clock()
    }

    pub fn set_playing(&self, value: bool) {
        let mut state = self.state.lock().unwrap();
        if value != state.playing {
            state.clock_at = state.current_clock();
            state.clock_stamp = Some(Instant::now());
            state.playing = value;
            state.clock_moving = false;
        }
        self.condition.notify_all();
    }

    pub fn set_wants_pictures(&self, value: bool) {
        let mut state = self.state.lock().unwrap();
        if value && !state.wants_pictures {
            state.resync = true;
            state.shown_first = false;
            state.frames.clear();
        }
        state.wants_pictures = value;
        self.condition.notify_all();
    }

    pub fn set_volume(&self, value: f32) {
        self.state.lock().unwrap().volume = value;
    }

    /// The newest frame whose time has come, dropping any older ones. Nil when none is
    /// due. (Swift: `takeDue`, from a surface's frame callback.)
    pub fn take_due(&self) -> Option<Frame> {
        let mut state = self.state.lock().unwrap();
        let now = state.current_clock();
        let mut due: Option<Frame> = None;
        if !state.shown_first && !state.frames.is_empty() {
            state.shown_first = true;
            due = Some(state.frames.remove(0));
        }
        while let Some(first) = state.frames.first() {
            if first.time <= now + 0.012 {
                due = Some(state.frames.remove(0));
            } else {
                break;
            }
        }
        if due.is_some() {
            self.condition.notify_all();
        }
        due
    }

    pub fn drop_due(&self) {
        let _ = self.take_due();
    }
}

/// Opens one of the service's streams: the token already rides on the address, and the
/// network's own retries are the service's, so a refused or dropped connection fails
/// rather than reconnecting. The interrupt callback makes any blocking read return once
/// the session is stopped.
fn open_input(url: &str, cancelled: &Arc<AtomicBool>) -> Result<ffmpeg::format::context::Input, ffmpeg::Error> {
    let cancelled = cancelled.clone();
    let mut options = ffmpeg::Dictionary::new();
    options.set("rw_timeout", "15000000");
    options.set("user_agent", "Music (Linux)");
    ffmpeg::format::input_with_interrupt_and_dictionary(url, move || cancelled.load(Ordering::Relaxed), options)
}

fn fail(state: &Mutex<State>, message: &str) {
    let mut state = state.lock().unwrap();
    if state.failure.is_none() && !state.stopped {
        state.failure = Some(message.to_string());
    }
}

/// The sound, and the clock. (Swift: `runAudio`.) Decodes one stream, resamples it to
/// 48 kHz packed f32 stereo, and writes it -- paced by the wall clock until the sound
/// server's own stream lands.
fn run_audio(url: &str, start: f64, state: Arc<Mutex<State>>, condition: Arc<Condvar>, cancelled: Arc<AtomicBool>) {
    let Ok(mut input) = open_input(url, &cancelled) else {
        fail(&state, "The video's sound wouldn't open.");
        return;
    };
    let Some(stream) = input.streams().best(media::Type::Audio) else {
        fail(&state, "The video's sound wouldn't open.");
        return;
    };
    let stream_index = stream.index();
    let Ok(context) = codec::context::Context::from_parameters(stream.parameters()) else {
        fail(&state, "The video's sound wouldn't open.");
        return;
    };
    // Opening the decoder finds its codec from the stream's own id.
    let Ok(mut decoder) = context.decoder().audio() else {
        fail(&state, "The video's sound wouldn't open.");
        return;
    };
    // The resampler's shape is only known once the decoder is open.
    let Ok(mut resampler) = resampling::Context::get(
        decoder.format(),
        decoder.channel_layout(),
        decoder.rate(),
        format::Sample::F32(format::sample::Type::Packed),
        ffmpeg::channel_layout::ChannelLayout::STEREO,
        RATE,
    ) else {
        fail(&state, "The video's sound wouldn't open.");
        return;
    };
    if start > 0.0 {
        // Land on the key frame before the time asked for; the chunks before it are
        // decoded and thrown away below.
        let rate = f64::from(stream.time_base());
        let _ = input.seek(((start / rate) as i64).max(0), i64::MIN..i64::MAX);
    }
    {
        let mut state = state.lock().unwrap();
        state.audio_open = true;
        state.last_write = Some(Instant::now());
    }

    let mut written = 0.0;
    let mut decoded = frame::Audio::empty();
    let mut output = frame::Audio::empty();
    loop {
        let mut was_paused = false;
        let gain;
        {
            let mut state = state.lock().unwrap();
            while !state.playing && !state.stopped {
                was_paused = true;
                state = condition.wait(state).unwrap();
            }
            if state.stopped {
                return;
            }
            gain = state.volume;
        }
        if was_paused {
            // What was queued and flushed was never heard: the time goes back to the
            // clock's, where it stopped.
            written = state.lock().unwrap().clock_at - start;
        }
        // One decoded chunk, resampled; nil at the end.
        let chunk = match next_chunk(
            &mut decoder,
            &mut input,
            &mut resampler,
            &mut decoded,
            &mut output,
            stream_index,
        ) {
            Ok(chunk) => chunk,
            Err(_) => {
                fail(&state, "The video's sound stopped.");
                return;
            }
        };
        let Some(samples) = chunk else {
            // The wall clock carries the time on from here, so pictures still queued
            // come due and the end is reached.
            let mut state = state.lock().unwrap();
            state.clock_at = start + written;
            state.clock_stamp = Some(Instant::now());
            state.clock_moving = true;
            state.audio_ended = true;
            return;
        };
        let count = samples.len() / 2;
        let mut interleaved = Vec::with_capacity(samples.len());
        for pair in samples.chunks(2) {
            interleaved.push(pair[0] * gain);
            interleaved.push(pair[1] * gain);
        }
        // No sound server yet: the wall clock paces it instead.
        std::thread::sleep(Duration::from_secs_f64(count as f64 / RATE as f64));
        written += count as f64 / RATE as f64;
        let mut state = state.lock().unwrap();
        state.clock_at = start + written.max(0.0);
        state.clock_stamp = Some(Instant::now());
        state.clock_moving = true;
        state.last_write = Some(Instant::now());
    }
}

/// One decoded chunk: the samples resampled to 48 kHz packed f32 stereo (interleaved),
/// or nil at the end. The decoder is fed only when it is empty, so a packet is never
/// dropped between them.
fn next_chunk(
    decoder: &mut codec::decoder::Audio,
    input: &mut ffmpeg::format::context::Input,
    resampler: &mut resampling::Context,
    decoded: &mut frame::Audio,
    output: &mut frame::Audio,
    stream_index: usize,
) -> Result<Option<Vec<f32>>, ffmpeg::Error> {
    let mut packets = input.packets();
    loop {
        match decoder.receive_frame(decoded) {
            Ok(()) => {
                resampler.run(decoded, output)?;
                let data = output.data(0);
                let samples: Vec<f32> = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|half| f32::from_le_bytes([half[0], half[1], half[2], half[3]]))
                    .collect();
                return Ok(Some(samples));
            }
            Err(ffmpeg::Error::Eof) => return Ok(None),
            Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN => {
                // The decoder is empty: feed it the next packet for this stream. When
                // there are none, signal the end and let the receive below answer it.
                let mut fed = false;
                for (_stream, packet) in packets.by_ref() {
                    if packet.stream() != stream_index {
                        continue;
                    }
                    match decoder.send_packet(&packet) {
                        Ok(()) => {
                            fed = true;
                            break;
                        }
                        Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN => continue,
                        Err(error) => return Err(error),
                    }
                }
                if !fed {
                    decoder.send_eof()?;
                }
            }
            Err(error) => return Err(error),
        }
    }
}

/// AVERROR(EAGAIN), unwrapped: the decoder wants a packet, or it is full.
const EAGAIN: i32 = 11;

/// The pictures. (Swift: `runVideo`.) Decodes the video stream, scales each frame to
/// packed RGB no larger than 1920x1080, and queues at most a few -- never far ahead of
/// the sound.
fn run_video(url: &str, start: f64, state: Arc<Mutex<State>>, condition: Arc<Condvar>, cancelled: Arc<AtomicBool>) {
    let Ok(mut input) = open_input(url, &cancelled) else {
        fail(&state, "The video's picture wouldn't open.");
        return;
    };
    let Some(stream) = input.streams().best(media::Type::Video) else {
        fail(&state, "The video's picture wouldn't open.");
        return;
    };
    let stream_index = stream.index();
    let time_base = f64::from(stream.time_base());
    let Ok(mut context) = codec::context::Context::from_parameters(stream.parameters()) else {
        fail(&state, "The video's picture wouldn't open.");
        return;
    };
    // Every core: 1080p H.264 in software, at a fraction of real time.
    context.set_threading(codec::threading::Config {
        kind: codec::threading::Type::Frame,
        count: 0,
    });
    let Ok(mut decoder) = context.decoder().video() else {
        fail(&state, "The video's picture wouldn't open.");
        return;
    };
    if start > 0.0 {
        let _ = input.seek(((start / time_base) as i64).max(0), i64::MIN..i64::MAX);
    }
    {
        let mut state = state.lock().unwrap();
        state.video_open = true;
    }
    let mut from = start;
    let mut decoded = frame::Video::empty();
    let mut scaler: Option<scaling::Context> = None;
    let mut scaler_shape = (format::Pixel::None, 0u32, 0u32);
    loop {
        if state.lock().unwrap().stopped {
            return;
        }
        // Pictures wanted again: go back to the time heard now.
        let resync_at = {
            let mut state = state.lock().unwrap();
            if state.resync {
                state.resync = false;
                Some(state.current_clock())
            } else {
                None
            }
        };
        if let Some(at) = resync_at {
            let _ = input.seek(((at / time_base) as i64).max(0), i64::MIN..i64::MAX);
            from = at;
        }
        let time = match next_frame(&mut decoder, &mut input, &mut decoded, stream_index, time_base) {
            Ok(Some(time)) => time,
            Ok(None) => {
                state.lock().unwrap().video_ended = true;
                return;
            }
            Err(_) => {
                fail(&state, "The video's picture stopped.");
                return;
            }
        };
        // Before the place asked for: the decoder starts from the key frame before it.
        if time < from - 0.02 {
            continue;
        }
        // Never far ahead of the sound, and never more than a few frames queued.
        loop {
            let mut state = state.lock().unwrap();
            if state.stopped {
                return;
            }
            if state.resync || state.frames.len() < QUEUE_LENGTH || time <= state.current_clock() + AHEAD {
                break;
            }
            state = condition.wait_timeout(state, Duration::from_millis(20)).unwrap().0;
        }
        let (showing, late) = {
            let state = state.lock().unwrap();
            (
                state.wants_pictures,
                time < state.current_clock() - 0.1 && !state.frames.is_empty(),
            )
        };
        if state.lock().unwrap().stopped {
            return;
        }
        if !showing || late {
            continue;
        }
        let Some(frame_data) = scale(&mut scaler, &mut scaler_shape, &decoded, time) else {
            continue;
        };
        state.lock().unwrap().frames.push(frame_data);
        condition.notify_all();
    }
}

/// The frame's own time, in seconds; nil at the end. The decoder is fed only when it is
/// empty, so a packet is never dropped between them.
fn next_frame(
    decoder: &mut codec::decoder::Video,
    input: &mut ffmpeg::format::context::Input,
    decoded: &mut frame::Video,
    stream_index: usize,
    time_base: f64,
) -> Result<Option<f64>, ffmpeg::Error> {
    let mut packets = input.packets();
    loop {
        match decoder.receive_frame(decoded) {
            Ok(()) => {
                return Ok(decoded.timestamp().map(|stamp| stamp as f64 * time_base));
            }
            Err(ffmpeg::Error::Eof) => return Ok(None),
            Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN => {
                // The decoder is empty: feed it the next packet for this stream. When
                // there are none, signal the end and let the receive below answer it.
                let mut fed = false;
                for (_stream, packet) in packets.by_ref() {
                    if packet.stream() != stream_index {
                        continue;
                    }
                    match decoder.send_packet(&packet) {
                        Ok(()) => {
                            fed = true;
                            break;
                        }
                        Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN => continue,
                        Err(error) => return Err(error),
                    }
                }
                if !fed {
                    decoder.send_eof()?;
                }
            }
            Err(error) => return Err(error),
        }
    }
}

/// The decoded frame as packed RGB, no larger than 1920x1080 and never enlarged. The
/// scaler is kept and reconfigured only when the frame's shape changes.
fn scale(
    scaler: &mut Option<scaling::Context>,
    shape: &mut (format::Pixel, u32, u32),
    decoded: &frame::Video,
    time: f64,
) -> Option<Frame> {
    let (source_width, source_height) = (decoded.width(), decoded.height());
    if source_width == 0 || source_height == 0 {
        return None;
    }
    let factor = (1920.0 / source_width as f64)
        .min(1.0)
        .min(1080.0 / source_height as f64);
    // Even sizes: the scaler's chroma handling wants them.
    let width = ((source_width as f64 * factor) as u32).max(2) & !1;
    let height = ((source_height as f64 * factor) as u32).max(2) & !1;
    let source = decoded.format();
    if scaler.is_none() || *shape != (source, source_width, source_height) {
        let context = scaling::Context::get(
            source,
            source_width,
            source_height,
            format::Pixel::RGB24,
            width,
            height,
            scaling::Flags::FAST_BILINEAR,
        )
        .ok()?;
        *scaler = Some(context);
        *shape = (source, source_width, source_height);
    }
    let mut scaled = frame::Video::new(format::Pixel::RGB24, width, height);
    scaler.as_mut().unwrap().run(decoded, &mut scaled).ok()?;
    // Rows 64-byte aligned, with room to spare after the last: the scaler's SIMD writes
    // run past the end of a row, which in an exact-size buffer is past the end of the
    // buffer.
    let stride = (width as usize * 3 + 63) & !63;
    let mut pixels = vec![0u8; stride * (height as usize + 1) + 128];
    let rows = scaled.data(0);
    let row_stride = scaled.stride(0);
    for row in 0..height as usize {
        let from = &rows[row * row_stride..row * row_stride + width as usize * 3];
        let to = &mut pixels[row * stride..row * stride + width as usize * 3];
        to.copy_from_slice(from);
    }
    Some(Frame {
        time,
        pixels,
        width,
        height,
        stride,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(playing: bool) -> VideoSession {
        VideoSession::new("video.mp4", "audio.opus", 0.0, playing, true, 1.0)
    }

    fn frame_at(time: f64) -> Frame {
        Frame {
            time,
            pixels: vec![0; 12],
            width: 2,
            height: 2,
            stride: 64,
        }
    }

    #[test]
    fn the_clock_holds_when_paused() {
        let session = session(true);
        session.set_playing(true);
        // The clock only moves once the sound has been written; before that it stands.
        assert_eq!(session.clock(), 0.0);
        session.set_playing(false);
        assert_eq!(session.clock(), 0.0);
    }

    #[test]
    fn the_first_picture_shows_at_once() {
        let session = session(true);
        // Nothing queued yet: nothing due, even playing.
        assert!(session.take_due().is_none());
        session.state.lock().unwrap().frames.push(frame_at(0.5));
        // Paused, the frame at 0.5 is still the first one shown.
        session.set_playing(false);
        let due = session.take_due();
        assert!(due.is_some());
        assert_eq!(due.unwrap().time, 0.5);
        // And it is not shown twice.
        assert!(session.take_due().is_none());
    }

    #[test]
    fn frames_come_due_in_order() {
        let session = session(true);
        {
            let mut state = session.state.lock().unwrap();
            state.frames.push(frame_at(0.4));
            state.frames.push(frame_at(0.9));
        }
        // The clock stands at 0.5: only the first is due.
        {
            let mut state = session.state.lock().unwrap();
            state.clock_moving = true;
            state.clock_at = 0.5;
            state.clock_stamp = Some(Instant::now());
        }
        let due = session.take_due().unwrap();
        assert_eq!(due.time, 0.4);
        assert!(session.take_due().is_none());
    }

    #[test]
    fn asking_for_pictures_again_resyncs() {
        let session = session(true);
        session.set_wants_pictures(false);
        session.set_wants_pictures(true);
        let state = session.state.lock().unwrap();
        assert!(state.resync);
        assert!(!state.shown_first);
        assert!(state.frames.is_empty());
    }

    #[test]
    fn the_end_is_reached_when_sound_and_pictures_are() {
        let session = session(true);
        {
            let mut state = session.state.lock().unwrap();
            state.audio_ended = true;
            state.video_ended = true;
        }
        assert!(session.has_ended());
        {
            let mut state = session.state.lock().unwrap();
            state.frames.push(frame_at(1.0));
        }
        assert!(!session.has_ended());
        // The first picture is shown at once even paused, so dropping due clears it and
        // the end is reached.
        session.drop_due();
        assert!(session.has_ended());
    }

    #[test]
    fn waiting_while_the_sound_is_behind() {
        let session = session(true);
        // Not open: waiting.
        assert!(session.is_waiting());
        {
            let mut state = session.state.lock().unwrap();
            state.audio_open = true;
            state.video_open = true;
            state.playing = true;
        }
        // Open and playing, but nothing written yet: waiting.
        assert!(session.is_waiting());
        {
            let mut state = session.state.lock().unwrap();
            state.last_write = Some(Instant::now());
        }
        assert!(!session.is_waiting());
        {
            let mut state = session.state.lock().unwrap();
            state.last_write = Some(Instant::now() - Duration::from_secs(1));
        }
        assert!(session.is_waiting());
    }

    /// Two synthetic files -- a song's Opus and the video's H.264 -- made with the local
    /// ffmpeg, as the service would relay them. Nil when the machine has no ffmpeg.
    fn fixture() -> Option<std::path::PathBuf> {
        let dir = std::env::temp_dir().join(format!("video-fixture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        let audio = dir.join("audio.opus");
        let video = dir.join("video.mp4");
        let run = |args: &[&str]| -> bool {
            std::process::Command::new("ffmpeg")
                .args(args)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
        };
        let made_audio = run(&[
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:a",
            "libopus",
            "-f",
            "opus",
            audio.to_str().unwrap(),
        ]);
        let made_video = run(&[
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=25",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            video.to_str().unwrap(),
        ]);
        if made_audio && made_video { Some(dir) } else { None }
    }

    #[test]
    fn a_video_plays_and_the_clock_moves() {
        let Some(dir) = fixture() else {
            // No ffmpeg on this machine: the state machine is what is pinned here.
            return;
        };
        let audio = dir.join("audio.opus");
        let video = dir.join("video.mp4");
        let mut session = VideoSession::new(video.to_str().unwrap(), audio.to_str().unwrap(), 0.0, true, true, 1.0);
        session.start();
        // The sound opens and the clock moves with it.
        let mut opened = false;
        for _ in 0..100 {
            if session.is_open() && session.clock() > 0.1 {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(opened, "the video never opened");
        assert!(session.failure().is_none(), "{}", session.failure().unwrap_or_default());
        // The pictures come due as the sound carries on.
        let mut frames = 0;
        for _ in 0..60 {
            if let Some(frame) = session.take_due() {
                frames += 1;
                assert!(frame.width > 0 && frame.height > 0);
                assert!(frame.pixels.len() >= frame.stride * frame.height as usize);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(frames > 0, "no picture was ever due");
        session.stop();
    }
}
