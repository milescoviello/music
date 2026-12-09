//! Scores, notes and picks on screen: the score on the player and beside albums and artists,
//! the rating sheet, the summary on Stats, and Rank Songs. (Swift: `OpinionViews`,
//! `ComparePage`.)

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::models::Song;
use music_engine::opinion_store::OpinionStore;
use music_engine::opinions::{self, About, Basis, Item, Outcome, PLACED_AT, Score, Source};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, ellipsized, label};
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions};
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
    if let (Some(placed_score), Some(given)) = (entry.as_ref().and_then(|e| e.score), given) {
        if (placed_score - given).abs() >= 1.0 {
            let s = set.clone();
            let b = components::button(
                &format!("Your picks put it at {}: use that", opinions::text(placed_score)),
                &["flat"],
                move || s(placed_score),
            );
            b.set_halign(gtk::Align::Center);
            content.append(&b);
        }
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

fn wins(w: f64) -> String {
    if w == w.round() {
        format!("{}", w as i64)
    } else {
        format!("{w:.1}")
    }
}

fn action_row(title: &str, subtitle: Option<&str>) -> adw::ActionRow {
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

// MARK: Rank Songs

struct CompareState {
    source: Cell<Source>,
    songs: RefCell<Vec<Song>>,
    pair: RefCell<Option<(Item, Item)>>,
    made: RefCell<Vec<(String, (Item, Item))>>,
}

pub fn compare_page(env: &Env, scope: RankScope) -> Page {
    let app = env.app.clone();
    let (source, sources, title) = match &scope {
        RankScope::All => (
            Source::Close,
            vec![Source::Close, Source::Played, Source::Queue],
            "Rank Songs".to_string(),
        ),
        RankScope::Album { name, .. } => (
            Source::Album,
            vec![Source::Album, Source::Close, Source::Played, Source::Queue],
            name.clone(),
        ),
        RankScope::Artist { name, .. } => (
            Source::Artist,
            vec![Source::Artist, Source::Close, Source::Played, Source::Queue],
            name.clone(),
        ),
        RankScope::Queue => (
            Source::Queue,
            vec![Source::Close, Source::Played, Source::Queue],
            "Rank Against the Queue".to_string(),
        ),
    };
    let state = Rc::new(CompareState {
        source: Cell::new(source),
        songs: RefCell::new(Vec::new()),
        pair: RefCell::new(None),
        made: RefCell::new(Vec::new()),
    });
    let picking = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let ranking = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let stack = gtk::Stack::new();
    stack.add_named(&picking, Some("pick"));
    stack.add_named(&ranking, Some("ranking"));
    let undo = components::icon_button("edit-undo-symbolic", &["flat"], "Undo the last pick", || {});
    undo.set_sensitive(false);
    let source_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    source_row.add_css_class("linked");
    source_row.set_halign(gtk::Align::Center);

    let show_pair: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let next: Rc<dyn Fn()> = {
        let (env, state, show_pair) = (env.clone(), state.clone(), show_pair.clone());
        Rc::new(move || {
            let app = &env.app;
            let (queue_songs, current): (Vec<Song>, Option<Song>) = app
                .engine()
                .and_then(|e| {
                    e.ask(|e| {
                        let q = e.playback.queue();
                        (
                            q.up_next().into_iter().chain(q.earlier()).take(500).collect(),
                            q.current().cloned(),
                        )
                    })
                })
                .unwrap_or_default();
            let first = (state.source.get() == Source::Queue)
                .then(|| current.map(|c| Item::song(&c)))
                .flatten();
            let pool = match state.source.get() {
                Source::Album | Source::Artist => app.opinions.pool(app, state.source.get(), &state.songs.borrow()),
                Source::Queue => app.opinions.pool(app, Source::Queue, &queue_songs),
                s => app.opinions.pool(app, s, &[]),
            };
            *state.pair.borrow_mut() = app.opinions.next_pair(app, &pool, first.as_ref());
            if let Some(f) = show_pair.borrow().clone() {
                f();
            }
        })
    };
    let choose: Rc<dyn Fn(Outcome)> = {
        let (app, state, undo, next) = (app.clone(), state.clone(), undo.clone(), next.clone());
        Rc::new(move |result: Outcome| {
            let Some(pair) = state.pair.borrow().clone() else {
                return;
            };
            let id = OpinionStore::pick(&app, &pair.0, &pair.1, result, state.source.get());
            state.made.borrow_mut().push((id, pair));
            undo.set_sensitive(true);
            next();
        })
    };
    let card = {
        let (env, choose) = (env.clone(), choose.clone());
        move |item: &Item, result: Outcome| -> gtk::Widget {
            let artwork = ArtworkView::new(Some(220), Shape::Card);
            artwork.show(
                &env,
                item.cover_art.as_deref(),
                Size::Card,
                item.album.as_deref().unwrap_or(&item.title),
            );
            let (e, song) = (env.clone(), item.as_song());
            let play = components::icon_button("media-playback-start-symbolic", &["circular", "osd"], "", move || {
                hear(&e, song.clone())
            });
            let e = env.clone();
            let ahead = components::button("+30s", &["flat"], move || e.command(|p| p.skip_by(30.0)));
            ahead.set_tooltip_text(Some("Thirty seconds on"));
            let (id, t) = (item.id.clone(), item.title.clone());
            env.playback.watch(&play, move |b, s| {
                let playing = s.current.as_ref().is_some_and(|c| c.id == id);
                b.set_icon_name(if playing && s.is_playing {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                });
                b.set_tooltip_text(Some(&if playing && s.is_playing {
                    "Pause".to_string()
                } else {
                    format!("Play “{t}”")
                }));
                ahead.set_visible(playing);
            });
            let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            controls.append(&play);
            controls.set_halign(gtk::Align::Center);
            let title = label(&item.title, &["heading"]);
            title.set_wrap(true);
            title.set_justify(gtk::Justification::Center);
            title.set_lines(2);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_xalign(0.5);
            let artist = ellipsized(item.artist.as_deref().unwrap_or(""), &["dim-label"]);
            artist.set_xalign(0.5);
            let c = choose.clone();
            let this = components::button("This One", &["suggested-action", "pill"], move || c(result));
            this.set_halign(gtk::Align::Center);
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            artwork.root.set_halign(gtk::Align::Center);
            column.append(&artwork.root);
            column.append(&controls);
            column.append(&title);
            column.append(&artist);
            column.append(&this);
            column.set_hexpand(true);
            column.upcast()
        }
    };
    let show: Rc<dyn Fn()> = {
        let (app, state, picking, choose) = (app.clone(), state.clone(), picking.clone(), choose.clone());
        Rc::new(move || {
            while let Some(c) = picking.first_child() {
                picking.remove(&c);
            }
            let Some((a, b)) = state.pair.borrow().clone() else {
                let why = match state.source.get() {
                    Source::Queue => "Put some songs in the queue first.",
                    Source::Played => "Songs show up here once you have played them a few times.",
                    Source::Close => "Songs with a score show up here: rate a few, or pick from the most played.",
                    Source::Album | Source::Artist => "Not enough songs here to compare.",
                };
                picking.append(&page::status(
                    "view-sort-descending-symbolic",
                    "Nothing to Compare",
                    Some(why),
                ));
                return;
            };
            let built = app.opinions.built();
            let picks = built.ledger.picks.iter().filter(|p| p.result != Outcome::Skip).count();
            let placed = built.ranking.order.len();
            let question = label("Which is better?", &["title-3"]);
            question.set_halign(gtk::Align::Center);
            picking.append(&question);
            let cards = gtk::Box::new(gtk::Orientation::Horizontal, 24);
            cards.set_homogeneous(true);
            cards.append(&card(&a, Outcome::A));
            cards.append(&card(&b, Outcome::B));
            picking.append(&cards);
            let more = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let (c1, c2) = (choose.clone(), choose.clone());
            more.append(&components::button("About the Same", &[], move || c1(Outcome::Tie)));
            more.append(&components::button("Can't Say", &[], move || c2(Outcome::Skip)));
            more.set_halign(gtk::Align::Center);
            picking.append(&more);
            let counts = label(
                &format!(
                    "{picks} pick{} · {placed} song{} placed · from {}",
                    if picks == 1 { "" } else { "s" },
                    if placed == 1 { "" } else { "s" },
                    state.source.get().title().to_lowercase()
                ),
                &["dim-label", "caption"],
            );
            counts.set_halign(gtk::Align::Center);
            picking.append(&counts);
        })
    };
    *show_pair.borrow_mut() = Some(show.clone());
    let mut first_toggle: Option<gtk::ToggleButton> = None;
    for option in sources {
        let toggle = gtk::ToggleButton::with_label(option.title());
        if let Some(f) = &first_toggle {
            toggle.set_group(Some(f));
        } else {
            first_toggle = Some(toggle.clone());
        }
        toggle.set_active(option == state.source.get());
        let (st, n) = (state.clone(), next.clone());
        toggle.connect_toggled(move |t| {
            if t.is_active() && st.source.get() != option {
                st.source.set(option);
                n();
            }
        });
        source_row.append(&toggle);
    }
    let (app2, st, sh) = (app.clone(), state.clone(), show.clone());
    let u = undo.clone();
    undo.connect_clicked(move |_| {
        let Some((id, pair)) = st.made.borrow_mut().pop() else {
            return;
        };
        OpinionStore::unpick(&app2, &id);
        u.set_sensitive(!st.made.borrow().is_empty());
        *st.pair.borrow_mut() = Some(pair);
        sh();
    });
    let show_ranking: Rc<dyn Fn()> = {
        let (env, state, ranking) = (env.clone(), state.clone(), ranking.clone());
        Rc::new(move || {
            while let Some(c) = ranking.first_child() {
                ranking.remove(&c);
            }
            let app = &env.app;
            let all = app.opinions.ranked();
            let here: Option<HashSet<opinions::Subject>> = (!state.songs.borrow().is_empty())
                .then(|| state.songs.borrow().iter().map(|s| Item::song(s).subject()).collect());
            let shown: Vec<_> = match &here {
                Some(subjects) => all
                    .into_iter()
                    .filter(|(i, _)| subjects.contains(&i.subject()))
                    .collect(),
                None => all,
            };
            let built = app.opinions.built();
            let waiting: Vec<Item> = match &here {
                Some(subjects) => state
                    .songs
                    .borrow()
                    .iter()
                    .map(Item::song)
                    .filter(|i| subjects.contains(&i.subject()) && built.ranking.score(&i.subject()).is_none())
                    .collect(),
                None => Vec::new(),
            };
            if shown.is_empty() && waiting.is_empty() {
                ranking.append(&page::status(
                    "view-sort-descending-symbolic",
                    "No Ranking Yet",
                    Some(&format!(
                        "Pick between songs to rank them: a song is placed after {PLACED_AT} picks."
                    )),
                ));
                return;
            }
            let line = |item: &Item, place: Option<usize>| -> adw::ActionRow {
                let entry = built.ranking.entry(&item.subject()).cloned();
                let row = action_row(&item.title, item.artist.as_deref());
                let artwork = ArtworkView::new(Some(37), Shape::Thumb);
                artwork.show(
                    &env,
                    item.cover_art.as_deref(),
                    Size::Thumb,
                    item.album.as_deref().unwrap_or(&item.title),
                );
                row.add_prefix(&label(
                    &place.map(|p| p.to_string()).unwrap_or_else(|| "–".into()),
                    &["song-number"],
                ));
                row.add_prefix(&artwork.root);
                let mut text = entry
                    .as_ref()
                    .and_then(|e| e.score)
                    .map(opinions::text)
                    .or_else(|| app.opinions.score_of(app, item, 0).map(|s| s.text()))
                    .unwrap_or_default();
                if let Some(e) = entry.as_ref().filter(|e| e.games > 0) {
                    text += &format!("  {} of {}", wins(e.wins), e.games);
                }
                row.add_suffix(&label(&text, &["dim-label", "numeric"]));
                let (e, song) = (env.clone(), item.as_song());
                let menu = crate::menus::menu_button("view-more-symbolic", &["flat"], "", move || {
                    crate::actions::song(&e, &song, true, true, true)
                });
                menu.set_valign(gtk::Align::Center);
                row.add_suffix(&menu);
                row.set_activatable(true);
                let (e, song) = (env.clone(), item.as_song());
                row.connect_activated(move |_| hear(&e, song.clone()));
                row
            };
            if !shown.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_description(Some(&format!("A song is placed after {PLACED_AT} picks. Its score here is where its picks put it; one you gave it yourself comes first everywhere else.")));
                for (index, (item, entry)) in shown.iter().take(1000).enumerate() {
                    group.add(&line(
                        item,
                        Some(if here.is_none() {
                            entry.rank.unwrap_or(index + 1)
                        } else {
                            index + 1
                        }),
                    ));
                }
                ranking.append(&group);
            }
            if !waiting.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Not Placed Yet");
                for item in &waiting {
                    group.add(&line(item, None));
                }
                ranking.append(&group);
            }
        })
    };
    let pick = gtk::ToggleButton::with_label("Pick");
    let ranked = gtk::ToggleButton::with_label("Ranking");
    ranked.set_group(Some(&pick));
    pick.set_active(true);
    let (sk, u, sr, shr) = (stack.clone(), undo.clone(), source_row.clone(), show_ranking.clone());
    ranked.connect_toggled(move |r| {
        sk.set_visible_child_name(if r.is_active() { "ranking" } else { "pick" });
        u.set_visible(!r.is_active());
        sr.set_visible(!r.is_active());
        if r.is_active() {
            shr();
        }
    });
    let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    switcher.add_css_class("linked");
    switcher.set_halign(gtk::Align::Center);
    switcher.append(&pick);
    switcher.append(&ranked);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&switcher);
    body.append(&source_row);
    body.append(&stack);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    let page = page::make(
        &title,
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    );
    page.header.pack_end(&undo);
    // While this is open, a song played to judge it does not count as a play's skip.
    let e = env.clone();
    body.connect_map(move |_| e.command(|p| p.is_comparing = true));
    let e = env.clone();
    body.connect_unmap(move |_| e.command(|p| p.is_comparing = false));
    env.command(|p| p.is_comparing = true);
    let (e, st, n, sh) = (env.clone(), state.clone(), next.clone(), show.clone());
    let client = env.client();
    let scope2 = scope.clone();
    env.load(
        async move {
            match scope2 {
                RankScope::Album { id, .. } => client
                    .album_detail(&id)
                    .await
                    .ok()
                    .and_then(|d| d.song)
                    .unwrap_or_default(),
                RankScope::Artist { id, .. } => client.artist_songs(&id).await.unwrap_or_default(),
                _ => Vec::new(),
            }
        },
        move |songs| {
            *st.songs.borrow_mut() = songs;
            n();
            let a = e.app.clone();
            e.app.runtime.spawn(async move { OpinionStore::sync(&a, false).await });
        },
    );
    sh();
    page
}
