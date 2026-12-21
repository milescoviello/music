use super::*;

pub(super) fn proc_address(name: &str) -> *const std::ffi::c_void {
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
                if let Ok(lib) = libloading::Library::new(library)
                    && let Ok(get) = lib.get::<GetProc>(symbol)
                {
                    let get = *get;
                    found.push((lib, get));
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

pub(super) const LIBRARY: &str = include_str!("../../resources/shaders/library.glsl");
pub(super) const VERTEX: &str = include_str!("../../resources/shaders/vertex.glsl");

pub(super) fn fragment(function: &str) -> Option<&'static str> {
    Some(match function {
        "viz_amnesiac" => include_str!("../../resources/shaders/viz_amnesiac.glsl"),
        "viz_amoeba" => include_str!("../../resources/shaders/viz_amoeba.glsl"),
        "viz_aurora" => include_str!("../../resources/shaders/viz_aurora.glsl"),
        "viz_disco_ball" => include_str!("../../resources/shaders/viz_disco_ball.glsl"),
        "viz_freaqy" => include_str!("../../resources/shaders/viz_freaqy.glsl"),
        "viz_galaxy" => include_str!("../../resources/shaders/viz_galaxy.glsl"),
        "viz_hyper_paint" => include_str!("../../resources/shaders/viz_hyper_paint.glsl"),
        "viz_neutrona" => include_str!("../../resources/shaders/viz_neutrona.glsl"),
        "viz_paint_mixer" => include_str!("../../resources/shaders/viz_paint_mixer.glsl"),
        "viz_pulsar_joy" => include_str!("../../resources/shaders/viz_pulsar_joy.glsl"),
        "viz_retrospect" => include_str!("../../resources/shaders/viz_retrospect.glsl"),
        "viz_rothko" => include_str!("../../resources/shaders/viz_rothko.glsl"),
        "viz_scratch" => include_str!("../../resources/shaders/viz_scratch.glsl"),
        "viz_shuriken" => include_str!("../../resources/shaders/viz_shuriken.glsl"),
        "viz_snowflake" => include_str!("../../resources/shaders/viz_snowflake.glsl"),
        "viz_soundprint" => include_str!("../../resources/shaders/viz_soundprint.glsl"),
        "viz_spectrum" => include_str!("../../resources/shaders/viz_spectrum.glsl"),
        "viz_strings" => include_str!("../../resources/shaders/viz_strings.glsl"),
        "viz_trails" => include_str!("../../resources/shaders/viz_trails.glsl"),
        "viz_vertigo" => include_str!("../../resources/shaders/viz_vertigo.glsl"),
        "viz_waffles" => include_str!("../../resources/shaders/viz_waffles.glsl"),
        _ => return None,
    })
}

pub(super) struct Compiled {
    pub(super) program: glow::Program,
    pub(super) resolution: Option<glow::UniformLocation>,
    pub(super) time: Option<glow::UniformLocation>,
    pub(super) progress: Option<glow::UniformLocation>,
    pub(super) crossfade: Option<glow::UniformLocation>,
    pub(super) pixel_ratio: Option<glow::UniformLocation>,
    pub(super) history_index: Option<glow::UniformLocation>,
}

pub(super) struct Gl {
    pub(super) gl: glow::Context,
    pub(super) is_es: bool,
    pub(super) vertex_array: glow::VertexArray,
    pub(super) palette: glow::Texture,
    pub(super) frequencies: glow::Texture,
    pub(super) loudness: glow::Texture,
    pub(super) history: glow::Texture,
    pub(super) compiled: HashMap<&'static str, Compiled>,
    pub(super) broken: HashSet<&'static str>,
}

pub(super) fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

impl Gl {
    /// SAFETY: called with the area's context current.
    pub(super) unsafe fn new(is_es: bool) -> Result<Gl, String> {
        // SAFETY: the loader returns the current context's functions.
        let gl = unsafe { glow::Context::from_loader_function(proc_address) };
        // SAFETY: Gl::new is called with the area's context current.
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

    pub(super) unsafe fn drop_all(&mut self) {
        // SAFETY: callers make the context current, and these objects are its own.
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

    pub(super) unsafe fn shader(
        &mut self,
        program: &'static Program,
        app: &music_engine::app::App,
    ) -> Option<&Compiled> {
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
            // SAFETY: shader is called with the area's context current.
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
            compile(glow::FRAGMENT_SHADER, format!("{version}{LIBRARY}\n{source}")),
        ) else {
            self.broken.insert(function);
            return None;
        };
        // SAFETY: shader is called with the area's context current.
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

    pub(super) unsafe fn upload(&self, feed: &Feed) {
        let gl = &self.gl;
        let floats = |values: &[f32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_ne_bytes()).collect() };
        // SAFETY: upload is called with the area's context current.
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
