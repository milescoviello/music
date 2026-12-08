//! A year in music, as one long page: what the play log says about it. This year from Stats,
//! or any earlier one in the log from Earlier Years there. In the order the 2026 Wrapped tells
//! it, with what it added, worked out in the engine as on the phone: the first song, the top
//! three and when each was found, receipts behind the top lists, the artists as cards, Sound
//! Status, Listening Age, Listening Place, the year as a book and the Time Machine. Then, from
//! ListenBrainz through the service, as they come: each card artist's standing among their
//! listeners, the Audio Twin and the Wrapped Party. (Swift: `RecapPage`.)

use std::collections::HashMap;

use chrono::{Datelike, Local};
use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_core::models::Song;
use music_engine::recap::{self, Entry, Listener, Party, Recap};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components;
use crate::env::Env;
use crate::page::{self, Page, PageOptions};
use crate::pages::stats;

/// The year's counts are all usize; `stats::grouped` takes i64.
fn grouped(n: usize) -> String {
    stats::grouped(n as i64)
}

pub fn make(env: &Env, year: i32) -> Page {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    stats::margins(&body, 12, 24);
    let spinner = components::spinner(32);
    spinner.set_halign(gtk::Align::Center);
    body.append(&spinner);
    // Off the main thread: the stories read every play in the log. The library's albums
    // give the release years for the Listening Age.
    let (e, b) = (env.clone(), body.clone());
    let history = env.app.history.clone();
    let app = env.app.clone();
    env.load(
        async move {
            let scope = app.library_scope();
            app.library_index.ensure_loaded(&app, &scope).await;
            let albums = app.library_index.albums();
            let skips: Vec<music_engine::dates::Date> = app
                .skips
                .lock()
                .unwrap()
                .skips()
                .iter()
                .map(|s| s.at)
                .collect();
            tokio::task::spawn_blocking(move || {
                history.wait_loaded();
                let plays = history.plays();
                let years = music_engine::insights::AlbumYears::new(&albums);
                let release = |p: &music_engine::history::Play| years.year_of(p).map(|y| y as i32);
                recap::make(&plays, year, 20, &skips, Some(&release))
            })
            .await
            .ok()
        },
        move |recap| {
            if let Some(recap) = recap {
                stats::clear(&b);
                fill(&e, &b, recap, year);
            }
        },
    );
    page::make(
        &format!("Your {year}"),
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    )
}

fn fill(env: &Env, body: &gtk::Box, recap: Recap, wanted: i32) {
    let year = recap.year.to_string();

    if recap.is_empty() {
        let this_year = Local::now().year();
        let status = adw::StatusPage::new();
        status.set_icon_name(Some("audio-x-generic-symbolic"));
        status.set_title("Nothing Yet");
        let nothing = if wanted == this_year { "Nothing has been played this year.".to_string() } else { format!("Nothing was played in {year}.") };
        status.set_description(Some(&nothing));
        body.append(&status);
        return;
    }

    let intro = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let title = components::label(&format!("Your {year} in music"), &["title-1"]);
    title.set_xalign(0.5);
    let minutes = components::label(
        &grouped(recap.minutes),
        &["recap-big", "accent", "numeric"],
    );
    minutes.set_xalign(0.5);
    let heard = components::label("minutes listened", &["title-4", "dim"]);
    heard.set_xalign(0.5);
    let counts = components::label(
        &format!(
            "{} plays · {} songs · {} artists",
            grouped(recap.plays),
            grouped(recap.song_count),
            grouped(recap.artist_count)
        ),
        &["dim"],
    );
    counts.set_xalign(0.5);
    intro.append(&title);
    intro.append(&minutes);
    intro.append(&heard);
    intro.append(&counts);
    // Only when the log begins after the year's first week, as on the phone: before, every
    // year said its log began on the 1st of January.
    if let Some(since) = recap.since {
        let d = stats::local(since);
        if d.date_naive().ordinal() > 7 {
            let line = components::label(
                &format!(
                    "Counted since {}, when the play log began.",
                    d.format("%B %-e")
                ),
                &["caption", "dim"],
            );
            line.set_xalign(0.5);
            intro.append(&line);
        }
    }
    body.append(&intro);

    if let Some(first) = &recap.intro_track {
        let group = adw::PreferencesGroup::new();
        group.set_title("Your First Song");
        group.set_description(Some(&format!("Where {year} started.")));
        let mut parts: Vec<String> = Vec::new();
        if let Some(detail) = &first.detail {
            parts.push(detail.clone());
        }
        if let Some(since) = recap.since {
            parts.push(stats::local(since).format("%B %-e, %-I:%M %p").to_string());
        }
        let row = stats::action_row(&first.name, Some(&parts.join(" · ")));
        artwork_prefix(env, first.cover_art.as_deref(), &first.name, &row);
        group.add(&row);
        body.append(&group);
    }

    if !recap.top_genres.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Top Genres");
        group.set_description(Some("Play one to hear its sound: its most played song."));
        for (place, genre) in recap.top_genres.iter().enumerate() {
            let song = recap.genre_songs.get(&genre.id);
            let mut parts: Vec<String> = Vec::new();
            if let Some(song) = song {
                let detail = song.detail.as_deref().unwrap_or("");
                parts.push(if detail.is_empty() {
                    song.name.clone()
                } else {
                    format!("{} · {}", song.name, detail)
                });
            }
            parts.push(format!("{} minutes", grouped(genre.minutes)));
            let row = stats::action_row(&genre.name, Some(&parts.join(" · ")));
            row.add_prefix(&components::label(
                &(place + 1).to_string(),
                &["song-number"],
            ));
            if let Some(id) = song.and_then(|s| s.song_id.clone()) {
                let (e2, source) = (env.clone(), format!("Your {year}: {}", genre.name));
                let play = components::icon_button(
                    "media-playback-start-symbolic",
                    &["flat", "circular"],
                    &format!("Play {}", song.map(|s| s.name.clone()).unwrap_or_default()),
                    move || {
                        let (e3, id2, source2) = (e2.clone(), id.clone(), source.clone());
                        let client = e3.client();
                        let e4 = e3.clone();
                        e3.load(async move { client.song(&id2).await.ok() }, move |found| {
                            if let Some(song) = found {
                                e4.play(vec![song], 0, &source2, false);
                            } else {
                                e4.toast("Couldn't reach the server for that song");
                            }
                        });
                    },
                );
                play.set_valign(gtk::Align::Center);
                row.add_suffix(&play);
            }
            group.add(&row);
        }
        body.append(&group);
    }

    if !recap.top_songs.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Your Top Three Songs");
        group.set_description(Some("How often, when you found each, and when it peaked."));
        for (place, song) in recap.top_songs.iter().take(3).enumerate() {
            let mut parts: Vec<String> = Vec::new();
            if let Some(detail) = &song.detail {
                parts.push(detail.clone());
            }
            parts.push(format!("{} plays", grouped(song.plays)));
            if let Some(found) = found_line(song, &recap) {
                parts.push(found);
            }
            if let Some(month) = song.peak_month() {
                parts.push(format!("most in {}", recap::month_name(month)));
            }
            let row = stats::action_row(&song.name, Some(&parts.join(" · ")));
            row.set_subtitle_lines(2);
            row.add_prefix(&components::label(
                &(place + 1).to_string(),
                &["song-number"],
            ));
            artwork_prefix(env, song.cover_art.as_deref(), &song.name, &row);
            group.add(&row);
        }
        body.append(&group);
    }

    receipt(body, env, "Top Songs", &recap.top_songs, true, |e| {
        format!("{} plays", grouped(e.plays))
    });
    receipt(body, env, "Top Albums", &recap.top_albums, true, |e| {
        format!("{} plays", grouped(e.plays))
    });

    let mut fan_labels: HashMap<String, gtk::Label> = HashMap::new();
    if !recap.artist_cards.is_empty() {
        let cards = gtk::FlowBox::new();
        cards.set_column_spacing(12);
        cards.set_row_spacing(12);
        cards.set_min_children_per_line(1);
        cards.set_max_children_per_line(5);
        cards.set_selection_mode(gtk::SelectionMode::None);
        for card in &recap.artist_cards {
            let (widget, fan) = trading_card(env, card, recap.year);
            cards.append(&widget);
            fan_labels.insert(card.name.to_lowercase(), fan);
        }
        let cards_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        cards_box.append(&cards);
        body.append(&stats::section(
            "Your Top Artists",
            Some("Your top five, each as a card."),
            &cards_box,
        ));
    }
    receipt(body, env, "Top Artists", &recap.top_artists, false, |e| {
        format!("{} minutes", grouped(e.minutes))
    });

    if let Some(status) = &recap.sound_status {
        let group = adw::PreferencesGroup::new();
        group.set_title("Sound Status");
        let row = stats::action_row(status.kind.title(), Some(&status.line));
        row.set_subtitle_lines(3);
        group.add(&row);
        body.append(&group);
    }

    let habits = adw::PreferencesGroup::new();
    habits.set_title("How You Listened");
    let fact = |title: &str, value: &str, habits: &adw::PreferencesGroup| {
        let row = stats::action_row(title, None);
        stats::suffix(&row, value, &["accent"]);
        habits.add(&row);
    };
    if let Some((date, minutes)) = recap.biggest_day {
        fact(
            "Biggest day",
            &format!("{minutes} minutes, {}", date.format("%A %B %-e")),
            &habits,
        );
    }
    fact(
        "Longest streak",
        &format!("{} days in a row", recap.longest_streak),
        &habits,
    );
    if let Some(hour) = recap.favourite_hour {
        fact("Favourite hour", &recap::hour_name(hour), &habits);
    }
    if recap.skips > 0 {
        fact(
            "Skipped early",
            &format!("{} songs", grouped(recap.skips)),
            &habits,
        );
    }
    body.append(&habits);

    if let Some(age) = &recap.listening_age {
        body.append(&listening_age(env, age));
    }

    if let Some(place) = &recap.place {
        let group = adw::PreferencesGroup::new();
        group.set_title("Listening Place");
        let row = stats::action_row(&place.name, Some(&place.reason));
        row.set_subtitle_lines(2);
        group.add(&row);
        body.append(&group);
    }
    if let Some(book) = &recap.book {
        let group = adw::PreferencesGroup::new();
        group.set_title("Your Year as a Book");
        let row = stats::action_row(&book.title, Some(&book.subtitle));
        row.set_subtitle_lines(2);
        group.add(&row);
        body.append(&group);
    }
    let twin_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&twin_slot);

    if recap.months.len() > 1 {
        let months = adw::PreferencesGroup::new();
        months.set_title("Month by Month");
        for month in &recap.months {
            let row = stats::action_row(recap::month_name(month.month), Some(&month.artist));
            stats::suffix(&row, &format!("{} min", month.minutes), &["dim"]);
            months.add(&row);
        }
        body.append(&months);
    }

    if let Some(machine) = &recap.time_machine {
        let mut notes: Vec<String> = Vec::new();
        if let Some((name, years)) = &machine.constant {
            notes.push(format!(
                "{name} made your top five in {years} of these years."
            ));
        }
        match &machine.biggest {
            Some(biggest) if biggest.minutes > recap.minutes => notes.push(format!(
                "Your biggest year was {}: {} minutes.",
                biggest.year,
                grouped(biggest.minutes)
            )),
            _ => notes.push(format!("{year} is your biggest year yet.")),
        }
        let group = adw::PreferencesGroup::new();
        group.set_title("Time Machine");
        group.set_description(Some(&notes.join(" ")));
        for look in &machine.years {
            let mut parts: Vec<String> = Vec::new();
            if let Some(song) = &look.top_song {
                parts.push(song.clone());
            }
            parts.push(format!("{} minutes", grouped(look.minutes)));
            let row = stats::action_row(
                look.top_artist.as_deref().unwrap_or("Nothing"),
                Some(&parts.join(" · ")),
            );
            row.add_prefix(&components::label(&look.year.to_string(), &["song-number"]));
            group.add(&row);
        }
        body.append(&group);
    }

    let party_slot = gtk::Box::new(gtk::Orientation::Vertical, 24);
    body.append(&party_slot);

    load_company(env, &recap, &fan_labels, &twin_slot, &party_slot);

    let group = adw::PreferencesGroup::new();
    let button = adw::ButtonRow::new();
    button.set_title("Play Your Top Songs");
    button.set_start_icon_name(Some("media-playback-start-symbolic"));
    button.add_css_class("suggested-action");
    let (e2, year2) = (env.clone(), recap.year);
    button.connect_activated(move |_| play_recap(&e2, year2));
    group.add(&button);
    body.append(&group);
}

/// A top list with its receipt: the first ten, the rest to twenty under them, and each
/// one opening to its months, as Spotify's Listening Receipts.
fn receipt(
    body: &gtk::Box,
    env: &Env,
    title: &str,
    entries: &[Entry],
    art: bool,
    detail: impl Fn(&Entry) -> String + 'static,
) {
    if entries.is_empty() {
        return;
    }
    let group = receipt_box(env, title, entries, art, detail);
    body.append(&group);
}

fn receipt_box(
    env: &Env,
    title: &str,
    entries: &[Entry],
    art: bool,
    detail: impl Fn(&Entry) -> String + 'static,
) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_title(title);
    if entries.len() >= 3 {
        group.set_description(Some("Open one for its months."));
    }
    let row = |place: usize, entry: &Entry| -> adw::ExpanderRow {
        let mut parts: Vec<String> = Vec::new();
        if let Some(d) = &entry.detail {
            parts.push(d.clone());
        }
        parts.push(detail(entry));
        let row = adw::ExpanderRow::new();
        row.set_title(&entry.name);
        row.set_subtitle(&parts.join(" · "));
        row.add_prefix(&components::label(
            &(place + 1).to_string(),
            &["song-number"],
        ));
        if art {
            let artwork = ArtworkView::new(Some(40), Shape::Thumb);
            artwork.show(env, entry.cover_art.as_deref(), Size::Thumb, &entry.name);
            row.add_prefix(&artwork.root);
        }
        let by_minutes = title == "Top Artists";
        let values = if by_minutes {
            &entry.monthly_minutes[..]
        } else {
            &entry.monthly_plays[..]
        };
        let months: Vec<String> = values
            .iter()
            .enumerate()
            .filter(|(_, v)| **v > 0)
            .map(|(i, v)| {
                format!(
                    "{} {}",
                    recap::short_month_name(i as u32 + 1),
                    grouped(*v)
                )
            })
            .collect();
        let inner = stats::action_row(
            if by_minutes {
                "Minutes by month"
            } else {
                "Plays by month"
            },
            Some(&months.join(" · ")),
        );
        inner.set_subtitle_lines(3);
        row.add_row(&inner);
        if let Some(first) = entry.first_played {
            let fact = stats::action_row("First played", None);
            stats::suffix(
                &fact,
                &stats::local(first).format("%B %-d, %Y").to_string(),
                &["dim"],
            );
            row.add_row(&fact);
        }
        row
    };
    for (place, entry) in entries.iter().take(10).enumerate() {
        group.add(&row(place, entry));
    }
    if entries.len() > 10 {
        let rest = adw::ExpanderRow::new();
        rest.set_title(&format!("11 to {}", entries.len()));
        rest.set_subtitle("The rest of the receipt");
        for (place, entry) in entries.iter().enumerate().skip(10) {
            rest.add_row(&row(place, entry));
        }
        group.add(&rest);
    }
    group.upcast()
}

/// The standings, the listeners like you and the party, each into its place as it comes;
/// a service that cannot answer leaves the places empty. (Swift: `RecapPage.loadCompany`.)
fn load_company(
    env: &Env,
    recap: &Recap,
    fan_labels: &HashMap<String, gtk::Label>,
    twin_slot: &gtk::Box,
    party_slot: &gtk::Box,
) {
    let cards: Vec<(String, usize)> = recap
        .artist_cards
        .iter()
        .map(|c| (c.name.clone(), c.plays))
        .collect();
    let range = recap::listen_brainz_range(recap.year, Local::now().timestamp() as f64);
    // Each card artist's standing among their listeners.
    if let (Some(range), false) = (range, cards.is_empty()) {
        let (app, e, labels, cards2) = (
            env.app.clone(),
            env.clone(),
            fan_labels.clone(),
            cards.clone(),
        );
        env.load(
            async move { app.sonic.standing(&app, &cards2, Some(range)).await },
            move |ranked| {
                for standing in ranked {
                    if let Some(label) = labels.get(&standing.name.to_lowercase()) {
                        if let Some(fan) = recap::FanStanding::new(
                            standing.top_percent,
                            standing.rank,
                            standing.exact,
                            standing.listeners,
                        ) {
                            label.set_text(&format!("{}. {}.", fan.headline, fan.detail));
                            label.set_visible(true);
                        }
                    }
                }
            },
        );
    }
    // The Audio Twin and the Wrapped Party.
    if range.is_some() && !recap.artist_plays.is_empty() {
        let (app, e, year) = (env.app.clone(), env.clone(), recap.year);
        let artists = recap.artist_plays.clone();
        let recap2 = recap.clone();
        let (twin_slot2, party_slot2) = (twin_slot.clone(), party_slot.clone());
        env.load(
            async move { app.sonic.company(&app, year, &artists).await },
            move |company| {
                let Some(company) = company else { return };
                if let Some(ref twin) = company.twin {
                    twin_slot2.append(&audio_twin(&e, twin));
                }
                if let Some(party) = Party::make(&recap2, &company) {
                    for widget in wrapped_party(&party) {
                        party_slot2.append(&widget);
                    }
                }
            },
        );
    }
}

/// Spotify's Audio Twin: the listener whose year was most like yours, on ListenBrainz, and a
/// song of theirs you have never played.
fn audio_twin(env: &Env, twin: &Listener) -> adw::PreferencesGroup {
    let mut facts: Vec<String> =
        vec!["The listener on ListenBrainz whose year sounded most like yours.".to_string()];
    if !twin.shared.is_empty() {
        let names: Vec<String> = twin.shared.iter().take(3).map(|s| s.name.clone()).collect();
        facts.push(format!("You both played {}.", recap::list(&names)));
    }
    if let Some(day) = &twin.weekday {
        facts.push(format!("Listens most on {day}s."));
    }
    if let Some(all) = twin.all_time {
        facts.push(format!("{} listens logged in all.", grouped(all)));
    }
    let group = adw::PreferencesGroup::new();
    group.set_title("Your Audio Twin");
    let row = stats::action_row(&twin.alias, Some(&facts.join(" ")));
    row.set_subtitle_lines(4);
    group.add(&row);
    if let Some(gift) = &twin.gift {
        let row = stats::action_row(
            &format!("A gift from your twin: {}", gift.title),
            Some(&format!(
                "{} · {}",
                gift.artist,
                if gift.in_library {
                    "in your library, never played"
                } else {
                    "not in your library"
                }
            )),
        );
        if let Some(id) = &gift.song_id {
            let (e2, id2) = (env.clone(), id.clone());
            let play = components::icon_button(
                "media-playback-start-symbolic",
                &["flat", "circular"],
                &format!("Play {}", gift.title),
                move || {
                    let (e3, id3) = (e2.clone(), id2.clone());
                    let client = e3.client();
                    let e4 = e3.clone();
                    e3.load(async move { client.song(&id3).await.ok() }, move |found| {
                        if let Some(song) = found {
                            e4.play(vec![song], 0, "From your Audio Twin", false);
                        } else {
                            e4.toast("Couldn't reach the server for that song");
                        }
                    });
                },
            );
            play.set_valign(gtk::Align::Center);
            row.add_suffix(&play);
        }
        group.add(&row);
    }
    group
}

/// Spotify's Wrapped Party, with the listeners most like you on ListenBrainz for guests:
/// the year side by side, the awards and the quiz.
fn wrapped_party(party: &Party) -> Vec<gtk::Widget> {
    let guests = adw::PreferencesGroup::new();
    guests.set_title("Your Wrapped Party");
    guests.set_description(Some("You and the listeners most like you on ListenBrainz."));
    for guest in &party.guests {
        let row = stats::action_row(
            &guest.name,
            Some(&format!(
                "{} artists · most of all {}",
                grouped(guest.artists),
                guest.top_artist
            )),
        );
        stats::suffix(
            &row,
            &format!("{} plays", grouped(guest.listens)),
            &[if guest.is_you { "accent" } else { "dim" }],
        );
        guests.add(&row);
    }
    let awards = adw::PreferencesGroup::new();
    awards.set_title("Party Awards");
    for award in &party.awards {
        let row = stats::action_row(&award.title, Some(&award.why));
        stats::suffix(&row, &award.winner, &["accent"]);
        awards.add(&row);
    }
    let mut widgets: Vec<gtk::Widget> = vec![guests.upcast(), awards.upcast()];
    if let Some(quiz) = &party.quiz {
        let group = adw::PreferencesGroup::new();
        group.set_title("Party Quiz");
        group.set_description(Some(&quiz.question));
        let answer = stats::action_row("", Some(&quiz.reveal));
        answer.set_subtitle_lines(2);
        let options = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let choices = stats::action_row("Who was it?", None);
        choices.add_suffix(&options);
        let answer_index = quiz.answer;
        for (index, option) in quiz.options.iter().enumerate() {
            let (g, a, c, picked) = (group.clone(), answer.clone(), choices.clone(), index);
            let button = components::button(option, &["pill"], move || {
                a.set_title(if picked == answer_index {
                    "Right!"
                } else {
                    "Not quite"
                });
                g.remove(&c);
                g.add(&a);
            });
            button.set_valign(gtk::Align::Center);
            options.append(&button);
        }
        group.add(&choices);
        widgets.push(group.upcast());
    }
    widgets
}

/// The year's top songs, as songs to play: each fetched by the id of the copy last
/// played, in the recap's order. (Swift: `AppState.playRecap`.)
fn play_recap(env: &Env, year: i32) {
    let e = env.clone();
    let ec = e.clone();
    let history = env.app.history.clone();
    e.load(
        async move {
            tokio::task::spawn_blocking(move || {
                history.wait_loaded();
                let plays = history.plays();
                let recap = recap::make(&plays, year, 50, &[], None);
                recap
                    .top_songs
                    .iter()
                    .filter_map(|e| e.song_id.clone())
                    .collect::<Vec<String>>()
            })
            .await
            .ok()
        },
        move |ids| {
            let ids = ids.unwrap_or_default();
            if ids.is_empty() {
                ec.toast("Couldn't reach the server for those songs");
                return;
            }
            let client = ec.client();
            let (e2, source) = (ec.clone(), format!("Your {year}"));
            ec.load(
                async move {
                    let found = futures::future::join_all(ids.iter().map(|id| {
                        let client = client.clone_for_tasks();
                        let id = id.clone();
                        async move { client.song(&id).await.ok() }
                    }))
                    .await;
                    found.into_iter().flatten().collect::<Vec<Song>>()
                },
                move |songs| {
                    if songs.is_empty() {
                        e2.toast("Couldn't reach the server for those songs");
                    } else {
                        e2.play(songs, 0, &source, false);
                    }
                },
            );
        },
    );
}

/// When a song was first played, as its line says it: "found May 2024", or a day this year.
fn found_line(entry: &Entry, recap: &Recap) -> Option<String> {
    let first = entry.first_played?;
    let d = stats::local(first);
    if d.year() == recap.year {
        // A log that starts this year cannot say it was found then.
        recap.time_machine.as_ref()?;
        Some(format!("found {}", d.format("%B %-e")))
    } else {
        Some(format!("found {}", d.format("%B %Y")))
    }
}

fn artwork_prefix(env: &Env, cover: Option<&str>, name: &str, row: &adw::ActionRow) {
    let artwork = ArtworkView::new(Some(40), Shape::Thumb);
    artwork.show(env, cover, Size::Thumb, name);
    row.add_prefix(&artwork.root);
}

/// One of the top five artists as a trading card: how the year was spent with them, and
/// the one thing that set them apart. The last line is filled in when the service says
/// where you stand among their listeners.
fn trading_card(env: &Env, card: &recap::ArtistCard, year: i32) -> (gtk::Widget, gtk::Label) {
    let artwork = ArtworkView::new(Some(150), Shape::Card);
    artwork.show(env, card.cover_art.as_deref(), Size::Full, &card.name);
    // Held to a card's width, the words wrapping inside it: a wrapping label asks for its
    // whole text's width, and the cards took half the page each.
    let line = |text: &str, classes: &[&str], lines: i32| {
        let l = components::label(text, classes);
        l.set_wrap(true);
        l.set_max_width_chars(1);
        l.set_lines(lines);
        l.set_xalign(0.0);
        l
    };
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 6);
    box_.add_css_class("trading-card");
    box_.set_size_request(182, -1);
    box_.append(&line(
        &format!("#{} · {year}", card.rank),
        &["caption", "dim"],
        3,
    ));
    artwork.root.set_halign(gtk::Align::Center);
    box_.append(&artwork.root);
    box_.append(&line(&card.name, &["title-3"], 2));
    box_.append(&line(
        &format!(
            "{} minutes · {} plays",
            grouped(card.minutes),
            grouped(card.plays)
        ),
        &["caption"],
        3,
    ));
    box_.append(&line(
        &format!(
            "{} songs · {}% of your year",
            grouped(card.songs),
            (card.share * 100.0).round() as i64
        ),
        &["caption", "dim"],
        3,
    ));
    if let Some(song) = &card.top_song {
        box_.append(&line(&format!("Top song: {song}"), &["caption"], 2));
    }
    box_.append(&line(&card.standout, &["caption", "accent"], 3));
    // Filled in when the service says where you stand among their listeners.
    let fan = line("", &["caption"], 3);
    fan.set_visible(false);
    box_.append(&fan);
    (box_.upcast(), fan)
}

/// Spotify's Listening Age, with last year's to guess against first when there is one.
fn listening_age(env: &Env, age: &recap::ListeningAge) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_title("Listening Age");
    let answer = stats::action_row(
        &age.age.to_string(),
        Some(&format!(
            "Mostly music from {}. {}",
            age.era_name(),
            age.change_line().unwrap_or_else(|| format!("Most of what you played came out around {}, the music people tend to love at eighteen.", age.era))
        )),
    );
    answer.set_subtitle_lines(3);
    if let (Some(last), Some(change)) = (age.last_year_age, age.change()) {
        let question = stats::action_row(
            &format!("Last year you were {last}"),
            Some("Older or younger this year?"),
        );
        let age_value = age.age;
        let guess = |title: &str, picked: recap::AgeChange| {
            let (g, a, q) = (group.clone(), answer.clone(), question.clone());
            let button = components::button(title, &["pill"], move || {
                g.remove(&q);
                a.set_title(&format!(
                    "{age_value}: {}",
                    if picked == change {
                        "you called it"
                    } else {
                        "not quite"
                    }
                ));
                g.add(&a);
            });
            button.set_valign(gtk::Align::Center);
            button
        };
        let options = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        options.append(&guess("Younger", recap::AgeChange::Younger));
        options.append(&guess("Same", recap::AgeChange::Same));
        options.append(&guess("Older", recap::AgeChange::Older));
        question.add_suffix(&options);
        group.add(&question);
    } else {
        group.add(&answer);
    }
    group.upcast()
}
