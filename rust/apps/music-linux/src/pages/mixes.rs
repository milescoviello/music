//! Daily mixes and stations: Made for You's cards, a mix's own page, every station.
//! (Swift: `MixPages`.)

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita::prelude::*;
use music_engine::daily_mixes::{DailyMixes, Mix};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, CARD_SIDE, ellipsized, shelf};
use crate::env::{Destination, Env};

/// Made for You on Home: a card per mix, more built as the end scrolls into view.
pub fn shelf_widget(env: &Env) -> Option<gtk::Widget> {
    let app = &env.app;
    let mixes = app.mixes.mixes();
    if mixes.is_empty() {
        if !app.mixes.is_building() {
            return None;
        }
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.append(&components::label("Made for You", &["shelf-title"]));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(16, 16);
        spinner.start();
        row.append(&spinner);
        row.append(&components::label("Building today's mixes…", &["caption", "dim"]));
        column.append(&row);
        return Some(column.upcast());
    }
    let mut cards: Vec<gtk::Widget> = mixes.iter().map(|m| card(env, m)).collect();
    if app.mixes.can_load_more() {
        // Still until it is loading: a spinner here spun for as long as Home was open, which
        // kept the whole window redrawing every frame.
        let more: gtk::Widget = if app.mixes.is_building() {
            let s = gtk::Spinner::new();
            s.set_size_request(24, 24);
            s.start();
            s.upcast()
        } else {
            let i = gtk::Image::from_icon_name("view-more-horizontal-symbolic");
            i.set_pixel_size(24);
            i.set_opacity(0.4);
            i.upcast()
        };
        more.set_valign(gtk::Align::Center);
        more.set_margin_start(24);
        more.set_margin_end(24);
        let a = app.clone();
        components::on_scrolled_into_view(&more, move || DailyMixes::load_more(&a, a.scope.mix_scope()));
        cards.push(more);
    }
    let e = env.clone();
    Some(shelf(
        "Made for You",
        None,
        Some(Box::new(move || e.open(Destination::DailyMixes))),
        cards,
    ))
}

fn card(env: &Env, mix: &Mix) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&tile(env, &mix.covers(), CARD_SIDE));
    column.append(&ellipsized(&mix.title, &["card-title"]));
    column.append(&ellipsized(&mix.subtitle, &["card-subtitle"]));
    column.set_size_request(CARD_SIDE, -1);
    let b = gtk::Button::new();
    b.set_child(Some(&column));
    b.add_css_class("card-button");
    b.add_css_class("flat");
    let (e, id) = (env.clone(), mix.id.clone());
    b.connect_clicked(move |_| e.open(Destination::DailyMix(id.clone())));
    b.upcast()
}

/// Four covers in a square, or one when a mix has fewer albums than that.
pub fn tile(env: &Env, covers: &[String], side: i32) -> gtk::Widget {
    if covers.len() < 4 {
        let artwork = ArtworkView::new(Some(side), Shape::Card);
        artwork.show(env, covers.first().map(String::as_str), Size::for_side(side), "");
        return artwork.root.upcast();
    }
    let grid = gtk::Grid::new();
    for (index, cover) in covers.iter().take(4).enumerate() {
        let artwork = ArtworkView::new(Some(side / 2), Shape::Card);
        artwork.root.add_css_class("flat-corners");
        artwork.show(env, Some(cover), if side > 100 { Size::Card } else { Size::Thumb }, "");
        grid.attach(&artwork.root, (index % 2) as i32, (index / 2) as i32, 1, 1);
    }
    let bin = adw_bin(&grid);
    bin.add_css_class("artwork");
    bin.set_overflow(gtk::Overflow::Hidden);
    bin.set_size_request(side, side);
    bin.set_halign(gtk::Align::Center);
    bin.upcast()
}

fn adw_bin(child: &impl IsA<gtk::Widget>) -> libadwaita::Bin {
    let bin = libadwaita::Bin::new();
    libadwaita::prelude::BinExt::set_child(&bin, Some(child));
    bin
}

fn scope(env: &Env) -> music_core::cache::LibraryScope {
    env.app.scope.mix_scope()
}

/// Every mix, as rows: Made for You's See All.
pub fn list_page(env: &Env) -> crate::page::Page {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&list);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    let e = env.clone();
    let fill = std::rc::Rc::new(move |list: &gtk::ListBox| {
        list.remove_all();
        let mixes = e.app.mixes.mixes();
        let ids: Vec<String> = mixes.iter().map(|m| m.id.clone()).collect();
        for mix in &mixes {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.append(&tile(&e, &mix.covers(), 56));
            let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
            names.append(&ellipsized(&mix.title, &[]));
            names.append(&ellipsized(
                &format!("{} songs · {}", mix.songs.len(), mix.subtitle),
                &["caption", "dim"],
            ));
            names.set_valign(gtk::Align::Center);
            names.set_hexpand(true);
            row.append(&names);
            row.set_margin_start(12);
            row.set_margin_end(12);
            row.set_margin_top(6);
            row.set_margin_bottom(6);
            list.append(&row);
            if let Some(r) = list.last_child().and_then(|c| c.downcast::<gtk::ListBoxRow>().ok()) {
                r.set_activatable(true);
            }
        }
        if e.app.mixes.can_load_more() {
            let more = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            more.append(&components::spinner(16));
            more.append(&components::label("Building more…", &["caption", "dim"]));
            more.set_margin_top(12);
            more.set_margin_bottom(12);
            more.set_margin_start(12);
            more.set_margin_end(12);
            let e2 = e.clone();
            components::on_scrolled_into_view(&more, move || DailyMixes::load_more(&e2.app, scope(&e2)));
            list.append(&more);
        }
        if mixes.is_empty() && !e.app.mixes.is_building() {
            let status = crate::page::status(
                "starred-symbolic",
                "No Mixes Yet",
                Some("Play a few things and these build themselves."),
            );
            status.add_css_class("compact");
            list.set_placeholder(Some(&status));
        }
        let e3 = e.clone();
        let ids = std::rc::Rc::new(ids);
        list.connect_row_activated(move |_, row| {
            if let Some(id) = ids.get(row.index().max(0) as usize) {
                e3.open(Destination::DailyMix(id.clone()));
            }
        });
    });
    let f = fill.clone();
    let seen = std::cell::Cell::new(u64::MAX);
    env.hub.watch(&list, move |list, hub| {
        if seen.replace(hub.mixes) != hub.mixes {
            f(list);
        }
    });
    DailyMixes::load(&env.app, scope(env));
    let page = crate::page::make("Made for You", &body, crate::page::PageOptions::default());
    page.header.pack_end(&mix_scope_menu(env));
    page
}

/// Which library the mixes are made from, apart from the one browsed: both, or one.
/// (Swift: `MixScope.menuItem`.)
fn mix_scope_menu(env: &Env) -> gtk::MenuButton {
    let app = env.app.clone();
    let button = crate::menus::menu_button("folder-open-symbolic", &["flat"], "Mixes From", move || {
        let mut options = vec![("-1".to_string(), "Both Libraries".to_string())];
        options.extend(
            app.scope
                .folders()
                .into_iter()
                .map(|f| (f.id.to_string(), f.name.clone())),
        );
        let selected = app.settings.int(music_core::cache::MIXES_KEY).unwrap_or(-1).to_string();
        let app = app.clone();
        vec![vec![crate::menus::choice(
            "Mixes From",
            options,
            &selected,
            move |chosen| {
                let id: i64 = chosen.parse().unwrap_or(-1);
                app.settings.set(
                    music_core::cache::MIXES_KEY,
                    music_core::settings::Value::Integer(id.into()),
                );
                DailyMixes::load(&app, app.scope.mix_scope());
            },
        )]]
    });
    let app = env.app.clone();
    env.hub
        .watch(&button, move |b, _| b.set_visible(app.scope.is_switchable()));
    button
}

/// One mix: it keeps growing as you scroll to its end.
pub fn mix_page(env: &Env, id: &str) -> crate::page::Page {
    let slot = libadwaita::Bin::new();
    let title = env.app.mixes.mix(id).map(|m| m.title).unwrap_or_else(|| "Mix".into());
    let (e, id) = (env.clone(), id.to_string());
    let shown = std::cell::RefCell::new(None::<(usize, Option<bool>)>);
    env.hub.watch(&slot, move |slot, _| {
        let Some(mix) = e.app.mixes.mix(&id) else {
            slot.set_child(Some(&crate::page::status(
                "starred-symbolic",
                "Mix Not Available",
                Some("This mix has been replaced by today's."),
            )));
            return;
        };
        let key = (mix.songs.len(), mix.is_exhausted);
        if shown.borrow().as_ref() == Some(&key) {
            return;
        }
        *shown.borrow_mut() = Some(key);
        slot.set_child(Some(&mix_body(&e, &mix)));
    });
    crate::page::make(
        &title,
        &slot,
        crate::page::PageOptions {
            heading: false,
            ..Default::default()
        },
    )
}

fn mix_body(env: &Env, mix: &Mix) -> gtk::Box {
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    header.append(&tile(env, &mix.covers(), 200));
    let side = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let title = components::label(&mix.title, &["page-title"]);
    title.set_wrap(true);
    side.append(&title);
    let detail = components::label(&format!("{} songs · {}", mix.songs.len(), mix.subtitle), &["dim"]);
    detail.set_wrap(true);
    side.append(&detail);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let (e, songs, name) = (env.clone(), mix.songs.clone(), mix.title.clone());
    buttons.append(&crate::pages::album::pill(
        "Play",
        "media-playback-start-symbolic",
        &["suggested-action", "pill"],
        move || e.play(songs.clone(), 0, &name, false),
    ));
    let (e, songs, name) = (env.clone(), mix.songs.clone(), mix.title.clone());
    buttons.append(&crate::pages::album::pill(
        "Shuffle",
        "media-playlist-shuffle-symbolic",
        &["pill"],
        move || e.play(songs.clone(), 0, &name, true),
    ));
    let (e, songs, name, id) = (
        env.clone(),
        mix.songs.clone(),
        mix.title.clone(),
        format!("mix-{}", mix.id),
    );
    buttons.append(&crate::pages::album::pill(
        "Download",
        "folder-download-symbolic",
        &["pill"],
        move || {
            music_engine::downloads::DownloadCenter::download(
                &e.app,
                &songs,
                Some((&id, &name)),
                music_core::download_catalog::DownloadQuality::Original,
            )
        },
    ));
    buttons.set_margin_top(12);
    side.append(&buttons);
    side.set_valign(gtk::Align::End);
    side.set_hexpand(true);
    header.append(&side);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&header);
    body.append(&components::song_list(
        env,
        &mix.songs,
        &mix.title,
        components::RowStyle::Artwork,
        None,
    ));
    if mix.is_exhausted != Some(true) {
        let more = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        more.append(&components::spinner(16));
        more.append(&components::label("Adding more…", &["caption", "dim"]));
        let (e, title) = (env.clone(), mix.title.clone());
        components::on_scrolled_into_view(&more, move || DailyMixes::extend(&e.app, &title, scope(&e)));
        body.append(&more);
    }
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    body
}

/// Every station: the core two, the moods (with the sonic service), the decades the library
/// has, and its biggest genres.
pub fn stations_page(env: &Env) -> crate::page::Page {
    use music_engine::stations::Station;
    let owned = env.clone();
    let row = move |station: Station| -> libadwaita::ActionRow {
        let env = &owned;
        let row = libadwaita::ActionRow::new();
        row.set_title(&gtk::glib::markup_escape_text(&station.title()));
        row.set_subtitle(&gtk::glib::markup_escape_text(&station.subtitle()));
        row.add_prefix(&gtk::Image::from_icon_name(crate::icons::named(station.symbol())));
        row.set_activatable(true);
        let spinner = components::spinner(16);
        spinner.set_visible(false);
        row.add_suffix(&spinner);
        let (app, s) = (env.app.clone(), station.clone());
        env.hub.watch(&spinner, move |sp, _| {
            sp.set_visible(app.stations.starting().as_ref() == Some(&s))
        });
        let (app, s) = (env.app.clone(), station.clone());
        row.connect_activated(move |_| crate::actions::station_play(&app, s.clone()));
        row
    };
    let group = |title: &str| {
        let g = libadwaita::PreferencesGroup::new();
        g.set_title(title);
        g
    };
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let core = group("Stations");
    for station in music_engine::station_service::CORE {
        core.add(&row(station));
    }
    body.append(&core);
    let moods = group("Moods");
    for tag in Station::MOOD_TAGS {
        moods.add(&row(Station::mood(tag)));
    }
    moods.set_visible(env.app.sonic.is_available());
    body.append(&moods);
    let decades = group("Decades");
    let genres = group("Genres");
    decades.set_visible(false);
    genres.set_visible(false);
    body.append(&decades);
    body.append(&genres);
    let app = env.app.clone();
    let this_year = chrono::Datelike::year(&chrono::Local::now()) as i64;
    let candidates: Vec<i64> = (0..)
        .map(|i| music_engine::autoplay::rules::decade_start(this_year) - 10 * i)
        .take_while(|y| *y >= 1920)
        .collect();
    let c = candidates.clone();
    let (d, g, rowf) = (decades.clone(), genres.clone(), std::rc::Rc::new(row));
    env.load(
        async move {
            let client = app.client.read().unwrap().clone_for_tasks();
            let scope = app.library_scope();
            let found = futures::future::join_all(c.iter().map(|start| {
                let (client, scope, start) = (client.clone_for_tasks(), scope.clone(), *start);
                async move {
                    (
                        start,
                        client
                            .albums_by_year(start, start + 9, 1, 0, &scope)
                            .await
                            .map(|a| !a.is_empty())
                            .unwrap_or(false),
                    )
                }
            }))
            .await;
            let all = client.genres(&scope).await.unwrap_or_default();
            (found, all)
        },
        move |(found, mut all)| {
            let present: std::collections::HashSet<i64> = found.into_iter().filter(|f| f.1).map(|f| f.0).collect();
            for start in candidates.iter().filter(|s| present.contains(s)) {
                d.add(&rowf(Station::decade(*start)));
            }
            d.set_visible(!present.is_empty());
            all.sort_by(|a, b| b.song_count.unwrap_or(0).cmp(&a.song_count.unwrap_or(0)));
            for genre in all.iter().take(16) {
                g.add(&rowf(Station::genre(&genre.value)));
            }
            g.set_visible(!all.is_empty());
        },
    );
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    crate::page::make("Stations", &body, crate::page::PageOptions::default())
}

/// Sonic Adventure: from the song, to another found by search, through what each end is
/// related to.
pub fn adventure_page(env: &Env, start: &music_core::models::Song) -> crate::page::Page {
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Where to?"));
    entry.set_search_delay(250);
    let from = components::SongRowView::new(env, components::RowStyle::Artwork);
    from.bind(start, None, None, None);
    let from_list = gtk::ListBox::new();
    from_list.add_css_class("boxed-list");
    from_list.set_selection_mode(gtk::SelectionMode::None);
    from_list.append(&from.root);
    let results = gtk::ListBox::new();
    results.add_css_class("boxed-list");
    results.set_selection_mode(gtk::SelectionMode::None);
    let building = std::rc::Rc::new(std::cell::Cell::new(false));
    let generation = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let (e, r, start_song) = (env.clone(), results.clone(), start.clone());
    entry.connect_search_changed(move |entry| {
        let text = entry.text().trim().to_string();
        r.remove_all();
        let g = generation.get() + 1;
        generation.set(g);
        if text.is_empty() {
            return;
        }
        let app = e.app.clone();
        let (e, r, start_song, generation, building) = (
            e.clone(),
            r.clone(),
            start_song.clone(),
            generation.clone(),
            building.clone(),
        );
        e.clone().load(
            async move {
                let client = app.client.read().unwrap().clone_for_tasks();
                client
                    .search_in(&text, 0, 0, 30, &app.library_scope())
                    .await
                    .ok()
                    .map(|f| f.song.unwrap_or_default())
                    .unwrap_or_default()
            },
            move |songs| {
                if generation.get() != g {
                    return;
                }
                r.remove_all();
                for song in songs.into_iter().filter(|s| s.id != start_song.id) {
                    let row = components::SongRowView::new(&e, components::RowStyle::Artwork);
                    row.bind(&song, None, None, None);
                    let spinner = components::spinner(16);
                    spinner.set_visible(false);
                    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                    row.root.set_hexpand(true);
                    content.append(&row.root);
                    content.append(&spinner);
                    let click = gtk::GestureClick::new();
                    let (e, start_song, building) = (e.clone(), start_song.clone(), building.clone());
                    click.connect_released(move |g, _, _, _| {
                        g.set_state(gtk::EventSequenceState::Claimed);
                        if building.replace(true) {
                            return;
                        }
                        spinner.set_visible(true);
                        let app = e.app.clone();
                        let (from, to) = (start_song.clone(), song.clone());
                        let (e, building, spinner) = (e.clone(), building.clone(), spinner.clone());
                        e.clone().load(
                            async move {
                                music_engine::station_service::StationService::play_adventure(&app, from, to).await
                            },
                            move |_| {
                                building.set(false);
                                spinner.set_visible(false);
                                e.go_back();
                            },
                        );
                    });
                    content.add_controller(click);
                    r.append(&content);
                }
            },
        );
    });
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&components::label("From", &["heading"]));
    body.append(&from_list);
    let note = components::label(
        "Plexamp walks a map of how tracks sound. Navidrome has no such map, so the way is found through what your server considers related to each end: tracks near the start, then near both, then near the destination.",
        &["caption", "dim"],
    );
    note.set_wrap(true);
    body.append(&note);
    body.append(&components::label("To", &["heading"]));
    body.append(&entry);
    body.append(&results);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    let e2 = entry.clone();
    entry.connect_map(move |_| {
        e2.grab_focus();
    });
    crate::page::make("Sonic Adventure", &body, crate::page::PageOptions::default())
}
