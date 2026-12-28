//! 300 ms are written ahead in 100 ms requests: 80 in 20 had the sound server and the app
//! up fifty times a second each while playing. A seek, a skip and a pause flush or cork it
//! at the server, so none of them waits on it.
//! Locking: PulseAudio's threaded mainloop has one lock, and every call into PulseAudio here
//! is made holding it -- the callbacks run on the mainloop's thread with it held, and every
//! method takes it first. That lock is what makes the shared cells below safe.
//! Locking order, everywhere: the mainloop lock, then the mixer's.

use std::cell::{Cell, UnsafeCell};
use std::sync::{Arc, Mutex};

use libpulse_binding as pa;
use pa::callbacks::ListResult;
use pa::context::subscribe::{Facility, InterestMaskSet};
use pa::context::{Context, FlagSet as ContextFlags, State as ContextState};
use pa::def::BufferAttr;
use pa::mainloop::threaded::Mainloop;
use pa::proplist::{Proplist, properties};
use pa::sample::{Format, Spec};
use pa::stream::{FlagSet as StreamFlags, SeekMode, State as StreamState, Stream};
use pa::volume::{ChannelVolumes, Volume, VolumeLinear};

use super::{Backend, OutputDevice, RenderFn};

const BUFFER_SECONDS: f64 = 0.3;
const REQUEST_SECONDS: f64 = 0.1;
const FRAME_BYTES: usize = 8;

/// One `begin_write` hands out at most a memory-pool block (64 KiB, 186 ms here), less than a
/// request can be. The server never asks again for what was left out, and a stream short of its
/// prebuffer never starts: on PulseAudio itself the music then never plays.
fn fill_request(mut remaining: usize, mut write_block: impl FnMut(usize) -> usize) {
    while remaining >= FRAME_BYTES {
        let written = write_block(remaining);
        if written == 0 {
            return;
        }
        remaining = remaining.saturating_sub(written);
    }
}

type Hook<T> = Mutex<Option<Arc<dyn Fn(T) + Send + Sync>>>;

struct Inner {
    server: Option<String>,
    mainloop: UnsafeCell<Mainloop>,
    context: UnsafeCell<Context>,
    stream: UnsafeCell<Option<Stream>>,
    render: UnsafeCell<Option<RenderFn>>,
    rate: Cell<u32>,
    corked: Cell<bool>,
    sink_index: Cell<Option<u32>>,
    last_latency: Cell<f64>,
    on_cork: Hook<bool>,
    on_output: Hook<OutputDevice>,
    on_lost: Hook<()>,
    on_volume: Hook<f64>,
}

// Every field is touched only with the mainloop lock held (see the module comment).
unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}

impl Inner {
    #[allow(clippy::mut_from_ref)]
    fn mainloop(&self) -> &mut Mainloop {
        unsafe { &mut *self.mainloop.get() }
    }
    #[allow(clippy::mut_from_ref)]
    fn context(&self) -> &mut Context {
        unsafe { &mut *self.context.get() }
    }
    #[allow(clippy::mut_from_ref)]
    fn stream(&self) -> Option<&mut Stream> {
        unsafe { (*self.stream.get()).as_mut() }
    }

    fn lock(&self) {
        self.mainloop().lock();
    }

    fn unlock(&self) {
        self.mainloop().unlock();
    }

    /// Mainloop thread, lock held.
    fn write(&self, bytes: usize) {
        let Some(stream) = self.stream() else { return };
        fill_request(bytes, |remaining| {
            let Ok(Some(data)) = stream.begin_write(Some(remaining)) else {
                return 0;
            };
            let frames = data.len() / FRAME_BYTES;
            if frames == 0 {
                let _ = stream.cancel_write();
                return 0;
            }
            let samples = unsafe { std::slice::from_raw_parts_mut(data.as_mut_ptr() as *mut f32, frames * 2) };
            match unsafe { (*self.render.get()).as_mut() } {
                Some(render) => render(samples, frames),
                None => samples.fill(0.0),
            }
            let _ = stream.write(&data[..frames * FRAME_BYTES], None, 0, SeekMode::Relative);
            frames * FRAME_BYTES
        });
    }

    /// Lock held.
    fn query_sink(&'static self, index: u32) {
        let _ = self
            .context()
            .introspect()
            .get_sink_info_by_index(index, move |result| {
                if let ListResult::Item(info) = result {
                    let id = info.name.as_deref().unwrap_or_default().to_string();
                    let name = info
                        .description
                        .as_deref()
                        .map(str::to_string)
                        .unwrap_or_else(|| id.clone());
                    let hook = self.on_output.lock().unwrap().clone();
                    if let Some(hook) = hook {
                        hook(OutputDevice { id, name });
                    }
                }
            });
    }

    /// Lock held.
    fn moved(&'static self) {
        let Some(stream) = self.stream() else { return };
        let previous = self.sink_index.get();
        let now = stream.get_device_index();
        self.sink_index.set(now);
        if let Some(index) = now {
            self.query_sink(index);
        }
        if let Some(previous) = previous {
            let _ = self
                .context()
                .introspect()
                .get_sink_info_by_index(previous, move |result| {
                    if let ListResult::Error = result
                        && let Some(hook) = self.on_lost.lock().unwrap().clone()
                    {
                        hook(());
                    }
                });
        }
    }

    /// Lock held.
    fn read_volume(&'static self) {
        let Some(index) = self.stream().and_then(|s| s.get_index()) else {
            return;
        };
        let _ = self.context().introspect().get_sink_input_info(index, move |result| {
            if let ListResult::Item(info) = result {
                let level = VolumeLinear::from(info.volume.avg()).0.cbrt();
                let hook = self.on_volume.lock().unwrap().clone();
                if let Some(hook) = hook {
                    hook(level);
                }
            }
        });
    }
}

fn shared<T: Default>() -> (Arc<Mutex<T>>, Arc<Mutex<T>>) {
    let made = Arc::<Mutex<T>>::default();
    (made.clone(), made)
}

fn new_context(mainloop: &Mainloop) -> Option<Context> {
    let mut props = Proplist::new()?;
    let _ = props.set_str(properties::APPLICATION_NAME, "Music");
    let _ = props.set_str(properties::APPLICATION_ID, "com.milescoviello.Music");
    let _ = props.set_str(properties::APPLICATION_ICON_NAME, "com.milescoviello.Music");
    Context::new_with_proplist(mainloop, "Music", &props)
}

pub struct PulseBackend {
    inner: &'static Inner,
}

impl PulseBackend {
    pub fn connect() -> Option<Self> {
        Self::connect_to(None)
    }

    pub(super) fn connect_to(server: Option<String>) -> Option<Self> {
        let mainloop = Mainloop::new()?;
        let context = new_context(&mainloop)?;
        // Leaked on purpose: one stream for the process's life.
        let inner: &'static Inner = Box::leak(Box::new(Inner {
            server,
            mainloop: UnsafeCell::new(mainloop),
            context: UnsafeCell::new(context),
            stream: UnsafeCell::new(None),
            render: UnsafeCell::new(None),
            rate: Cell::new(48_000),
            corked: Cell::new(true),
            sink_index: Cell::new(None),
            last_latency: Cell::new(0.0),
            on_cork: Mutex::new(None),
            on_output: Mutex::new(None),
            on_lost: Mutex::new(None),
            on_volume: Mutex::new(None),
        }));
        inner.lock();
        if inner.mainloop().start().is_err() {
            inner.unlock();
            return None;
        }
        let opened = Self::open_context(inner) && {
            Self::read_rate(inner);
            Self::open_stream(inner)
        };
        if opened {
            Self::follow_volume(inner);
        }
        inner.unlock();
        opened.then_some(PulseBackend { inner })
    }

    /// Lock held.
    fn open_context(inner: &'static Inner) -> bool {
        inner.context().set_state_callback(Some(Box::new(move || {
            inner.mainloop().signal(false);
        })));
        if inner
            .context()
            .connect(inner.server.as_deref(), ContextFlags::NOFLAGS, None)
            .is_err()
        {
            crate::log::record("audio", "no sound server to connect to");
            return false;
        }
        loop {
            match inner.context().get_state() {
                ContextState::Ready => break,
                ContextState::Failed | ContextState::Terminated => {
                    crate::log::record("audio", "the sound server refused the connection");
                    return false;
                }
                _ => inner.mainloop().wait(),
            }
        }
        inner.context().set_state_callback(None);
        true
    }

    pub fn level_heard(&self, card: Option<i32>) -> f64 {
        let inner = self.inner;
        inner.lock();
        let (stream, sink) = (inner.stream().and_then(|s| s.get_index()), inner.sink_index.get());
        let own = stream.and_then(|index| {
            let (own, into) = shared::<Option<f64>>();
            let asked = inner
                .context()
                .introspect()
                .get_sink_input_info(index, move |found| match found {
                    ListResult::Item(info) => *into.lock().unwrap() = Some(VolumeLinear::from(info.volume.avg()).0),
                    _ => inner.mainloop().signal(false),
                });
            Self::wait_for(inner, &asked);
            *own.lock().unwrap()
        });
        let (sinks, into) = shared::<Vec<f64>>();
        let asked = inner
            .context()
            .introspect()
            .get_sink_info_list(move |found| match found {
                ListResult::Item(info) => {
                    let of_card = info.proplist.get_str("alsa.card").and_then(|n| n.parse::<i32>().ok());
                    if Some(info.index) == sink || (card.is_some() && of_card == card) {
                        let level = if info.mute {
                            0.0
                        } else {
                            VolumeLinear::from(info.volume.avg()).0
                        };
                        into.lock().unwrap().push(level);
                    }
                }
                _ => inner.mainloop().signal(false),
            });
        Self::wait_for(inner, &asked);
        inner.unlock();
        let through = sinks.lock().unwrap().iter().product::<f64>();
        (own.unwrap_or(1.0) * through).cbrt()
    }

    /// Lock held.
    fn wait_for<T: ?Sized>(inner: &'static Inner, asked: &pa::operation::Operation<T>) {
        while asked.get_state() == pa::operation::State::Running {
            inner.mainloop().wait();
        }
    }

    pub fn announce(&self) {
        let inner = self.inner;
        inner.lock();
        if let Some(index) = inner.sink_index.get() {
            inner.query_sink(index);
        }
        inner.read_volume();
        inner.unlock();
    }

    /// Lock held.
    fn read_rate(inner: &'static Inner) {
        let rate = Arc::new(Mutex::new(None::<u32>));
        let found = rate.clone();
        let op = inner.context().introspect().get_server_info(move |info| {
            *found.lock().unwrap() = Some(info.sample_spec.rate);
            inner.mainloop().signal(false);
        });
        while op.get_state() == pa::operation::State::Running {
            inner.mainloop().wait();
        }
        drop(op);
        let server_rate = rate
            .lock()
            .unwrap()
            .filter(|r| (8_000..=384_000).contains(r))
            .unwrap_or(48_000);
        inner.rate.set(server_rate);
    }

    /// Lock held.
    fn follow_volume(inner: &'static Inner) {
        inner
            .context()
            .set_subscribe_callback(Some(Box::new(move |facility, _op, index| {
                if facility == Some(Facility::SinkInput) && inner.stream().and_then(|s| s.get_index()) == Some(index) {
                    inner.read_volume();
                }
            })));
        let _ = inner.context().subscribe(InterestMaskSet::SINK_INPUT, |_| {});
        inner.read_volume();
    }

    /// Lock held.
    fn close_stream(inner: &'static Inner) {
        if let Some(stream) = inner.stream() {
            stream.set_state_callback(None);
            stream.set_write_callback(None);
            stream.set_moved_callback(None);
            stream.set_event_callback(None);
            let _ = stream.disconnect();
        }
        unsafe { *inner.stream.get() = None };
        inner.sink_index.set(None);
    }

    /// A sound server that restarted takes the connection with it. Lock held.
    fn reconnect_if_lost(inner: &'static Inner) -> bool {
        if inner.context().get_state() == ContextState::Ready {
            return true;
        }
        let Some(context) = new_context(inner.mainloop()) else {
            return false;
        };
        inner.context().set_state_callback(None);
        inner.context().set_subscribe_callback(None);
        unsafe { *inner.context.get() = context };
        Self::open_context(inner)
    }

    /// With the lock held.
    fn open_stream(inner: &'static Inner) -> bool {
        let spec = Spec {
            format: Format::F32le,
            channels: 2,
            rate: inner.rate.get(),
        };
        let mut props = match Proplist::new() {
            Some(p) => p,
            None => return false,
        };
        let _ = props.set_str(properties::MEDIA_ROLE, "music");
        let _ = props.set_str(properties::MEDIA_NAME, "Music");
        let map = {
            let mut m = pa::channelmap::Map::default();
            m.init_stereo();
            m
        };
        let Some(mut stream) = Stream::new_with_proplist(inner.context(), "Music", &spec, Some(&map), &mut props)
        else {
            crate::log::record("audio", "could not open a playback stream");
            return false;
        };
        stream.set_state_callback(Some(Box::new(move || inner.mainloop().signal(false))));
        stream.set_write_callback(Some(Box::new(move |bytes| inner.write(bytes))));
        stream.set_moved_callback(Some(Box::new(move || inner.moved())));
        stream.set_event_callback(Some(Box::new(move |name, _props| {
            let cork = match name.as_str() {
                "request-cork" => true,
                "request-uncork" => false,
                _ => return,
            };
            let hook = inner.on_cork.lock().unwrap().clone();
            if let Some(hook) = hook {
                hook(cork);
            }
        })));
        let frame_bytes = FRAME_BYTES as u32;
        let attr = BufferAttr {
            maxlength: u32::MAX,
            tlength: (inner.rate.get() as f64 * BUFFER_SECONDS) as u32 * frame_bytes,
            prebuf: u32::MAX,
            minreq: (inner.rate.get() as f64 * REQUEST_SECONDS) as u32 * frame_bytes,
            fragsize: u32::MAX,
        };
        let flags = StreamFlags::INTERPOLATE_TIMING
            | StreamFlags::AUTO_TIMING_UPDATE
            | StreamFlags::ADJUST_LATENCY
            | StreamFlags::START_CORKED;
        if stream.connect_playback(None, Some(&attr), flags, None, None).is_err() {
            crate::log::record("audio", "could not connect the playback stream");
            return false;
        }
        unsafe { *inner.stream.get() = Some(stream) };
        loop {
            match inner.stream().map(|s| s.get_state()) {
                Some(StreamState::Ready) => break,
                Some(StreamState::Creating) => inner.mainloop().wait(),
                _ => {
                    crate::log::record("audio", "the playback stream failed");
                    return false;
                }
            }
        }
        let index = inner.stream().and_then(|s| s.get_device_index());
        inner.sink_index.set(index);
        if let Some(index) = index {
            inner.query_sink(index);
        }
        true
    }
}

impl Backend for PulseBackend {
    fn rate(&self) -> u32 {
        self.inner.rate.get()
    }

    fn set_render(&self, render: RenderFn) {
        self.inner.lock();
        unsafe { *self.inner.render.get() = Some(render) };
        self.inner.unlock();
    }

    fn set_playing(&self, playing: bool) {
        let inner = self.inner;
        inner.lock();
        if inner.corked.get() == playing {
            inner.corked.set(!playing);
            if let Some(stream) = inner.stream() {
                if playing {
                    let _ = stream.uncork(None);
                } else {
                    let _ = stream.cork(None);
                }
            }
        }
        inner.unlock();
    }

    fn restart(&self) {
        let inner = self.inner;
        inner.lock();
        Self::close_stream(inner);
        if Self::reconnect_if_lost(inner) && Self::open_stream(inner) {
            Self::follow_volume(inner);
            if !inner.corked.get()
                && let Some(stream) = inner.stream()
            {
                let _ = stream.uncork(None);
            }
        }
        inner.unlock();
    }

    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        let inner = self.inner;
        inner.lock();
        body();
        if flush && let Some(stream) = inner.stream() {
            let _ = stream.flush(None);
        }
        inner.unlock();
    }

    fn latency(&self) -> f64 {
        let inner = self.inner;
        inner.lock();
        if let Some(stream) = inner.stream()
            && let Ok(latency) = stream.get_latency()
        {
            let seconds = match latency {
                pa::stream::Latency::Positive(us) => us.0 as f64 / 1e6,
                _ => 0.0,
            };
            inner.last_latency.set(seconds);
        }
        let latency = inner.last_latency.get();
        inner.unlock();
        latency
    }

    fn set_volume(&self, level: f64) {
        let inner = self.inner;
        inner.lock();
        if let Some(index) = inner.stream().and_then(|s| s.get_index()) {
            let mut volume = ChannelVolumes::default();
            volume.set(2, Volume::from(VolumeLinear(level.clamp(0.0, 1.0).powi(3))));
            let _ = inner.context().introspect().set_sink_input_volume(index, &volume, None);
        }
        inner.unlock();
    }

    fn set_on_cork(&self, callback: Box<dyn Fn(bool) + Send + Sync>) {
        *self.inner.on_cork.lock().unwrap() = Some(Arc::from(callback));
    }

    fn set_on_output(&self, callback: Box<dyn Fn(OutputDevice) + Send + Sync>) {
        *self.inner.on_output.lock().unwrap() = Some(Arc::from(callback));
        self.announce();
    }

    fn set_on_lost(&self, callback: Box<dyn Fn() + Send + Sync>) {
        let callback: Arc<dyn Fn() + Send + Sync> = Arc::from(callback);
        *self.inner.on_lost.lock().unwrap() = Some(Arc::new(move |()| callback()));
    }

    fn set_on_volume(&self, callback: Box<dyn Fn(f64) + Send + Sync>) {
        *self.inner.on_volume.lock().unwrap() = Some(Arc::from(callback));
    }
}

#[cfg(test)]
mod tests;
