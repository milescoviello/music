//! One sound card, opened alone and at each track's own rate: the samples reach it as the file has
//! them. A quarter of a second is written ahead. One thread owns the card, so nothing else has to lock it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alsa::pcm::{Access, HwParams, PCM, State};
use alsa::{Direction, ValueOr};

use super::RenderFn;

mod device;
mod encoding;
mod reservation;

pub use device::{card_index, list as devices};

use device::Volume;
use encoding::Encoding;
use reservation::Reservation;

const BUFFERS_PER_SECOND: i64 = 4;
const PERIODS_PER_SECOND: i64 = 20;
const KEPT_WHILE_PAUSED: Duration = Duration::from_secs(5);
const COMMON_RATES: [u32; 4] = [96_000, 48_000, 88_200, 44_100];

enum Command {
    Open(u32, Sender<Result<u32, String>>),
    Play(bool),
    Close(Sender<()>),
}

#[derive(Clone, Copy)]
struct Buffered {
    seconds: f64,
    playing_since: Option<Instant>,
}

struct Shared {
    device: String,
    render: Mutex<Option<RenderFn>>,
    flush: AtomicBool,
    buffered: Mutex<Buffered>,
    gain: AtomicU32,
    volume: Mutex<Option<Volume>>,
    bits: AtomicU32,
    runs_at: Mutex<HashMap<u32, u32>>,
    lost: Box<dyn Fn() + Send + Sync>,
}

pub struct DirectOutput {
    shared: Arc<Shared>,
    commands: Sender<Command>,
}

impl DirectOutput {
    pub fn new(device: &str, level: f64, lost: Box<dyn Fn() + Send + Sync>) -> DirectOutput {
        let volume = device::card_index(device).and_then(Volume::of_card);
        let shared = Arc::new(Shared {
            device: device.to_string(),
            render: Mutex::new(None),
            flush: AtomicBool::new(false),
            buffered: Mutex::new(Buffered {
                seconds: 0.0,
                playing_since: None,
            }),
            gain: AtomicU32::new(1f32.to_bits()),
            volume: Mutex::new(volume),
            bits: AtomicU32::new(0),
            runs_at: Mutex::default(),
            lost,
        });
        let (commands, received) = channel();
        let output = DirectOutput {
            shared: shared.clone(),
            commands,
        };
        output.set_volume(level);
        std::thread::Builder::new()
            .name("Music direct output".into())
            .spawn(move || Player::new(shared).run(&received))
            .expect("a thread");
        output
    }

    pub fn device(&self) -> &str {
        &self.shared.device
    }

    pub fn open(&self, rate: u32) -> Result<u32, String> {
        let (reply, answer) = channel();
        let gone = || "the output's thread has ended".to_string();
        self.commands.send(Command::Open(rate, reply)).map_err(|_| gone())?;
        let runs_at = answer.recv().map_err(|_| gone())??;
        self.shared.runs_at.lock().unwrap().insert(rate, runs_at);
        Ok(runs_at)
    }

    pub fn rate_for(&self, track: u32) -> u32 {
        self.shared
            .runs_at
            .lock()
            .unwrap()
            .get(&track)
            .copied()
            .unwrap_or(track)
    }

    pub fn close(&self) {
        let (reply, answer) = channel();
        if self.commands.send(Command::Close(reply)).is_ok() {
            let _ = answer.recv();
        }
    }

    pub fn set_render(&self, render: RenderFn) {
        *self.shared.render.lock().unwrap() = Some(render);
    }

    pub fn set_playing(&self, playing: bool) {
        let _ = self.commands.send(Command::Play(playing));
    }

    pub fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        let _held = self.shared.render.lock().unwrap();
        body();
        if flush {
            self.shared.flush.store(true, Ordering::SeqCst);
        }
    }

    pub fn latency(&self) -> f64 {
        let buffered = *self.shared.buffered.lock().unwrap();
        let played = buffered
            .playing_since
            .map_or(0.0, |since| since.elapsed().as_secs_f64());
        (buffered.seconds - played).max(0.0)
    }

    pub fn set_volume(&self, level: f64) {
        let volume = self.shared.volume.lock().unwrap();
        match volume.as_ref() {
            Some(volume) => volume.set(level),
            None => self.shared.gain.store(device::gain(level).to_bits(), Ordering::Relaxed),
        }
    }

    pub fn scales_samples(&self) -> bool {
        self.shared.gain.load(Ordering::Relaxed) != 1f32.to_bits()
    }

    pub fn bits(&self) -> Option<u32> {
        Some(self.shared.bits.load(Ordering::Relaxed)).filter(|bits| *bits > 0)
    }
}

struct Open {
    pcm: PCM,
    rate: u32,
    encoding: Encoding,
    period: usize,
    /// The last buffer's worth of bytes written: what a pause takes back from the card and the
    /// resume plays, since dropping them would skip that much of the song.
    written: VecDeque<u8>,
    capacity: usize,
}

struct Player {
    shared: Arc<Shared>,
    open: Option<Open>,
    reservation: Option<Reservation>,
    playing: bool,
    track_rate: u32,
    held_back: Vec<u8>,
    samples: Vec<f32>,
    bytes: Vec<u8>,
    paused_at: Instant,
}

impl Player {
    fn new(shared: Arc<Shared>) -> Player {
        Player {
            shared,
            open: None,
            reservation: None,
            playing: false,
            track_rate: 48_000,
            held_back: Vec::new(),
            samples: Vec::new(),
            bytes: Vec::new(),
            paused_at: Instant::now(),
        }
    }

    fn run(&mut self, commands: &Receiver<Command>) {
        loop {
            let wait = if self.playing && self.open.is_some() {
                Duration::ZERO
            } else {
                KEPT_WHILE_PAUSED
            };
            match commands.recv_timeout(wait) {
                Ok(Command::Open(rate, reply)) => {
                    let _ = reply.send(self.open_at(rate));
                }
                Ok(Command::Play(playing)) => self.set_playing(playing),
                Ok(Command::Close(reply)) => {
                    self.close();
                    let _ = reply.send(());
                }
                Err(RecvTimeoutError::Disconnected) => return self.close(),
                Err(RecvTimeoutError::Timeout) if self.playing => {
                    if let Err(error) = self.write_period() {
                        self.failed(&error.to_string());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.open.is_some() && self.paused_at.elapsed() >= KEPT_WHILE_PAUSED {
                        self.close();
                    }
                }
            }
        }
    }

    fn open_at(&mut self, rate: u32) -> Result<u32, String> {
        let is_right = self.open.is_some() && self.track_rate == rate;
        self.track_rate = rate;
        if !is_right {
            self.close_card();
            self.held_back.clear();
            if self.reservation.is_none()
                && let Some(card) = device::card_index(&self.shared.device)
            {
                match Reservation::take(card, &self.shared.device) {
                    Ok(held) => self.reservation = Some(held),
                    Err(why) => crate::log::record("audio", &format!("card {card} not reserved: {why}")),
                }
            }
            let open = open_card(&self.shared.device, rate).map_err(|e| {
                self.reservation = None;
                format!("{} would not open: {e}", self.shared.device)
            })?;
            crate::log::record(
                "audio",
                &format!(
                    "{} alone at {} Hz, {} bits, for a track at {rate}",
                    self.shared.device,
                    open.rate,
                    open.encoding.bits()
                ),
            );
            self.shared.bits.store(open.encoding.bits(), Ordering::Relaxed);
            self.open = Some(open);
        }
        self.paused_at = Instant::now();
        Ok(self.open.as_ref().map_or(rate, |open| open.rate))
    }

    fn set_playing(&mut self, playing: bool) {
        if self.playing == playing {
            return;
        }
        self.playing = playing;
        if !playing {
            self.paused_at = Instant::now();
            self.take_back();
        } else if self.open.is_none()
            && let Err(why) = self.open_at(self.track_rate)
        {
            self.failed(&why);
        }
    }

    fn take_back(&mut self) {
        let Some(open) = self.open.as_mut() else { return };
        let frame = open.encoding.bytes() * 2;
        let waiting = open.pcm.delay().unwrap_or(0).max(0) as usize * frame;
        let _ = open.pcm.drop();
        let from = open.written.len() - waiting.min(open.written.len());
        self.held_back = open.written.drain(..).skip(from).collect();
        self.note_buffered(self.held_back.len() / frame);
    }

    fn note_buffered(&self, frames: usize) {
        let rate = self.open.as_ref().map_or(48_000, |open| open.rate);
        *self.shared.buffered.lock().unwrap() = Buffered {
            seconds: frames as f64 / rate as f64,
            playing_since: self.playing.then(Instant::now),
        };
    }

    fn write_period(&mut self) -> alsa::Result<()> {
        let Some(open) = self.open.as_mut() else { return Ok(()) };
        if matches!(open.pcm.state(), State::Setup | State::XRun) {
            open.pcm.prepare()?;
        }
        if open.pcm.state() == State::Running && !open.pcm.wait(Some(200))? {
            return Ok(());
        }
        if !self.held_back.is_empty() && !self.shared.flush.load(Ordering::SeqCst) {
            let bytes = std::mem::take(&mut self.held_back);
            return self.write(&bytes);
        }
        {
            let mut render = self.shared.render.lock().unwrap();
            if self.shared.flush.swap(false, Ordering::SeqCst) {
                let _ = open.pcm.drop();
                open.pcm.prepare()?;
                open.written.clear();
                self.held_back.clear();
            }
            self.samples.resize(open.period * 2, 0.0);
            match render.as_mut() {
                Some(render) => render(&mut self.samples, open.period),
                None => self.samples.fill(0.0),
            }
        }
        let gain = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        open.encoding.encode(&self.samples, gain, &mut self.bytes);
        let bytes = std::mem::take(&mut self.bytes);
        let written = self.write(&bytes);
        self.bytes = bytes;
        written
    }

    fn write(&mut self, bytes: &[u8]) -> alsa::Result<()> {
        let Some(open) = self.open.as_mut() else { return Ok(()) };
        let frame = open.encoding.bytes() * 2;
        let mut rest = bytes;
        while !rest.is_empty() {
            let written = open.pcm.io_bytes().writei(rest);
            match written {
                Ok(frames) => rest = &rest[frames * frame..],
                Err(error) => {
                    open.pcm.try_recover(error, true)?;
                    crate::log::record("audio", "the card ran dry");
                }
            }
        }
        open.written.extend(bytes);
        let surplus = open.written.len().saturating_sub(open.capacity);
        open.written.drain(..surplus);
        let waiting = open.pcm.delay().unwrap_or(0).max(0) as usize;
        self.note_buffered(waiting);
        Ok(())
    }

    fn failed(&mut self, error: &str) {
        crate::log::record("audio", &format!("{} stopped: {error}", self.shared.device));
        self.playing = false;
        self.close();
        (self.shared.lost)();
    }

    fn close_card(&mut self) {
        if let Some(open) = self.open.take() {
            let _ = open.pcm.drop();
        }
        self.shared.bits.store(0, Ordering::Relaxed);
    }

    fn close(&mut self) {
        self.close_card();
        self.reservation = None;
    }
}

fn open_card(device: &str, wanted: u32) -> alsa::Result<Open> {
    let pcm = PCM::new(device, Direction::Playback, false)?;
    let (rate, encoding, period, buffer) = {
        let params = HwParams::any(&pcm)?;
        params.set_rate_resample(false)?;
        params.set_access(Access::RWInterleaved)?;
        params.set_channels(2)?;
        let encoding = Encoding::deepest(&params).ok_or_else(|| alsa::Error::unsupported("no integer format"))?;
        params.set_format(encoding.format())?;
        let rate = [wanted, wanted * 2, wanted * 4]
            .into_iter()
            .chain(COMMON_RATES)
            .find(|rate| params.test_rate(*rate).is_ok())
            .ok_or_else(|| alsa::Error::unsupported("no common rate"))?;
        params.set_rate(rate, ValueOr::Nearest)?;
        // In frames: at 44.1 kHz some cards have no size that is a whole number of microseconds.
        params.set_buffer_size_near(rate as i64 / BUFFERS_PER_SECOND)?;
        params.set_period_size_near(rate as i64 / PERIODS_PER_SECOND, ValueOr::Nearest)?;
        pcm.hw_params(&params)?;
        (rate, encoding, params.get_period_size()?, params.get_buffer_size()?)
    };
    {
        let software = pcm.sw_params_current()?;
        software.set_start_threshold(buffer - period)?;
        software.set_avail_min(period)?;
        pcm.sw_params(&software)?;
    }
    Ok(Open {
        pcm,
        rate,
        encoding,
        period: period as usize,
        written: VecDeque::new(),
        capacity: buffer as usize * encoding.bytes() * 2,
    })
}

#[cfg(test)]
mod tests;
