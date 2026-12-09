//! Scores, notes and picks on screen: the score on the player and beside albums and artists,
//! the rating sheet, the summary on Stats, and Rank Songs. (Swift: `OpinionViews`,
//! `ComparePage`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::models::Song;
use music_engine::opinion_store::OpinionStore;
use music_engine::opinions::{self, About, Basis, Item, PLACED_AT, Score};

use crate::components::{self, ellipsized, label};
use crate::env::{Destination, Env};
use crate::pages::album::pill;

/// Where Rank Songs draws from.
#[derive(Debug, Clone, PartialEq)]
pub enum RankScope {
    All,
    Album { id: String, name: String },
    Artist { id: String, name: String },
    Queue,
}

impl RankScope {
    pub fn raw(&self) -> String {
        match self {
            RankScope::All => "all".into(),
            RankScope::Queue => "queue".into(),
            RankScope::Album { id, name } => format!("album\u{1F}{id}\u{1F}{name}"),
            RankScope::Artist { id, name } => format!("artist\u{1F}{id}\u{1F}{name}"),
        }
    }

    pub fn from_raw(raw: &str) -> RankScope {
        let parts: Vec<&str> = raw.split('\u{1F}').collect();
        match parts.as_slice() {
            ["album", id, name] => RankScope::Album {
                id: id.to_string(),
                name: name.to_string(),
            },
            ["artist", id, name] => RankScope::Artist {
                id: id.to_string(),
                name: name.to_string(),
            },
            ["queue"] => RankScope::Queue,
            _ => RankScope::All,
        }
    }
}

pub fn glyph(score: &Score) -> String {
    format!(
        "{} {}",
        if score.basis == Basis::Yours { "★" } else { "☆" },
        score.text()
    )
}

pub fn spoken(score: &Score) -> String {
    format!(
        "{} out of 10{}",
        score.text(),
        match score.basis {
            Basis::Yours => "",
            Basis::Picks => ", from picks",
            _ => ", a guess",
        }
    )
}

pub fn basis(score: Option<&Score>, entry: Option<&opinions::Entry>, placed: usize) -> String {
    let mut parts = vec![match score.map(|s| s.basis) {
        Some(Basis::Yours) => "Your score".to_string(),
        Some(Basis::Picks) => "Where your picks put it".to_string(),
        Some(Basis::Guess) => "A guess from your listening and old stars".to_string(),
        Some(Basis::Stars) => "A guess from its old stars".to_string(),
        None => "No score yet".to_string(),
    }];
    match entry {
        Some(e) if e.rank.is_some() => parts.push(format!("#{} of {placed} by picks", e.rank.unwrap())),
        Some(e) if e.games > 0 => parts.push(format!("{} of {PLACED_AT} picks to place it", e.games)),
        _ => {}
    }
    parts.join(" · ")
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

/// The player's score: a star and the number, a click to rate.
pub fn score_button(env: &Env, song: Rc<dyn Fn() -> Option<Song>>) -> gtk::Button {
    let button = gtk::Button::with_label("Rate");
    button.add_css_class("flat");
    button.add_css_class("np-score");
    let (e, s) = (env.clone(), song.clone());
    button.connect_clicked(move |_| {
        if let Some(song) = s() {
            present(&e, Item::song(&song));
        }
    });
    let refresh = {
        let (b, e, s) = (button.clone(), env.clone(), song.clone());
        move || {
            let Some(song) = s() else { return };
            let score = e.app.opinions.score_of_song(&e.app, &song);
            b.set_label(&score.as_ref().map(glyph).unwrap_or_else(|| "☆ Rate".into()));
            set_class(&b, "filled", score.as_ref().is_some_and(|x| x.basis == Basis::Yours));
            b.set_tooltip_text(Some(
                &score.as_ref().map(spoken).unwrap_or_else(|| "Rate and Note".into()),
            ));
        }
    };
    let r = refresh.clone();
    env.hub.watch(&button, move |_, _| r());
    env.playback.watch(&button, move |_, _| refresh());
    button
}

/// Beside an album or artist: its score, its note, and the ways to change them.
pub fn panel(env: &Env, item: Item, rank: RankScope, server_stars: Rc<dyn Fn() -> i64>) -> gtk::Widget {
    let heading = label("Your Score", &["side-heading"]);
    let value = label("", &["title-2", "numeric"]);
    let note = label("", &["side-fact"]);
    note.set_wrap(true);
    note.set_max_width_chars(30);
    note.set_lines(4);
    note.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let (e, i) = (env.clone(), item.clone());
    let rate = pill("Rate and Note", "starred-symbolic", &["flat"], move || {
        present(&e, i.clone())
    });
    let e = env.clone();
    let rank_button = pill(
        if item.about == About::Album {
            "Rank Its Songs"
        } else {
            "Rank Their Songs"
        },
        "view-sort-descending-symbolic",
        &["flat"],
        move || e.open(Destination::Rank(rank.raw())),
    );
    rate.set_halign(gtk::Align::Start);
    rank_button.set_halign(gtk::Align::Start);
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for w in [
        heading.upcast_ref::<gtk::Widget>(),
        value.upcast_ref(),
        note.upcast_ref(),
        rate.upcast_ref(),
        rank_button.upcast_ref(),
    ] {
        panel.append(w);
    }
    panel.add_css_class("glass");
    panel.add_css_class("side-panel");
    let e = env.clone();
    env.hub.watch(&panel, move |_, _| {
        let score = e.app.opinions.score_of(&e.app, &item, server_stars());
        let words = e.app.opinions.note(&item);
        value.set_text(
            &score
                .as_ref()
                .map(|s| s.text())
                .unwrap_or_else(|| "No score yet".into()),
        );
        let yours = score.as_ref().is_some_and(|s| s.basis == Basis::Yours);
        set_class(&value, "accent", yours);
        set_class(&value, "dim-label", !yours);
        let guess = score
            .as_ref()
            .is_some_and(|s| matches!(s.basis, Basis::Guess | Basis::Stars));
        note.set_text(&words.unwrap_or_else(|| {
            if guess {
                "A guess, until you rate it or picks place it.".into()
            } else {
                String::new()
            }
        }));
        note.set_visible(!note.text().is_empty());
    });
    panel.upcast()
}

/// The sheet to give a score out of ten, in tenths, and a note.
pub fn present(env: &Env, item: Item) {
    let app = env.app.clone();
    let current = app.opinions.score_of(&app, &item, 0);
    let entry = if item.about == About::Song {
        app.opinions.entry(&item)
    } else {
        None
    };
    let given = app.opinions.given(&item);
    let value = Rc::new(Cell::new(given.or(current.map(|c| c.value)).unwrap_or(5.0)));
    let scoring = Rc::new(Cell::new(given.is_some()));
    let number = label("", &["title-1", "numeric", "score-number"]);
    number.set_xalign(0.5);
    let basis_label = label("", &["dim-label", "caption"]);
    basis_label.set_wrap(true);
    basis_label.set_justify(gtk::Justification::Center);
    basis_label.set_xalign(0.5);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 10.0, 0.1);
    scale.set_value(value.get());
    scale.set_hexpand(true);
    for mark in [0.0, 2.0, 4.0, 6.0, 8.0, 10.0] {
        scale.add_mark(mark, gtk::PositionType::Bottom, None);
    }
    let placed = app.opinions.built().ranking.order.len();
    let show: Rc<dyn Fn()> = {
        let (number, basis_label, value, scoring, current, entry) = (
            number.clone(),
            basis_label.clone(),
            value.clone(),
            scoring.clone(),
            current,
            entry.clone(),
        );
        Rc::new(move || {
            number.set_text(&if scoring.get() {
                opinions::text(value.get())
            } else {
                current.map(|c| c.text()).unwrap_or_else(|| opinions::text(value.get()))
            });
            set_class(&number, "accent", scoring.get());
            set_class(&number, "dim-label", !scoring.get() && current.is_none());
            basis_label.set_text(&if scoring.get() {
                "Your score".to_string()
            } else if current.is_none() {
                "No score yet: move the slider".to_string()
            } else {
                basis(current.as_ref(), entry.as_ref(), placed)
            });
        })
    };
    let adjusting = Rc::new(Cell::new(false));
    let set: Rc<dyn Fn(f64)> = {
        let (value, scoring, scale, show, adjusting) = (
            value.clone(),
            scoring.clone(),
            scale.clone(),
            show.clone(),
            adjusting.clone(),
        );
        Rc::new(move |new: f64| {
            value.set(opinions::tenth(new));
            scoring.set(true);
            if (scale.value() - value.get()).abs() > 0.001 {
                adjusting.set(true);
                scale.set_value(value.get());
                adjusting.set(false);
            }
            show();
        })
    };
    let (s, a) = (set.clone(), adjusting.clone());
    scale.connect_value_changed(move |sc| {
        if !a.get() {
            s(sc.value());
        }
    });
    let (s, v) = (set.clone(), value.clone());
    let minus = components::icon_button("list-remove-symbolic", &["circular"], "A tenth lower", move || {
        s(v.get() - 0.1)
    });
    let (s, v) = (set.clone(), value.clone());
    let plus = components::icon_button("list-add-symbolic", &["circular"], "A tenth higher", move || {
        s(v.get() + 0.1)
    });
    show();
    let note = gtk::TextView::new();
    note.buffer().set_text(&app.opinions.note(&item).unwrap_or_default());
    note.set_wrap_mode(gtk::WrapMode::WordChar);
    let note_box = gtk::ScrolledWindow::new();
    note_box.set_child(Some(&note));
    note_box.set_size_request(-1, 140);
    note_box.add_css_class("card");
    note_box.add_css_class("note-box");
    let note_text = {
        let n = note.clone();
        move || {
            let b = n.buffer();
            b.text(&b.start_iter(), &b.end_iter(), false).to_string()
        }
    };
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let t = label(&item.title, &["heading"]);
    t.set_wrap(true);
    t.set_justify(gtk::Justification::Center);
    t.set_xalign(0.5);
    names.append(&t);
    if let (Some(artist), false) = (&item.artist, item.about == About::Artist) {
        let a = ellipsized(artist, &["dim-label"]);
        a.set_xalign(0.5);
        names.append(&a);
    }
    content.append(&names);
    content.append(&number);
    content.append(&basis_label);
    let slider = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    minus.set_valign(gtk::Align::Center);
    plus.set_valign(gtk::Align::Center);
    slider.append(&minus);
    slider.append(&scale);
    slider.append(&plus);
    content.append(&slider);
    if let (Some(placed_score), Some(given)) = (entry.as_ref().and_then(|e| e.score), given)
        && (placed_score - given).abs() >= 1.0
    {
        let s = set.clone();
        let b = components::button(
            &format!("Your picks put it at {}: use that", opinions::text(placed_score)),
            &["flat"],
            move || s(placed_score),
        );
        b.set_halign(gtk::Align::Center);
        content.append(&b);
    }
    content.append(&label("Your Note", &["heading"]));
    content.append(&note_box);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if given.is_some() {
        let (a, i, nt, d) = (app.clone(), item.clone(), note_text.clone(), dialog.clone());
        let take_back = components::button("Take Back Your Score", &["destructive-action"], move || {
            OpinionStore::set_score(&a, None, &i);
            OpinionStore::set_note(&a, &nt(), &i);
            if let Some(d) = d.borrow().as_ref() {
                d.close();
            }
        });
        take_back.set_tooltip_text(Some(
            "Picks, or a guess from your listening and old stars, give it a score again",
        ));
        buttons.append(&take_back);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    buttons.append(&spacer);
    let d = dialog.clone();
    buttons.append(&components::button("Cancel", &[], move || {
        if let Some(d) = d.borrow().as_ref() {
            d.close();
        }
    }));
    let (a, i, nt, d, sc, v) = (
        app.clone(),
        item.clone(),
        note_text,
        dialog.clone(),
        scoring.clone(),
        value.clone(),
    );
    buttons.append(&components::button("Save", &["suggested-action"], move || {
        if sc.get() && Some(v.get()) != a.opinions.given(&i) {
            OpinionStore::set_score(&a, Some(v.get()), &i);
        }
        OpinionStore::set_note(&a, &nt(), &i);
        if let Some(d) = d.borrow().as_ref() {
            d.close();
        }
    }));
    content.append(&buttons);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    let title = match item.about {
        About::Song => "Rate the Song",
        About::Album => "Rate the Album",
        About::Artist => "Rate the Artist",
    };
    *dialog.borrow_mut() = Some(crate::dialogs::sheet(title, &content, 460, 480));
}

pub(crate) fn wins(w: f64) -> String {
    if w == w.round() {
        format!("{}", w as i64)
    } else {
        format!("{w:.1}")
    }
}

pub(crate) fn action_row(title: &str, subtitle: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if let Some(s) = subtitle {
        row.set_subtitle(&glib::markup_escape_text(s));
    }
    row
}

/// Plays a song to judge it: pauses it if playing, else plays it now.
pub fn hear(env: &Env, song: Song) {
    env.command(move |p| {
        if p.current_song.as_ref().is_some_and(|c| c.id == song.id) {
            p.toggle_play_pause();
        } else if p.queue().tracks.is_empty() {
            p.play_songs(vec![song], 0, "Compare", false, 0.0, None);
        } else {
            p.play_next(vec![song]);
            p.next();
        }
    });
}

/// The scores summed up, on Stats.
pub fn stats_box(env: &Env) -> gtk::Widget {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let shown = Rc::new(Cell::new(u64::MAX));
    let e = env.clone();
    env.hub.watch(&container, move |c, _| {
        let generation = e.app.opinions.generation.load(std::sync::atomic::Ordering::SeqCst);
        if shown.replace(generation) == generation {
            return;
        }
        while let Some(child) = c.first_child() {
            c.remove(&child);
        }
        for group in groups(&e, &e.app.opinions.summary()) {
            c.append(&group);
        }
    });
    container.upcast()
}

fn groups(env: &Env, summary: &opinions::Summary) -> Vec<gtk::Widget> {
    let mut groups: Vec<gtk::Widget> = Vec::new();
    let scored = summary.yours + summary.from_picks + summary.guessed;
    let main = adw::PreferencesGroup::new();
    main.set_title("Your Scores");
    main.set_description(Some(&format!("Scores run from 0 to 10 in tenths. A song's is yours if you gave it one; else where your picks put it, once it has {PLACED_AT}; else a guess from what you have played and skipped this past month or two, its old stars and any picks it has.")));
    let rank = action_row("Rank Songs", Some("Two songs side by side: pick the better one"));
    rank.add_prefix(&gtk::Image::from_icon_name("view-sort-descending-symbolic"));
    rank.add_suffix(&crate::components::chevron());
    rank.set_activatable(true);
    let e = env.clone();
    rank.connect_activated(move |_| e.open(Destination::Rank("all".into())));
    main.add(&rank);
    let yours = action_row("Your Ratings & Notes", Some("Every score you gave and note you left"));
    yours.add_prefix(&gtk::Image::from_icon_name("starred-symbolic"));
    yours.add_suffix(&crate::components::chevron());
    yours.set_activatable(true);
    let e = env.clone();
    yours.connect_activated(move |_| e.open(Destination::YourRatings));
    main.add(&yours);
    let counts = action_row(
        &format!("{scored} songs with a score"),
        Some(&format!(
            "{} yours · {} from picks · {} guessed",
            summary.yours, summary.from_picks, summary.guessed
        )),
    );
    if let Some(avg) = summary.average {
        counts.add_suffix(&label(
            &format!("average {}", opinions::text(avg)),
            &["dim-label", "numeric"],
        ));
    }
    main.add(&counts);
    let notes = if summary.notes > 0 {
        format!(" · {} note{}", summary.notes, if summary.notes == 1 { "" } else { "s" })
    } else {
        String::new()
    };
    main.add(&action_row(
        &format!("{} picks, {} this week", summary.picks, summary.last_week),
        Some(&format!("{} songs placed{notes}", summary.placed)),
    ));
    main.add(&spread(&summary.spread));
    groups.push(main.upcast());
    if !summary.top.is_empty() {
        let top = adw::PreferencesGroup::new();
        top.set_title("Top by Your Picks");
        for row in summary.top.iter().take(10) {
            let line = action_row(&row.item.title, row.item.artist.as_deref());
            line.add_prefix(&label(&row.rank.to_string(), &["song-number"]));
            line.add_suffix(&label(
                &format!("{} · {} of {}", opinions::text(row.score), wins(row.wins), row.games),
                &["dim-label", "numeric"],
            ));
            line.set_activatable(true);
            let (e, song) = (env.clone(), row.item.as_song());
            line.connect_activated(move |_| hear(&e, song.clone()));
            top.add(&line);
        }
        let all = action_row("The Whole Ranking", None);
        all.add_suffix(&crate::components::chevron());
        all.set_activatable(true);
        let e = env.clone();
        all.connect_activated(move |_| e.open(Destination::Rank("all".into())));
        top.add(&all);
        groups.push(top.upcast());
    }
    if !summary.disagreements.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Your Score and Your Picks Disagree");
        group.set_description(Some("A point or more apart. Click one to look at its score again."));
        for row in summary.disagreements.iter().take(6) {
            let line = action_row(&row.item.title, row.item.artist.as_deref());
            line.add_suffix(&label(
                &format!(
                    "yours {} · picks {}",
                    opinions::text(row.yours),
                    opinions::text(row.picks)
                ),
                &["accent", "numeric"],
            ));
            line.set_activatable(true);
            let (e, item) = (env.clone(), row.item.clone());
            line.connect_activated(move |_| present(&e, item.clone()));
            group.add(&line);
        }
        groups.push(group.upcast());
    }
    for (title, list, album) in [
        ("Best-Scored Albums", &summary.albums, true),
        ("Best-Scored Artists", &summary.artists, false),
    ] {
        if list.is_empty() {
            continue;
        }
        let group = adw::PreferencesGroup::new();
        group.set_title(title);
        group.set_description(Some("By the average of their songs' scores, three songs or more."));
        for (index, entry) in list.iter().take(5).enumerate() {
            let line = action_row(&entry.title, entry.artist.as_deref());
            line.add_prefix(&label(&(index + 1).to_string(), &["song-number"]));
            line.add_suffix(&label(
                &format!("{} · {} songs", opinions::text(entry.average), entry.songs),
                &["accent", "numeric"],
            ));
            line.set_activatable(true);
            let (e, entry) = (env.clone(), entry.clone());
            line.connect_activated(move |_| {
                let Some(id) = entry.id.clone() else { return };
                e.open(if album {
                    Destination::Album {
                        id,
                        name: entry.title.clone(),
                        artist: entry.artist.clone(),
                        cover_art: None,
                    }
                } else {
                    Destination::Artist {
                        id,
                        name: entry.title.clone(),
                        cover_art: None,
                    }
                });
            });
            group.add(&line);
        }
        groups.push(group.upcast());
    }
    groups
}

fn spread(counts: &[usize; 10]) -> gtk::Widget {
    let most = (*counts.iter().max().unwrap_or(&0)).max(1);
    let bars = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    bars.set_homogeneous(true);
    for (score, count) in counts.iter().enumerate() {
        let height = (70.0 * *count as f64 / most as f64).max(3.0) as i32;
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bar.add_css_class("score-bar");
        bar.set_size_request(-1, height);
        bar.set_valign(gtk::Align::End);
        set_class(&bar, "empty", *count == 0);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 3);
        column.append(&label(
            &if *count > 0 { count.to_string() } else { String::new() },
            &["caption", "dim-label", "numeric"],
        ));
        column.append(&bar);
        column.append(&label(&score.to_string(), &["caption", "dim-label", "numeric"]));
        column.set_valign(gtk::Align::End);
        bars.append(&column);
    }
    bars.set_size_request(-1, 110);
    bars.set_margin_start(12);
    bars.set_margin_end(12);
    bars.set_margin_top(10);
    bars.set_margin_bottom(10);
    bars.upcast()
}
