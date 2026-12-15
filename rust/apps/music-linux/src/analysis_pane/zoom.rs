//! The timeline zoomed and scrolled: Ctrl with the scroll wheel, or a pinch on a touchpad,
//! zooms about the pointer, the buttons zoom in steps, and the frequencies stay at the left
//! edge while the timeline scrolls under them.

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

const LARGEST: f64 = 16.0;

#[derive(Clone)]
pub struct Zoom {
    pub root: gtk::Box,
    scroller: gtk::ScrolledWindow,
    timeline: gtk::DrawingArea,
    scale: Rc<Cell<f64>>,
    shown: gtk::Label,
}

impl Zoom {
    /// `timeline` in a sideways scroller, with `labels` drawn over its left edge.
    pub fn new(timeline: &gtk::DrawingArea, labels: &gtk::DrawingArea) -> Zoom {
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        scroller.set_child(Some(timeline));
        scroller.set_hexpand(true);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&scroller));
        labels.set_can_target(false);
        labels.set_halign(gtk::Align::Start);
        labels.set_valign(gtk::Align::Start);
        labels.set_content_width(70);
        overlay.add_overlay(labels);

        let shown = gtk::Label::new(Some("Ctrl+scroll or pinch to zoom"));
        shown.add_css_class("dim-label");
        shown.add_css_class("caption");
        shown.set_hexpand(true);
        shown.set_xalign(0.0);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.append(&shown);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.append(&row);
        root.append(&overlay);

        let zoom = Zoom {
            root,
            scroller,
            timeline: timeline.clone(),
            scale: Rc::new(Cell::new(1.0)),
            shown,
        };
        for (icon, tooltip, factor) in [
            ("zoom-out-symbolic", "Zoom Out", 0.5),
            ("zoom-in-symbolic", "Zoom In", 2.0),
            ("zoom-fit-best-symbolic", "Whole Song", 0.0),
        ] {
            let button = gtk::Button::from_icon_name(icon);
            button.set_tooltip_text(Some(tooltip));
            button.add_css_class("flat");
            let z = zoom.clone();
            button.connect_clicked(move |_| {
                let target = if factor == 0.0 { 1.0 } else { z.scale.get() * factor };
                z.set(target, z.scroller.width() as f64 / 2.0);
            });
            row.append(&button);
        }

        // Where the pointer is across the view, for zooming about it.
        let pointer = Rc::new(Cell::new(0.0));
        let motion = gtk::EventControllerMotion::new();
        {
            let p = pointer.clone();
            motion.connect_motion(move |_, x, _| p.set(x));
        }
        zoom.scroller.add_controller(motion);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        {
            let z = zoom.clone();
            scroll.connect_scroll(move |controller, _, dy| {
                if !controller
                    .current_event_state()
                    .contains(gtk::gdk::ModifierType::CONTROL_MASK)
                {
                    return glib::Propagation::Proceed;
                }
                z.set(z.scale.get() * if dy < 0.0 { 1.25 } else { 0.8 }, pointer.get());
                glib::Propagation::Stop
            });
        }
        zoom.scroller.add_controller(scroll);

        let pinch = gtk::GestureZoom::new();
        {
            let z = zoom.clone();
            let start = Rc::new(Cell::new(1.0));
            let s = start.clone();
            pinch.connect_begin(move |_, _| s.set(z.scale.get()));
            let z = zoom.clone();
            pinch.connect_scale_changed(move |gesture, factor| {
                let x = gesture
                    .bounding_box_center()
                    .map_or(z.scroller.width() as f64 / 2.0, |(x, _)| x);
                z.set(start.get() * factor, x);
            });
        }
        zoom.scroller.add_controller(pinch);
        zoom
    }

    /// Back to the whole song, for a new track.
    pub fn reset(&self) {
        self.set(1.0, 0.0);
    }

    /// Zooms to `scale`, keeping the time under `anchor` (pixels into the view) where it is.
    fn set(&self, scale: f64, anchor: f64) {
        let scale = scale.clamp(1.0, LARGEST);
        let view = self.scroller.width() as f64;
        let adjustment = self.scroller.hadjustment();
        let before = (view * self.scale.get()).max(1.0);
        let fraction = (adjustment.value() + anchor) / before;
        self.scale.set(scale);
        let width = (view * scale).round();
        self.timeline
            .set_size_request(if scale > 1.0 { width as i32 } else { -1 }, -1);
        self.shown.set_text(&if scale > 1.0 {
            format!("{scale:.1}×")
        } else {
            "Ctrl+scroll or pinch to zoom".into()
        });
        // After the new width is laid out, so the scroller can reach the place.
        glib::idle_add_local_once(move || {
            adjustment.set_value((fraction * width - anchor).max(0.0));
        });
    }
}
