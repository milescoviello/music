//! Choosing several tracks of a list to act on at once. (Swift: `TrackSelection`.)

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use music_core::download_catalog::DownloadQuality;
use music_core::models::Song;
use music_engine::downloads::DownloadCenter;
use music_engine::user_state::UserStateStore;

use crate::env::Env;
use crate::reactive::Observable;

#[derive(Clone, Default, PartialEq)]
pub struct State {
    pub active: bool,
    pub chosen: HashSet<String>,
}

#[derive(Clone)]
pub struct TrackSelection(pub Observable<State>);

impl TrackSelection {
    pub fn new() -> TrackSelection {
        TrackSelection(Observable::new(State::default()))
    }

    pub fn is_active(&self) -> bool {
        self.0.with(|s| s.active)
    }

    pub fn begin(&self) {
        self.0.set(State {
            active: true,
            chosen: HashSet::new(),
        });
    }

    pub fn end(&self) {
        self.0.set(State::default());
    }

    pub fn set(&self, id: &str, on: bool) {
        self.0.update(|s| {
            if on {
                s.chosen.insert(id.to_string());
            } else {
                s.chosen.remove(id);
            }
        });
    }

    pub fn toggle(&self, id: &str) {
        let on = !self.0.with(|s| s.chosen.contains(id));
        self.set(id, on);
    }

    pub fn songs(&self, all: &[Song]) -> Vec<Song> {
        self.0
            .with(|s| all.iter().filter(|x| s.chosen.contains(&x.id)).cloned().collect())
    }

    /// A tap on a row: chooses it while selecting, else `otherwise`.
    pub fn activate(&self, song: &Song, otherwise: impl FnOnce()) {
        if self.is_active() {
            self.toggle(&song.id);
        } else {
            otherwise();
        }
    }

    /// The row with a check before it, shown while selecting.
    pub fn row(&self, content: &impl IsA<gtk::Widget>, song: &Song) -> gtk::Widget {
        let check = SelectionCheck::new(self);
        check.bind(song);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.append(&check.root);
        content.set_hexpand(true);
        row.append(content);
        row.upcast()
    }

    pub fn button(&self) -> gtk::Button {
        let s = self.clone();
        let b = crate::components::icon_button("selection-mode-symbolic", &["flat"], "Select Tracks", move || {
            if s.is_active() { s.end() } else { s.begin() }
        });
        self.0.watch(&b, |b, s| {
            if s.active {
                b.add_css_class("accent");
            } else {
                b.remove_css_class("accent");
            }
        });
        b
    }

    /// What can be done with the chosen tracks, over the list while selecting.
    pub fn bar(&self, env: &Env, all: Rc<RefCell<Vec<Song>>>, source: &str) -> gtk::Widget {
        let count = crate::components::label("", &["heading"]);
        count.set_hexpand(true);
        let chosen = {
            let (sel, all) = (self.clone(), all.clone());
            move || sel.songs(&all.borrow())
        };
        let mut actions: Vec<gtk::Button> = Vec::new();
        let pill = |text: &str, icon: &str, classes: &[&str], f: Box<dyn Fn()>| {
            let content = libadwaita::ButtonContent::new();
            content.set_label(text);
            content.set_icon_name(icon);
            let b = gtk::Button::new();
            b.set_child(Some(&content));
            b.add_css_class("pill");
            for c in classes {
                b.add_css_class(c);
            }
            b.connect_clicked(move |_| f());
            b
        };
        {
            let (e, c, s, src) = (env.clone(), chosen.clone(), self.clone(), source.to_string());
            actions.push(pill(
                "Play",
                "media-playback-start-symbolic",
                &["suggested-action"],
                Box::new(move || {
                    e.play(c(), 0, &src, false);
                    s.end();
                }),
            ));
            let (e, c, s) = (env.clone(), chosen.clone(), self.clone());
            actions.push(pill(
                "Play Next",
                "list-add-symbolic",
                &[],
                Box::new(move || {
                    let songs = c();
                    e.command(move |p| p.play_next(songs));
                    s.end();
                }),
            ));
            let (e, c, s) = (env.clone(), chosen.clone(), self.clone());
            actions.push(pill(
                "Queue",
                "view-list-symbolic",
                &[],
                Box::new(move || {
                    let songs = c();
                    e.command(move |p| p.append(songs));
                    s.end();
                }),
            ));
            let (e, c, s) = (env.clone(), chosen.clone(), self.clone());
            actions.push(pill(
                "Download",
                "folder-download-symbolic",
                &[],
                Box::new(move || {
                    DownloadCenter::download(&e.app, &c(), None, DownloadQuality::Original);
                    s.end();
                }),
            ));
            let (e, c, s) = (env.clone(), chosen.clone(), self.clone());
            actions.push(pill(
                "Favourite",
                "music-heart-symbolic",
                &[],
                Box::new(move || {
                    for song in c() {
                        if !e.app.user_state.song_starred(&song) {
                            UserStateStore::toggle_song(&e.app, &song);
                        }
                    }
                    s.end();
                }),
            ));
            let (e, c, s) = (env.clone(), chosen.clone(), self.clone());
            actions.push(pill(
                "Add to Playlist…",
                "list-add-symbolic",
                &[],
                Box::new(move || {
                    crate::playlist_picker::show(&e, &c(), "");
                    s.end();
                }),
            ));
        }
        let s = self.clone();
        let done = crate::components::button("Done", &["flat"], move || s.end());
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        top.append(&count);
        top.append(&done);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for a in &actions {
            buttons.append(a);
        }
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&buttons));
        scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        scroller.set_propagate_natural_height(true);
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 8);
        bar.append(&top);
        bar.append(&scroller);
        bar.add_css_class("selection-bar");
        self.0.watch(&bar, move |bar, s| {
            bar.set_visible(s.active);
            count.set_text(&if s.chosen.is_empty() {
                "Select tracks".to_string()
            } else {
                format!("{} selected", s.chosen.len())
            });
            for a in &actions {
                a.set_sensitive(!s.chosen.is_empty());
            }
        });
        bar.upcast()
    }
}

/// A row's check, for a song bound to it now and then (a long list reuses its rows).
/// (Swift: `SelectionCheck`.)
#[derive(Clone)]
pub struct SelectionCheck {
    pub root: gtk::CheckButton,
    id: Rc<RefCell<Option<String>>>,
    selection: TrackSelection,
}

impl SelectionCheck {
    pub fn new(selection: &TrackSelection) -> SelectionCheck {
        let root = gtk::CheckButton::new();
        root.set_valign(gtk::Align::Center);
        root.set_margin_start(6);
        root.set_margin_end(6);
        let check = SelectionCheck {
            root,
            id: Rc::new(RefCell::new(None)),
            selection: selection.clone(),
        };
        let c = check.clone();
        check.root.connect_toggled(move |b| {
            let Some(id) = c.id.borrow().clone() else {
                return;
            };
            let on = b.is_active();
            if c.selection.0.with(|s| s.chosen.contains(&id)) != on {
                c.selection.set(&id, on);
            }
        });
        let c = check.clone();
        selection.0.watch(&check.root, move |_, _| c.refresh());
        check
    }

    pub fn bind(&self, song: &Song) {
        *self.id.borrow_mut() = Some(song.id.clone());
        self.refresh();
    }

    fn refresh(&self) {
        let (active, on) = self.selection.0.with(|s| {
            (
                s.active,
                self.id.borrow().as_ref().is_some_and(|id| s.chosen.contains(id)),
            )
        });
        self.root.set_visible(active);
        if self.root.is_active() != on {
            self.root.set_active(on);
        }
    }
}
