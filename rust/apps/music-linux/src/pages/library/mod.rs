//! Every list of the library -- albums, artists, playlists, genres, tracks, favourites,
//! folders, facets -- each opened from the sidebar or from another page. (Swift: `AlbumList`,
//! `ArtistList`, `PlaylistList`, `LibraryLists`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::cache::CacheKey;
use music_core::genre::NameOrder;
use music_core::models::{Album, Artist, Genre, Playlist, Song, Starred2};
use music_core::search::SearchRanking;
use music_engine::library_index::Readiness;
use music_engine::playlists::Sort as PlaylistSort;
use music_engine::station_service::{self, StationService};
use music_engine::stations::Station;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{
    self, CARD_SIDE, RowStyle, album_card, artist_card, ellipsized, label, shelf, song_list, spinner,
};
use crate::env::{Destination, Env};
use crate::item_list::{ItemList, Layout, on_near_end};
use crate::menus;
use crate::page::{self, Loader, Page, PageOptions, status};
use crate::pages::home::scope_menu;

mod albums;
mod artists;
mod browse;
mod genres;
mod playlists;

pub use albums::*;
pub use artists::*;
pub use browse::*;
pub use genres::*;
pub use playlists::*;

fn whole(title: &str, content: &impl IsA<gtk::Widget>) -> Page {
    page::make(
        title,
        content,
        PageOptions {
            scrolls: false,
            clamp: None,
            heading: false,
            tag: None,
        },
    )
}

fn scrolling(title: &str, content: &impl IsA<gtk::Widget>) -> Page {
    page::make(
        title,
        content,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    )
}

fn margins(w: &impl IsA<gtk::Widget>, h: i32, v: i32) {
    w.set_margin_start(h);
    w.set_margin_end(h);
    w.set_margin_top(v);
    w.set_margin_bottom(v);
}

fn stack() -> gtk::Stack {
    let s = gtk::Stack::new();
    s.set_vexpand(true);
    s
}

/// A row that opens something, with a chevron. (Swift: `ActionRow(...).chevron()`.)
fn link_row(title: &str, icon: Option<&str>, suffix: Option<&str>, open: impl Fn() + 'static) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if let Some(icon) = icon {
        row.add_prefix(&gtk::Image::from_icon_name(icon));
    }
    if let Some(text) = suffix {
        row.add_suffix(&label(text, &["song-meta"]));
    }
    row.add_suffix(&crate::components::chevron());
    row.set_activatable(true);
    row.connect_activated(move |_| open());
    row
}

fn boxed_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}
