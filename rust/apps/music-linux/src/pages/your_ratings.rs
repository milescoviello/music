//! Every score given and every note left, newest first: songs, albums and artists, with what
//! a score was before it changed, and an export to CSV. Nothing here changes them; a row
//! opens what it is about. (Swift: `YourRatingsView`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_engine::opinions::{self, About, Item, Kind};

use crate::components;
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Showing {
    Scores,
    Notes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    Newest,
    Highest,
    Lowest,
    Name,
}

const ORDERS: [(Order, &str); 4] = [
    (Order::Newest, "Newest"),
    (Order::Highest, "Highest"),
    (Order::Lowest, "Lowest"),
    (Order::Name, "A to Z"),
];

struct Choice {
    showing: Cell<Showing>,
    order: Cell<Order>,
    query: RefCell<String>,
}

pub fn page(env: &Env) -> Page {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    let choice = Rc::new(Choice {
        showing: Cell::new(Showing::Scores),
        order: Cell::new(Order::Newest),
        query: RefCell::new(String::new()),
    });
    let list = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let fill: Rc<dyn Fn()> = {
        let (env, list, choice) = (env.clone(), list.clone(), choice.clone());
        Rc::new(move || {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            list.append(&match choice.showing.get() {
                Showing::Scores => score_list(&env, &choice),
                Showing::Notes => note_list(&env, &choice),
            });
        })
    };
    content.append(&controls(env, &choice, &fill));
    content.append(&components::label(
        "Yours, as you gave them. Nothing here changes them: a score or a note changes only from its own rating sheet, and every earlier one is kept.",
        &["dim-label", "caption"],
    ));
    content.append(&list);
    let shown = Rc::new(Cell::new(u64::MAX));
    let (app, refill) = (env.app.clone(), fill.clone());
    env.hub.watch(&list, move |_, _| {
        let generation = app.opinions.generation.load(std::sync::atomic::Ordering::SeqCst);
        if shown.replace(generation) != generation {
            refill();
        }
    });
    fill();
    page::make("Your Ratings & Notes", &content, PageOptions::default())
}

/// Ratings or notes, the order, the search, and the export.
fn controls(env: &Env, choice: &Rc<Choice>, fill: &Rc<dyn Fn()>) -> gtk::Widget {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let scores = gtk::ToggleButton::with_label("Ratings");
    let notes = gtk::ToggleButton::with_label("Notes");
    notes.set_group(Some(&scores));
    scores.set_active(true);
    let shows = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    shows.add_css_class("linked");
    shows.append(&scores);
    shows.append(&notes);
    bar.append(&shows);
    let (c, f) = (choice.clone(), fill.clone());
    notes.connect_toggled(move |button| {
        c.showing.set(if button.is_active() {
            Showing::Notes
        } else {
            Showing::Scores
        });
        f();
    });
    let order = gtk::DropDown::from_strings(&ORDERS.map(|(_, name)| name));
    let (c, f) = (choice.clone(), fill.clone());
    order.connect_selected_notify(move |drop| {
        c.order.set(ORDERS[drop.selected() as usize % ORDERS.len()].0);
        f();
    });
    bar.append(&order);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Title or artist"));
    search.set_hexpand(true);
    let (c, f) = (choice.clone(), fill.clone());
    search.connect_search_changed(move |entry| {
        *c.query.borrow_mut() = entry.text().to_string();
        f();
    });
    bar.append(&search);
    let e = env.clone();
    bar.append(&components::button("Export…", &["pill"], move || {
        export(&e, e.app.opinions.export_csv())
    }));
    bar.upcast()
}

/// A rating of what the chosen library holds; every one with no library chosen.
fn in_library(env: &Env, item: &opinions::Item) -> bool {
    env.app.history.filter().is_none_or(|filter| filter.holds_rated(item))
}

fn score_list(env: &Env, choice: &Choice) -> gtk::Widget {
    let store = &env.app.opinions;
    let query = choice.query.borrow().to_lowercase();
    let mut given: Vec<opinions::Given> = store
        .given_scores()
        .into_iter()
        .filter(|g| matches(&g.item, &query) && in_library(env, &g.item))
        .collect();
    match choice.order.get() {
        Order::Newest => {}
        Order::Highest => given.sort_by(|a, b| b.value.total_cmp(&a.value).then(b.at.total_cmp(&a.at))),
        Order::Lowest => given.sort_by(|a, b| a.value.total_cmp(&b.value).then(b.at.total_cmp(&a.at))),
        Order::Name => given.sort_by_cached_key(|g| g.item.title.to_lowercase()),
    }
    if given.is_empty() {
        return empty(if query.is_empty() {
            "No ratings yet. Rate a song, album or artist and it is listed here."
        } else {
            "Nothing rated matches."
        });
    }
    let group = adw::PreferencesGroup::new();
    group.set_title(&format!("{} rated", given.len()));
    for score in &given {
        let earlier: Vec<f64> = store
            .said(Kind::Score, &score.item.subject())
            .iter()
            .filter_map(|e| e.score)
            .collect();
        let mut detail = vec![subtitle(&score.item), date(score.at)];
        if earlier.len() > 1 {
            let before = earlier[earlier.len() - 2];
            if opinions::text(before) != opinions::text(score.value) {
                detail.push(format!("was {}", opinions::text(before)));
            }
        }
        let row = item_row(env, &score.item, &detail.join(" · "));
        row.add_suffix(&components::label(
            &opinions::text(score.value),
            &["heading", "numeric"],
        ));
        group.add(&row);
    }
    group.upcast()
}

fn note_list(env: &Env, choice: &Choice) -> gtk::Widget {
    let store = &env.app.opinions;
    let query = choice.query.borrow().to_lowercase();
    let notes: Vec<opinions::Note> = store
        .given_notes()
        .into_iter()
        .filter(|n| in_library(env, &n.item))
        .filter(|n| matches(&n.item, &query) || n.text.to_lowercase().contains(&query))
        .collect();
    if notes.is_empty() {
        return empty(if query.is_empty() {
            "No notes yet. A note left on a song, album or artist is listed here."
        } else {
            "No note matches."
        });
    }
    let group = adw::PreferencesGroup::new();
    group.set_title(&format!("{} notes", notes.len()));
    for note in &notes {
        let versions = store.said(Kind::Note, &note.item.subject()).len();
        let mut detail = vec![subtitle(&note.item), date(note.at)];
        if versions > 1 {
            detail.push(format!("changed {}, every version kept", times(versions - 1)));
        }
        let row = item_row(env, &note.item, &detail.join(" · "));
        group.add(&row);
        let text = components::label(&note.text, &["body"]);
        text.set_wrap(true);
        text.set_selectable(true);
        text.set_xalign(0.0);
        text.set_margin_start(12);
        text.set_margin_end(12);
        text.set_margin_bottom(8);
        group.add(&text);
    }
    group.upcast()
}

/// A row for what a score or a note is about, opening its album or artist.
fn item_row(env: &Env, item: &Item, detail: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(&item.title));
    row.set_subtitle(&glib::markup_escape_text(detail));
    if let Some(destination) = destination(item) {
        row.add_suffix(&components::chevron());
        row.set_activatable(true);
        let e = env.clone();
        row.connect_activated(move |_| e.open(destination.clone()));
    }
    row
}

fn destination(item: &Item) -> Option<Destination> {
    match item.about {
        About::Song => Some(Destination::Album {
            id: item.album_id.clone()?,
            name: item.album.clone().unwrap_or_else(|| item.title.clone()),
            artist: item.artist.clone(),
            cover_art: item.cover_art.clone(),
        }),
        About::Album => Some(Destination::Album {
            id: item.id.clone(),
            name: item.title.clone(),
            artist: item.artist.clone(),
            cover_art: item.cover_art.clone(),
        }),
        About::Artist => Some(Destination::Artist {
            id: item.id.clone(),
            name: item.title.clone(),
            cover_art: item.cover_art.clone(),
        }),
    }
}

fn subtitle(item: &Item) -> String {
    match item.about {
        About::Song => [item.artist.clone(), item.album.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" — "),
        About::Album => item.artist.clone().unwrap_or_else(|| "Album".into()),
        About::Artist => "Artist".into(),
    }
}

fn matches(item: &Item, query: &str) -> bool {
    query.is_empty()
        || [Some(&item.title), item.artist.as_ref(), item.album.as_ref()]
            .into_iter()
            .flatten()
            .any(|text| text.to_lowercase().contains(query))
}

fn date(at: f64) -> String {
    chrono::DateTime::from_timestamp(at as i64, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%-d %b %Y").to_string())
        .unwrap_or_default()
}

fn times(count: usize) -> String {
    if count == 1 {
        "once".into()
    } else {
        format!("{count} times")
    }
}

fn empty(text: &str) -> gtk::Widget {
    let label = components::label(text, &["dim-label"]);
    label.set_margin_top(24);
    label.upcast()
}

/// The CSV, saved where the file dialog says.
fn export(env: &Env, csv: String) {
    let env = env.clone();
    let dialog = gtk::FileDialog::new();
    dialog.set_title("Export Your Ratings & Notes");
    dialog.set_initial_name(Some("Ratings and Notes.csv"));
    dialog.save(
        crate::dialogs::window().as_ref(),
        gtk::gio::Cancellable::NONE,
        move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            match std::fs::write(&path, csv.as_bytes()) {
                Ok(()) => env.toast("Saved your ratings and notes"),
                Err(error) => env.toast(&format!("Couldn't save them: {error}")),
            }
        },
    );
}
