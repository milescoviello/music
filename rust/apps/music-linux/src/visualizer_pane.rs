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

mod feed;
mod gl;
use feed::*;
use gl::*;
thread_local! {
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
            if let Some(p) = weak.upgrade()
                && let Some(f) = p.on_close.borrow().as_ref()
            {
                f();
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
        let refresh = {
            let weak = Rc::downgrade(&pane);
            Rc::new(move || {
                let Some(p) = weak.upgrade() else { return };
                let program = chosen(&p.env);
                p.feed.borrow_mut().select(&program.data);
                if let Some(shown) = p.shown_program.get()
                    && shown != program.name
                {
                    p.flash_name(program.name);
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
                shader.resolution,
                shader.time,
                shader.progress,
                shader.crossfade,
                shader.pixel_ratio,
                shader.history_index,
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
        } else if !wanted
            && running
            && let Some(id) = self.animator.borrow_mut().take()
        {
            id.remove();
        }
    }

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
            if vx.abs() > 400.0
                && let Some(p) = weak.upgrade()
            {
                p.cycle(vx < 0.0);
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

    fn flash_name(self: &Rc<Self>, text: &str) {
        self.name.set_text(text);
        self.name_revealer.set_reveal_child(true);
        let generation = self.name_generation.get() + 1;
        self.name_generation.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(1400), move || {
            if let Some(p) = weak.upgrade()
                && p.name_generation.get() == generation
            {
                p.name_revealer.set_reveal_child(false);
            }
        });
    }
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
