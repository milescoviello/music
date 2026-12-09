//! The player's visualiser mode: Plexamp's visualisers, where the artwork would be.
//!
//! - Click to go back to the artwork; right-click (or long-press) for Select Visualizer.
//! - Swipe or scroll sideways for the next or previous visualiser.
//! - Paused, a visualiser that is not meant to stay up while idle gives way to the artwork.
//!
//! Drawn into a GtkGLArea with Plexamp's programs (the phone's Metal ports, back in GLSL);
//! without GL, Plexamp's Spectrum is drawn with Cairo from the same feed. (Swift:
//! `VisualizerPane`, `VisualizerCanvas`, `VisualizerFeed`, `VisualizerFFT`,
//! `VisualizerPicker`.)

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use glow::HasContext;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use music_player::programs::{self, Program};
use music_player::sample_buffer::{self, SampleBuffer};
use music_player::spectrum;
use music_player::viz::{self, Crossfade, HostState, VisualizerData};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::Env;
use crate::reactive::Observable;

// MARK: - The choice

thread_local! {
    /// Which visualiser is up, shared by the player and Select Visualizer.
    static CHOICE: RefCell<Option<Observable<&'static str>>> = const { RefCell::new(None) };
}

fn choice(env: &Env) -> Observable<&'static str> {
    CHOICE.with(|c| {
        c.borrow_mut()
            .get_or_insert_with(|| {
                let name = env
                    .app
                    .settings
                    .string(programs::STORAGE_KEY)
                    .unwrap_or_else(|| programs::DEFAULT_NAME.to_string());
                Observable::new(programs::named(&name).name)
            })
            .clone()
    })
}

fn choose(env: &Env, program: &'static Program) {
    env.app.settings.set(programs::STORAGE_KEY, program.name);
    choice(env).set(program.name);
}

pub fn chosen(env: &Env) -> &'static Program {
    programs::named(choice(env).get())
}

// MARK: - The FFT

/// BASS's `BASS_DATA_FFT512 | BASS_DATA_FFT_REMOVEDC`: the newest 512 samples, the mean
/// taken out, a Hann window, and 256 magnitudes scaled so a full-scale sine reads about 0.5.
struct Fft {
    window: Vec<f32>,
    real: Vec<f32>,
    imaginary: Vec<f32>,
    cosines: Vec<f32>,
    sines: Vec<f32>,
    reversed: Vec<usize>,
}

impl Fft {
    fn new() -> Fft {
        let size = spectrum::FFT_SIZE;
        let bits = (size as f64).log2() as usize;
        Fft {
            window: (0..size)
                .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
                .collect(),
            real: vec![0.0; size],
            imaginary: vec![0.0; size],
            cosines: (0..size / 2)
                .map(|i| (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
                .collect(),
            sines: (0..size / 2)
                .map(|i| -(2.0 * std::f32::consts::PI * i as f32 / size as f32).sin())
                .collect(),
            reversed: (0..size)
                .map(|index| {
                    let mut value = 0;
                    for bit in 0..bits {
                        if index & (1 << bit) != 0 {
                            value |= 1 << (bits - 1 - bit);
                        }
                    }
                    value
                })
                .collect(),
        }
    }

    /// `samples` is the whole ring, oldest first; the last 512 are used.
    fn magnitudes(&mut self, samples: &[f32], output: &mut [f32]) {
        let size = spectrum::FFT_SIZE;
        if samples.len() < size || output.len() != size / 2 {
            return;
        }
        let base = samples.len() - size;
        let mean = samples[base..].iter().sum::<f32>() / size as f32;
        for index in 0..size {
            self.real[self.reversed[index]] = (samples[base + index] - mean) * self.window[index];
            self.imaginary[self.reversed[index]] = 0.0;
        }
        let mut length = 2;
        while length <= size {
            let stride = size / length;
            for start in (0..size).step_by(length) {
                for offset in 0..length / 2 {
                    let wr = self.cosines[offset * stride];
                    let wi = self.sines[offset * stride];
                    let even = start + offset;
                    let odd = even + length / 2;
                    let tr = self.real[odd] * wr - self.imaginary[odd] * wi;
                    let ti = self.real[odd] * wi + self.imaginary[odd] * wr;
                    self.real[odd] = self.real[even] - tr;
                    self.imaginary[odd] = self.imaginary[even] - ti;
                    self.real[even] += tr;
                    self.imaginary[even] += ti;
                }
            }
            length *= 2;
        }
        let scale = 2.0 / size as f32;
        for bin in 0..size / 2 {
            output[bin] = (self.real[bin] * self.real[bin] + self.imaginary[bin] * self.imaginary[bin]).sqrt() * scale;
        }
        output[0] = 0.0;
    }
}

// MARK: - The feed

/// Everything the visualisers read, kept current one frame at a time: Plexamp's
/// `VisualizerHost`, driven by the mixer's sample ring.
struct Feed {
    buffer: Arc<Mutex<SampleBuffer>>,
    fft: Fft,
    samples: Vec<f32>,
    magnitudes: Vec<f32>,
    bands: Vec<f32>,
    host: HostState,
    crossfade: Crossfade,
    data: VisualizerData,
    /// 32 RGBA texels per row, row 0 this track's and row 1 the last's.
    palette: Vec<u8>,
    /// 128 per row, the same two rows.
    loudness: Vec<f32>,
    crossfade_value: f32,
    progress: f32,
}

impl Feed {
    fn new(buffer: Arc<Mutex<SampleBuffer>>) -> Feed {
        Feed {
            buffer,
            fft: Fft::new(),
            samples: vec![0.0; sample_buffer::CAPACITY],
            magnitudes: vec![0.0; spectrum::BIN_COUNT],
            bands: vec![0.0; spectrum::BAND_COUNT],
            host: HostState::default(),
            crossfade: Crossfade::default(),
            data: VisualizerData::default(),
            palette: vec![0; music_player::palette::SIZE * 2 * 4],
            loudness: vec![0.0; viz::LOUDNESS_TEXELS * 2],
            crossfade_value: 1.0,
            progress: 0.0,
        }
    }

    fn select(&mut self, data: &VisualizerData) {
        if *data == self.data {
            return;
        }
        self.data = data.clone();
        self.host.select(data);
    }

    /// A new track's colours: the old row moves down and the fade starts.
    fn set_palette(&mut self, colours: &[(f64, f64, f64)]) {
        if colours.len() != music_player::palette::SIZE {
            return;
        }
        let row = music_player::palette::SIZE * 4;
        for index in 0..row {
            self.palette[row + index] = self.palette[index];
        }
        for (index, c) in colours.iter().enumerate() {
            self.palette[index * 4] = c.0.clamp(0.0, 255.0) as u8;
            self.palette[index * 4 + 1] = c.1.clamp(0.0, 255.0) as u8;
            self.palette[index * 4 + 2] = c.2.clamp(0.0, 255.0) as u8;
            self.palette[index * 4 + 3] = 0;
        }
        self.crossfade.start();
    }

    fn set_loudness(&mut self, texels: &[f32]) {
        let row = viz::LOUDNESS_TEXELS;
        if texels.len() != row {
            return;
        }
        for index in 0..row {
            self.loudness[row + index] = self.loudness[index];
            self.loudness[index] = texels[index];
        }
        self.crossfade.start();
    }

    fn tick(&mut self, playing: bool, elapsed: f64, duration: f64) {
        if self.data.wants_spectrum() {
            let rate = {
                let buffer = self.buffer.lock().unwrap();
                if playing {
                    buffer.snapshot(&mut self.samples);
                }
                buffer.sample_rate
            };
            if playing {
                self.fft.magnitudes(&self.samples, &mut self.magnitudes);
            } else {
                self.magnitudes.iter_mut().for_each(|m| *m = 0.0);
            }
            spectrum::bands(&self.magnitudes, rate as i32, &mut self.bands);
            let (bands, data) = (self.bands.clone(), self.data.clone());
            self.host.tick(&bands, &data);
        }
        self.progress = if duration > 0.0 {
            (elapsed / duration * 100.0).round() as f32
        } else {
            0.0
        };
        self.crossfade.advance();
        self.crossfade_value = self.crossfade.value();
    }
}

// MARK: - GL

/// GL's functions, from EGL (what GTK draws with on Wayland) or else GLX.
fn proc_address(name: &str) -> *const std::ffi::c_void {
    type GetProc = unsafe extern "C" fn(*const std::ffi::c_char) -> *const std::ffi::c_void;
    static LOADERS: OnceLock<Vec<(libloading::Library, GetProc)>> = OnceLock::new();
    let loaders = LOADERS.get_or_init(|| {
        let mut found = Vec::new();
        for (library, symbol) in [
            ("libEGL.so.1", &b"eglGetProcAddress\0"[..]),
            ("libGL.so.1", &b"glXGetProcAddressARB\0"[..]),
        ] {
            // SAFETY: loading the system's own GL loader libraries, which GTK has loaded already.
            unsafe {
                if let Ok(lib) = libloading::Library::new(library) {
                    if let Ok(get) = lib.get::<GetProc>(symbol) {
                        let get = *get;
                        found.push((lib, get));
                    }
                }
            }
        }
        found
    });
    let Ok(name) = std::ffi::CString::new(name) else {
        return std::ptr::null();
    };
    for (_, get) in loaders {
        // SAFETY: the loader is given a NUL-terminated name, as it asks.
        let address = unsafe { get(name.as_ptr()) };
        if !address.is_null() {
            return address;
        }
    }
    std::ptr::null()
}

const PRELUDE: &str = include_str!("../resources/shaders/prelude.glsl");
const VERTEX: &str = include_str!("../resources/shaders/vertex.glsl");

fn fragment(function: &str) -> Option<&'static str> {
    Some(match function {
        "viz_amnesiac" => include_str!("../resources/shaders/viz_amnesiac.glsl"),
        "viz_amoeba" => include_str!("../resources/shaders/viz_amoeba.glsl"),
        "viz_aurora" => include_str!("../resources/shaders/viz_aurora.glsl"),
        "viz_disco_ball" => include_str!("../resources/shaders/viz_disco_ball.glsl"),
        "viz_freaqy" => include_str!("../resources/shaders/viz_freaqy.glsl"),
        "viz_galaxy" => include_str!("../resources/shaders/viz_galaxy.glsl"),
        "viz_hyper_paint" => include_str!("../resources/shaders/viz_hyper_paint.glsl"),
        "viz_neutrona" => include_str!("../resources/shaders/viz_neutrona.glsl"),
        "viz_paint_mixer" => include_str!("../resources/shaders/viz_paint_mixer.glsl"),
        "viz_pulsar_joy" => include_str!("../resources/shaders/viz_pulsar_joy.glsl"),
        "viz_retrospect" => include_str!("../resources/shaders/viz_retrospect.glsl"),
        "viz_rothko" => include_str!("../resources/shaders/viz_rothko.glsl"),
        "viz_scratch" => include_str!("../resources/shaders/viz_scratch.glsl"),
        "viz_shuriken" => include_str!("../resources/shaders/viz_shuriken.glsl"),
        "viz_snowflake" => include_str!("../resources/shaders/viz_snowflake.glsl"),
        "viz_soundprint" => include_str!("../resources/shaders/viz_soundprint.glsl"),
        "viz_spectrum" => include_str!("../resources/shaders/viz_spectrum.glsl"),
        "viz_strings" => include_str!("../resources/shaders/viz_strings.glsl"),
        "viz_trails" => include_str!("../resources/shaders/viz_trails.glsl"),
        "viz_vertigo" => include_str!("../resources/shaders/viz_vertigo.glsl"),
        "viz_waffles" => include_str!("../resources/shaders/viz_waffles.glsl"),
        _ => return None,
    })
}

struct Compiled {
    program: glow::Program,
    resolution: Option<glow::UniformLocation>,
    time: Option<glow::UniformLocation>,
    progress: Option<glow::UniformLocation>,
    crossfade: Option<glow::UniformLocation>,
    pixel_ratio: Option<glow::UniformLocation>,
    history_index: Option<glow::UniformLocation>,
}

struct Gl {
    gl: glow::Context,
    is_es: bool,
    vertex_array: glow::VertexArray,
    palette: glow::Texture,
    frequencies: glow::Texture,
    loudness: glow::Texture,
    history: glow::Texture,
    compiled: HashMap<&'static str, Compiled>,
    broken: HashSet<&'static str>,
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

impl Gl {
    /// SAFETY: called with the area's context current.
    unsafe fn new(is_es: bool) -> Result<Gl, String> {
        // SAFETY: the loader returns the current context's functions.
        let gl = unsafe { glow::Context::from_loader_function(proc_address) };
        unsafe {
            let vertex_array = gl.create_vertex_array()?;
            let texture = |internal: u32,
                           width: usize,
                           height: usize,
                           format: u32,
                           ty: u32,
                           filter: u32|
             -> Result<glow::Texture, String> {
                let t = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    internal as i32,
                    width as i32,
                    height as i32,
                    0,
                    format,
                    ty,
                    glow::PixelUnpackData::Slice(None),
                );
                Ok(t)
            };
            let palette = texture(
                glow::RGBA8,
                music_player::palette::SIZE,
                2,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::LINEAR,
            )?;
            let frequencies = texture(glow::R16F, viz::BANDS, 2, glow::RED, glow::FLOAT, glow::LINEAR)?;
            // Nearest, as Plexamp's loudness DataTexture is: the spokes are steps, not a slope.
            let loudness = texture(
                glow::R16F,
                viz::LOUDNESS_TEXELS,
                2,
                glow::RED,
                glow::FLOAT,
                glow::NEAREST,
            )?;
            let history = texture(
                glow::R16F,
                viz::BANDS,
                viz::HISTORY_ROWS,
                glow::RED,
                glow::FLOAT,
                glow::LINEAR,
            )?;
            Ok(Gl {
                gl,
                is_es,
                vertex_array,
                palette,
                frequencies,
                loudness,
                history,
                compiled: HashMap::new(),
                broken: HashSet::new(),
            })
        }
    }

    unsafe fn drop_all(&mut self) {
        unsafe {
            for (_, c) in self.compiled.drain() {
                self.gl.delete_program(c.program);
            }
            for t in [self.palette, self.frequencies, self.loudness, self.history] {
                self.gl.delete_texture(t);
            }
            self.gl.delete_vertex_array(self.vertex_array);
        }
    }

    /// Compiled on first use: twenty-one programs up front would hold up the first frame.
    unsafe fn shader(&mut self, program: &'static Program, app: &music_engine::app::App) -> Option<&Compiled> {
        let function = program.function;
        if self.compiled.contains_key(function) {
            return self.compiled.get(function);
        }
        if self.broken.contains(function) {
            return None;
        }
        let source = fragment(function)?;
        let version = if self.is_es {
            "#version 300 es\n"
        } else {
            "#version 150\n"
        };
        let gl = &self.gl;
        let compile = |kind: u32, text: String| -> Option<glow::Shader> {
            unsafe {
                let shader = gl.create_shader(kind).ok()?;
                gl.shader_source(shader, &text);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    let log = gl.get_shader_info_log(shader);
                    app.log(
                        "visualizer",
                        &format!(
                            "{} failed to build: {}",
                            program.name,
                            log.chars().take(300).collect::<String>()
                        ),
                    );
                    gl.delete_shader(shader);
                    return None;
                }
                Some(shader)
            }
        };
        let (Some(vertex), Some(frag)) = (
            compile(glow::VERTEX_SHADER, format!("{version}{VERTEX}")),
            compile(glow::FRAGMENT_SHADER, format!("{version}{PRELUDE}\n{source}")),
        ) else {
            self.broken.insert(function);
            return None;
        };
        unsafe {
            let id = gl.create_program().ok()?;
            gl.attach_shader(id, vertex);
            gl.attach_shader(id, frag);
            gl.link_program(id);
            gl.delete_shader(vertex);
            gl.delete_shader(frag);
            if !gl.get_program_link_status(id) {
                app.log(
                    "visualizer",
                    &format!(
                        "{} failed to link: {}",
                        program.name,
                        gl.get_program_info_log(id).chars().take(300).collect::<String>()
                    ),
                );
                gl.delete_program(id);
                self.broken.insert(function);
                return None;
            }
            gl.use_program(Some(id));
            for (unit, name) in ["palette", "frequencies", "loudness", "history"].iter().enumerate() {
                if let Some(location) = gl.get_uniform_location(id, name) {
                    gl.uniform_1_i32(Some(&location), unit as i32);
                }
            }
            let compiled = Compiled {
                program: id,
                resolution: gl.get_uniform_location(id, "u.resolution"),
                time: gl.get_uniform_location(id, "u.time"),
                progress: gl.get_uniform_location(id, "u.progress"),
                crossfade: gl.get_uniform_location(id, "u.crossfade"),
                pixel_ratio: gl.get_uniform_location(id, "u.pixelRatio"),
                history_index: gl.get_uniform_location(id, "u.frequencyHistoryIndex"),
            };
            self.compiled.insert(function, compiled);
        }
        self.compiled.get(function)
    }

    unsafe fn upload(&self, feed: &Feed) {
        let gl = &self.gl;
        let floats = |values: &[f32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_ne_bytes()).collect() };
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.palette));
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                music_player::palette::SIZE as i32,
                2,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&feed.palette)),
            );
            for (texture, values, width, height) in [
                (self.frequencies, &feed.host.frequency_texels, viz::BANDS, 2),
                (self.loudness, &feed.loudness, viz::LOUDNESS_TEXELS, 2),
                (self.history, &feed.host.history_texels, viz::BANDS, viz::HISTORY_ROWS),
            ] {
                if values.len() < width * height {
                    continue;
                }
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    glow::RED,
                    glow::FLOAT,
                    glow::PixelUnpackData::Slice(Some(&floats(&values[..width * height]))),
                );
            }
        }
    }
}

// MARK: - The pane

pub struct VisualizerPane {
    pub root: gtk::Overlay,
    pub on_close: RefCell<Option<Box<dyn Fn()>>>,
    env: Env,
    stack: gtk::Stack,
    area: gtk::GLArea,
    feed: RefCell<Feed>,
    gl: RefCell<Option<Gl>>,
    failed: Cell<bool>,
    spectrum: RefCell<Option<gtk::DrawingArea>>,
    colours: RefCell<Vec<(f64, f64, f64)>>,
    name: gtk::Label,
    name_revealer: gtk::Revealer,
    name_generation: Cell<u64>,
    animator: RefCell<Option<glib::SourceId>>,
    on_screen: Cell<bool>,
    last_frame: Cell<Option<Instant>>,
    pending: Cell<f64>,
    last_switch: Cell<Option<Instant>>,
    shown_program: Cell<Option<&'static str>>,
    buffer_size: Cell<(i32, i32)>,
}

const FRAME: f64 = 1.0 / 60.0;

impl VisualizerPane {
    pub fn new(env: &Env) -> Rc<VisualizerPane> {
        let artwork = ArtworkView::new(None, Shape::Player);
        let frame = gtk::AspectFrame::new(0.5, 0.5, 1.0, false);
        frame.set_child(Some(&artwork.root));
        frame.set_hexpand(true);
        frame.set_vexpand(true);
        let area = gtk::GLArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        area.set_auto_render(false);
        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.add_named(&area, Some("canvas"));
        stack.add_named(&frame, Some("artwork"));
        stack.set_hexpand(true);
        stack.set_vexpand(true);
        let name = gtk::Label::new(None);
        name.add_css_class("visualizer-name");
        name.set_halign(gtk::Align::Center);
        let name_revealer = gtk::Revealer::new();
        name_revealer.set_child(Some(&name));
        name_revealer.set_transition_type(gtk::RevealerTransitionType::Crossfade);
        name_revealer.set_transition_duration(400);
        name_revealer.set_halign(gtk::Align::Center);
        name_revealer.set_valign(gtk::Align::Start);
        name_revealer.set_margin_top(8);
        name_revealer.set_can_target(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&stack));
        root.add_overlay(&name_revealer);
        let pane = Rc::new(VisualizerPane {
            root,
            on_close: RefCell::new(None),
            env: env.clone(),
            stack,
            area,
            feed: RefCell::new(Feed::new(env.spectrum_buffer.clone())),
            gl: RefCell::new(None),
            failed: Cell::new(false),
            spectrum: RefCell::new(None),
            colours: RefCell::new(Vec::new()),
            name,
            name_revealer,
            name_generation: Cell::new(0),
            animator: RefCell::new(None),
            on_screen: Cell::new(false),
            last_frame: Cell::new(None),
            pending: Cell::new(0.0),
            last_switch: Cell::new(None),
            shown_program: Cell::new(None),
            buffer_size: Cell::new((0, 0)),
        });
        pane.feed.borrow_mut().select(&chosen(env).data);
        pane.connect_gl();

        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&pane);
        click.connect_released(move |_, _, _, _| {
            if let Some(p) = weak.upgrade() {
                if let Some(f) = p.on_close.borrow().as_ref() {
                    f();
                }
            }
        });
        pane.root.add_controller(click);
        let e = env.clone();
        crate::menus::context_menu(&pane.root, move || {
            present_picker(&e, || {});
            None
        });
        pane.install_swipes();

        // Animated only while on screen: an FFT nobody is looking at is pure battery.
        let weak = Rc::downgrade(&pane);
        pane.root.connect_map(move |_| {
            let Some(p) = weak.upgrade() else { return };
            let buffer = p.env.spectrum_buffer.clone();
            p.env.command(move |c| c.set_spectrum_sink(Some(buffer)));
            p.on_screen.set(true);
            p.update_animation();
        });
        let weak = Rc::downgrade(&pane);
        pane.root.connect_unmap(move |_| {
            let Some(p) = weak.upgrade() else { return };
            p.on_screen.set(false);
            p.update_animation();
        });

        let e = env.clone();
        let shown = RefCell::new(None::<Option<String>>);
        let root = artwork.root.clone();
        env.playback.watch(&root, move |_, s| {
            let cover = s.current.as_ref().and_then(|c| c.cover_art.clone());
            if shown.borrow().as_ref() == Some(&cover) {
                return;
            }
            *shown.borrow_mut() = Some(cover.clone());
            artwork.show(
                &e,
                cover.as_deref(),
                Size::Full,
                s.current.as_ref().and_then(|c| c.album.as_deref()).unwrap_or(""),
            );
        });
        // The chosen program, and the artwork in its place while paused if it is not one that
        // stays up.
        let refresh = {
            let weak = Rc::downgrade(&pane);
            Rc::new(move || {
                let Some(p) = weak.upgrade() else { return };
                let program = chosen(&p.env);
                p.feed.borrow_mut().select(&program.data);
                if let Some(shown) = p.shown_program.get() {
                    if shown != program.name {
                        p.flash_name(program.name);
                    }
                }
                p.shown_program.set(Some(program.name));
                let playing = p.env.playback.with(|s| s.is_playing);
                let idle = !playing && !program.display_when_idle;
                let page = if idle {
                    "artwork"
                } else if p.spectrum.borrow().is_some() {
                    "spectrum"
                } else {
                    "canvas"
                };
                if p.stack.visible_child_name().as_deref() != Some(page) {
                    p.stack.set_visible_child_name(page);
                }
                p.update_animation();
            })
        };
        let r = refresh.clone();
        let playing = Cell::new(None::<bool>);
        env.playback.watch(&pane.root, move |_, s| {
            if playing.replace(Some(s.is_playing)) != Some(s.is_playing) {
                r();
            }
        });
        choice(env).watch(&pane.root, move |_, _| refresh());
        // The palette when the visualiser appears and on every track change after, which is
        // what fades it from one cover's colours to the next.
        let weak = Rc::downgrade(&pane);
        let last_cover = RefCell::new(None::<String>);
        env.playback.watch(&pane.root, move |_, s| {
            let Some(cover) = s.current.as_ref().and_then(|c| c.cover_art.clone()) else {
                return;
            };
            if last_cover.borrow().as_deref() == Some(cover.as_str()) {
                return;
            }
            *last_cover.borrow_mut() = Some(cover.clone());
            let Some(p) = weak.upgrade() else { return };
            let weak = Rc::downgrade(&p);
            crate::backdrop::colours(&p.env, &cover, move |colours| {
                let (Some(p), Some(colours)) = (weak.upgrade(), colours) else {
                    return;
                };
                p.feed.borrow_mut().set_palette(&colours);
                *p.colours.borrow_mut() = colours;
            });
        });
        // The seekbar's loudness for this track, which Soundprint draws. A track whose levels
        // have not arrived keeps the last track's.
        let weak = Rc::downgrade(&pane);
        let last_levels = RefCell::new(None::<String>);
        let loudness = Rc::new(move |e: &Env| {
            let Some(p) = weak.upgrade() else { return };
            let Some(id) = e.playback.with(|s| s.current.as_ref().map(|c| c.id.clone())) else {
                return;
            };
            if last_levels.borrow().as_deref() == Some(id.as_str()) {
                return;
            }
            let Some(levels) = e.app.seekbar_levels.levels(&id) else {
                return;
            };
            *last_levels.borrow_mut() = Some(id);
            p.feed.borrow_mut().set_loudness(&viz::loudness_texels(&levels));
        });
        let (l, e) = (loudness.clone(), env.clone());
        env.playback.watch(&pane.root, move |_, _| l(&e));
        let e = env.clone();
        env.hub.watch(&pane.root, move |_, _| loudness(&e));
        pane
    }

    fn connect_gl(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.area.connect_realize(move |area| {
            let Some(p) = weak.upgrade() else { return };
            area.make_current();
            if let Some(error) = area.error() {
                p.fail(&error.to_string());
                return;
            }
            let Some(context) = area.context() else {
                p.fail("no GL context");
                return;
            };
            // SAFETY: the area's context was just made current.
            match unsafe { Gl::new(context.uses_es()) } {
                Ok(gl) => *p.gl.borrow_mut() = Some(gl),
                Err(error) => p.fail(&error),
            }
        });
        let weak = Rc::downgrade(self);
        self.area.connect_unrealize(move |area| {
            let Some(p) = weak.upgrade() else { return };
            area.make_current();
            if let Some(mut gl) = p.gl.borrow_mut().take() {
                // SAFETY: the context is current, and these objects are its own.
                unsafe { gl.drop_all() };
            }
        });
        let weak = Rc::downgrade(self);
        self.area.connect_resize(move |_, width, height| {
            if let Some(p) = weak.upgrade() {
                p.buffer_size.set((width, height));
            }
        });
        let weak = Rc::downgrade(self);
        self.area.connect_render(move |area, _| {
            if let Some(p) = weak.upgrade() {
                p.render(area);
            }
            glib::Propagation::Stop
        });
    }

    fn fail(self: &Rc<Self>, reason: &str) {
        if self.failed.replace(true) {
            return;
        }
        self.env.app.log("visualizer", &format!("no GL: {reason}"));
        self.fall_back_to_spectrum();
    }

    fn render(&self, area: &gtk::GLArea) {
        let mut gl_slot = self.gl.borrow_mut();
        let Some(gl) = gl_slot.as_mut() else { return };
        let (mut width, mut height) = self.buffer_size.get();
        if width <= 0 || height <= 0 {
            let scale = area.scale_factor();
            width = area.width() * scale;
            height = area.height() * scale;
        }
        let program = chosen(&self.env);
        let feed = self.feed.borrow();
        // SAFETY: GTK makes the area's context current before "render".
        unsafe {
            if width <= 0 || height <= 0 {
                return;
            }
            let Some(shader) = gl.shader(program, &self.env.app) else {
                gl.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.gl.clear(glow::COLOR_BUFFER_BIT);
                return;
            };
            let (id, resolution, time, progress, crossfade, pixel_ratio, history_index) = (
                shader.program,
                shader.resolution.clone(),
                shader.time.clone(),
                shader.progress.clone(),
                shader.crossfade.clone(),
                shader.pixel_ratio.clone(),
                shader.history_index.clone(),
            );
            let logical = area.width().max(1);
            let ratio = crate::now_playing::ZOOM * width as f64 / logical as f64;
            gl.upload(&feed);
            let g = &gl.gl;
            g.use_program(Some(id));
            g.uniform_2_f32(resolution.as_ref(), width as f32, height as f32);
            g.uniform_1_f32(time.as_ref(), epoch().elapsed().as_secs_f32());
            g.uniform_1_f32(progress.as_ref(), feed.progress);
            g.uniform_1_f32(crossfade.as_ref(), feed.crossfade_value);
            g.uniform_1_f32(pixel_ratio.as_ref(), ratio as f32);
            g.uniform_1_f32(history_index.as_ref(), feed.host.history_index as f32);
            for (unit, texture) in [gl.palette, gl.frequencies, gl.loudness, gl.history]
                .into_iter()
                .enumerate()
            {
                g.active_texture(glow::TEXTURE0 + unit as u32);
                g.bind_texture(glow::TEXTURE_2D, Some(texture));
            }
            g.bind_vertex_array(Some(gl.vertex_array));
            g.viewport(0, 0, width, height);
            g.clear_color(0.0, 0.0, 0.0, 0.0);
            g.clear(glow::COLOR_BUFFER_BIT);
            g.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    /// Sixty steps a second by a timer, and only while there is something moving to see.
    fn update_animation(self: &Rc<Self>) {
        let wanted = self.on_screen.get() && self.stack.visible_child_name().as_deref() != Some("artwork");
        let running = self.animator.borrow().is_some();
        if wanted && !running {
            self.last_frame.set(None);
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local(Duration::from_millis(16), move || match weak.upgrade() {
                Some(p) => {
                    p.step();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
            *self.animator.borrow_mut() = Some(id);
        } else if !wanted && running {
            if let Some(id) = self.animator.borrow_mut().take() {
                id.remove();
            }
        }
    }

    /// One frame of the display: as many 60 Hz steps of the feed as are due, then a draw.
    fn step(&self) {
        if self.stack.visible_child_name().as_deref() == Some("artwork") {
            self.last_frame.set(None);
            return;
        }
        let now = Instant::now();
        let last = self.last_frame.get().unwrap_or(now - Duration::from_secs_f64(FRAME));
        let mut pending = self.pending.get() + now.duration_since(last).as_secs_f64();
        self.last_frame.set(Some(now));
        // After a stall, one step rather than a burst of catching up.
        if pending > 0.1 {
            pending = FRAME;
        }
        let mut stepped = false;
        let (playing, elapsed, duration) = (
            self.env.is_time_moving(),
            self.env.elapsed_now(),
            self.env.playback.with(|s| s.duration),
        );
        while pending >= FRAME - 0.001 {
            self.feed.borrow_mut().tick(playing, elapsed, duration);
            pending -= FRAME;
            stepped = true;
        }
        self.pending.set(pending);
        if stepped {
            match self.spectrum.borrow().as_ref() {
                Some(s) => s.queue_draw(),
                None => self.area.queue_render(),
            }
        }
    }

    fn install_swipes(self: &Rc<Self>) {
        let swipe = gtk::GestureSwipe::new();
        let weak = Rc::downgrade(self);
        swipe.connect_swipe(move |_, vx, _| {
            if vx.abs() > 400.0 {
                if let Some(p) = weak.upgrade() {
                    p.cycle(vx < 0.0);
                }
            }
        });
        self.root.add_controller(swipe);
        // Touchpads scroll sideways; each deliberate flick is one step.
        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::HORIZONTAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |_, dx, _| {
            if dx == 0.0 {
                return glib::Propagation::Proceed;
            }
            if let Some(p) = weak.upgrade() {
                p.cycle(dx > 0.0);
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(scroll);
    }

    /// The next or previous visualiser, at most one per half second.
    fn cycle(&self, forward: bool) {
        let now = Instant::now();
        if self
            .last_switch
            .get()
            .is_some_and(|l| now.duration_since(l) < Duration::from_millis(500))
        {
            return;
        }
        self.last_switch.set(Some(now));
        let program = chosen(&self.env);
        choose(
            &self.env,
            if forward {
                programs::next(program)
            } else {
                programs::previous(program)
            },
        );
    }

    /// The name, briefly, whenever the visualiser changes.
    fn flash_name(self: &Rc<Self>, text: &str) {
        self.name.set_text(text);
        self.name_revealer.set_reveal_child(true);
        let generation = self.name_generation.get() + 1;
        self.name_generation.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(1400), move || {
            if let Some(p) = weak.upgrade() {
                if p.name_generation.get() == generation {
                    p.name_revealer.set_reveal_child(false);
                }
            }
        });
    }

    // MARK: Without GL

    fn fall_back_to_spectrum(self: &Rc<Self>) {
        let area = gtk::DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        let weak = Rc::downgrade(self);
        area.set_draw_func(move |_, cr, width, height| {
            if let Some(p) = weak.upgrade() {
                p.draw_spectrum(cr, width as f64, height as f64);
            }
        });
        self.stack.add_named(&area, Some("spectrum"));
        *self.spectrum.borrow_mut() = Some(area);
        self.feed.borrow_mut().select(&VisualizerData {
            frequency: true,
            frequency_history: false,
            peaks: true,
            alpha: 0.3,
        });
        if self.stack.visible_child_name().as_deref() == Some("canvas") {
            self.stack.set_visible_child_name("spectrum");
        }
    }

    /// Plexamp's Spectrum: 64 bands in the cover's colours, with falling peaks.
    fn draw_spectrum(&self, cr: &gtk::cairo::Context, width: f64, height: f64) {
        let feed = self.feed.borrow();
        let texels = &feed.host.frequency_texels;
        let count = spectrum::BAND_COUNT;
        if texels.len() < count * 2 || width <= 0.0 || height <= 0.0 {
            return;
        }
        let colours = self.colours.borrow();
        let slot = width / count as f64;
        let bar = (slot * 0.7).max(1.0);
        let scale = height / 0.48;
        for band in 0..count {
            let c = if colours.is_empty() {
                (250.0, 71.0, 92.0)
            } else {
                colours[band * colours.len() / count]
            };
            let (r, g, b) = (c.0 / 255.0, c.1 / 255.0, c.2 / 255.0);
            let level = (texels[band] as f64 * scale).min(height);
            let x = band as f64 * slot + (slot - bar) / 2.0;
            cr.set_source_rgba(r, g, b, 0.9);
            rounded(cr, x, height - level, bar, level.max(2.0), bar / 3.0);
            let _ = cr.fill();
            let peak = (texels[count + band] as f64 * scale).min(height);
            cr.set_source_rgba(r, g, b, 1.0);
            cr.rectangle(x, height - peak - 3.0, bar, 2.0);
            let _ = cr.fill();
        }
    }
}

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
    cr.close_path();
}

/// Select Visualizer: every visualiser, the current one ticked. Choosing one switches to it
/// there and then, behind the dialog, which stays until closed.
pub fn present_picker(env: &Env, on_select: impl Fn() + 'static) {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let mut checks: Vec<(&'static str, gtk::Image)> = Vec::new();
    let current = chosen(env).name;
    let mut current_row = None;
    for program in programs::ALL {
        let icon = gtk::Image::from_icon_name("music-waveform-symbolic");
        icon.add_css_class("dim");
        let name = gtk::Label::new(Some(program.name));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("accent");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&icon);
        row.append(&name);
        row.append(&check);
        row.set_margin_top(10);
        row.set_margin_bottom(10);
        row.set_margin_start(12);
        row.set_margin_end(12);
        list.append(&row);
        if program.name == current {
            current_row = Some(row.clone());
        }
        checks.push((program.name, check));
    }
    for i in 0..programs::ALL.len() {
        if let Some(r) = list.row_at_index(i as i32) {
            r.set_activatable(true);
        }
    }
    let e = env.clone();
    list.connect_row_activated(move |_, row| {
        if let Some(program) = programs::ALL.get(row.index().max(0) as usize) {
            choose(&e, program);
            on_select();
        }
    });
    choice(env).watch(&list, move |_, selected| {
        for (name, check) in &checks {
            check.set_visible(name == selected);
        }
    });
    list.set_margin_top(12);
    list.set_margin_bottom(12);
    list.set_margin_start(12);
    list.set_margin_end(12);
    let clamp = libadwaita::Clamp::new();
    clamp.set_maximum_size(460);
    clamp.set_child(Some(&list));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&clamp));
    scroller.set_vexpand(true);
    crate::dialogs::sheet("Select Visualizer", &scroller, 380, 560);
    // Focusing the current row scrolls it into view.
    if let Some(row) = current_row.and_then(|r| r.parent()) {
        row.grab_focus();
    }
}
