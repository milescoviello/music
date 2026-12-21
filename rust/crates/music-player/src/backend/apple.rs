use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::{Backend, RenderFn};

struct Shared {
    render: Option<RenderFn>,
}

enum Command {
    Play(bool),
    Restart,
}

type SessionStarter = Box<dyn Fn() -> bool + Send + Sync>;

fn session_starter() -> &'static Mutex<Option<SessionStarter>> {
    static STARTER: OnceLock<Mutex<Option<SessionStarter>>> = OnceLock::new();
    STARTER.get_or_init(Default::default)
}

static NON_FINITE: AtomicU64 = AtomicU64::new(0);

pub fn set_session_starter(starter: SessionStarter) {
    *session_starter().lock().unwrap() = Some(starter);
}

fn start_session() -> bool {
    session_starter().lock().unwrap().as_ref().is_none_or(|start| start())
}

fn start(stream: cpal::Stream, shared: &Arc<Mutex<Shared>>, rate: u32) -> Option<cpal::Stream> {
    if !start_session() {
        crate::log::record(
            "audio",
            "the audio session was refused: starting the output all the same",
        );
    }
    let Err(error) = stream.play() else {
        return Some(stream);
    };
    crate::log::record(
        "audio",
        &format!("the output did not start ({error}): building it again"),
    );
    drop(stream);
    let Some((fresh, _)) = open(shared, Some(rate)) else {
        crate::log::record("audio", "the output could not be built again");
        return None;
    };
    if let Err(error) = fresh.play() {
        crate::log::record(
            "audio",
            &format!("the output built again did not start either: {error}"),
        );
    }
    Some(fresh)
}

fn report_non_finite() {
    let silenced = NON_FINITE.swap(0, Ordering::Relaxed);
    if silenced > 0 {
        crate::log::record(
            "audio",
            &format!("silenced {silenced} samples from the mixer that were not numbers"),
        );
    }
}

pub struct AppleBackend {
    rate: u32,
    shared: Arc<Mutex<Shared>>,
    // cpal's stream is not Send on every platform; it lives on its own thread, told by
    // messages to play, pause or start again.
    control: std::sync::mpsc::Sender<Command>,
}

fn open(shared: &Arc<Mutex<Shared>>, rate: Option<u32>) -> Option<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device()?;
    let config = device.default_output_config().ok()?;
    let rate = rate.unwrap_or(config.sample_rate().0);
    let channels = config.channels() as usize;
    let stream_config = cpal::StreamConfig {
        channels: config.channels(),
        sample_rate: cpal::SampleRate(rate),
        buffer_size: cpal::BufferSize::Default,
    };
    let shared = shared.clone();
    let mut stereo: Vec<f32> = Vec::new();
    let stream = device
        .build_output_stream(
            &stream_config,
            move |data: &mut [f32], _| {
                let frames = data.len() / channels.max(1);
                if stereo.len() < frames * 2 {
                    stereo.resize(frames * 2, 0.0);
                }
                let filled = match shared.try_lock() {
                    Ok(mut shared) => match shared.render.as_mut() {
                        Some(render) => {
                            render(&mut stereo[..frames * 2], frames);
                            true
                        }
                        None => false,
                    },
                    Err(_) => false,
                };
                for f in 0..frames {
                    for c in 0..channels {
                        let sample = if filled { stereo[f * 2 + c.min(1)] } else { 0.0 };
                        data[f * channels + c] = if sample.is_finite() {
                            sample
                        } else {
                            NON_FINITE.fetch_add(1, Ordering::Relaxed);
                            0.0
                        };
                    }
                }
            },
            |error| crate::log::record("audio", &format!("output stream: {error}")),
            None,
        )
        .ok()?;
    let _ = stream.pause();
    Some((stream, rate))
}

impl AppleBackend {
    pub fn new() -> Option<Self> {
        let shared = Arc::new(Mutex::new(Shared { render: None }));
        let (control, commands) = std::sync::mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Option<u32>>();
        let for_thread = shared.clone();
        std::thread::Builder::new()
            .name("Music output".into())
            .spawn(move || {
                let Some((mut stream, rate)) = open(&for_thread, None) else {
                    let _ = ready_tx.send(None);
                    return;
                };
                let _ = ready_tx.send(Some(rate));
                let mut playing = false;
                for command in commands {
                    match command {
                        Command::Play(play) => {
                            playing = play;
                            if play {
                                let Some(started) = start(stream, &for_thread, rate) else {
                                    return;
                                };
                                stream = started;
                            } else {
                                let _ = stream.pause();
                                report_non_finite();
                            }
                        }
                        Command::Restart => {
                            // The old stream first: its unit belongs to the services that went.
                            drop(stream);
                            let Some((fresh, _)) = open(&for_thread, Some(rate)) else {
                                crate::log::record("audio", "the output could not be built again");
                                return;
                            };
                            stream = fresh;
                            if playing {
                                let Some(started) = start(stream, &for_thread, rate) else {
                                    return;
                                };
                                stream = started;
                            }
                            crate::log::record(
                                "audio",
                                &format!("output built again, {}", if playing { "playing" } else { "paused" }),
                            );
                        }
                    }
                }
            })
            .ok()?;
        let rate = ready_rx.recv().ok().flatten()?;
        Some(AppleBackend { rate, shared, control })
    }
}

impl Backend for AppleBackend {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn set_render(&self, render: RenderFn) {
        self.shared.lock().unwrap().render = Some(render);
    }

    fn set_playing(&self, playing: bool) {
        let _ = self.control.send(Command::Play(playing));
    }

    fn with_rendering_held(&self, _flush: bool, body: &mut dyn FnMut()) {
        let _held = self.shared.lock().unwrap();
        body();
    }

    fn latency(&self) -> f64 {
        0.01
    }

    fn restart(&self) {
        let _ = self.control.send(Command::Restart);
    }
}
