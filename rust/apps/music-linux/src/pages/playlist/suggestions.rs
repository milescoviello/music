use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use music_core::models::Song;
use music_engine::playlists::Suggestions;

use crate::components::{RowStyle, SongRowView, icon_button, label};
use crate::env::Env;
use crate::row_actions::RowActions;

const LAYOUT_SETTLES: Duration = Duration::from_millis(500);

pub struct SuggestionsSection {
    root: gtk::Box,
    env: Env,
    playlist_id: String,
    list: gtk::ListBox,
    actions: RowActions,
    held: RefCell<Suggestions>,
    is_asking: Cell<bool>,
    is_adding: Cell<bool>,
}

impl SuggestionsSection {
    pub fn new(env: &Env, playlist_id: &str) -> Rc<SuggestionsSection> {
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.set_margin_start(12);
        root.set_margin_end(12);
        root.set_margin_bottom(24);
        root.append(&label("Suggestions", &["shelf-title"]));
        root.append(&label(
            "From your library, like the songs added last",
            &["caption", "dim"],
        ));
        root.append(&list);
        root.set_visible(false);
        Rc::new(SuggestionsSection {
            root,
            env: env.clone(),
            playlist_id: playlist_id.to_string(),
            actions: RowActions::on(&list),
            list,
            held: RefCell::default(),
            is_asking: Cell::default(),
            is_adding: Cell::default(),
        })
    }

    pub fn below(&self, page: &impl IsA<gtk::Widget>) -> gtk::Box {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(page);
        column.append(&self.root);
        column
    }

    fn scrolled(&self) -> Option<gtk::Adjustment> {
        let scroller = self.root.ancestor(gtk::ScrolledWindow::static_type())?;
        Some(scroller.downcast::<gtk::ScrolledWindow>().ok()?.vadjustment())
    }

    /// The playlist grows above this section while it is being added to from here, and would push
    /// the next button to press out from under the pointer.
    fn hold_in_view(&self) {
        let Some(scrolled) = self.scrolled() else { return };
        let (before, until) = (scrolled.upper(), Instant::now() + LAYOUT_SETTLES);
        self.root.add_tick_callback(move |_, _| {
            let grown = scrolled.upper() - before;
            if grown != 0.0 {
                scrolled.set_value(scrolled.value() + grown);
                return glib::ControlFlow::Break;
            }
            if Instant::now() < until {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    pub fn playlist_loaded(self: &Rc<Self>, songs: &[Song]) {
        if self.is_adding.take() {
            self.hold_in_view();
        }
        self.held.borrow_mut().leave_out(songs);
        self.draw();
        let takes_songs = self
            .env
            .app
            .playlist_store
            .writable()
            .iter()
            .any(|p| p.id == self.playlist_id);
        if !takes_songs || !self.held.borrow().has_run_short() || self.is_asking.replace(true) {
            return;
        }
        let (app, songs, me) = (self.env.app.clone(), songs.to_vec(), self.clone());
        self.env.load(
            async move { Suggestions::sounding_like_the_end_of(&app, &songs).await },
            move |found| {
                me.is_asking.set(false);
                *me.held.borrow_mut() = found;
                me.draw();
            },
        );
    }

    fn draw(self: &Rc<Self>) {
        self.actions.clear();
        self.list.remove_all();
        let shown = Rc::new(self.held.borrow().shown().to_vec());
        for (index, song) in shown.iter().enumerate() {
            let row = SongRowView::new(&self.env, RowStyle::Artwork);
            row.bind(song, None, None, None);
            row.root.set_hexpand(true);
            let (me, added) = (Rc::downgrade(self), song.clone());
            let add = icon_button(
                "list-add-symbolic",
                &["flat", "circular"],
                "Add to Playlist",
                move || {
                    if let Some(me) = me.upgrade() {
                        me.add(&added);
                    }
                },
            );
            add.set_valign(gtk::Align::Center);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            line.append(&row.root);
            line.append(&add);
            let item = gtk::ListBoxRow::new();
            item.set_child(Some(&line));
            let (env, songs) = (self.env.clone(), shown.clone());
            self.actions
                .add(&item, move || env.play(songs.to_vec(), index, "Suggestions", false));
            self.list.append(&item);
        }
        self.root.set_visible(!shown.is_empty());
    }

    fn add(self: &Rc<Self>, song: &Song) {
        let playlists = self.env.app.playlist_store.writable();
        let Some(playlist) = playlists.into_iter().find(|p| p.id == self.playlist_id) else {
            return;
        };
        self.is_adding.set(true);
        self.held.borrow_mut().leave_out(std::slice::from_ref(song));
        self.draw();
        let (app, song) = (self.env.app.clone(), song.clone());
        self.env.load(
            async move { app.playlist_store.add(&app, &[song], &[playlist]).await },
            |()| {},
        );
    }
}
