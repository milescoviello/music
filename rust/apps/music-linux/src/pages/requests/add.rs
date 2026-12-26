use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::grab::{self, AddMusicItem};

use super::line;
use crate::artwork::{self, ArtworkView, Shape, Size};
use crate::components;
use crate::env::{Destination, Env};

pub fn show_add(env: &Env, item: AddMusicItem) {
    let library = Rc::new(Cell::new(env.app.grab.last_library(&env.app)));
    let album_too = Rc::new(Cell::new(false));
    let sending = Rc::new(Cell::new(false));
    let dialog_slot: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let title = item.title();
    let sheet_title = if item.is_album() {
        "Get the Album"
    } else {
        "Get the Song"
    };
    let primary_label = if item.is_lossless() { "Get It Lossless" } else { "Add" };
    let footer = if item.is_lossless() {
        "A lossless copy replaces the file where it is, keeping its plays, stars and tags."
    } else {
        "Only lossless copies, from Soulseek. Add takes the best one; Choose the Copy shows every one found."
    };
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    {
        let m = &content;
        m.set_margin_start(18);
        m.set_margin_end(18);
        m.set_margin_top(12);
        m.set_margin_bottom(12);
    }
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.append(&sheet_cover(env, &item, 64));
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title_label = components::label(&title, &["card-title"]);
    title_label.set_wrap(true);
    column.append(&title_label);
    column.append(&line(&item.artist(), &["caption", "dim"]));
    column.append(&line(&kind_line(&item), &["caption", "dimmer"]));
    head.append(&column);
    content.append(&head);
    if item.asks_for_library() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Add To");
        let music = gtk::ToggleButton::with_label("Music");
        let mine = gtk::ToggleButton::with_label("My Music");
        mine.set_group(Some(&music));
        music.set_active(library.get() == grab::Library::Music);
        mine.set_active(library.get() == grab::Library::MyMusic);
        let l = library.clone();
        music.connect_toggled(move |b| {
            if b.is_active() {
                l.set(grab::Library::Music);
            }
        });
        let l = library.clone();
        mine.connect_toggled(move |b| {
            if b.is_active() {
                l.set(grab::Library::MyMusic);
            }
        });
        let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        switcher.add_css_class("linked");
        switcher.append(&music);
        switcher.append(&mine);
        group.add(&switcher);
        content.append(&group);
    }
    if matches!(item, AddMusicItem::Song { .. }) {
        let row = adw::ActionRow::new();
        row.set_title("Also Get Its Album");
        let switch = gtk::Switch::new();
        let too = album_too.clone();
        switch.connect_active_notify(move |s| too.set(s.is_active()));
        row.add_suffix(&switch);
        content.append(&row);
        let note = line("The song comes first, so it plays within minutes.", &["caption", "dim"]);
        note.set_margin_start(12);
        note.set_margin_end(12);
        content.append(&note);
    }
    let send: Rc<dyn Fn(bool)> = {
        let (env, library, album_too, sending, dialog_slot, title, item) = (
            env.clone(),
            library.clone(),
            album_too.clone(),
            sending.clone(),
            dialog_slot.clone(),
            title.clone(),
            item,
        );
        Rc::new(move |choose: bool| {
            if sending.get() {
                return;
            }
            sending.set(true);
            let ask = item.ask(library.get(), choose, album_too.get());
            let then_album = album_too.get();
            let (sending, dialog_slot, title, env_cb) =
                (sending.clone(), dialog_slot.clone(), title.clone(), env.clone());
            let app = env.app.clone();
            env.load(async move { app.grab.ask(&app, &ask).await }, move |result| {
                sending.set(false);
                match result {
                    Ok(request) => {
                        if choose {
                            env_cb.open(Destination::GrabRequest(request.id));
                        } else {
                            if then_album {
                                env_cb.toast(&format!("Getting \u{201C}{title}\u{201D}, then its album"));
                            } else {
                                env_cb.toast(&format!("Getting \u{201C}{title}\u{201D}"));
                            }
                        }
                        if let Some(dialog) = dialog_slot.borrow().as_ref() {
                            dialog.close();
                        }
                    }
                    Err(error) => {
                        let text = error.to_string();
                        crate::dialogs::alert(
                            "Couldn't Do That",
                            Some(&text),
                            &[("ok", "OK", adw::ResponseAppearance::Default)],
                            Some("ok"),
                            None,
                            |_| {},
                        );
                    }
                }
            });
        })
    };
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let add = components::button(primary_label, &["suggested-action"], {
        let send = send.clone();
        move || send(false)
    });
    let pick = components::button("Choose the Copy\u{2026}", &["flat"], {
        let send = send.clone();
        move || send(true)
    });
    buttons.append(&add);
    buttons.append(&pick);
    content.append(&buttons);
    let note = line(footer, &["caption", "dim"]);
    note.set_margin_start(12);
    note.set_margin_end(12);
    content.append(&note);
    let dialog = crate::dialogs::sheet(sheet_title, &content, 440, -1);
    *dialog_slot.borrow_mut() = Some(dialog);
}

fn kind_line(item: &AddMusicItem) -> String {
    match item {
        AddMusicItem::Song { .. } => "Song".into(),
        AddMusicItem::Album { year, .. } => {
            let mut parts = vec!["Album".to_string()];
            if let Some(year) = year.as_deref().filter(|year| !year.is_empty()) {
                parts.push(year.to_string());
            }
            parts.join(" \u{00B7} ")
        }
        AddMusicItem::FullAlbum(_) => "The album this song is on".into(),
        AddMusicItem::Lossless(song) => {
            format!(
                "In your library as {}",
                song.suffix
                    .as_deref()
                    .map(|suffix| suffix.to_uppercase())
                    .unwrap_or_else(|| "a lossy file".into())
            )
        }
    }
}

fn sheet_cover(env: &Env, item: &AddMusicItem, side: i32) -> gtk::Widget {
    if let Some(url) = item.cover() {
        return url_cover(env, Some(url.as_str()), side);
    }
    let view = ArtworkView::new(Some(side), Shape::Thumb);
    view.show(env, item.cover_art(), Size::for_side(side), &item.title());
    view.root.clone().upcast()
}

pub(super) fn url_cover(env: &Env, url: Option<&str>, side: i32) -> gtk::Widget {
    let overlay = gtk::Overlay::new();
    let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    placeholder.add_css_class("artwork-placeholder");
    overlay.set_child(Some(&placeholder));
    let image = gtk::Image::new();
    image.set_pixel_size(side);
    overlay.add_overlay(&image);
    if let Some(url) = url {
        let (e, u) = (env.clone(), url.to_string());
        artwork::load_url(&e, &u, move |texture| {
            if let Some(texture) = &texture {
                image.set_paintable(Some(texture));
            }
        });
    }
    overlay.upcast()
}
