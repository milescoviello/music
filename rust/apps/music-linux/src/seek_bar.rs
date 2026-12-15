//! Where in the song, and the way to move in it: a waveform of the song's loudness with the
//! played part in the accent. (Swift: `SeekBar`, the desktop variant.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

use crate::env::Env;

const BAR_HEIGHT: f64 = 24.0;
pub const DESKTOP_HEIGHT: i32 = 28;
const TINT: (f64, f64, f64) = (0.98, 0.28, 0.36);

pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Whether a seek bar draws the song's sections: only where the player shows the analysis.
#[derive(Clone, Default)]
pub struct Sections(Rc<SectionsState>);

#[derive(Default)]
struct SectionsState {
    shown: Cell<bool>,
    canvas: RefCell<Option<glib::WeakRef<gtk::DrawingArea>>>,
}

impl Sections {
    pub fn set(&self, shown: bool) {
        if self.0.shown.replace(shown) != shown
            && let Some(canvas) = self.0.canvas.borrow().as_ref().and_then(|c| c.upgrade())
        {
            canvas.queue_draw();
        }
    }
}

struct State {
    sections: Sections,
    scrub: Cell<Option<f64>>,
    heights: RefCell<Vec<f32>>,
    elapsed: Cell<f64>,
    duration: Cell<f64>,
    marks: RefCell<Option<Marks>>,
}

/// The song's sections, from its analysis, in seconds, each with its group's colour.
struct Marks {
    sections: Vec<(f64, f64, (f64, f64, f64))>,
}

impl Marks {
    fn of(analysis: &music_core::analysis::Analysis) -> Marks {
        Marks {
            sections: analysis
                .sections
                .iter()
                .map(|s| {
                    let colour = crate::analysis_pane::charts::group_colour(&s.group);
                    (s.start as f64, s.end as f64, colour)
                })
                .collect(),
        }
    }
}

/// The section line's thickness, and how far its colours blend at a join, in pixels.
const LINE_PX: f64 = 2.0;
const BLEND_PX: f64 = 6.0;

pub fn make(env: &Env, sections: Sections) -> gtk::Widget {
    let state = Rc::new(State {
        sections: sections.clone(),
        scrub: Cell::new(None),
        heights: RefCell::new(Vec::new()),
        elapsed: Cell::new(0.0),
        duration: Cell::new(0.0),
        marks: RefCell::new(None),
    });
    let canvas = gtk::DrawingArea::new();
    *sections.0.canvas.borrow_mut() = Some(canvas.downgrade());
    canvas.set_content_height(DESKTOP_HEIGHT);
    canvas.set_hexpand(true);
    let s = state.clone();
    canvas.set_draw_func(move |_, cr, width, height| draw(&s, cr, width as f64, height as f64));
    let elapsed = gtk::Label::new(Some("0:00"));
    elapsed.add_css_class("time");
    elapsed.set_xalign(1.0);
    elapsed.set_size_request(36, -1);
    elapsed.set_valign(gtk::Align::Center);
    let remaining = gtk::Label::new(Some("--:--"));
    remaining.add_css_class("time");
    remaining.set_xalign(0.0);
    remaining.set_size_request(36, -1);
    remaining.set_valign(gtk::Align::Center);
    let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    root.append(&elapsed);
    root.append(&canvas);
    root.append(&remaining);
    root.add_css_class("desktop-seekbar");

    let refresh = {
        let (s, e, r, c) = (state.clone(), elapsed.clone(), remaining.clone(), canvas.clone());
        Rc::new(move || {
            let position = s.scrub.get().unwrap_or(s.elapsed.get());
            e.set_text(&clock(position));
            let d = s.duration.get();
            r.set_text(&if d > 0.0 { clock(d) } else { "--:--".into() });
            c.set_opacity(if d > 0.0 { 1.0 } else { 0.35 });
            c.queue_draw();
        })
    };
    // The song's sections and beats, from its analysis, once it is here.
    let marks = {
        let (s, e, c) = (state.clone(), env.clone(), canvas.clone());
        Rc::new(move |id: Option<&str>| {
            let found = id.and_then(|id| e.app.track_analyses.get(id));
            *s.marks.borrow_mut() = found.as_deref().and_then(|f| f.analysis()).map(Marks::of);
            c.queue_draw();
        })
    };
    // The track's shape, from the service (kept per track), once it is here.
    let shape = {
        let (s, e, c) = (state.clone(), env.clone(), canvas.clone());
        Rc::new(move |id: Option<&str>| {
            let heights = id.and_then(|id| e.app.seekbar_levels.levels(id)).map(|levels| {
                use music_core::sonic::SeekbarShape;
                SeekbarShape::interpolate(&SeekbarShape::heights(&levels), 128)
            });
            *s.heights.borrow_mut() = heights.unwrap_or_default();
            c.queue_draw();
        })
    };
    let (s, f, sh, e, mk) = (
        state.clone(),
        refresh.clone(),
        shape.clone(),
        env.clone(),
        marks.clone(),
    );
    let last_song = Rc::new(RefCell::new(None::<String>));
    env.playback.watch(&root, move |_, snap| {
        let id = snap.current.as_ref().map(|c| c.id.clone());
        if *last_song.borrow() != id {
            s.scrub.set(None);
            *last_song.borrow_mut() = id.clone();
            sh(id.as_deref());
            mk(id.as_deref());
            if let Some(id) = &id {
                music_engine::track_analyses::TrackAnalyses::request(&e.app, id);
            }
            if let Some(id) = &id
                && e.app.player_settings().seekbar != music_engine::player_settings::SeekbarStyle::Line
            {
                music_engine::seekbar_levels::SeekbarLevels::request(&e.app, id);
            }
        }
        s.elapsed.set(snap.elapsed);
        s.duration.set(snap.duration);
        f();
    });
    let seen = Cell::new(u64::MAX);
    let seen_analysis = Cell::new(u64::MAX);
    let e = env.clone();
    env.hub.watch(&root, move |_, hub| {
        let id = || e.playback.with(|s| s.current.as_ref().map(|c| c.id.clone()));
        if seen.replace(hub.seekbar_levels) != hub.seekbar_levels {
            shape(id().as_deref());
        }
        if seen_analysis.replace(hub.track_analysis) != hub.track_analysis {
            marks(id().as_deref());
        }
    });
    // The time moves between the engine's answers four times a second while it plays, as
    // Swift's `elapsed` does; nothing runs while paused.
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let (s, f, e2, t) = (state.clone(), refresh.clone(), env.clone(), timer.clone());
    env.playback.watch(&root, move |_, snap| {
        let moving = snap.is_playing && !snap.is_buffering;
        let running = t.borrow().is_some();
        if moving && !running {
            let (s, f, e) = (s.clone(), f.clone(), e2.clone());
            let id = glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
                if s.scrub.get().is_none() {
                    s.elapsed.set(e.engine.snapshot().elapsed);
                    f();
                }
                glib::ControlFlow::Continue
            });
            *t.borrow_mut() = Some(id);
        } else if !moving
            && running
            && let Some(id) = t.borrow_mut().take()
        {
            id.remove();
        }
    });
    let t = timer.clone();
    root.connect_destroy(move |_| {
        if let Some(id) = t.borrow_mut().take() {
            id.remove();
        }
    });

    let drag = gtk::GestureDrag::new();
    let start = Rc::new(Cell::new(0.0));
    let (s, f, c, st) = (state.clone(), refresh.clone(), canvas.clone(), start.clone());
    drag.connect_drag_begin(move |g, x, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        st.set(x);
        scrubbed(&s, &c, x);
        f();
    });
    let (s, f, c, st) = (state.clone(), refresh.clone(), canvas.clone(), start.clone());
    drag.connect_drag_update(move |_, dx, _| {
        scrubbed(&s, &c, st.get() + dx);
        f();
    });
    let (s, c, st, e) = (state.clone(), canvas.clone(), start, env.clone());
    drag.connect_drag_end(move |_, dx, _| {
        let d = s.duration.get();
        if d > 0.0 {
            let target = fraction(&c, st.get() + dx) * d;
            s.elapsed.set(target);
            e.command(move |p| p.seek(target));
        }
        s.scrub.set(None);
        c.queue_draw();
    });
    canvas.add_controller(drag);
    canvas.set_cursor_from_name(Some("pointer"));
    root.upcast()
}

fn fraction(canvas: &gtk::DrawingArea, x: f64) -> f64 {
    let width = canvas.width() as f64;
    if width <= 0.0 { 0.0 } else { (x / width).clamp(0.0, 1.0) }
}

fn scrubbed(state: &State, canvas: &gtk::DrawingArea, x: f64) {
    let d = state.duration.get();
    if d > 0.0 {
        state.scrub.set(Some(fraction(canvas, x) * d));
    }
}

fn draw(state: &State, cr: &gtk::cairo::Context, width: f64, height: f64) {
    let position = state.scrub.get().unwrap_or(state.elapsed.get());
    let d = state.duration.get();
    let progress = if d > 0.0 { (position / d).clamp(0.0, 1.0) } else { 0.0 };
    let middle = height / 2.0;
    let half = middle - 1.0;
    let heights = state.heights.borrow();
    if !heights.is_empty() {
        let count = heights.len().min((width / 3.0) as usize).max(2);
        let values: Vec<f64> = resample(&heights, count)
            .into_iter()
            .map(|v| (v / BAR_HEIGHT).min(1.0) * half)
            .collect();
        let step = width / (count - 1) as f64;
        let trace = |sign: f64| {
            let points: Vec<(f64, f64)> = values
                .iter()
                .enumerate()
                .map(|(i, v)| (i as f64 * step, middle - sign * v))
                .collect();
            cr.line_to(points[0].0, points[0].1);
            for i in 0..points.len() - 1 {
                let p0 = points[i.saturating_sub(1)];
                let p1 = points[i];
                let p2 = points[i + 1];
                let p3 = points[(i + 2).min(points.len() - 1)];
                cr.curve_to(
                    p1.0 + (p2.0 - p0.0) / 6.0,
                    p1.1 + (p2.1 - p0.1) / 6.0,
                    p2.0 - (p3.0 - p1.0) / 6.0,
                    p2.1 - (p3.1 - p1.1) / 6.0,
                    p2.0,
                    p2.1,
                );
            }
        };
        cr.move_to(0.0, middle);
        trace(1.0);
        cr.line_to(width, middle);
        cr.close_path();
        cr.move_to(0.0, middle);
        trace(-1.0);
        cr.line_to(width, middle);
        cr.close_path();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        let _ = cr.fill();
    }
    if d > 0.0
        && state.sections.0.shown.get()
        && let Some(marks) = state.marks.borrow().as_ref()
    {
        draw_marks(cr, marks, width, height, d, progress);
    }
    let line = if state.scrub.get().is_none() { 2.0 } else { 3.0 };
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.35);
    cr.rectangle(0.0, middle - line / 2.0, width, line);
    let _ = cr.fill();
    cr.set_source_rgb(TINT.0, TINT.1, TINT.2);
    cr.rectangle(0.0, middle - line / 2.0, width * progress, line);
    let _ = cr.fill();
}

/// The sections as one thin rounded line along the bottom, their colours blending into each
/// other at the joins: dim ahead of the playhead, full behind it.
fn draw_marks(cr: &gtk::cairo::Context, marks: &Marks, width: f64, height: f64, duration: f64, progress: f64) {
    if marks.sections.is_empty() || width <= 0.0 {
        return;
    }
    let gradient = gtk::cairo::LinearGradient::new(0.0, 0.0, width, 0.0);
    for (start, end, (r, g, b)) in &marks.sections {
        let (x0, x1) = ((start / duration).clamp(0.0, 1.0), (end / duration).clamp(0.0, 1.0));
        // A few pixels of blend at each join, less in a short section.
        let blend = ((x1 - x0) / 4.0).min(BLEND_PX / width);
        gradient.add_color_stop_rgb(x0 + blend, *r, *g, *b);
        gradient.add_color_stop_rgb(x1 - blend, *r, *g, *b);
    }
    let (thickness, y) = (LINE_PX, height - LINE_PX - 1.0);
    let radius = thickness / 2.0;
    cr.new_sub_path();
    cr.arc(
        radius,
        y + radius,
        radius,
        std::f64::consts::FRAC_PI_2,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.arc(
        width - radius,
        y + radius,
        radius,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
    cr.save().ok();
    cr.clip();
    let _ = cr.set_source(&gradient);
    let _ = cr.paint_with_alpha(0.35);
    cr.rectangle(0.0, y, width * progress.clamp(0.0, 1.0), thickness);
    cr.clip();
    let _ = cr.paint_with_alpha(0.9);
    cr.restore().ok();
}

/// Linear interpolation to `count` points, at least 2 high (a silent stretch still shows).
fn resample(source: &[f32], count: usize) -> Vec<f64> {
    if source.is_empty() {
        return vec![2.0; count];
    }
    if source.len() == count {
        return source.iter().map(|v| (*v as f64).max(2.0)).collect();
    }
    (0..count)
        .map(|i| {
            let x = i as f64 * (source.len() - 1) as f64 / (count.max(2) - 1) as f64;
            let lo = x.floor() as usize;
            let hi = (lo + 1).min(source.len() - 1);
            let t = x - lo as f64;
            (source[lo] as f64 * (1.0 - t) + source[hi] as f64 * t).max(2.0)
        })
        .collect()
}

use gtk4::glib;
