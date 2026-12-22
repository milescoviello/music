use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use music_core::download_catalog::{CollectionState, DownloadQuality};
use music_core::models::Song;
use music_engine::downloads::DownloadCenter;

use crate::env::Env;

const TINT: (f64, f64, f64) = (0.98, 0.28, 0.36);

#[derive(Clone)]
pub struct DownloadButton {
    pub root: gtk::Button,
    ring: gtk::DrawingArea,
    state: Rc<Cell<CollectionState>>,
    songs: Rc<RefCell<Vec<Song>>>,
    env: Env,
    group_id: String,
}

impl DownloadButton {
    pub fn new(env: &Env, group_id: &str, group_name: &str, songs: Rc<RefCell<Vec<Song>>>) -> DownloadButton {
        let ring = gtk::DrawingArea::new();
        ring.set_content_width(20);
        ring.set_content_height(20);
        let state = Rc::new(Cell::new(CollectionState::None));
        let s = state.clone();
        ring.set_draw_func(move |_, cairo, width, height| draw(cairo, width as f64, height as f64, s.get()));
        let root = gtk::Button::new();
        root.set_child(Some(&ring));
        root.add_css_class("flat");
        let button = DownloadButton {
            root,
            ring,
            state,
            songs,
            env: env.clone(),
            group_id: group_id.to_string(),
        };
        let (songs, state, e, group, name) = (
            button.songs.clone(),
            button.state.clone(),
            env.clone(),
            button.group_id.clone(),
            group_name.to_string(),
        );
        button.root.connect_clicked(move |_| {
            let list = songs.borrow().clone();
            match state.get() {
                CollectionState::None => {
                    DownloadCenter::download(&e.app, &list, Some((&group, &name)), DownloadQuality::Original)
                }
                _ => DownloadCenter::remove_group(&e.app, &group, None),
            }
        });
        let parts = button.parts();
        env.hub.watch(&button.root, move |root, _| parts.show(root));
        button
    }

    pub fn songs_changed(&self) {
        self.parts().show(&self.root);
    }

    fn parts(&self) -> Parts {
        Parts {
            ring: self.ring.clone(),
            state: self.state.clone(),
            songs: self.songs.clone(),
            env: self.env.clone(),
            group_id: self.group_id.clone(),
        }
    }
}

struct Parts {
    ring: gtk::DrawingArea,
    state: Rc<Cell<CollectionState>>,
    songs: Rc<RefCell<Vec<Song>>>,
    env: Env,
    group_id: String,
}

impl Parts {
    fn show(&self, root: &gtk::Button) {
        let list = self.songs.borrow().clone();
        let state = self
            .env
            .app
            .downloads_center
            .collection_state(&self.env.app, &list, &self.group_id);
        self.state.set(state);
        root.set_tooltip_text(Some(match state {
            CollectionState::Working(_) => "Downloading — click to remove",
            CollectionState::Complete => "Downloaded — click to remove",
            CollectionState::None => "Download",
        }));
        root.set_sensitive(!list.is_empty());
        self.ring.queue_draw();
    }
}

fn draw(cairo: &gtk::cairo::Context, width: f64, height: f64, state: CollectionState) {
    let (cx, cy) = (width / 2.0, height / 2.0);
    let radius = width.min(height) / 2.0 - 2.0;
    match state {
        CollectionState::Working(fraction) => {
            cairo.set_source_rgba(TINT.0, TINT.1, TINT.2, 0.25);
            cairo.arc(cx, cy, radius, 0.0, 2.0 * PI);
            cairo.set_line_width(2.5);
            let _ = cairo.stroke();
            cairo.set_source_rgb(TINT.0, TINT.1, TINT.2);
            cairo.arc(
                cx,
                cy,
                radius,
                -PI / 2.0,
                -PI / 2.0 + 2.0 * PI * fraction.clamp(0.03, 1.0),
            );
            let _ = cairo.stroke();
            rounded(cairo, cx - 3.5, cy - 3.5, 7.0, 7.0, 1.5);
            let _ = cairo.fill();
        }
        CollectionState::Complete => {
            cairo.set_source_rgb(TINT.0, TINT.1, TINT.2);
            cairo.arc(cx, cy, radius + 1.0, 0.0, 2.0 * PI);
            let _ = cairo.fill();
            cairo.set_source_rgb(1.0, 1.0, 1.0);
            cairo.move_to(cx - 4.0, cy);
            cairo.line_to(cx - 1.0, cy + 3.0);
            cairo.line_to(cx + 4.5, cy - 3.5);
            cairo.set_line_width(2.0);
            let _ = cairo.stroke();
        }
        CollectionState::None => {
            cairo.set_source_rgba(1.0, 1.0, 1.0, 0.75);
            cairo.arc(cx, cy, radius, 0.0, 2.0 * PI);
            cairo.set_line_width(1.5);
            let _ = cairo.stroke();
            cairo.move_to(cx, cy - 4.5);
            cairo.line_to(cx, cy + 3.5);
            cairo.move_to(cx - 3.5, cy);
            cairo.line_to(cx, cy + 3.5);
            cairo.line_to(cx + 3.5, cy);
            let _ = cairo.stroke();
        }
    }
}

fn rounded(cairo: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cairo.new_sub_path();
    cairo.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cairo.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cairo.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cairo.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cairo.close_path();
}
