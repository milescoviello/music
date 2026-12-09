//! Home: Jump Back In, the day's mixes, stations, and shelves of the library, in the order
//! and with the shelves the user chose. (Swift: `HomePage`, `HomeTiles`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_engine::home::{HomeHub, HomeLayout, HomeModel};
use music_engine::recent_plays::PlayOrigin;
use music_engine::station_service::{self, StationService};
use music_engine::stations::Station;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, CARD_SIDE, RowStyle, album_card, ellipsized, label, shelf, song_list, tile_grid};
use crate::env::{Destination, Env};
use crate::menus;
use crate::page::{self, Page, PageOptions};

struct State {
    env: Env,
    model: RefCell<HomeModel>,
    shelves: gtk::Box,
    rebuild_pending: Cell<bool>,
    loading: Cell<u64>,
}

pub fn make(env: &Env) -> Page {
    let shelves = gtk::Box::new(gtk::Orientation::Vertical, 28);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&shelves);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    let state = Rc::new(State {
        env: env.clone(),
        model: RefCell::new(HomeModel::default()),
        shelves,
        rebuild_pending: Cell::new(false),
        loading: Cell::new(0),
    });
    crate::reactive::keep(&body, state.clone());

    // Loaded again when the library changes or the server comes back; built again when what
    // the shelves show changes.
    let last = Rc::new(RefCell::new((u64::MAX, u64::MAX)));
    let s = state.clone();
    env.hub.watch(&body, move |_, hub| {
        let key = (hub.scope, hub.server_returns);
        if *last.borrow() != key {
            *last.borrow_mut() = key;
            load(&s);
            music_engine::daily_mixes::DailyMixes::load(&s.env.app, s.env.app.scope.mix_scope());
        }
        schedule_rebuild(&s);
    });
    let page = page::make(
        "Home",
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: true,
            tag: Some("home".into()),
        },
    );

    let s = state.clone();
    let gear = menus::menu_button("emblem-system-symbolic", &["flat"], "", move || {
        let (a, b, c) = (s.clone(), s.clone(), s.clone());
        vec![vec![
            menus::action("Edit Home…", move || edit_layout(&a)),
            menus::action("Refresh", move || load(&b)),
            menus::action("Settings", move || c.env.open(Destination::Settings)),
        ]]
    });
    page.header.pack_end(&gear);
    page.header.pack_end(&scope_menu(env));
    let e = env.clone();
    let shuffle = components::icon_button(
        "media-playlist-shuffle-symbolic",
        &["flat"],
        "Shuffle Library",
        move || StationService::play(&e.app, Station::Library),
    );
    page.header.pack_end(&shuffle);
    page
}

/// The library being browsed, when the server has more than one. (Swift: `ScopeMenu`.)
pub fn scope_menu(env: &Env) -> gtk::MenuButton {
    let app = env.app.clone();
    let button = menus::menu_button("folder-open-symbolic", &["flat"], "Library", move || {
        let options: Vec<(String, String)> = app
            .scope
            .options()
            .iter()
            .map(|o| (o.cache_key(), o.short_name()))
            .collect();
        let selected = app.library_scope().cache_key();
        let app = app.clone();
        vec![vec![menus::choice("Library", options, &selected, move |key| {
            if let Some(option) = app.scope.options().into_iter().find(|o| o.cache_key() == key) {
                app.set_library_scope(&option);
            }
        })]]
    });
    let app = env.app.clone();
    env.hub
        .watch(&button, move |b, _| b.set_visible(app.scope.is_switchable()));
    button
}

fn load(state: &Rc<State>) {
    let ticket = state.loading.get() + 1;
    state.loading.set(ticket);
    let app = state.env.app.clone();
    let scope = app.library_scope();
    let (tx, rx) = async_channel::unbounded::<HomeModel>();
    let a = app.clone();
    app.runtime.spawn(async move {
        HomeModel::load(&a, &scope, |m| {
            let _ = tx.send_blocking(m.clone());
        })
        .await;
    });
    let weak = Rc::downgrade(state);
    glib::spawn_future_local(async move {
        while let Ok(model) = rx.recv().await {
            let Some(state) = weak.upgrade() else { return };
            if state.loading.get() != ticket {
                return;
            }
            *state.model.borrow_mut() = model;
            schedule_rebuild(&state);
        }
    });
}

/// Built again 200 ms after the last change: a load's steps and the hub's changes arrive
/// together, and one rebuild serves them all.
fn schedule_rebuild(state: &Rc<State>) {
    if state.rebuild_pending.replace(true) {
        return;
    }
    let weak = Rc::downgrade(state);
    glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
        if let Some(state) = weak.upgrade() {
            state.rebuild_pending.set(false);
            rebuild(&state);
        }
    });
}

fn rebuild(state: &Rc<State>) {
    let env = &state.env;
    let shelves = &state.shelves;
    while let Some(child) = shelves.first_child() {
        shelves.remove(&child);
    }
    let model = state.model.borrow().clone();
    let mixes_empty = env.app.mixes.mixes().is_empty();
    if let Some(here) = on_this_device(env) {
        shelves.append(&here);
        if model.is_empty() && mixes_empty {
            return;
        }
    }
    if model.is_empty() && model.has_loaded && mixes_empty {
        let again = state.clone();
        let retry = components::button("Try Again", &["pill"], move || load(&again));
        retry.set_halign(gtk::Align::Center);
        let status = adw::StatusPage::new();
        status.set_icon_name(Some("go-home-symbolic"));
        status.set_title("Nothing to Show");
        status.set_description(Some("Couldn't reach the server, or the library is empty."));
        status.set_child(Some(&retry));
        shelves.append(&status);
        return;
    }
    let layout = HomeLayout::load(&env.app);
    let hubs = layout.visible();
    if hubs.contains(&HomeHub::RecentPlays) {
        let origins = env.app.recent_plays.lock().unwrap().origins.clone();
        if let Some(tiles) = jump_back_in(env, &origins) {
            shelves.append(&tiles);
        }
    }
    for hub in hubs.into_iter().filter(|h| *h != HomeHub::RecentPlays) {
        if let Some(widget) = shelf_for(env, hub, &model) {
            shelves.append(&widget);
        }
    }
}

fn shelf_for(env: &Env, hub: HomeHub, model: &HomeModel) -> Option<gtk::Widget> {
    let app = &env.app;
    match hub {
        // TODO(daily mixes): the shelf appears once that service is in.
        HomeHub::MadeForYou => crate::pages::mixes::shelf_widget(env),
        HomeHub::NewReleases => {
            env.app.radar.load(&env.app);
            new_releases(env)
        }
        HomeHub::Shows => {
            env.app.shows.load(&env.app);
            shows_near_you(env)
        }
        HomeHub::RecentPlays => {
            let origins = app.recent_plays.lock().unwrap().origins.clone();
            if origins.is_empty() {
                return None;
            }
            Some(shelf(
                "Recent Plays",
                None,
                None,
                origins.iter().map(|o| recent_play(env, o)).collect(),
            ))
        }
        HomeHub::Stations => Some(stations(env)),
        HomeHub::RecentlyPlayed => albums(
            env,
            "Recently Played",
            &model.recently_played,
            Destination::Albums("recent".into()),
        ),
        HomeHub::RecentlyAdded => albums(
            env,
            "Recently Added",
            &model.recently_added,
            Destination::Albums("newest".into()),
        ),
        HomeHub::MostPlayed => albums(
            env,
            "Most Played",
            &model.most_played,
            Destination::Albums("frequent".into()),
        ),
        HomeHub::MoreInGenre => {
            let (name, list) = model.more_in_genre.as_ref()?;
            albums(env, &format!("More in {name}"), list, Destination::Genre(name.clone()))
        }
        HomeHub::BestOfLastYear => {
            let title = format!("Best of {}", music_engine::home::last_year());
            albums(
                env,
                &title,
                &model.best_of_last_year,
                Destination::AlbumCollection {
                    title: title.clone(),
                    albums: model.best_of_last_year.clone(),
                },
            )
        }
        HomeHub::Favourites => {
            if model.favorite_songs.is_empty() {
                return None;
            }
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            let e = env.clone();
            column.append(&header("Favourites", move || e.open(Destination::Favorites)));
            column.append(&song_list(
                env,
                &model.favorite_songs,
                "Favourites",
                RowStyle::Artwork,
                None,
            ));
            Some(column.upcast())
        }
        HomeHub::ForgottenFavourites => {
            let songs = model.forgotten.remaining(app, 3);
            if songs.is_empty() {
                return None;
            }
            let last_played = model.forgotten.last_played.clone();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            let e = env.clone();
            column.append(&header("Forgotten Favourites", move || e.open(Destination::Favorites)));
            let trailing =
                move |song: &music_core::models::Song| Some(last_played_text(last_played.get(&song.id).copied()));
            column.append(&song_list(
                env,
                &songs,
                "Forgotten Favourites",
                RowStyle::Artwork,
                Some(&trailing),
            ));
            Some(column.upcast())
        }
        HomeHub::OnThisDay => {
            if model.on_this_day.is_empty() {
                return None;
            }
            let cards = model
                .on_this_day
                .iter()
                .map(|(album, years)| {
                    let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
                    card.append(&album_card(env, album, CARD_SIDE));
                    let when = if *years == 1 {
                        "1 year ago today".to_string()
                    } else {
                        format!("{years} years ago today")
                    };
                    let l = ellipsized(&when, &["caption", "accent"]);
                    l.set_margin_start(6);
                    l.set_margin_end(6);
                    card.append(&l);
                    card.upcast()
                })
                .collect();
            Some(shelf("On This Day", None, None, cards))
        }
    }
}

/// New releases by the artists actually played, that the library does not have yet,
/// from the service's radar; one tap gets one, lossless, from Soulseek.
/// (Swift: `ReleaseShelf`.)
fn new_releases(env: &Env) -> Option<gtk::Widget> {
    let items = env.app.radar.items();
    if items.is_empty() {
        return None;
    }
    Some(shelf(
        "New Releases",
        None,
        None,
        items.iter().map(|item| release_card(env, item)).collect(),
    ))
}

fn release_card(env: &Env, item: &music_core::sonic::RadarItem) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(CARD_SIDE), Shape::Card);
    match &item.cover_path {
        Some(path) => {
            let app = env.app.clone();
            let path = path.clone();
            artwork.show_remote(env, &item.title, async move {
                app.sonic.radar_cover(&app, &path).await.ok().flatten()
            });
        }
        None => artwork.show(env, item.cover.as_deref(), Size::Card, &item.title),
    }
    let detail = if env.app.radar.is_requested(&item.id) {
        "Requested".to_string()
    } else {
        music_engine::discovery::ReleaseRadar::detail(item)
    };
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&artwork.root);
    let title = ellipsized(&item.title, &["card-title"]);
    title.set_hexpand(true);
    column.append(&title);
    column.append(&ellipsized(&item.artist, &["card-subtitle"]));
    column.append(&ellipsized(&detail, &[if item.upcoming { "accent" } else { "dim" }]));
    column.set_size_request(CARD_SIDE, -1);
    column.set_halign(gtk::Align::Center);
    let (e, item) = (env.clone(), item.clone());
    let button = gtk::Button::new();
    button.set_child(Some(&column));
    button.add_css_class("card-button");
    button.add_css_class("flat");
    button.connect_clicked(move |_| ask(&e, &item));
    button.upcast()
}

/// What tapping a release says: a "Get It" question while music can be got, the offer
/// as a toast otherwise. (Swift: `ReleaseShelf.ask`.)
fn ask(env: &Env, item: &music_core::sonic::RadarItem) {
    let item = item.clone();
    let (e, app) = (env.clone(), env.app.clone());
    let e2 = e.clone();
    e.load(
        async move {
            app.grab.refresh_availability(&app, false).await;
            app.grab.is_available()
        },
        move |can| {
            if !can || item.upcoming {
                e2.toast(&music_engine::discovery::ReleaseRadar::offer(&item, can));
                return;
            }
            let (e3, item2) = (e2.clone(), item.clone());
            crate::dialogs::alert(
                &format!("“{}” by {}", item2.title, item2.artist),
                Some(&music_engine::discovery::ReleaseRadar::offer(&item2, true)),
                &[
                    ("cancel", "Cancel", adw::ResponseAppearance::Default),
                    ("request", "Get It", adw::ResponseAppearance::Suggested),
                ],
                None,
                None,
                move |response| {
                    if response != "request" {
                        return;
                    }
                    let (e4, item3) = (e3.clone(), item2.clone());
                    let title = item3.title.clone();
                    let (e5, e6) = (e4.clone(), e4.clone());
                    let app = e5.app.clone();
                    e5.load(async move { app.radar.request(&app, &item3).await }, move |sent| {
                        let text = if sent {
                            format!("Getting “{title}”")
                        } else {
                            "Couldn't ask for it".to_string()
                        };
                        e6.toast(&text);
                    });
                },
            );
        },
    );
}

/// Concerts coming up near home by the artists played most, from the service's
/// Ticketmaster key. A card opens the ticket page in the browser.
/// (Swift: `ShowsShelf`.)
fn shows_near_you(env: &Env) -> Option<gtk::Widget> {
    let items = env.app.shows.items();
    if items.is_empty() {
        return None;
    }
    Some(shelf(
        "Shows Near You",
        None,
        None,
        items.iter().map(|show| show_card(env, show)).collect(),
    ))
}

fn show_card(env: &Env, show: &music_core::sonic::Show) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(CARD_SIDE), Shape::Card);
    if let Some(image) = &show.image {
        let url = image.clone();
        artwork.show_remote(env, &show.artist, async move {
            let bytes = reqwest::Client::new().get(&url).send().await.ok()?.bytes().await.ok()?;
            Some(bytes.to_vec())
        });
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&artwork.root);
    let title = ellipsized(&show.artist, &["card-title"]);
    title.set_hexpand(true);
    column.append(&title);
    column.append(&ellipsized(
        &music_engine::discovery::Shows::when(show),
        &["card-subtitle", "accent"],
    ));
    column.append(&ellipsized(
        &music_engine::discovery::Shows::place(show),
        &["caption", "dim"],
    ));
    column.set_size_request(CARD_SIDE, -1);
    column.set_halign(gtk::Align::Center);
    let url = show.url.clone();
    let button = gtk::Button::new();
    button.set_child(Some(&column));
    button.add_css_class("card-button");
    button.add_css_class("flat");
    button.set_tooltip_text(Some(&show.name));
    button.connect_clicked(move |_| {
        let _ = gtk::gio::AppInfo::launch_default_for_uri(&url, None::<&gtk::gio::AppLaunchContext>);
    });
    button.upcast()
}

fn header(title: &str, more: impl Fn() + 'static) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let l = label(title, &["shelf-title"]);
    l.set_hexpand(true);
    row.append(&l);
    row.append(&components::button("See All", &["flat"], more));
    row.upcast()
}

fn albums(env: &Env, title: &str, albums: &[music_core::models::Album], more: Destination) -> Option<gtk::Widget> {
    if albums.is_empty() {
        return None;
    }
    let e = env.clone();
    Some(shelf(
        title,
        None,
        Some(Box::new(move || e.open(more.clone()))),
        albums.iter().map(|a| album_card(env, a, CARD_SIDE)).collect(),
    ))
}

/// "3 weeks ago", "Never" -- as Foundation's relative formatter says it.
pub fn last_played_text(at: Option<f64>) -> String {
    let Some(at) = at else { return "Never".into() };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let seconds = (now - at).max(0.0);
    let (count, unit) = if seconds < 60.0 {
        return "now".into();
    } else if seconds < 3600.0 {
        ((seconds / 60.0) as i64, "minute")
    } else if seconds < 86_400.0 {
        ((seconds / 3600.0) as i64, "hour")
    } else if seconds < 7.0 * 86_400.0 {
        ((seconds / 86_400.0) as i64, "day")
    } else if seconds < 30.0 * 86_400.0 {
        ((seconds / (7.0 * 86_400.0)) as i64, "week")
    } else if seconds < 365.0 * 86_400.0 {
        ((seconds / (30.0 * 86_400.0)) as i64, "month")
    } else {
        ((seconds / (365.0 * 86_400.0)) as i64, "year")
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

// MARK: Tiles (Swift: `HomeTiles`)

fn jump_back_in(env: &Env, origins: &[PlayOrigin]) -> Option<gtk::Widget> {
    let shown: Vec<&PlayOrigin> = origins.iter().take(8).collect();
    if shown.is_empty() {
        return None;
    }
    let grid = tile_grid(shown.iter().map(|o| tile(env, o)).collect(), 230, 4);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.append(&label("Jump Back In", &["shelf-title"]));
    column.append(&grid);
    Some(column.upcast())
}

fn tile(env: &Env, origin: &PlayOrigin) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(56), Shape::Thumb);
    artwork.show(env, origin.cover_art(), Size::Thumb, &origin.title());
    let title = ellipsized(&origin.title(), &["tile-title"]);
    title.set_hexpand(true);
    let subtitle = ellipsized(&origin.subtitle(), &["tile-subtitle"]);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 1);
    names.append(&title);
    names.append(&subtitle);
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    content.append(&artwork.root);
    content.append(&names);
    content.set_margin_end(44);
    let open = gtk::Button::new();
    open.set_child(Some(&content));
    open.add_css_class("glass");
    open.add_css_class("jump-tile");
    let (e, o) = (env.clone(), origin.clone());
    open.connect_clicked(move |_| open_origin(&e, &o));
    let (e, o) = (env.clone(), origin.clone());
    let play = components::icon_button(
        "media-playback-start-symbolic",
        &["circular", "tile-play"],
        "Play",
        move || play_origin(&e, &o),
    );
    play.set_halign(gtk::Align::End);
    play.set_valign(gtk::Align::Center);
    play.set_margin_end(10);
    play.set_opacity(0.0);
    play.set_can_target(false);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&open));
    overlay.add_overlay(&play);
    let hover = gtk::EventControllerMotion::new();
    let p = play.clone();
    hover.connect_enter(move |_, _, _| {
        p.set_opacity(1.0);
        p.set_can_target(true);
    });
    let p = play.clone();
    hover.connect_leave(move |_| {
        p.set_opacity(0.0);
        p.set_can_target(false);
    });
    overlay.add_controller(hover);
    overlay.upcast()
}

fn recent_play(env: &Env, origin: &PlayOrigin) -> gtk::Widget {
    let card = components::AlbumCardView::new(env, 136);
    card.bind_text(&origin.title(), Some(&origin.subtitle()), origin.cover_art());
    let b = gtk::Button::new();
    b.set_child(Some(&card.root));
    b.add_css_class("card-button");
    b.add_css_class("flat");
    let (e, o) = (env.clone(), origin.clone());
    b.connect_clicked(move |_| open_origin(&e, &o));
    b.upcast()
}

fn open_origin(env: &Env, origin: &PlayOrigin) {
    match origin {
        PlayOrigin::Album {
            id,
            name,
            artist,
            cover_art,
        } => env.open(Destination::Album {
            id: id.clone(),
            name: name.clone(),
            artist: artist.clone(),
            cover_art: cover_art.clone(),
        }),
        PlayOrigin::Playlist { id, name, cover_art } => env.open(Destination::Playlist {
            id: id.clone(),
            name: name.clone(),
            cover_art: cover_art.clone(),
        }),
        PlayOrigin::Artist { id, name, cover_art } => env.open(Destination::Artist {
            id: id.clone(),
            name: name.clone(),
            cover_art: cover_art.clone(),
        }),
        PlayOrigin::Station { station, .. } => StationService::play(&env.app, station.clone()),
    }
}

fn play_origin(env: &Env, origin: &PlayOrigin) {
    let client = env.client();
    match origin.clone() {
        PlayOrigin::Album { id, name, .. } => {
            let e = env.clone();
            env.load(
                async move { client.album_detail(&id).await.ok().and_then(|d| d.song) },
                move |songs| {
                    if let Some(songs) = songs.filter(|s| !s.is_empty()) {
                        e.play(songs, 0, &name, false);
                    }
                },
            );
        }
        PlayOrigin::Playlist { id, name, .. } => {
            let e = env.clone();
            env.load(
                async move { client.playlist_detail(&id).await.ok().and_then(|d| d.entry) },
                move |songs| {
                    if let Some(songs) = songs.filter(|s| !s.is_empty()) {
                        e.play(songs, 0, &name, false);
                    }
                },
            );
        }
        PlayOrigin::Artist { id, name, .. } => {
            StationService::play(&env.app, Station::artist_mix(vec![id], vec![name]))
        }
        PlayOrigin::Station { station, .. } => StationService::play(&env.app, station),
    }
}

fn stations(env: &Env) -> gtk::Widget {
    let tiles: Vec<gtk::Widget> = station_service::CORE
        .iter()
        .map(|s| station_tile(env, s.clone()))
        .collect();
    let grid = tile_grid(tiles, 260, 3);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = label("Stations", &["shelf-title"]);
    title.set_hexpand(true);
    top.append(&title);
    let e = env.clone();
    top.append(&components::button("See All", &["flat", "see-all"], move || {
        e.open(Destination::Stations)
    }));
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.append(&top);
    column.append(&grid);
    column.upcast()
}

fn station_tile(env: &Env, station: Station) -> gtk::Widget {
    let symbol = gtk::Image::from_icon_name(crate::icons::named(station.symbol()));
    symbol.set_pixel_size(20);
    symbol.add_css_class("station-icon");
    symbol.set_valign(gtk::Align::Center);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 1);
    names.append(&ellipsized(&station.title(), &["tile-title"]));
    names.append(&ellipsized(&station.subtitle(), &["tile-subtitle"]));
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    let spinner = gtk::Spinner::new();
    spinner.set_size_request(16, 16);
    spinner.set_visible(false);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    content.append(&symbol);
    content.append(&names);
    content.append(&spinner);
    let button = gtk::Button::new();
    button.set_child(Some(&content));
    button.add_css_class("glass");
    button.add_css_class("station-tile");
    let (app, s): (Arc<_>, Station) = (env.app.clone(), station.clone());
    button.connect_clicked(move |_| StationService::play(&app, s.clone()));
    let app = env.app.clone();
    env.hub.watch(&spinner, move |sp, _| {
        let on = app.stations.starting().as_ref() == Some(&station);
        sp.set_visible(on);
        sp.set_spinning(on);
    });
    button.upcast()
}

// MARK: Edit Home

fn edit_layout(state: &Rc<State>) {
    let layout = Rc::new(RefCell::new(HomeLayout::load(&state.env.app)));
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let f = {
        let (list, layout, fill) = (list.clone(), layout.clone(), fill.clone());
        Rc::new(move || {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let order = layout.borrow().order.clone();
            for (index, hub) in order.iter().copied().enumerate() {
                let row = adw::SwitchRow::new();
                row.set_title(hub.title());
                row.set_active(layout.borrow().is_visible(hub));
                let l = layout.clone();
                row.connect_active_notify(move |r| l.borrow_mut().set_visible(r.is_active(), hub));
                let (l, fl) = (layout.clone(), fill.clone());
                let up = components::icon_button("go-up-symbolic", &["flat", "circular"], "", move || {
                    l.borrow_mut().move_item(index, index.saturating_sub(1));
                    if let Some(f) = fl.borrow().clone() {
                        f();
                    }
                });
                let (l, fl) = (layout.clone(), fill.clone());
                let down = components::icon_button("go-down-symbolic", &["flat", "circular"], "", move || {
                    l.borrow_mut().move_item(index, index + 2);
                    if let Some(f) = fl.borrow().clone() {
                        f();
                    }
                });
                up.set_sensitive(index > 0);
                down.set_sensitive(index + 1 < order.len());
                up.set_valign(gtk::Align::Center);
                down.set_valign(gtk::Align::Center);
                row.add_prefix(&up);
                row.add_prefix(&down);
                list.append(&row);
            }
        })
    };
    *fill.borrow_mut() = Some(f.clone());
    f();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&list);
    let note = label(
        "Shelves with nothing to show stay out of the way on their own.",
        &["caption", "dim"],
    );
    note.set_wrap(true);
    body.append(&note);
    let (l, ff) = (layout.clone(), f.clone());
    let reset = components::button("Reset to Default", &["pill"], move || {
        *l.borrow_mut() = HomeLayout::default();
        ff();
    });
    reset.set_halign(gtk::Align::Start);
    body.append(&reset);
    {
        let m = &body as &gtk::Box;
        m.set_margin_start(12);
        m.set_margin_end(12);
        m.set_margin_top(12);
        m.set_margin_bottom(12);
    }
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(520);
    clamp.set_child(Some(&body));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&clamp));
    scroller.set_vexpand(true);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroller));
    let dialog = adw::Dialog::new();
    dialog.set_title("Edit Home");
    dialog.set_content_width(460);
    dialog.set_content_height(640);
    dialog.set_child(Some(&toolbar));
    let s = state.clone();
    dialog.connect_closed(move |_| {
        layout.borrow().save(&s.env.app);
        rebuild(&s);
    });
    let parent = state.shelves.root().and_then(|r| r.downcast::<gtk::Window>().ok());
    dialog.present(parent.as_ref());
}

/// With no server: what is downloaded, to play here. (Swift: `OnThisDeviceShelf`.)
fn on_this_device(env: &Env) -> Option<gtk::Widget> {
    if !env.app.is_server_unreachable() {
        return None;
    }
    let folders = env.app.folders();
    if folders.songs.is_empty() {
        return None;
    }
    let mut kept: Vec<music_engine::download_folders::Folder> =
        folders.playlists.iter().chain(folders.albums.iter()).cloned().collect();
    kept.sort_by(|a, b| {
        b.added_at
            .0
            .partial_cmp(&a.added_at.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    kept.truncate(24);
    let mut cards: Vec<gtk::Widget> = Vec::new();
    // Shuffle Downloads first.
    let mut covers: Vec<String> = Vec::new();
    for c in folders.songs.iter().filter_map(|s| s.cover_art.clone()) {
        if !covers.contains(&c) {
            covers.push(c);
        }
        if covers.len() == 4 {
            break;
        }
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&crate::pages::mixes::tile(env, &covers, CARD_SIDE));
    let t = ellipsized("Shuffle Downloads", &["card-title"]);
    t.set_hexpand(true);
    column.append(&t);
    let n = folders.songs.len();
    column.append(&ellipsized(
        &format!("{n} {}", if n == 1 { "song" } else { "songs" }),
        &["card-subtitle"],
    ));
    column.set_size_request(CARD_SIDE, -1);
    column.set_halign(gtk::Align::Center);
    let b = gtk::Button::new();
    b.set_child(Some(&column));
    b.add_css_class("card-button");
    b.add_css_class("flat");
    let (e, songs) = (env.clone(), folders.songs.clone());
    b.connect_clicked(move |_| e.play(songs.clone(), 0, "Downloads", true));
    cards.push(b.upcast());
    for folder in kept {
        let artwork = ArtworkView::new(Some(CARD_SIDE), Shape::Card);
        artwork.show(env, folder.cover_art.as_deref(), Size::Card, &folder.name);
        let detail = folder.artist.clone().unwrap_or_else(|| {
            format!(
                "{} {}",
                folder.songs.len(),
                if folder.songs.len() == 1 { "song" } else { "songs" }
            )
        });
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.append(&artwork.root);
        let t = ellipsized(&folder.name, &["card-title"]);
        t.set_hexpand(true);
        column.append(&t);
        column.append(&ellipsized(&detail, &["card-subtitle"]));
        column.set_size_request(CARD_SIDE, -1);
        column.set_halign(gtk::Align::Center);
        let b = gtk::Button::new();
        b.set_child(Some(&column));
        b.add_css_class("card-button");
        b.add_css_class("flat");
        let (e, id) = (env.clone(), folder.id.clone());
        b.connect_clicked(move |_| e.open(Destination::DownloadFolder(id.clone())));
        cards.push(b.upcast());
    }
    Some(shelf(
        "On This Device",
        Some("The server can't be reached: these play here"),
        None,
        cards,
    ))
}
