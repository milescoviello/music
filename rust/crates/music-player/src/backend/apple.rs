//! CoreAudio on the phone, through cpal: an output stream whose callback is the mixer's.
//! The Swift side owns the audio session (category, interruptions, route changes); this
//! only plays. Pausing stops the callback rather than feeding silence, so a paused phone
//! does no audio work at all.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::{Backend, RenderFn};

struct Shared {
    render: Option<RenderFn>,
}

enum Command {
    Play(bool),
    /// The system's audio services restarted: the stream is built again.
    Restart,
}

pub struct AppleBackend {
    rate: u32,
    shared: Arc<Mutex<Shared>>,
    // cpal's stream is not Send on every platform; it lives on its own thread, told by
    // messages to play, pause or start again.
    control: std::sync::mpsc::Sender<Command>,
}

/// An output stream on the default device, its callback the mixer's, paused. At `rate`
/// when given (a stream built again keeps the rate everything was decoded for: CoreAudio
/// converts to the device's), else at the device's own. None when there is no device or
/// it refuses the stream.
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
                        data[f * channels + c] = if filled { stereo[f * 2 + c.min(1)] } else { 0.0 };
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
                                let _ = stream.play();
                            } else {
                                let _ = stream.pause();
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
                                let _ = stream.play();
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
        // CoreAudio's output latency on the phone is a few milliseconds; the Swift side can
        // pass AVAudioSession.outputLatency in later if it matters.
        0.01
    }

    fn restart(&self) {
        let _ = self.control.send(Command::Restart);
    }
}
