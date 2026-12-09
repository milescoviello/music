//! The About section of an album or artist page, as the phone's `RecordAboutSection`
//! (`SongAbout` from the companion service): Claude's summary, else the first passage of its
//! Genius or Wikipedia page, saying whose words they are. "Sources" opens a dialog with
//! everything it rests on, quoted, and the pages' links. (Swift: `RecordAboutPage`.)

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_engine::about::{RecordKind, SongAbout};

use crate::env::Env;
use crate::song_about;

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    for c in classes {
        l.add_css_class(c);
    }
    l.set_wrap(true);
    l.set_xalign(0.0);
    l
}

/// `None` when there is nothing to say: then the page shows the server agents' review or
/// biography, if any.
pub fn group(env: &Env, about: &SongAbout, kind: RecordKind, title: &str, byline: Option<&str>) -> Option<gtk::Widget> {
    let preview = about.preview(kind)?;
    let group = adw::PreferencesGroup::new();
    group.set_title(if kind == RecordKind::Album {
        "About This Album"
    } else {
        "About"
    });
    let inside = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let text = label(&preview.text, &["dim"]);
    text.set_selectable(true);
    inside.append(&text);
    inside.append(&label(&preview.credit, &["caption", "dim"]));
    inside.append(&song_about::flag_row(env, about, kind.about_kind(), title, byline));
    inside.set_margin_top(12);
    inside.set_margin_bottom(12);
    inside.set_margin_start(12);
    inside.set_margin_end(12);
    group.add(&inside);
    if about.has_sources() {
        let sources = gtk::Button::with_label("Sources");
        sources.add_css_class("flat");
        let (env, about, title, byline) = (
            env.clone(),
            about.clone(),
            title.to_string(),
            byline.map(str::to_string),
        );
        sources.connect_clicked(move |_| present(&env, &about, kind, &title, byline.as_deref()));
        group.set_header_suffix(Some(&sources));
    }
    Some(group.upcast())
}

pub fn present(env: &Env, about: &SongAbout, kind: RecordKind, title: &str, byline: Option<&str>) {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 22);
    column.set_margin_top(18);
    column.set_margin_bottom(18);
    column.set_margin_start(18);
    column.set_margin_end(18);
    let head = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let name = label(title, &["title-2"]);
    name.set_selectable(true);
    head.append(&name);
    if let Some(byline) = byline.filter(|b| !b.is_empty()) {
        head.append(&label(byline, &["dim"]));
    }
    if kind == RecordKind::Album {
        if let Some(released) = about.released_line() {
            head.append(&label(&released, &["caption", "dim"]));
        }
    }
    column.append(&head);
    if let (Some(summary), Some(preview)) = (&about.summary, about.preview(kind)) {
        let heading = if kind == RecordKind::Album {
            "What it's about"
        } else {
            "Who they are"
        };
        column.append(&song_about::summary_card(heading, &summary.text, &preview.credit));
    }
    if let Some(background) = song_about::background(&about.sections) {
        column.append(&background);
    }
    if let Some(links) = song_about::links(&about.links) {
        column.append(&links);
    }
    column.append(&song_about::flag_row(env, about, kind.about_kind(), title, byline));
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(600);
    clamp.set_child(Some(&column));
    let scrolled = gtk::ScrolledWindow::new();
    scrolled.set_child(Some(&clamp));
    scrolled.set_vexpand(true);
    let dialog = crate::dialogs::sheet(
        if kind == RecordKind::Album {
            "About This Album"
        } else {
            "About This Artist"
        },
        &scrolled,
        560,
        680,
    );
    // Not the selectable title, which would open selected.
    dialog.set_focus(None::<&gtk::Widget>);
}
