//! Behind every page: three soft pools of the cover's colours on near-black, drifting while
//! the music plays, and the accent taken from them. (Swift: `WindowBackdrop`, `CoverColours`,
//! `VisualizerArtworkPalette.colours`.)
//!
//! Drawn small (96 pixels across) and stretched: the pools are soft anyway, and a small image
//! is next to no work. The drift is one step a second, only while playing, mapped, focused,
//! on mains power, and on a machine with more than two cores.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use music_player::palette::{self, Rgb};

use crate::env::Env;

pub const RESTING: [(f64, f64, f64); 3] = [(150.0, 40.0, 60.0), (30.0, 50.0, 110.0), (70.0, 40.0, 110.0)];
pub const GROUND: (f64, f64, f64) = (10.0, 10.0, 14.0);
const POOL_STRENGTH: f64 = 0.62;
const ORBITS: [(f64, f64, f64, f64, f64, f64, f64); 3] = [
    (0.25, 0.3, 0.011, 0.017, 0.22, 0.2, 0.0),
    (0.75, 0.35, 0.013, 0.009, 0.2, 0.24, 2.1),
    (0.5, 0.8, 0.008, 0.012, 0.28, 0.16, 4.2),
];

pub fn centre(index: usize, time: f64) -> (f64, f64) {
    let o = ORBITS[index % ORBITS.len()];
    (
        o.0 + o.4 * (time * o.2 + o.6).sin(),
        o.1 + o.5 * (time * o.3 + o.6 * 1.3).cos(),
    )
}

pub fn radius(width: f64, height: f64) -> f64 {
    0.85 * (width * width + height * height).sqrt() / 1.6
}

/// Brought to a lightness the pages read well on, and a little greyed.
pub fn tame(c: (f64, f64, f64)) -> (f64, f64, f64) {
    let (r, g, b) = (c.0 / 255.0, c.1 / 255.0, c.2 / 255.0);
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    let lightness = (high + low) / 2.0;
    let target = lightness.clamp(0.3, 0.46);
    let grey = (r + g + b) / 3.0;
    let (sr, sg, sb) = (
        grey + (r - grey) * 0.8,
        grey + (g - grey) * 0.8,
        grey + (b - grey) * 0.8,
    );
    let scale = if lightness > 0.001 { target / lightness } else { 1.0 };
    (
        (sr * scale * 255.0).min(255.0),
        (sg * scale * 255.0).min(255.0),
        (sb * scale * 255.0).min(255.0),
    )
}

/// Three pools, as different from each other as the cover allows.
pub fn pick(colours: &[(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    let usable: Vec<(f64, f64, f64)> = colours
        .iter()
        .map(|c| tame(*c))
        .filter(|c| c.0.max(c.1).max(c.2) > 25.0)
        .collect();
    let Some(first) = usable.first().copied() else {
        return RESTING.to_vec();
    };
    let distance = |a: (f64, f64, f64), b: (f64, f64, f64)| {
        let (dr, dg, db) = (a.0 - b.0, a.1 - b.1, a.2 - b.2);
        dr * dr * 0.3 + dg * dg * 0.59 + db * db * 0.11
    };
    let mut chosen = vec![first];
    while chosen.len() < 3 {
        let nearest = |c: (f64, f64, f64)| chosen.iter().map(|x| distance(*x, c)).fold(f64::INFINITY, f64::min);
        let Some(next) = usable.iter().copied().max_by(|a, b| {
            nearest(*a)
                .partial_cmp(&nearest(*b))
                .unwrap_or(std::cmp::Ordering::Equal)
        }) else {
            break;
        };
        if nearest(next) < 120.0 {
            let base = chosen[0];
            chosen.push((base.0 * 0.55, base.1 * 0.55, base.2 * 0.7));
        } else {
            chosen.push(next);
        }
    }
    chosen
}

/// The backdrop at `aspect`, `time` into its drift, as a small texture.
pub fn render(pools: &[(f64, f64, f64)], aspect: f64, time: f64) -> gdk::Texture {
    let width = 96usize;
    let height = ((width as f64 / aspect).round() as usize).max(1);
    let (w, h) = (aspect, 1.0);
    let centres: Vec<(f64, f64)> = (0..3)
        .map(|i| {
            let c = centre(i, time);
            (c.0 * w, c.1 * h)
        })
        .collect();
    let r0 = radius(w, h);
    let mut pixels = vec![255u8; width * height * 4];
    for y in 0..height {
        let py = (y as f64 + 0.5) / height as f64 * h;
        for x in 0..width {
            let px = (x as f64 + 0.5) / width as f64 * w;
            let (mut r, mut g, mut b) = GROUND;
            for (i, colour) in pools.iter().take(3).enumerate() {
                let (cx, cy) = centres[i];
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() / r0;
                if d >= 1.0 {
                    continue;
                }
                let falloff = 1.0 - d;
                let alpha = POOL_STRENGTH * falloff * falloff * (3.0 - 2.0 * falloff);
                r = colour.0 * alpha + r * (1.0 - alpha);
                g = colour.1 * alpha + g * (1.0 - alpha);
                b = colour.2 * alpha + b * (1.0 - alpha);
            }
            let i = (y * width + x) * 4;
            pixels[i] = b.round().clamp(0.0, 255.0) as u8;
            pixels[i + 1] = g.round().clamp(0.0, 255.0) as u8;
            pixels[i + 2] = r.round().clamp(0.0, 255.0) as u8;
        }
    }
    let bytes = glib::Bytes::from_owned(pixels);
    gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::B8g8r8a8,
        &bytes,
        width * 4,
    )
    .upcast()
}

thread_local! {
    static PALETTES: RefCell<HashMap<String, Vec<(f64, f64, f64)>>> = RefCell::new(HashMap::new());
}

thread_local! {
    static CORNERS: RefCell<HashMap<String, Vec<(f64, f64, f64)>>> = RefCell::new(HashMap::new());
}

/// RGBA rows nearest-sampled to 150 across, as Swift's `VisualizerArtworkPalette.rgba`.
fn sampled(raw: &[u8], stride: usize, source_width: usize, source_height: usize) -> (Vec<u8>, usize, usize) {
    if source_width == 0 || source_height == 0 {
        return (Vec::new(), 0, 0);
    }
    let aspect = source_width as f64 / source_height as f64;
    let width = if aspect >= 1.0 {
        150
    } else {
        ((150.0 * aspect) as usize).max(1)
    };
    let height = if aspect >= 1.0 {
        ((150.0 / aspect) as usize).max(1)
    } else {
        150
    };
    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        let sy = (y * source_height / height).min(source_height - 1);
        for x in 0..width {
            let sx = (x * source_width / width).min(source_width - 1);
            let from = sy * stride + sx * 4;
            let to = (y * width + x) * 4;
            pixels[to..to + 3].copy_from_slice(&raw[from..from + 3]);
            pixels[to + 3] = 255;
        }
    }
    (pixels, width, height)
}

/// The cover's four corner colours, as the player's Smooth and Flat backgrounds and the play
/// button's tint use them.
pub fn corners(env: &Env, cover: &str, then: impl FnOnce(Option<Vec<(f64, f64, f64)>>) + 'static) {
    if let Some(hit) = CORNERS.with(|p| p.borrow().get(cover).cloned()) {
        then(Some(hit));
        return;
    }
    let key = cover.to_string();
    let env2 = env.clone();
    crate::artwork::load(env, cover, crate::artwork::Size::Thumb, move |texture| {
        let Some(texture) = texture else {
            then(None);
            return;
        };
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = downloader.download_bytes();
        let (width, height) = (texture.width() as usize, texture.height() as usize);
        let raw = bytes.to_vec();
        env2.load(
            async move {
                let (pixels, w, h) = sampled(&raw, stride, width, height);
                let quadrants = palette::quadrant_colours(&pixels, w, h, 5);
                palette::pick_circular_gradient_colours(&quadrants)
                    .into_iter()
                    .map(|c: Rgb| (c.r, c.g, c.b))
                    .collect::<Vec<_>>()
            },
            move |colours| {
                if colours.len() != 4 {
                    then(None);
                    return;
                }
                CORNERS.with(|p| {
                    let mut p = p.borrow_mut();
                    if p.len() > 256 {
                        p.clear();
                    }
                    p.insert(key, colours.clone());
                });
                then(Some(colours));
            },
        );
    });
}

/// A cover's 32-colour gradient (the visualiser's and the backdrop's source), from its thumb.
pub fn colours(env: &Env, cover: &str, then: impl FnOnce(Option<Vec<(f64, f64, f64)>>) + 'static) {
    if let Some(hit) = PALETTES.with(|p| p.borrow().get(cover).cloned()) {
        then(Some(hit));
        return;
    }
    let key = cover.to_string();
    let env2 = env.clone();
    crate::artwork::load(env, cover, crate::artwork::Size::Thumb, move |texture| {
        let Some(texture) = texture else {
            then(None);
            return;
        };
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = downloader.download_bytes();
        let (width, height) = (texture.width() as usize, texture.height() as usize);
        let raw = bytes.to_vec();
        env2.load(
            async move {
                let (pixels, width, height) = sampled(&raw, stride, width, height);
                let quadrants = palette::quadrant_colours(&pixels, width, height, 5);
                palette::gradient(&quadrants)
                    .into_iter()
                    .map(|c: Rgb| (c.r, c.g, c.b))
                    .collect::<Vec<_>>()
            },
            move |colours| {
                if colours.len() != palette::SIZE {
                    then(None);
                    return;
                }
                PALETTES.with(|p| {
                    let mut p = p.borrow_mut();
                    if p.len() > 256 {
                        p.clear();
                    }
                    p.insert(key, colours.clone());
                });
                then(Some(colours));
            },
        );
    });
}

pub struct Backdrop {
    pub root: gtk::Overlay,
    picture: gtk::Picture,
    pools: RefCell<Vec<(f64, f64, f64)>>,
    aspect: Cell<f64>,
    time: Cell<f64>,
    cover: RefCell<Option<String>>,
    generation: Cell<u64>,
    drifting: Cell<bool>,
    pub active: Cell<bool>,
}

impl Backdrop {
    pub fn new(env: &Env) -> Rc<Self> {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Fill);
        let sizer = gtk::DrawingArea::new();
        sizer.set_hexpand(true);
        sizer.set_vexpand(true);
        sizer.set_can_target(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&picture));
        root.add_overlay(&sizer);
        root.add_css_class("window-backdrop");
        let seed = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0)
            % 1000) as f64;
        let backdrop = Rc::new(Backdrop {
            root,
            picture,
            pools: RefCell::new(RESTING.to_vec()),
            aspect: Cell::new(1.6),
            time: Cell::new(seed),
            cover: RefCell::new(None),
            generation: Cell::new(0),
            drifting: Cell::new(false),
            active: Cell::new(true),
        });
        let weak = Rc::downgrade(&backdrop);
        sizer.connect_resize(move |_, width, height| {
            if let Some(b) = weak.upgrade()
                && width > 0
                && height > 0
            {
                b.aspect.set(width as f64 / height as f64);
                b.draw();
            }
        });
        let weak = Rc::downgrade(&backdrop);
        env.playback.observe(move |s| match weak.upgrade() {
            Some(b) => {
                b.update(s.is_playing);
                true
            }
            None => false,
        });
        backdrop.draw();
        backdrop
    }

    fn draw(&self) {
        self.picture
            .set_paintable(Some(&render(&self.pools.borrow(), self.aspect.get(), self.time.get())));
    }

    /// Shows a cover's colours (or the resting ones), setting the accent when asked.
    pub fn show(self: &Rc<Self>, env: &Env, cover: Option<&str>, sets_accent: bool) {
        if self.cover.borrow().as_deref() == cover {
            return;
        }
        *self.cover.borrow_mut() = cover.map(String::from);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let Some(cover) = cover else {
            *self.pools.borrow_mut() = RESTING.to_vec();
            if sets_accent {
                crate::style::set_accent(None);
            }
            self.draw();
            return;
        };
        let weak = Rc::downgrade(self);
        colours(env, cover, move |colours| {
            let Some(b) = weak.upgrade() else { return };
            let Some(colours) = colours else { return };
            if b.generation.get() != generation {
                return;
            }
            let pools = pick(&colours);
            if sets_accent {
                let most = pools.iter().copied().max_by(|a, c| {
                    crate::style::hsl(*a)
                        .1
                        .partial_cmp(&crate::style::hsl(*c).1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                crate::style::set_accent(most);
            }
            *b.pools.borrow_mut() = pools;
            b.draw();
        });
    }

    fn update(self: &Rc<Self>, playing: bool) {
        let wanted = playing && self.active.get() && !crate::style::is_slow_machine() && !on_battery();
        if wanted == self.drifting.get() {
            return;
        }
        self.drifting.set(wanted);
        if !wanted {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(1, move || {
            let Some(b) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !b.drifting.get() || on_battery() {
                b.drifting.set(false);
                return glib::ControlFlow::Break;
            }
            b.time.set(b.time.get() + 1.0);
            b.draw();
            glib::ControlFlow::Continue
        });
    }
}

fn on_battery() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    for entry in entries.flatten() {
        let folder = entry.path();
        if std::fs::read_to_string(folder.join("type"))
            .map(|t| t.trim() == "Mains")
            .unwrap_or(false)
        {
            return std::fs::read_to_string(folder.join("online"))
                .map(|o| o.trim() == "0")
                .unwrap_or(false);
        }
    }
    false
}
