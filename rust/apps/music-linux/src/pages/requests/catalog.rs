use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::grab::{AddMusicItem, CatalogRecord, CatalogResults};

use super::add::{show_add, url_cover};
use super::icon;
use crate::components;
use crate::env::Env;
use crate::page::status;

pub fn catalog_view(env: &Env, query: &str, results: Option<&CatalogResults>) -> gtk::Widget {
    if !env.app.grab.is_available() {
        return status(
            "folder-download-symbolic",
            "Soulseek Needs the Server",
            Some("Getting music goes through the request service on the server. It isn't answering right now."),
        );
    }
    if query.is_empty() {
        return status(
            "folder-download-symbolic",
            "Get Music",
            Some("Songs and albums that aren't in your library yet. Add one, and it comes in lossless from Soulseek."),
        );
    }
    let Some(results) = results else {
        return status(
            "network-offline-symbolic",
            "Can\u{2019}t Search Right Now",
            Some("The search didn't go through. Try again in a moment."),
        );
    };
    if results.songs.is_empty() && results.albums.is_empty() {
        return status(
            "system-search-symbolic",
            "No Results",
            Some(&format!("Nothing for \u{201C}{query}\u{201D}.")),
        );
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    if !results.albums.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Albums");
        for album in &results.albums {
            let mut parts: Vec<&str> = Vec::new();
            if !album.artist.is_empty() {
                parts.push(&album.artist);
            }
            if !album.kind.is_empty() {
                parts.push(&album.kind);
            }
            if let Some(year) = album.year.as_deref().filter(|year| !year.is_empty()) {
                parts.push(year);
            }
            group.add(&catalog_row(
                env,
                &album.title,
                &parts.join(" \u{00B7} "),
                album.cover.as_ref().map(|cover| cover.as_str()),
                album.have,
                AddMusicItem::Album {
                    artist: album.artist.clone(),
                    title: album.title.clone(),
                    year: album.year.clone(),
                    album_id: Some(album.album_id.clone()),
                    cover: album.cover.clone(),
                },
            ));
        }
        body.append(&group);
    }
    if !results.songs.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Songs");
        for song in &results.songs {
            let mut parts: Vec<&str> = Vec::new();
            if !song.artist.is_empty() {
                parts.push(&song.artist);
            }
            if let Some(album) = song.album.as_deref().filter(|album| !album.is_empty()) {
                parts.push(album);
            }
            group.add(&catalog_row(
                env,
                &song.title,
                &parts.join(" \u{00B7} "),
                song.cover.as_ref().map(|cover| cover.as_str()),
                song.have,
                AddMusicItem::Song {
                    artist: song.artist.clone(),
                    title: song.title.clone(),
                    album: song.album.clone(),
                    album_id: song.album_id.clone(),
                    seconds: song.seconds,
                    video_id: song.video_id.clone(),
                    cover: song.cover.clone(),
                },
            ));
        }
        body.append(&group);
    }
    body.upcast()
}

fn catalog_row(
    env: &Env,
    title: &str,
    subtitle: &str,
    cover: Option<&str>,
    have: bool,
    item: AddMusicItem,
) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if !subtitle.is_empty() {
        row.set_subtitle(&glib::markup_escape_text(subtitle));
    }
    row.add_prefix(&url_cover(env, cover, 48));
    if have {
        let mark = icon("object-select-symbolic", &["dim-label"]);
        mark.set_tooltip_text(Some("In Library"));
        row.add_suffix(&mark);
    } else {
        let (e, item) = (env.clone(), item);
        let plus = components::icon_button("list-add-symbolic", &["flat"], &format!("Get {title}"), move || {
            show_add(&e, item.clone())
        });
        row.add_suffix(&plus);
    }
    row
}

pub fn missing_albums(env: &Env, artist: &str, records: &[CatalogRecord]) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&components::label("Not in Your Library", &["shelf-title"]));
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let shown = 4usize;
    let extra: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    for (index, record) in records.iter().enumerate() {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&record.title));
        let mut parts: Vec<&str> = Vec::new();
        if !record.kind.is_empty() {
            parts.push(&record.kind);
        }
        if let Some(year) = record.year.as_deref().filter(|year| !year.is_empty()) {
            parts.push(year);
        }
        if !parts.is_empty() {
            row.set_subtitle(&glib::markup_escape_text(&parts.join(" \u{00B7} ")));
        }
        let (e, name, title, year) = (
            env.clone(),
            artist.to_string(),
            record.title.clone(),
            record.year.clone(),
        );
        let plus = components::icon_button(
            "list-add-symbolic",
            &["flat"],
            &format!("Get {}", record.title),
            move || {
                show_add(
                    &e,
                    AddMusicItem::Album {
                        artist: name.clone(),
                        title: title.clone(),
                        year: year.clone(),
                        album_id: None,
                        cover: None,
                    },
                );
            },
        );
        row.add_suffix(&plus);
        if index >= shown {
            row.set_visible(false);
            extra.borrow_mut().push(row.clone());
        }
        list.append(&row);
    }
    column.append(&list);
    if records.len() > shown {
        let total = records.len();
        let shows_all = Rc::new(Cell::new(false));
        let extra = extra.clone();
        let button = gtk::Button::with_label(&format!("Show All {total}"));
        button.add_css_class("flat");
        button.add_css_class("see-all");
        button.set_halign(gtk::Align::Start);
        button.connect_clicked(move |b| {
            let show = !shows_all.get();
            shows_all.set(show);
            for row in extra.borrow().iter() {
                row.set_visible(show);
            }
            let label = if show {
                "Show Less".to_string()
            } else {
                format!("Show All {total}")
            };
            b.set_label(&label);
        });
        column.append(&button);
    }
    column.upcast()
}
