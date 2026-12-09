//! What the song is about, in a dialog over the player, as the phone's About This Song: a
//! few sentences written ahead of time, background quoted from the song's Genius and
//! Wikipedia pages, and Genius's notes on its lines, each saying where it came from.
//! (Swift: `SongAboutPage`.)

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;

use music_core::models::Song;
use music_engine::about::{self, AboutAnswer, AboutKind, Section, SongAbout};

use crate::env::Env;
use crate::page::{Loader, status};

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    for c in classes {
        l.add_css_class(c);
    }
    l.set_wrap(true);
    l.set_xalign(0.0);
    l
}

pub fn heading(title: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(&title.to_uppercase()));
    l.add_css_class("caption-heading");
    l.add_css_class("dim");
    l.set_xalign(0.0);
    l
}

pub fn present(env: &Env, song: &Song) {
    let loader = Rc::new(Loader::new());
    crate::dialogs::sheet("About This Song", &loader.bin, 560, 680);
    let app = env.app.clone();
    let id = song.id.clone();
    let (env, song, l) = (env.clone(), song.clone(), loader.clone());
    env.clone()
        .load(async move { about::song(&app, &id, false).await }, move |answer| {
            let content: gtk::Widget = match answer {
                AboutAnswer::Unreachable => Loader::offline(),
                AboutAnswer::Unknown => status(
                    "dialog-question-symbolic",
                    "The server doesn't know this song",
                    Some("Songs on this computer alone have no background yet."),
                ),
                AboutAnswer::About(about) if about.is_empty() => {
                    if about.unavailable {
                        status(
                            "network-offline-symbolic",
                            "Couldn't reach Genius or Wikipedia",
                            Some("The server tries again within the hour."),
                        )
                    } else {
                        let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
                        let s = status(
                            "system-search-symbolic",
                            "Nothing written about this song yet",
                            Some("Neither Genius nor Wikipedia has a page for it."),
                        );
                        s.set_vexpand(true);
                        b.append(&s);
                        let flag = flag_row(&env, &about, AboutKind::Song, &song.title, song.artist.as_deref());
                        for m in 0..4 {
                            match m {
                                0 => flag.set_margin_top(18),
                                1 => flag.set_margin_bottom(18),
                                2 => flag.set_margin_start(18),
                                _ => flag.set_margin_end(18),
                            }
                        }
                        b.append(&flag);
                        b.upcast()
                    }
                }
                AboutAnswer::About(about) => {
                    let clamp = adw::Clamp::new();
                    clamp.set_maximum_size(600);
                    clamp.set_child(Some(&page(&env, &song, &about)));
                    let s = gtk::ScrolledWindow::new();
                    s.set_child(Some(&clamp));
                    s.set_vexpand(true);
                    s.upcast()
                }
            };
            l.show(&content);
        });
}

fn page(env: &Env, song: &Song, about: &SongAbout) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 22);
    b.set_margin_top(18);
    b.set_margin_bottom(18);
    b.set_margin_start(18);
    b.set_margin_end(18);
    let byline = [song.artist.clone(), song.album.clone()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let top = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let title = label(&song.title, &["title-2"]);
    title.set_selectable(true);
    top.append(&title);
    if !byline.is_empty() {
        top.append(&label(&byline, &["dim"]));
    }
    if let Some(facts) = about.facts() {
        top.append(&label(&facts, &["caption", "dim"]));
    }
    b.append(&top);
    if let Some(summary) = &about.summary {
        let credit = if summary.is_reading_of_lyrics() {
            "Claude's reading of the lyrics: nothing has been written about this song."
        } else {
            "Written by Claude from the sources below."
        };
        b.append(&summary_card("What it's about", &summary.text, credit));
    }
    if let Some(background) = background(&about.sections) {
        b.append(&background);
    }
    if !about.notes.is_empty() {
        let notes = gtk::Box::new(gtk::Orientation::Vertical, 14);
        notes.append(&heading("Notes on the lyrics"));
        for note in &about.notes {
            let one = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let fragment = gtk::Label::new(None);
            fragment.set_markup(&format!("<i>{}</i>", gtk::glib::markup_escape_text(&note.fragment)));
            fragment.set_wrap(true);
            fragment.set_xalign(0.0);
            fragment.set_selectable(true);
            one.append(&fragment);
            let text = label(&note.text, &["dim"]);
            text.set_selectable(true);
            one.append(&text);
            one.set_margin_start(12);
            notes.append(&one);
        }
        notes.append(&label("From Genius, written mostly by listeners.", &["caption", "dim"]));
        b.append(&notes);
    }
    if let Some(links) = links(&about.links) {
        b.append(&links);
    }
    b.append(&flag_row(
        env,
        about,
        AboutKind::Song,
        &song.title,
        song.artist.as_deref(),
    ));
    b
}

/// Claude's summary in its card, saying whose words they are and what they rest on.
pub fn summary_card(title: &str, text: &str, credit: &str) -> gtk::Widget {
    let inside = gtk::Box::new(gtk::Orientation::Vertical, 8);
    inside.append(&heading(title));
    let body = label(text, &[]);
    body.set_selectable(true);
    inside.append(&body);
    inside.append(&label(credit, &["caption", "dim"]));
    inside.set_margin_top(14);
    inside.set_margin_bottom(14);
    inside.set_margin_start(14);
    inside.set_margin_end(14);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.append(&inside);
    card.add_css_class("card");
    card.upcast()
}

/// The passages quoted from Genius and Wikipedia, each under where it came from.
pub fn background(quoted: &[Section]) -> Option<gtk::Widget> {
    if quoted.is_empty() {
        return None;
    }
    let sections = gtk::Box::new(gtk::Orientation::Vertical, 16);
    sections.append(&heading("Background"));
    for section in quoted {
        let one = gtk::Box::new(gtk::Orientation::Vertical, 4);
        one.append(&label(
            &format!("{} · {}", section.source, section.heading),
            &["caption-heading", "dim"],
        ));
        let text = label(&section.text, &[]);
        text.set_selectable(true);
        one.append(&text);
        sections.append(&one);
    }
    Some(sections.upcast())
}

/// The pages themselves, as buttons that open them.
pub fn links(all: &[about::Link]) -> Option<gtk::Widget> {
    let links: Vec<(&str, &str)> = all
        .iter()
        .filter_map(|l| l.url.as_deref().map(|u| (l.name.as_str(), u)))
        .collect();
    if links.is_empty() {
        return None;
    }
    let row = gtk::FlowBox::new();
    row.set_selection_mode(gtk::SelectionMode::None);
    row.set_row_spacing(8);
    row.set_column_spacing(8);
    for (name, url) in links {
        let content = adw::ButtonContent::new();
        content.set_label(name);
        content.set_icon_name("adw-external-link-symbolic");
        let b = gtk::Button::new();
        b.set_child(Some(&content));
        b.add_css_class("flat");
        b.add_css_class("pill");
        let url = url.to_string();
        b.connect_clicked(move |_| {
            let _ = gtk::gio::AppInfo::launch_default_for_uri(&url, None::<&gtk::gio::AppLaunchContext>);
        });
        row.insert(&b, -1);
    }
    Some(row.upcast())
}

/// "Flag for a fix": tells Claude a summary is wrong or weak, with what's wrong if you say.
pub fn flag_row(env: &Env, about: &SongAbout, kind: AboutKind, title: &str, artist: Option<&str>) -> gtk::Box {
    let failed = label("Couldn't reach the music server. Try again.", &["caption", "error"]);
    failed.set_visible(false);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 6);
    outer.append(&content);
    outer.append(&failed);
    let state = Rc::new((
        env.clone(),
        about.clone(),
        kind,
        title.to_string(),
        artist.map(str::to_string),
        content,
        failed,
    ));
    fill_flag(state);
    outer
}

type FlagState = Rc<(Env, SongAbout, AboutKind, String, Option<String>, gtk::Box, gtk::Label)>;

fn send_flag(state: FlagState, note: String, clear: bool) {
    let (env, about, kind, title, artist, _, failed) =
        (&state.0, &state.1, state.2, &state.3, &state.4, &state.5, &state.6);
    failed.set_visible(false);
    let app = env.app.clone();
    let (about, title, artist) = (about.clone(), title.clone(), artist.clone());
    let s = state.clone();
    env.load(
        async move {
            app.about_flags
                .send(&app, &about, kind, &title, artist.as_deref(), &note, clear)
                .await
        },
        move |sent| {
            s.6.set_visible(!sent);
            fill_flag(s.clone());
        },
    );
}

fn fill_flag(state: FlagState) {
    let content = &state.5;
    while let Some(c) = content.first_child() {
        content.remove(&c);
    }
    match state.0.app.about_flags.flag(&state.1, state.2) {
        Some(flag) => {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let l = gtk::Label::new(Some("Flagged for a fix"));
            l.add_css_class("warning");
            row.append(&l);
            let unflag = gtk::Button::with_label("Unflag");
            unflag.add_css_class("flat");
            let s = state.clone();
            unflag.connect_clicked(move |_| send_flag(s.clone(), String::new(), true));
            row.append(&unflag);
            content.append(&row);
            if !flag.note.is_empty() {
                let n = label(&format!("\u{201C}{}\u{201D}", flag.note), &["caption", "dim"]);
                n.set_halign(gtk::Align::Start);
                content.append(&n);
            }
        }
        None => {
            let ask = gtk::Button::with_label("Flag for a fix");
            ask.add_css_class("flat");
            ask.set_halign(gtk::Align::Start);
            let s = state.clone();
            ask.connect_clicked(move |_| {
                let entry = gtk::Entry::new();
                entry.set_placeholder_text(Some("What's wrong? (optional)"));
                entry.set_activates_default(true);
                let (e, s) = (entry.clone(), s.clone());
                crate::dialogs::alert(
                    "Flag for a fix",
                    Some("Claude rewrites flagged summaries from their sources."),
                    &[
                        ("cancel", "Cancel", adw::ResponseAppearance::Default),
                        ("flag", "Flag", adw::ResponseAppearance::Suggested),
                    ],
                    Some("flag"),
                    Some(entry.upcast_ref()),
                    move |r| {
                        if r == "flag" {
                            send_flag(s.clone(), e.text().to_string(), false);
                        }
                    },
                );
                entry.grab_focus();
            });
            content.append(&ask);
            let note = label(
                "Wrong, thin or off? Flag it and Claude rewrites it from its sources.",
                &["caption", "dim"],
            );
            note.set_halign(gtk::Align::Start);
            content.append(&note);
        }
    }
}
