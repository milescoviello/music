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

pub struct AppleBackend {
    rate: u32,
    shared: Arc<Mutex<Shared>>,
    // cpal's stream is not Send on every platform; it lives on its own thread, told by
    // messages to play or pause.
    control: std::sync::mpsc::Sender<bool>,
}

impl AppleBackend {
    pub fn new() -> Option<Self> {
        let shared = Arc::new(Mutex::new(Shared { render: None }));
        let (control, commands) = std::sync::mpsc::channel::<bool>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Option<u32>>();
        let for_thread = shared.clone();
        std::thread::Builder::new()
            .name("Music output".into())
            .spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_output_device() else {
                    let _ = ready_tx.send(None);
                    return;
                };
                let Ok(config) = device.default_output_config() else {
                    let _ = ready_tx.send(None);
                    return;
                };
                let rate = config.sample_rate().0;
                let channels = config.channels() as usize;
                let stream_config = cpal::StreamConfig {
                    channels: config.channels(),
                    sample_rate: config.sample_rate(),
                    buffer_size: cpal::BufferSize::Default,
                };
                let mut stereo: Vec<f32> = Vec::new();
                let stream = device.build_output_stream(
                    &stream_config,
                    move |data: &mut [f32], _| {
                        let frames = data.len() / channels.max(1);
                        if stereo.len() < frames * 2 {
                            stereo.resize(frames * 2, 0.0);
                        }
                        let filled = match for_thread.try_lock() {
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
                );
                let Ok(stream) = stream else {
                    let _ = ready_tx.send(None);
                    return;
                };
                let _ = stream.pause();
                let _ = ready_tx.send(Some(rate));
                for playing in commands {
                    if playing {
                        let _ = stream.play();
                    } else {
                        let _ = stream.pause();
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
        let _ = self.control.send(playing);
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
}
