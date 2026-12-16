//! An album: its cover, name and artist over Play and Shuffle, the tracks by disc, details
//! and similar albums beside them, more by the artist below. (Swift: `AlbumPage`.)

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::cache::CacheKey;
use music_core::models::{Album, AlbumDetail, Song};
use music_core::search::SearchRanking;
use music_core::subsonic::StarKind;
use music_engine::station_service;
use music_engine::stations::Station;
use music_engine::user_state::UserStateStore;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, CARD_SIDE, RowStyle, SongRowView, album_card, ellipsized, label, shelf};
use crate::download_button::DownloadButton;
use crate::env::{Destination, Env};
use crate::menus;
use crate::page::{self, Loader, Page, PageOptions, status};
use crate::selection::TrackSelection;

pub struct AlbumRef {
    pub id: String,
    pub name: String,
    pub artist: Option<String>,
    pub cover_art: Option<String>,
}

thread_local! {
    static COVER_CHANGED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Told when a page's cover is set (the backdrop follows the page open).
pub fn on_cover_change(f: impl Fn() + 'static) {
    COVER_CHANGED.with(|c| *c.borrow_mut() = Some(Box::new(f)));
}

/// The cover a page asks the backdrop for. (Swift: `NavigationPage.coverArt`.)
pub fn set_page_cover(page: &adw::NavigationPage, cover: Option<&str>) {
    unsafe { page.set_data("music-cover", cover.map(String::from)) };
    COVER_CHANGED.with(|c| {
        if let Some(f) = c.borrow().as_ref() {
            f();
        }
    });
}

pub fn page_cover(page: &adw::NavigationPage) -> Option<String> {
    unsafe {
        page.data::<Option<String>>("music-cover")
            .and_then(|p| p.as_ref().clone())
    }
}

pub fn pill(text: &str, icon: &str, classes: &[&str], action: impl Fn() + 'static) -> gtk::Button {
    let content = libadwaita::ButtonContent::new();
    content.set_label(text);
    content.set_icon_name(icon);
    let b = gtk::Button::new();
    b.set_child(Some(&content));
    for c in classes {
        b.add_css_class(c);
    }
    b.connect_clicked(move |_| action());
    b
}

pub fn make(env: &Env, album: AlbumRef) -> Page {
    let app = env.app.clone();
    let loader = Loader::new();
    let songs: Rc<RefCell<Vec<Song>>> = Rc::new(RefCell::new(Vec::new()));
    let selection = TrackSelection::new();
    let download = DownloadButton::new(env, &album.id, &album.name, songs.clone());
    let album = Rc::new(album);
    let (e, s, a) = (env.clone(), songs.clone(), album.clone());
    let menu = menus::menu_button("view-more-symbolic", &["flat"], "", move || {
        let list = s.borrow().clone();
        let (app, a2, l2) = (e.app.clone(), a.clone(), list.clone());
        vec![
            crate::actions::queue_items(&e, &list),
            vec![
                menus::action("Start Radio", move || start_radio(&app, &a2.name, &l2)),
                crate::actions::playlist_item(&e, &list, &a.name),
            ],
            {
                let (e1, e2, item, id, name) = (
                    e.clone(),
                    e.clone(),
                    music_engine::opinions::Item::album_ref(
                        &a.id,
                        &a.name,
                        a.artist.as_deref(),
                        a.cover_art.as_deref(),
                    ),
                    a.id.clone(),
                    a.name.clone(),
                );
                vec![
                    menus::action("Rate and Note…", move || {
                        crate::pages::opinions::present(&e1, item.clone())
                    }),
                    menus::action("Rank Its Songs", move || {
                        e2.open(Destination::Rank(
                            crate::pages::opinions::RankScope::Album {
                                id: id.clone(),
                                name: name.clone(),
                            }
                            .raw(),
                        ))
                    }),
                ]
            },
        ]
    });
    let favourite = components::icon_button("music-heart-symbolic", &["flat"], "Favourite", || {});
    let starred_on_server = Rc::new(Cell::new(false));
    let (a2, id, sos) = (app.clone(), album.id.clone(), starred_on_server.clone());
    favourite.connect_clicked(move |_| {
        let starred = a2.user_state.is_starred_id(&id, sos.get());
        UserStateStore::toggle_star_id(&a2, &id, StarKind::Album, starred);
    });
    let (a2, id, sos) = (app.clone(), album.id.clone(), starred_on_server.clone());
    env.hub.watch(&favourite, move |b, _| {
        let starred = a2.user_state.is_starred_id(&id, sos.get());
        if starred {
            b.add_css_class("accent");
        } else {
            b.remove_css_class("accent");
        }
        b.set_tooltip_text(Some(if starred { "Remove Favourite" } else { "Favourite" }));
    });
    let page = page::make(
        &album.name,
        &loader.bin,
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: false,
            tag: None,
        },
    );
    page.header.pack_end(&menu);
    page.header.pack_end(&favourite);
    page.header.pack_end(&download.root);
    page.header.pack_end(&selection.button());
    set_page_cover(&page.page, album.cover_art.as_deref());

    let answered = Rc::new(Cell::new(false));
    let load: Rc<dyn Fn()> = {
        let (env, bin, songs, download, page_ref, answered, sos, selection, album) = (
            env.clone(),
            loader.bin.clone(),
            songs.clone(),
            download.clone(),
            page.page.clone(),
            answered.clone(),
            starred_on_server.clone(),
            selection.clone(),
            album.clone(),
        );
        Rc::new(move || {
            let (app, id) = (env.app.clone(), album.id.clone());
            let (env, bin, songs, download, page_ref, answered, sos, selection, album) = (
                env.clone(),
                bin.clone(),
                songs.clone(),
                download.clone(),
                page_ref.clone(),
                answered.clone(),
                sos.clone(),
                selection.clone(),
                album.clone(),
            );
            env.clone().load(
                async move {
                    let client = app.tasks_client();
                    let id2 = id.clone();
                    app.cached::<AlbumDetail, _, _>(&CacheKey::album(&id), move || {
                        let client = client.clone_for_tasks();
                        let id = id2.clone();
                        async move { client.album_detail(&id).await.map_err(|e| e.message()) }
                    })
                    .await
                },
                move |detail| {
                    let Some(detail) = detail else {
                        bin.set_child(Some(&status(
                            "network-offline-symbolic",
                            "Couldn't Load This Album",
                            Some("It could not be loaded, and there is no saved copy."),
                        )));
                        return;
                    };
                    answered.set(true);
                    *songs.borrow_mut() = detail.song.clone().unwrap_or_default();
                    download.songs_changed();
                    if page_cover(&page_ref).is_none() {
                        set_page_cover(&page_ref, detail.cover_art.as_deref());
                    }
                    sos.set(detail.starred.is_some());
                    env.hub.update(|_| {});
                    bin.set_child(Some(&content(&env, &album, &detail, &selection, songs.clone(), true)));
                },
            );
        })
    };
    load();
    // Loaded again when the server answers after a silence (Swift: `reloadsWhenServerReturns`).
    let (l, last) = (load.clone(), Rc::new(Cell::new(env.hub.with(|h| h.server_returns))));
    env.hub.watch(&loader.bin, move |_, hub| {
        if last.replace(hub.server_returns) != hub.server_returns {
            l();
        }
    });
    // The saved copy at once, while the server is asked.
    if let Some(saved) = app.cache.load::<AlbumDetail>(&CacheKey::album(&album.id))
        && !answered.get()
    {
        *songs.borrow_mut() = saved.song.clone().unwrap_or_default();
        download.songs_changed();
        if page_cover(&page.page).is_none() {
            set_page_cover(&page.page, saved.cover_art.as_deref());
        }
        loader.show(&content(env, &album, &saved, &selection, songs.clone(), false));
    }
    page
}

fn content(
    env: &Env,
    album: &AlbumRef,
    detail: &AlbumDetail,
    selection: &TrackSelection,
    all: Rc<RefCell<Vec<Song>>>,
    with_extras: bool,
) -> gtk::Widget {
    let app = env.app.clone();
    let songs = detail.song.clone().unwrap_or_default();
    let artist = album.artist.clone().or_else(|| detail.artist.clone());
    let artwork = ArtworkView::new(Some(232), Shape::Player);
    artwork.show(
        env,
        album.cover_art.as_deref().or(detail.cover_art.as_deref()),
        Size::Full,
        &album.name,
    );
    let mut subtitle = Vec::new();
    if let Some(year) = detail.year {
        subtitle.push(year.to_string());
    }
    if let Some(count) = detail.song_count {
        subtitle.push(if count == 1 {
            "1 song".into()
        } else {
            format!("{count} songs")
        });
    }
    if let Some(d) = detail.duration {
        subtitle.push(crate::pages::library::long_duration(d));
    }
    let artist_button = gtk::Button::with_label(artist.as_deref().unwrap_or(""));
    for c in ["flat", "link-button", "hero-artist"] {
        artist_button.add_css_class(c);
    }
    artist_button.set_halign(gtk::Align::Start);
    artist_button.set_visible(artist.is_some());
    if let (Some(id), Some(name)) = (detail.artist_id.clone(), artist.clone()) {
        let e = env.clone();
        artist_button.connect_clicked(move |_| {
            e.open(Destination::Artist {
                id: id.clone(),
                name: name.clone(),
                cover_art: None,
            })
        });
    }
    let kind = label(if songs.len() == 1 { "Single" } else { "Album" }, &["hero-kind"]);
    let title = label(&album.name, &["hero-title"]);
    title.set_wrap(true);
    title.set_lines(2);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let meta = label(&subtitle.join(" · "), &["hero-meta"]);
    let (e, s, n) = (env.clone(), songs.clone(), album.name.clone());
    let play = pill(
        "Play",
        "media-playback-start-symbolic",
        &["suggested-action", "pill"],
        move || e.play(s.clone(), 0, &n, false),
    );
    let (e, s, n) = (env.clone(), songs.clone(), album.name.clone());
    let shuffle = pill(
        "Shuffle",
        "media-playlist-shuffle-symbolic",
        &["pill", "glass-pill"],
        move || e.play(s.clone(), 0, &n, true),
    );
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    buttons.append(&play);
    buttons.append(&shuffle);
    buttons.set_margin_top(14);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 4);
    for w in [
        kind.upcast_ref::<gtk::Widget>(),
        title.upcast_ref(),
        artist_button.upcast_ref(),
        meta.upcast_ref(),
        buttons.upcast_ref(),
    ] {
        words.append(w);
    }
    words.set_valign(gtk::Align::End);
    words.set_hexpand(true);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 28);
    header.append(&artwork.root);
    header.append(&words);

    let tracks = gtk::Box::new(gtk::Orientation::Vertical, 12);
    tracks.append(&selection.bar(env, all, &album.name));
    let mut discs: BTreeMap<i64, Vec<Song>> = BTreeMap::new();
    for song in &songs {
        discs
            .entry(song.disc_number.unwrap_or(1))
            .or_default()
            .push(song.clone());
    }
    if discs.len() > 1 {
        for (number, disc) in &discs {
            let heading = label(&format!("Disc {number}"), &["heading"]);
            heading.set_margin_top(6);
            heading.set_margin_start(8);
            tracks.append(&heading);
            tracks.append(&numbered_list(
                env,
                disc,
                &songs,
                &album.name,
                artist.as_deref(),
                selection,
            ));
        }
    } else {
        tracks.append(&numbered_list(
            env,
            &songs,
            &songs,
            &album.name,
            artist.as_deref(),
            selection,
        ));
    }
    let side = gtk::Box::new(gtk::Orientation::Vertical, 14);
    side.set_hexpand(false);
    side.set_size_request(300, -1);
    let facts = describe(detail, &songs);
    if !facts.is_empty() {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
        panel.add_css_class("glass");
        panel.add_css_class("side-panel");
        panel.append(&label("Details", &["side-heading"]));
        for fact in facts {
            let l = label(&fact, &["side-fact"]);
            l.set_wrap(true);
            l.set_max_width_chars(30);
            panel.append(&l);
        }
        side.append(&panel);
    }
    side.append(&crate::pages::stats::panel(
        env,
        music_engine::insights::ListeningSubject::album(
            &album.name,
            detail.artist.as_deref().or(album.artist.as_deref()),
            Some(&album.id),
            detail.artist_id.as_deref(),
            album.cover_art.as_deref(),
        ),
    ));
    let rating = music_engine::opinions::Item::album_ref(
        &album.id,
        &album.name,
        album.artist.as_deref(),
        album.cover_art.as_deref(),
    );
    let user_rating = detail.user_rating.unwrap_or(0);
    side.append(&crate::pages::opinions::panel(
        env,
        rating,
        crate::pages::opinions::RankScope::Album {
            id: album.id.clone(),
            name: album.name.clone(),
        },
        Rc::new(move || user_rating),
    ));
    // The album's other copy in the other library, once the service says.
    let copies = gtk::Box::new(gtk::Orientation::Vertical, 6);
    copies.add_css_class("glass");
    copies.add_css_class("side-panel");
    copies.set_visible(false);
    side.append(&copies);
    let similar_panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
    similar_panel.add_css_class("glass");
    similar_panel.add_css_class("side-panel");
    similar_panel.set_visible(false);
    side.append(&similar_panel);
    let side_clamp = adw::Clamp::new();
    side_clamp.set_maximum_size(300);
    side_clamp.set_tightening_threshold(300);
    side_clamp.set_child(Some(&side));
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 28);
    tracks.set_hexpand(true);
    columns.append(&tracks);
    columns.append(&side_clamp);
    let (c, sd, sc, h, art) = (
        columns.clone(),
        side.clone(),
        side_clamp.clone(),
        header.clone(),
        artwork.root.clone(),
    );
    let sizer = crate::widths::sizer(move |width| {
        let narrow = width < 860;
        c.set_orientation(if narrow {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        sd.set_size_request(if narrow { -1 } else { 300 }, -1);
        sc.set_maximum_size(if narrow { 4000 } else { 300 });
        h.set_orientation(if width < 560 {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        art.set_halign(if width < 560 {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        });
    });
    let body = gtk::Box::new(gtk::Orientation::Vertical, 22);
    body.append(&header);
    body.append(&sizer);
    body.append(&columns);
    let extras = gtk::Box::new(gtk::Orientation::Vertical, 24);
    body.append(&extras);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(20);
    body.set_margin_bottom(20);
    if !with_extras {
        return body.upcast();
    }
    let (id, name, artist_id, artist_name, current) = (
        album.id.clone(),
        detail.name.clone(),
        detail.artist_id.clone(),
        detail.artist.clone(),
        Album {
            id: album.id.clone(),
            name: detail.name.clone(),
            artist: detail.artist.clone(),
            ..Default::default()
        },
    );
    let (e, ex, sp, cp, artist2) = (
        env.clone(),
        extras.clone(),
        similar_panel.clone(),
        copies.clone(),
        artist.clone(),
    );
    let a = app.clone();
    env.load(
        async move {
            let client = a.tasks_client();
            let info = client.album_info(&id);
            let similar = a.sonic.similar_albums_with_singles(&a, &id, 6);
            let more = async {
                match artist_id {
                    Some(aid) => client
                        .artist_detail(&aid)
                        .await
                        .ok()
                        .map(|d| SearchRanking::more_by(&d.album.unwrap_or_default(), &current))
                        .unwrap_or_default(),
                    None => Vec::new(),
                }
            };
            let record = music_engine::about::album(&a, &id, &name, artist_name.as_deref());
            let duplicates = music_engine::local_pages::duplicates(&a);
            let (info, similar, more, record, duplicates) = tokio::join!(info, similar, more, record, duplicates);
            // Albums like it, and more by the artist, from the library chosen only.
            let scope = a.library_scope();
            let more = music_engine::station_service::keeping_albums(&a, more, &scope).await;
            let similar = match similar {
                Some(found) => {
                    let albums = found.iter().map(|(album, _)| album.clone()).collect();
                    let kept: HashSet<String> = music_engine::station_service::keeping_albums(&a, albums, &scope)
                        .await
                        .into_iter()
                        .map(|album| album.id)
                        .collect();
                    Some(
                        found
                            .into_iter()
                            .filter(|(album, _)| kept.contains(&album.id))
                            .collect::<Vec<_>>(),
                    )
                }
                None => None,
            };
            let about = match record {
                music_engine::about::AboutAnswer::About(found) => Some(found),
                _ => None,
            };
            let pair = duplicates.and_then(|list| {
                list.into_iter()
                    .find(|pair| pair.copies.iter().any(|copy| copy.album_id == id))
            });
            let others: Vec<music_core::sonic::DuplicateCopy> = pair
                .map(|pair| pair.copies.into_iter().filter(|copy| copy.album_id != id).collect())
                .unwrap_or_default();
            (
                info.ok().and_then(|i| i.plain_notes()),
                similar,
                more,
                about,
                others,
                name,
                artist_name,
            )
        },
        move |(review, similar, more, about, others, name, artist_name)| {
            if !others.is_empty() {
                let heading = if others.len() == 1 {
                    format!("Also in {}", others[0].library)
                } else {
                    "Other Copies".to_string()
                };
                cp.append(&label(&heading, &["side-heading"]));
                for copy in &others {
                    let names = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    names.append(&label(&copy.format, &["side-fact"]));
                    names.append(&label(
                        &format!("{} songs \u{b7} {} plays", copy.tracks, copy.plays),
                        &["side-detail"],
                    ));
                    names.set_hexpand(true);
                    let go = gtk::Image::from_icon_name("go-next-symbolic");
                    go.set_pixel_size(14);
                    go.set_opacity(0.6);
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    row.append(&names);
                    row.append(&go);
                    let link = gtk::Button::new();
                    link.set_child(Some(&row));
                    link.add_css_class("flat");
                    link.add_css_class("side-link");
                    let target = Album {
                        id: copy.album_id.clone(),
                        name: copy.name.clone(),
                        artist: Some(copy.artist.clone()),
                        ..Default::default()
                    };
                    let e2 = e.clone();
                    link.connect_clicked(move |_| e2.open(Destination::album(&target)));
                    cp.append(&link);
                }
                cp.set_visible(true);
            }
            if let Some(similar) = similar.filter(|s| !s.is_empty()) {
                sp.append(&label("Sonically Similar", &["side-heading"]));
                for (album, single) in similar.into_iter().take(5) {
                    let cover = ArtworkView::new(Some(40), Shape::Thumb);
                    cover.show(&e, album.cover_art.as_deref(), Size::Thumb, &album.name);
                    let names = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    names.append(&ellipsized(&album.name, &["side-fact"]));
                    names.append(&ellipsized(album.artist.as_deref().unwrap_or(""), &["side-detail"]));
                    names.set_hexpand(true);
                    names.set_valign(gtk::Align::Center);
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                    row.append(&cover.root);
                    row.append(&names);
                    let link = gtk::Button::new();
                    link.set_child(Some(&row));
                    link.add_css_class("flat");
                    link.add_css_class("side-link");
                    let (e2, a2, s2) = (e.clone(), album.clone(), single.clone());
                    link.connect_clicked(move |_| match &s2 {
                        Some(single) => e2.play(vec![single.clone()], 0, "Sonically Similar", false),
                        None => e2.open(Destination::album(&a2)),
                    });
                    let (e2, a2) = (e.clone(), album.clone());
                    menus::context_menu(&link, move || Some(crate::actions::album(&e2, &a2)));
                    sp.append(&link);
                }
                sp.set_visible(true);
            }
            // What the album is about; else the server agents' review, when they have one.
            let about_group = about.as_ref().and_then(|about| {
                crate::record_about::group(
                    &e,
                    about,
                    music_engine::about::RecordKind::Album,
                    &name,
                    artist_name.as_deref(),
                )
            });
            if let Some(group) = about_group {
                ex.append(&group);
            } else if let Some(review) = review {
                let group = adw::PreferencesGroup::new();
                group.set_title("About This Album");
                let text = label(&review, &["dim"]);
                text.set_wrap(true);
                text.set_selectable(true);
                text.set_margin_start(12);
                text.set_margin_end(12);
                text.set_margin_top(12);
                text.set_margin_bottom(12);
                group.add(&text);
                ex.append(&group);
            }
            if let (false, Some(artist)) = (more.is_empty(), artist2) {
                ex.append(&shelf(
                    &format!("More by {artist}"),
                    None,
                    None,
                    more.iter().map(|a| album_card(&e, a, CARD_SIDE)).collect(),
                ));
            }
        },
    );
    body.upcast()
}

fn numbered_list(
    env: &Env,
    songs: &[Song],
    all: &[Song],
    source: &str,
    artist: Option<&str>,
    selection: &TrackSelection,
) -> gtk::Widget {
    let list = gtk::ListBox::new();
    let actions = crate::row_actions::RowActions::on(&list);
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("track-list");
    let all = Rc::new(all.to_vec());
    for song in songs {
        let row = SongRowView::new(env, RowStyle::Numbered);
        row.bind(song, None, None, artist);
        let item = gtk::ListBoxRow::new();
        item.set_child(Some(&selection.row(&row.root, song)));
        let (sel, e, s, all, source) = (
            selection.clone(),
            env.clone(),
            song.clone(),
            all.clone(),
            source.to_string(),
        );
        let index = all.iter().position(|x| x.id == song.id).unwrap_or(0);
        actions.add(&item, move || {
            sel.activate(&s, || e.play(all.to_vec(), index, &source, false))
        });
        list.append(&item);
    }
    list.upcast()
}

fn describe(detail: &AlbumDetail, songs: &[Song]) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(first) = songs.first()
        && let Some(suffix) = first.suffix.as_ref().map(|s| s.to_uppercase())
        && songs
            .iter()
            .all(|s| s.suffix.as_ref().map(|x| x.to_uppercase()).as_deref() == Some(suffix.as_str()))
    {
        match (first.bit_depth, first.sampling_rate) {
            (Some(depth), Some(rate))
                if depth > 0
                    && rate > 0
                    && songs
                        .iter()
                        .all(|s| s.bit_depth == Some(depth) && s.sampling_rate == Some(rate)) =>
            {
                let khz = rate as f64 / 1000.0;
                let k = if khz == khz.round() {
                    format!("{}", khz as i64)
                } else {
                    format!("{khz:.1}")
                };
                parts.push(format!("{suffix} {depth}/{k}"));
            }
            _ => parts.push(suffix),
        }
    }
    if let Some(labels) = &detail.record_labels {
        let names: Vec<&str> = labels
            .iter()
            .map(|l| l.name.as_str())
            .filter(|n| !n.is_empty())
            .collect();
        if !names.is_empty() {
            parts.push(names.join(", "));
        }
    }
    if let Some(released) = detail
        .original_release_date
        .as_ref()
        .or(detail.release_date.as_ref())
        .and_then(|d| d.spelled_out())
    {
        parts.push(format!("Released {released}"));
    }
    let genres = detail
        .genres
        .as_ref()
        .map(|g| music_core::genre::MainGenre::usable(&g.iter().map(|n| n.name.clone()).collect::<Vec<_>>()));
    match genres {
        Some(g) if !g.is_empty() => parts.push(g.join(", ")),
        _ => {
            if let Some(genre) = detail.genre.as_ref().filter(|g| !g.is_empty()) {
                parts.push(genre.clone());
            }
        }
    }
    parts
}

pub fn start_radio(app: &std::sync::Arc<music_engine::app::App>, name: &str, songs: &[Song]) {
    use rand::seq::IndexedRandom;
    let Some(seed) = songs.choose(&mut rand::rng()).cloned() else {
        return;
    };
    let (a, name, ids) = (
        app.clone(),
        name.to_string(),
        songs.iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
    );
    let a2 = a.clone();
    a.runtime.spawn(async move {
        let scope = a2.library_scope();
        let mix = station_service::mix(&a2, &seed, &scope, 50).await;
        let title = format!("{name} Radio");
        crate::actions::start_radio(&a2, &title, mix, Some(Station::radio(ids, &title)));
    });
}
