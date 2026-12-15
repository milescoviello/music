//! The cover's colours behind the player.

use super::*;

// MARK: - Backdrop

/// The cover's colours behind the player, as Plexamp's desktop draws them. Ultrablur, the
/// default, is the window's own drifting backdrop showing through; Smooth and Flat are drawn
/// here. Drawn once per track and shape into a small image stretched to fill.
pub(super) struct PlayerBackdrop {
    pub(super) root: gtk::Overlay,
    picture: gtk::Picture,
    corners: RefCell<Option<Vec<(f64, f64, f64)>>>,
    aspect: Cell<f64>,
    env: Env,
}

thread_local! {
    static TINT: gtk::CssProvider = {
        let provider = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        provider
    };
}

impl PlayerBackdrop {
    pub(super) fn new(env: &Env) -> Rc<PlayerBackdrop> {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Fill);
        let sizer = gtk::DrawingArea::new();
        sizer.set_hexpand(true);
        sizer.set_vexpand(true);
        sizer.set_can_target(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&picture));
        root.add_overlay(&sizer);
        root.add_css_class("backdrop");
        let backdrop = Rc::new(PlayerBackdrop {
            root,
            picture,
            corners: RefCell::new(None),
            aspect: Cell::new(1.6),
            env: env.clone(),
        });
        let weak = Rc::downgrade(&backdrop);
        sizer.connect_resize(move |_, width, height| {
            let Some(b) = weak.upgrade() else { return };
            if width <= 0 || height <= 0 {
                return;
            }
            let aspect = width as f64 / height as f64;
            // Only the shape matters to the image; small changes are not worth a redraw.
            if (aspect - b.aspect.get()).abs() / b.aspect.get() <= 0.03 {
                return;
            }
            b.aspect.set(aspect);
            b.redraw();
        });
        let weak = Rc::downgrade(&backdrop);
        let shown = RefCell::new(None::<(Option<String>, Background)>);
        let refresh = Rc::new(move |cover: Option<String>| {
            let Some(b) = weak.upgrade() else { return };
            let style = b.env.app.player_settings().background;
            if shown.borrow().as_ref() == Some(&(cover.clone(), style)) {
                return;
            }
            *shown.borrow_mut() = Some((cover.clone(), style));
            b.picture
                .set_opacity(if style == Background::Ultrablur { 0.0 } else { 1.0 });
            let Some(cover) = cover else { return };
            let weak = Rc::downgrade(&b);
            crate::backdrop::corners(&b.env, &cover, move |corners| {
                let (Some(b), Some(corners)) = (weak.upgrade(), corners) else {
                    return;
                };
                set_tint(&corners);
                *b.corners.borrow_mut() = Some(corners);
                b.redraw();
            });
        });
        let r = refresh.clone();
        env.playback.watch(&backdrop.root, move |_, s| {
            r(s.current.as_ref().and_then(|c| c.cover_art.clone()))
        });
        let e = env.clone();
        env.hub.watch(&backdrop.root, move |_, _| {
            refresh(
                e.playback
                    .with(|s| s.current.as_ref().and_then(|c| c.cover_art.clone())),
            )
        });
        backdrop
    }

    fn redraw(&self) {
        let Some(corners) = self.corners.borrow().clone() else {
            return;
        };
        let style = self.env.app.player_settings().background;
        if style == Background::Ultrablur {
            return;
        }
        self.picture
            .set_paintable(Some(&render(&corners, style, self.aspect.get())));
    }
}

pub(super) fn render(colours: &[(f64, f64, f64)], style: Background, aspect: f64) -> gdk::Texture {
    let width = 160usize;
    let height = ((width as f64 / aspect).round() as usize).max(1);
    let (w, h) = (aspect, 1.0);
    let radius = (w * w + h * h).sqrt() * 0.8;
    let layers = [
        ((0.0, 0.0), colours[0]),
        ((w, 0.0), colours[1]),
        ((w, h), colours[2]),
        ((0.0, h), colours[3]),
    ];
    let mut pixels = vec![255u8; width * height * 4];
    for y in 0..height {
        let py = (y as f64 + 0.5) / height as f64 * h;
        for x in 0..width {
            let px = (x as f64 + 0.5) / width as f64 * w;
            let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
            match style {
                Background::Ultrablur => {
                    for ((cx, cy), c) in layers {
                        let distance = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt();
                        let alpha = if distance < radius {
                            0.8 * (1.0 - distance / radius)
                        } else {
                            0.0
                        };
                        r = c.0 * alpha + r * (1.0 - alpha);
                        g = c.1 * alpha + g * (1.0 - alpha);
                        b = c.2 * alpha + b * (1.0 - alpha);
                    }
                }
                Background::Smooth => {
                    let t = py / h;
                    r = (colours[0].0 * (1.0 - t) + colours[2].0 * t) * 0.8;
                    g = (colours[0].1 * (1.0 - t) + colours[2].1 * t) * 0.8;
                    b = (colours[0].2 * (1.0 - t) + colours[2].2 * t) * 0.8;
                }
                Background::Flat => {
                    (r, g, b) = (colours[0].0 * 0.5, colours[0].1 * 0.5, colours[0].2 * 0.5);
                }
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

/// The play button's tint, Plexamp's `buttonOverlayColor`: the most saturated corner, its
/// lightness raised by 30 %, at 19 %.
pub(super) fn set_tint(corners: &[(f64, f64, f64)]) {
    let Some(accent) = corners.iter().copied().max_by(|a, b| {
        crate::style::hsl(*a)
            .1
            .partial_cmp(&crate::style::hsl(*b).1)
            .unwrap_or(std::cmp::Ordering::Equal)
    }) else {
        return;
    };
    let (h, s, l) = crate::style::hsl(accent);
    let (r, g, b) = crate::style::from_hsl(h, s, (l * 1.3).min(1.0));
    let css = format!(
        ".now-playing .np-play {{ background-color: rgba({}, {}, {}, 0.19); }}",
        (r * 255.0) as i32,
        (g * 255.0) as i32,
        (b * 255.0) as i32
    );
    TINT.with(|p| p.load_from_string(&css));
}
