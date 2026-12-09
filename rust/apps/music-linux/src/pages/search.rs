//! Search: recent searches and genres to browse while empty, then the top result beside the
//! first songs, artists, albums, playlists, more songs and lyric lines. (Swift: `SearchPage`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::search::{SearchRanking, TopResult};
use music_engine::search_service::{Outcome, SearchService};
use music_engine::station_service::StationService;
use music_engine::stations::Station;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, CARD_SIDE, RowStyle, album_card, artist_card, ellipsized, label, shelf, song_list};
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions, status};
use crate::pages::home::scope_menu;

/// Which side of Search: the library, YouTube's music videos, or Soulseek's catalog of
/// what it lacks.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Library,
    YouTube,
    Soulseek,
}

pub fn make(env: &Env) -> Page {
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Artists, Albums, Songs"));
    entry.set_search_delay(300);
    entry.set_hexpand(true);
    let source = Rc::new(Cell::new(Source::Library));
    let stack = gtk::Stack::new();
    let idle = adw::Bin::new();
    let results = adw::Bin::new();
    stack.add_named(&idle, Some("idle"));
    let spinner = components::spinner(32);
    spinner.set_valign(gtk::Align::Start);
    spinner.set_margin_top(48);
    stack.add_named(&spinner, Some("searching"));
    stack.add_named(&results, Some("results"));
    let generation = Rc::new(Cell::new(0u64));
    let last_text = Rc::new(RefCell::new(String::new()));
    let last_unanswered = Rc::new(Cell::new(false));
    let search: Rc<dyn Fn(String)> = {
        let (env, stack, results, generation, last_text, last_unanswered, source) = (
            env.clone(),
            stack.clone(),
            results.clone(),
            generation.clone(),
            last_text.clone(),
            last_unanswered.clone(),
            source.clone(),
        );
        Rc::new(move |text: String| {
            let trimmed = text.trim().to_string();
            *last_text.borrow_mut() = text;
            last_unanswered.set(false);
            generation.set(generation.get() + 1);
            let current = generation.get();
            if trimmed.is_empty() {
                stack.set_visible_child_name("idle");
                return;
            }
            if source.get() == Source::Soulseek {
                // The catalog behind the Soulseek side: debounced, like the library's.
                if !env.app.grab.is_available() {
                    results.set_child(Some(&crate::pages::requests::catalog_view(&env, &trimmed, None)));
                    stack.set_visible_child_name("results");
                    return;
                }
                stack.set_visible_child_name("searching");
                let (tx, rx) = async_channel::unbounded::<Option<music_core::grab::CatalogResults>>();
                let app = env.app.clone();
                let q = trimmed.clone();
                let runtime = app.runtime.handle().clone();
                runtime.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(450)).await;
                    let found = app.sonic.client(&app).catalog_search(&q, 12).await.ok();
                    let _ = tx.send(found).await;
                });
                let (env, stack, results, generation) =
                    (env.clone(), stack.clone(), results.clone(), generation.clone());
                glib::spawn_future_local(async move {
                    while let Ok(found) = rx.recv().await {
                        if generation.get() != current {
                            return;
                        }
                        results.set_child(Some(&crate::pages::requests::catalog_view(
                            &env,
                            &trimmed,
                            found.as_ref(),
                        )));
                        stack.set_visible_child_name("results");
                        return;
                    }
                });
                return;
            }
            if source.get() == Source::YouTube {
                // YouTube's side searches for itself; the library is left alone meanwhile.
                stack.set_visible_child_name("searching");
                let (tx, rx) = async_channel::unbounded::<Option<Vec<music_core::video::Video>>>();
                let app = env.app.clone();
                let q = trimmed.clone();
                let runtime = app.runtime.handle().clone();
                runtime.spawn(async move {
                    let found = app.video.search(&app, &q).await;
                    let _ = tx.send(found).await;
                });
                let (env, stack, results, generation) =
                    (env.clone(), stack.clone(), results.clone(), generation.clone());
                glib::spawn_future_local(async move {
                    while let Ok(found) = rx.recv().await {
                        if generation.get() != current {
                            return;
                        }
                        results.set_child(Some(&crate::pages::video::youtube_results(&env, &trimmed, found)));
                        stack.set_visible_child_name("results");
                        return;
                    }
                });
                return;
            }
            stack.set_visible_child_name("searching");
            let app = env.app.clone();
            let scope = app.library_scope();
            let (tx, rx) = async_channel::unbounded::<(bool, Option<Outcome>)>();
            let a = app.clone();
            let q = trimmed.clone();
            app.runtime.spawn(async move {
                let early_tx = tx.clone();
                let found = SearchService::search(&a, &q, &scope, move |first| {
                    let _ = early_tx.send_blocking((false, Some(first)));
                })
                .await;
                let _ = tx.send((true, found)).await;
            });
            let (env, stack, results, generation, unanswered) = (
                env.clone(),
                stack.clone(),
                results.clone(),
                generation.clone(),
                last_unanswered.clone(),
            );
            glib::spawn_future_local(async move {
                while let Ok((last, outcome)) = rx.recv().await {
                    if generation.get() != current {
                        return;
                    }
                    if last {
                        unanswered.set(outcome.as_ref().is_none_or(|o| o.is_offline));
                    }
                    results.set_child(Some(&results_view(&env, &trimmed, outcome.as_ref())));
                    stack.set_visible_child_name("results");
                    if last {
                        return;
                    }
                }
            });
        })
    };
    let s = search.clone();
    entry.connect_search_changed(move |e| s(e.text().to_string()));
    let a = env.app.clone();
    entry.connect_activate(move |e| SearchService::record(&a, &e.text()));
    // Asked again when the server comes back, if it had not answered -- the library's
    // search only; the catalog side asks for itself.
    let (s, last, lt, lu, src_guard) = (
        search.clone(),
        Rc::new(Cell::new(env.hub.with(|h| h.server_returns))),
        last_text.clone(),
        last_unanswered.clone(),
        source.clone(),
    );
    env.hub.watch(&stack, move |_, hub| {
        if last.replace(hub.server_returns) != hub.server_returns && lu.get() && src_guard.get() == Source::Library {
            s(lt.borrow().clone());
        }
    });
    SearchService::prepare(&env.app);
    let shown = Rc::new(Cell::new((u64::MAX, u64::MAX)));
    let (e, en, s) = (env.clone(), entry.clone(), search.clone());
    env.hub.watch(&idle, move |bin, hub| {
        let key = (hub.scope, hub.recent_searches);
        if shown.replace(key) == key {
            return;
        }
        let (en, s) = (en.clone(), s.clone());
        bin.set_child(Some(&idle_view(&e, move |term| {
            en.set_text(&term);
            s(term);
        })));
    });
    // The library, or YouTube's music videos, or Soulseek's catalog of what it lacks. Each
    // button only while its side can be asked for, or while it is chosen; the whole
    // switcher then.
    let library_button = gtk::ToggleButton::with_label("Library");
    let youtube_button = gtk::ToggleButton::with_label("YouTube");
    let soulseek_button = gtk::ToggleButton::with_label("Soulseek");
    youtube_button.set_group(Some(&library_button));
    soulseek_button.set_group(Some(&library_button));
    library_button.set_active(true);
    let (s, src, entry_cb) = (search.clone(), source.clone(), entry.clone());
    library_button.connect_toggled(move |b| {
        if b.is_active() && src.get() != Source::Library {
            src.set(Source::Library);
            s(entry_cb.text().to_string());
        }
    });
    let (s, src, entry_cb) = (search.clone(), source.clone(), entry.clone());
    youtube_button.connect_toggled(move |b| {
        if b.is_active() && src.get() != Source::YouTube {
            src.set(Source::YouTube);
            s(entry_cb.text().to_string());
        }
    });
    let (s, src, entry_cb) = (search.clone(), source.clone(), entry.clone());
    soulseek_button.connect_toggled(move |b| {
        if b.is_active() && src.get() != Source::Soulseek {
            src.set(Source::Soulseek);
            s(entry_cb.text().to_string());
        }
    });
    let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    switcher.add_css_class("linked");
    switcher.set_halign(gtk::Align::Center);
    switcher.append(&library_button);
    switcher.append(&youtube_button);
    switcher.append(&soulseek_button);
    // The placeholder says what this side searches for.
    for (button, side) in [
        (&library_button, Source::Library),
        (&youtube_button, Source::YouTube),
        (&soulseek_button, Source::Soulseek),
    ] {
        let en = entry.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                en.set_placeholder_text(Some(match side {
                    Source::Library => "Artists, Albums, Songs",
                    Source::YouTube => "Music Videos, Songs",
                    Source::Soulseek => "Songs and Albums to Get",
                }));
            }
        });
    }
    let (yb, sb, sw, src2) = (
        youtube_button.clone(),
        soulseek_button.clone(),
        switcher.clone(),
        source.clone(),
    );
    let app = env.app.clone();
    let shown = Rc::new(Cell::new((u64::MAX, u64::MAX, Source::Library)));
    let show_sides: Rc<dyn Fn()> = Rc::new(move || {
        let soulseek = app.grab.is_available() || src2.get() == Source::Soulseek;
        let youtube = music_engine::video_service::VideoService::is_available(&app) || src2.get() == Source::YouTube;
        yb.set_visible(youtube);
        sb.set_visible(soulseek);
        sw.set_visible(soulseek || youtube);
    });
    {
        let (show_sides, src2) = (show_sides.clone(), source.clone());
        env.hub.watch(&switcher, move |_, hub| {
            let key = (hub.requests, hub.video, src2.get());
            if shown.replace(key) != key {
                show_sides();
            }
        });
    }
    // Whether the sonic service (YouTube) and its request service (Soulseek) answer: asked
    // as the page opens, so the switch shows without waiting for another page to ask.
    {
        let app = env.app.clone();
        env.load(
            async move {
                app.sonic.refresh_status(&app, false).await;
                app.grab.refresh_availability(&app, false).await;
            },
            move |_| show_sides(),
        );
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&entry);
    body.append(&switcher);
    body.append(&stack);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    let en = entry.clone();
    entry.connect_map(move |_| {
        en.grab_focus();
    });
    let page = page::make(
        "Search",
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: true,
            tag: Some("search".into()),
        },
    );
    page.header.pack_end(&scope_menu(env));
    page
}

fn idle_view(env: &Env, pick: impl Fn(String) + 'static) -> gtk::Widget {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let terms = SearchService::recent(&env.app);
    let pick = Rc::new(pick);
    if !terms.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Recent");
        let a = env.app.clone();
        group.set_header_suffix(Some(&components::button("Clear", &["flat"], move || {
            SearchService::clear_recent(&a)
        })));
        for term in terms {
            let row = adw::ActionRow::new();
            row.set_title(&glib::markup_escape_text(&term));
            row.add_prefix(&gtk::Image::from_icon_name("document-open-recent-symbolic"));
            row.set_activatable(true);
            let p = pick.clone();
            row.connect_activated(move |_| p(term.clone()));
            group.add(&row);
        }
        body.append(&group);
    }
    let genres = gtk::FlowBox::new();
    genres.set_column_spacing(8);
    genres.set_row_spacing(8);
    genres.set_min_children_per_line(2);
    genres.set_max_children_per_line(6);
    genres.set_homogeneous(true);
    genres.set_selection_mode(gtk::SelectionMode::None);
    let genre_group = adw::PreferencesGroup::new();
    genre_group.set_title("Browse Genres");
    genre_group.add(&genres);
    body.append(&genre_group);
    let (client, scope, e, g) = (env.client(), env.app.library_scope(), env.clone(), genres.clone());
    env.load(
        async move { client.genres(&scope).await.unwrap_or_default() },
        move |mut list| {
            list.sort_by(|a, b| b.album_count.unwrap_or(0).cmp(&a.album_count.unwrap_or(0)));
            for genre in list.into_iter().take(30) {
                let (e2, name) = (e.clone(), genre.value.clone());
                let b = components::button(&genre.value, &["card-button"], move || {
                    e2.open(Destination::Genre(name.clone()))
                });
                b.set_size_request(-1, 64);
                g.append(&b);
            }
        },
    );
    let decades = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for start in (1960..=2020).step_by(10) {
        let e = env.clone();
        decades.append(&components::button(&format!("{start}s"), &["pill"], move || {
            e.open(Destination::Decade(start))
        }));
    }
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&decades));
    scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
    scroller.set_propagate_natural_height(true);
    let decade_group = adw::PreferencesGroup::new();
    decade_group.set_title("Browse by Decade");
    decade_group.add(&scroller);
    body.append(&decade_group);
    body.upcast()
}

fn results_view(env: &Env, query: &str, outcome: Option<&Outcome>) -> gtk::Widget {
    let Some(outcome) = outcome else {
        return status(
            "network-offline-symbolic",
            "Can\u{2019}t Reach the Server",
            Some("Search needs the server. Downloads are in Library."),
        );
    };
    if outcome.is_offline && outcome.is_empty() {
        return status(
            "network-offline-symbolic",
            "Can\u{2019}t Reach the Server",
            Some(&format!("Nothing downloaded matches \u{201C}{query}\u{201D}.")),
        );
    }
    if outcome.is_empty() {
        // The one moment a request button is genuinely useful: you have just established
        // that the library does not have this. (The Soulseek switch above is the button;
        // it is only there while it can be asked for.)
        let description = if env.app.grab.is_available() {
            format!("Nothing in your library matches \u{201C}{query}\u{201D}. Soulseek, above, finds music to get.")
        } else {
            format!("Nothing in your library matches \u{201C}{query}\u{201D}.")
        };
        return status("system-search-symbolic", "No Results", Some(&description));
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let record = {
        let (a, q) = (env.app.clone(), query.to_string());
        Rc::new(move || SearchService::record(&a, &q))
    };
    if outcome.is_offline {
        body.append(&label("Offline · showing what is downloaded", &["caption", "dim"]));
    }
    if let Some(correction) = &outcome.correction {
        body.append(&label(
            &if outcome.is_correction_only {
                format!("Showing results for \u{201C}{correction}\u{201D}")
            } else {
                format!("Including results for \u{201C}{correction}\u{201D}")
            },
            &["caption", "dim"],
        ));
    }
    let top = SearchRanking::top_result(&outcome.ranked_for(), &outcome.results);
    let results = SearchRanking::rest(&outcome.results, top.as_ref());
    let songs = results.song.clone().unwrap_or_default();
    let leading: Vec<_> = songs.iter().take(if top.is_none() { 0 } else { 4 }).cloned().collect();
    if let Some(top) = &top {
        let songs_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        songs_box.append(&label("Songs", &["shelf-title"]));
        songs_box.append(&song_list(env, &leading, "Search", RowStyle::Artwork, None));
        songs_box.set_visible(!leading.is_empty());
        songs_box.set_hexpand(true);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.append(&label("Top Result", &["shelf-title"]));
        card.append(&top_card(env, top, record.clone()));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        row.append(&card);
        row.append(&songs_box);
        let r = row.clone();
        body.append(&crate::widths::sizer(move |width| {
            r.set_orientation(if width < 760 {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            })
        }));
        body.append(&row);
    }
    // The rest a step at a time, so the first rows show before the last are built.
    let artists = results.artist.clone().unwrap_or_default();
    let albums = results.album.clone().unwrap_or_default();
    let rest: Vec<_> = songs.iter().skip(leading.len()).take(20).cloned().collect();
    let lyrics: Vec<(music_core::models::Song, String)> = outcome
        .lyrics
        .iter()
        .map(|m| (m.song.clone(), m.line.clone()))
        .collect();
    let (e, b, q, rec) = (env.clone(), body.clone(), query.trim().to_string(), record.clone());
    let had_leading = !leading.is_empty();
    let steps: Vec<Box<dyn FnOnce()>> = vec![
        {
            let (e, b) = (e.clone(), b.clone());
            Box::new(move || {
                if !artists.is_empty() {
                    b.append(&shelf(
                        "Artists",
                        None,
                        None,
                        artists.iter().take(12).map(|a| artist_card(&e, a, 96)).collect(),
                    ));
                }
            })
        },
        {
            let (e, b) = (e.clone(), b.clone());
            Box::new(move || {
                if !albums.is_empty() {
                    b.append(&shelf(
                        "Albums",
                        None,
                        None,
                        albums.iter().take(12).map(|a| album_card(&e, a, CARD_SIDE)).collect(),
                    ));
                }
            })
        },
        {
            let (e, b, rec) = (e.clone(), b.clone(), rec.clone());
            Box::new(move || {
                let wanted = q.to_lowercase();
                let playlists: Vec<_> = e
                    .app
                    .playlist_store
                    .playlists()
                    .into_iter()
                    .filter(|p| p.name.to_lowercase().contains(&wanted))
                    .collect();
                if playlists.is_empty() {
                    return;
                }
                let group = adw::PreferencesGroup::new();
                group.set_title("Playlists");
                for playlist in playlists.into_iter().take(4) {
                    let artwork = ArtworkView::new(Some(40), Shape::Thumb);
                    artwork.show_playlist(
                        &e,
                        playlist.cover_art.as_deref(),
                        &playlist.id,
                        Size::Thumb,
                        &playlist.name,
                    );
                    let row = adw::ActionRow::new();
                    row.set_title(&glib::markup_escape_text(&playlist.name));
                    if let Some(n) = playlist.song_count {
                        row.set_subtitle(&format!("{n} songs"));
                    }
                    row.add_prefix(&artwork.root);
                    row.set_activatable(true);
                    let (e2, p, r) = (e.clone(), playlist.clone(), rec.clone());
                    row.connect_activated(move |_| {
                        r();
                        e2.open(Destination::playlist(&p));
                    });
                    group.add(&row);
                }
                b.append(&group);
            })
        },
        {
            let (e, b) = (e.clone(), b.clone());
            Box::new(move || {
                if !rest.is_empty() {
                    b.append(&label(
                        if had_leading { "More Songs" } else { "Songs" },
                        &["shelf-title"],
                    ));
                    b.append(&song_list(&e, &rest, "Search", RowStyle::Artwork, None));
                }
            })
        },
        {
            let (e, b, rec) = (e.clone(), b.clone(), rec.clone());
            Box::new(move || {
                if lyrics.is_empty() {
                    return;
                }
                let group = adw::PreferencesGroup::new();
                group.set_title("Lyrics");
                for (song, line) in lyrics {
                    let artwork = ArtworkView::new(Some(40), Shape::Thumb);
                    artwork.show(
                        &e,
                        song.cover_art.as_deref(),
                        Size::Thumb,
                        song.album.as_deref().unwrap_or(&song.title),
                    );
                    let row = adw::ActionRow::new();
                    row.set_title(&glib::markup_escape_text(&song.title));
                    row.set_subtitle(&glib::markup_escape_text(&format!(
                        "\u{201C}{line}\u{201D} · {}",
                        song.artist.as_deref().unwrap_or("")
                    )));
                    row.set_subtitle_lines(2);
                    row.add_prefix(&artwork.root);
                    row.set_activatable(true);
                    let (e2, s, r) = (e.clone(), song.clone(), rec.clone());
                    row.connect_activated(move |_| {
                        r();
                        e2.play(vec![s.clone()], 0, "Search", false);
                    });
                    let (e3, s) = (e.clone(), song.clone());
                    crate::menus::context_menu(&row, move || Some(crate::actions::song(&e3, &s, true, true, true)));
                    group.add(&row);
                }
                b.append(&group);
            })
        },
    ];
    let steps = Rc::new(RefCell::new(steps.into_iter()));
    glib::idle_add_local(move || match steps.borrow_mut().next() {
        Some(step) => {
            step();
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    body.upcast()
}

fn top_card(env: &Env, top: &TopResult, record: Rc<dyn Fn()>) -> gtk::Widget {
    let (artwork, name, kind): (ArtworkView, String, String);
    let open: Rc<dyn Fn()>;
    let play: Rc<dyn Fn()>;
    match top {
        TopResult::Artist(artist) => {
            artwork = ArtworkView::new(Some(112), Shape::Round);
            artwork.show(env, artist.cover_art.as_deref(), Size::Card, &artist.name);
            name = artist.name.clone();
            kind = "Artist".into();
            let (e, a) = (env.clone(), artist.clone());
            open = Rc::new(move || {
                e.open(Destination::Artist {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    cover_art: a.cover_art.clone(),
                })
            });
            let (app, a) = (env.app.clone(), artist.clone());
            play = Rc::new(move || {
                StationService::play(&app, Station::artist_mix(vec![a.id.clone()], vec![a.name.clone()]))
            });
        }
        TopResult::Album(album) => {
            artwork = ArtworkView::new(Some(112), Shape::Card);
            artwork.show(env, album.cover_art.as_deref(), Size::Card, &album.name);
            name = album.name.clone();
            kind = ["Album".to_string()]
                .into_iter()
                .chain(album.artist.clone())
                .collect::<Vec<_>>()
                .join(" · ");
            let (e, a) = (env.clone(), album.clone());
            open = Rc::new(move || e.open(Destination::album(&a)));
            let (e, a) = (env.clone(), album.clone());
            play = Rc::new(move || {
                let (client, id, n, e2) = (e.client(), a.id.clone(), a.name.clone(), e.clone());
                e.load(
                    async move { client.album_detail(&id).await.ok().and_then(|d| d.song) },
                    move |songs| {
                        if let Some(songs) = songs.filter(|s| !s.is_empty()) {
                            e2.play(songs, 0, &n, false);
                        }
                    },
                );
            });
        }
        TopResult::Song(song) => {
            artwork = ArtworkView::new(Some(112), Shape::Card);
            artwork.show(
                env,
                song.cover_art.as_deref(),
                Size::Card,
                song.album.as_deref().unwrap_or(&song.title),
            );
            name = song.title.clone();
            kind = ["Song".to_string()]
                .into_iter()
                .chain(song.artist.clone())
                .collect::<Vec<_>>()
                .join(" · ");
            let (e, s) = (env.clone(), song.clone());
            open = Rc::new(move || e.play(vec![s.clone()], 0, "Search", false));
            play = open.clone();
        }
    }
    artwork.root.set_halign(gtk::Align::Start);
    artwork.root.set_margin_bottom(10);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.append(&artwork.root);
    content.append(&ellipsized(&name, &["top-name"]));
    content.append(&ellipsized(&kind, &["top-kind"]));
    let card = gtk::Button::new();
    card.set_child(Some(&content));
    card.add_css_class("glass");
    card.add_css_class("top-result");
    let (r, o) = (record.clone(), open.clone());
    card.connect_clicked(move |_| {
        r();
        o();
    });
    let (r, p) = (record, play);
    let play_button = components::icon_button(
        "media-playback-start-symbolic",
        &["circular", "tile-play", "top-play"],
        "Play",
        move || {
            r();
            p();
        },
    );
    play_button.set_halign(gtk::Align::End);
    play_button.set_valign(gtk::Align::End);
    for m in [&play_button] {
        m.set_margin_start(16);
        m.set_margin_end(16);
        m.set_margin_top(16);
        m.set_margin_bottom(16);
    }
    match top {
        TopResult::Album(a) => {
            let (e, a) = (env.clone(), a.clone());
            crate::menus::context_menu(&card, move || Some(crate::actions::album(&e, &a)));
        }
        TopResult::Song(s) => {
            let (e, s) = (env.clone(), s.clone());
            crate::menus::context_menu(&card, move || Some(crate::actions::song(&e, &s, true, true, true)));
        }
        TopResult::Artist(_) => {}
    }
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&card));
    overlay.add_overlay(&play_button);
    overlay.set_size_request(320, -1);
    overlay.set_halign(gtk::Align::Start);
    overlay.upcast()
}
