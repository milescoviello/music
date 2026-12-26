use std::sync::{Arc, Mutex};

use super::direct::{self, DirectOutput};
use super::pulse::PulseBackend;
use super::{Backend, DirectReading, OutputDevice, RenderFn};

type Hook<T> = Arc<Mutex<Option<Arc<dyn Fn(T) + Send + Sync>>>>;

fn call<T>(hook: &Hook<T>, value: T) {
    let hook = hook.lock().unwrap().clone();
    if let Some(hook) = hook {
        hook(value);
    }
}

/// A card that is not there or that another app holds is left for the sound server, and tried again
/// with the next song.
pub struct LinuxOutput {
    system: PulseBackend,
    state: Mutex<State>,
    render: Arc<Mutex<Option<RenderFn>>>,
    on_output: Hook<OutputDevice>,
    on_lost: Hook<()>,
    on_volume: Hook<f64>,
}

#[derive(Default)]
struct State {
    direct: Option<Arc<DirectOutput>>,
    level: f64,
    is_open: bool,
    rate: u32,
    playing: bool,
    refused: Option<String>,
}

impl LinuxOutput {
    pub fn connect() -> Option<LinuxOutput> {
        PulseBackend::connect().map(LinuxOutput::over)
    }

    fn over(system: PulseBackend) -> LinuxOutput {
        LinuxOutput {
            system,
            state: Mutex::default(),
            render: Arc::default(),
            on_output: Arc::default(),
            on_lost: Arc::default(),
            on_volume: Arc::default(),
        }
    }

    fn direct(&self) -> Option<Arc<DirectOutput>> {
        let state = self.state.lock().unwrap();
        state.direct.clone().filter(|_| state.is_open)
    }

    fn shared_render(&self) -> RenderFn {
        let render = self.render.clone();
        Box::new(move |samples, frames| match render.lock().unwrap().as_mut() {
            Some(render) => render(samples, frames),
            None => samples.fill(0.0),
        })
    }

    fn turn_to_system(&self, state: &mut State) {
        if state.is_open {
            state.is_open = false;
            if let Some(direct) = &state.direct {
                direct.close();
            }
            self.system.set_playing(state.playing);
            self.system.announce();
        }
    }

    fn turn_to_direct(&self, state: &mut State, direct: &DirectOutput) -> Option<OutputDevice> {
        if state.is_open {
            return None;
        }
        state.is_open = true;
        self.system.set_playing(false);
        direct.set_playing(state.playing);
        let name = direct::devices()
            .into_iter()
            .find(|d| d.id == direct.device())
            .map_or_else(|| direct.device().to_string(), |d| d.name);
        Some(OutputDevice {
            id: direct.device().to_string(),
            name,
        })
    }
}

impl Backend for LinuxOutput {
    fn rate(&self) -> u32 {
        let state = self.state.lock().unwrap();
        if state.is_open { state.rate } else { self.system.rate() }
    }

    fn rate_for(&self, track: Option<u32>) -> u32 {
        let state = self.state.lock().unwrap();
        match (&state.direct, track) {
            (Some(direct), Some(rate)) if state.is_open => direct.rate_for(rate),
            (Some(_), None) if state.is_open => state.rate,
            _ => self.system.rate(),
        }
    }

    fn open_for(&self, track: Option<u32>) -> u32 {
        let mut state = self.state.lock().unwrap();
        let Some(direct) = state.direct.clone() else {
            return self.system.rate();
        };
        let wanted = track.or(state.is_open.then_some(state.rate)).unwrap_or(48_000);
        match direct.open(wanted) {
            Ok(rate) => {
                state.rate = rate;
                state.refused = None;
                let turned_to = self.turn_to_direct(&mut state, &direct);
                let level = state.level;
                // Told with the state let go: what listens reads it.
                drop(state);
                if let Some(device) = turned_to {
                    call(&self.on_output, device);
                    call(&self.on_volume, level);
                }
                rate
            }
            Err(why) => {
                crate::log::record("audio", &format!("{why}: through the sound server instead"));
                state.refused = Some(why);
                self.turn_to_system(&mut state);
                self.system.rate()
            }
        }
    }

    fn set_direct(&self, device: Option<&str>, level: Option<f64>) {
        let mut state = self.state.lock().unwrap();
        self.turn_to_system(&mut state);
        state.refused = None;
        state.level = level
            .unwrap_or_else(|| self.system.level_heard(device.and_then(direct::card_index)))
            .clamp(0.0, 1.0);
        let lost = self.on_lost.clone();
        state.direct = device.map(|device| {
            let direct = DirectOutput::new(device, state.level, Box::new(move || call(&lost, ())));
            direct.set_render(self.shared_render());
            Arc::new(direct)
        });
    }

    fn direct_reading(&self) -> Option<DirectReading> {
        let state = self.state.lock().unwrap();
        let direct = state.direct.as_ref()?;
        Some(DirectReading {
            bits: direct.bits().filter(|_| state.is_open),
            scales_samples: direct.scales_samples(),
            refused: state.refused.clone(),
        })
    }

    fn set_render(&self, render: RenderFn) {
        *self.render.lock().unwrap() = Some(render);
        self.system.set_render(self.shared_render());
    }

    fn set_playing(&self, playing: bool) {
        self.state.lock().unwrap().playing = playing;
        match self.direct() {
            Some(direct) => direct.set_playing(playing),
            None => self.system.set_playing(playing),
        }
    }

    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        match self.direct() {
            Some(direct) => direct.with_rendering_held(flush, body),
            None => self.system.with_rendering_held(flush, body),
        }
    }

    fn latency(&self) -> f64 {
        self.direct()
            .map_or_else(|| self.system.latency(), |direct| direct.latency())
    }

    fn set_volume(&self, level: f64) {
        match self.direct() {
            Some(direct) => {
                self.state.lock().unwrap().level = level;
                direct.set_volume(level);
            }
            None => self.system.set_volume(level),
        }
    }

    fn set_on_cork(&self, callback: Box<dyn Fn(bool) + Send + Sync>) {
        self.system.set_on_cork(callback);
    }

    fn set_on_output(&self, callback: Box<dyn Fn(OutputDevice) + Send + Sync>) {
        *self.on_output.lock().unwrap() = Some(Arc::from(callback));
        let hook = self.on_output.clone();
        self.system.set_on_output(Box::new(move |device| call(&hook, device)));
    }

    fn set_on_lost(&self, callback: Box<dyn Fn() + Send + Sync>) {
        *self.on_lost.lock().unwrap() = Some(Arc::new(move |()| callback()));
        let hook = self.on_lost.clone();
        self.system.set_on_lost(Box::new(move || call(&hook, ())));
    }

    fn set_on_volume(&self, callback: Box<dyn Fn(f64) + Send + Sync>) {
        *self.on_volume.lock().unwrap() = Some(Arc::from(callback));
        let hook = self.on_volume.clone();
        self.system.set_on_volume(Box::new(move |level| call(&hook, level)));
    }

    fn restart(&self) {
        if self.direct().is_none() {
            self.system.restart();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::private_server::{PrivateServer, within};
    use super::*;

    #[test]
    fn it_turns_to_a_card_and_back_and_carries_the_volume_over() {
        if !PrivateServer::is_installed() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("music-linux-output-{}", std::process::id()));
        let server = PrivateServer::start(&dir, 48_000);
        let output = LinuxOutput::over(PulseBackend::connect_to(Some(server.address())).expect("a connection"));
        let (volumes, outputs) = (
            Arc::new(Mutex::new(Vec::new())),
            Arc::new(Mutex::new(Vec::<String>::new())),
        );
        let (heard, landed) = (volumes.clone(), outputs.clone());
        output.set_on_volume(Box::new(move |level| heard.lock().unwrap().push(level)));
        output.set_on_output(Box::new(move |device| landed.lock().unwrap().push(device.id)));
        output.set_render(Box::new(|samples, _| samples.fill(0.0)));
        output.set_volume(0.5);
        let is_half = |level: f64| (level - 0.5).abs() < 0.01;
        assert!(
            within(Duration::from_secs(3), || is_half(output.system.level_heard(None))),
            "{}",
            output.system.level_heard(None)
        );
        assert_eq!((output.open_for(Some(44_100)), output.direct_reading()), (48_000, None));

        output.set_direct(Some("null"), None);
        assert_eq!(output.rate_for(Some(96_000)), 48_000, "not opened yet");
        assert_eq!(output.open_for(Some(44_100)), 44_100);
        assert_eq!((output.rate(), output.rate_for(Some(96_000))), (44_100, 96_000));
        let reading = output.direct_reading().unwrap();
        assert_eq!((reading.bits, reading.refused), (Some(32), None));
        assert!(
            reading.scales_samples,
            "at the volume the music was heard at, not at full"
        );
        assert!(is_half(*volumes.lock().unwrap().last().unwrap()));
        assert_eq!(outputs.lock().unwrap().last().unwrap(), "null");

        output.set_direct(None, None);
        assert_eq!((output.rate(), output.open_for(Some(44_100))), (48_000, 48_000));

        output.set_direct(Some("hw:CARD=Missing,DEV=0"), Some(1.0));
        assert_eq!(output.open_for(Some(44_100)), 48_000, "the sound server plays instead");
        let refused = output.direct_reading().unwrap().refused.unwrap();
        assert!(refused.contains("would not open"), "{refused}");
    }
}
