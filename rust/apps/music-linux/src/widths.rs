//! Widths, for pieces that go or rearrange as space narrows. (Swift: `Widths.watch`.)
//!
//! Both follow resizes only: nothing runs while the size stays put. (A tick callback did
//! this at first, and kept GTK's frame clock running at the display's rate for as long as
//! the window was open.)

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

/// Runs `f` with the window's width once `widget` is in a window, and whenever it changes.
pub fn watch(widget: &impl IsA<gtk::Widget>, f: impl Fn(i32) + 'static) {
    let f = Rc::new(f);
    let last = Rc::new(Cell::new(-1));
    widget.as_ref().connect_realize(move |w| {
        let Some(surface) = w.native().and_then(|n| n.surface()) else {
            return;
        };
        let (f2, last2) = (f.clone(), last.clone());
        surface.connect_layout(move |_, width, _| {
            if width > 0 && width != last2.get() {
                last2.set(width);
                f2(width);
            }
        });
        let width = surface.width();
        if width > 0 && width != last.get() {
            last.set(width);
            f(width);
        }
    });
}

/// A widget one pixel high that takes its container's width and runs `f` with it, after
/// layout, whenever it changes. Put it in the container being measured.
pub fn sizer(f: impl Fn(i32) + 'static) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_height(1);
    area.set_hexpand(true);
    area.set_can_target(false);
    let last = Rc::new(Cell::new(-1));
    let f = Rc::new(f);
    area.connect_resize(move |_, width, _| {
        if width <= 0 || width == last.get() {
            return;
        }
        last.set(width);
        // After this layout: changing the layout from inside it would loop.
        let f = f.clone();
        gtk::glib::idle_add_local_once(move || f(width));
    });
    area
}
