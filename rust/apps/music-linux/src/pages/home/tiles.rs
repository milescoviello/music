//! Home's tiles: Jump Back In, the recent plays and the stations. (Swift: `HomeTiles`.)

use super::*;

pub(super) fn jump_back_in(env: &Env, origins: &[PlayOrigin]) -> Option<gtk::Widget> {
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

pub(super) fn tile(env: &Env, origin: &PlayOrigin) -> gtk::Widget {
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

pub(super) fn recent_play(env: &Env, origin: &PlayOrigin) -> gtk::Widget {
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

pub(super) fn open_origin(env: &Env, origin: &PlayOrigin) {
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

pub(super) fn play_origin(env: &Env, origin: &PlayOrigin) {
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

pub(super) fn stations(env: &Env) -> gtk::Widget {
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

pub(super) fn station_tile(env: &Env, station: Station) -> gtk::Widget {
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
