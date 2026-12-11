//! An artist: their picture across the top, Play, Shuffle and Radio over the most popular
//! songs, the discography split Plexamp's way, what they appear on, who sounds like them,
//! and what the server knows of them. (Swift: `ArtistPage`, `ArtistHero`.)

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::cache::CacheKey;
use music_core::facets::LibraryFacets;
use music_core::models::{Album, ArtistDetail, Song};
use music_core::subsonic::StarKind;
use music_engine::station_service;
use music_engine::stations::Station;
use music_engine::user_state::UserStateStore;

use crate::components::{self, CARD_SIDE, RowStyle, SongRowView, album_card, artist_card, label, shelf};
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions};
use crate::pages::album::{page_cover, pill, set_page_cover};

const POPULAR_STEP: usize = 5;

pub struct ArtistRef {
    pub id: String,
    pub name: String,
    pub cover_art: Option<String>,
}

/// The picture cropped to fill, the name over its lower edge.
struct Hero {
    root: gtk::Overlay,
    picture: gtk::Picture,
    shown: RefCell<Option<String>>,
}

impl Hero {
    fn new(name: &str) -> Rc<Hero> {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
        scrim.add_css_class("hero-scrim");
        scrim.set_hexpand(true);
        scrim.set_vexpand(true);
        let title = label(name, &["hero-name"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_halign(gtk::Align::Fill);
        title.set_valign(gtk::Align::End);
        title.set_margin_bottom(18);
        title.set_margin_start(24);
        title.set_margin_end(24);
        let root = gtk::Overlay::new();
        root.set_child(Some(&picture));
        root.add_overlay(&scrim);
        root.add_overlay(&title);
        root.add_css_class("artist-hero");
        root.set_overflow(gtk::Overflow::Hidden);
        root.set_size_request(-1, 280);
        root.set_hexpand(true);
        Rc::new(Hero {
            root,
            picture,
            shown: RefCell::new(None),
        })
    }

    fn show(self: &Rc<Self>, env: &Env, cover: Option<&str>) {
        let Some(cover) = cover else { return };
        if self.shown.borrow().as_deref() == Some(cover) {
            return;
        }
        *self.shown.borrow_mut() = Some(cover.to_string());
        let me = self.clone();
        crate::artwork::load(env, cover, crate::artwork::Size::Full, move |texture| {
            if let Some(t) = texture {
                me.picture.set_paintable(Some(&t));
            }
        });
    }
}

fn artist_radio(env: &Env, id: &str, name: &str) {
    let (app, id, name) = (env.app.clone(), id.to_string(), name.to_string());
    let a = app.clone();
    app.runtime.spawn(async move {
        let scope = a.library_scope();
        let mix = station_service::artist_radio(&a, &id, &scope, 60).await;
        crate::actions::start_radio(
            &a,
            &format!("{name} Radio"),
            mix,
            Some(Station::artist_mix(vec![id.clone()], vec![name.clone()])),
        );
    });
}

pub fn make(env: &Env, artist: ArtistRef) -> Page {
    let app = env.app.clone();
    let artist = Rc::new(artist);
    let (e, a) = (env.clone(), artist.clone());
    let radio = components::icon_button(
        "network-wireless-symbolic",
        &["flat"],
        "Start Artist Radio",
        move || artist_radio(&e, &a.id, &a.name),
    );
    let body = gtk::Box::new(gtk::Orientation::Vertical, 28);
    let album_count = label("", &["hero-meta"]);
    let popular: Rc<RefCell<Vec<Song>>> = Rc::new(RefCell::new(Vec::new()));
    let (e, p, n) = (env.clone(), popular.clone(), artist.name.clone());
    let play = pill(
        "Play",
        "media-playback-start-symbolic",
        &["suggested-action", "pill"],
        move || e.play(p.borrow().clone(), 0, &n, false),
    );
    let (e, p, n) = (env.clone(), popular.clone(), artist.name.clone());
    let shuffle = pill(
        "Shuffle",
        "media-playlist-shuffle-symbolic",
        &["pill", "glass-pill"],
        move || e.play(p.borrow().clone(), 0, &n, true),
    );
    let r = radio.clone();
    let radio_pill = pill(
        "Radio",
        "network-wireless-symbolic",
        &["pill", "glass-pill"],
        move || {
            r.emit_clicked();
        },
    );
    let favourite = components::icon_button(
        "music-heart-symbolic",
        &["flat", "circular", "glass-pill"],
        "Favourite",
        || {},
    );
    favourite.set_valign(gtk::Align::Center);
    play.set_sensitive(false);
    shuffle.set_sensitive(false);
    let hero = Hero::new(&artist.name);
    hero.show(env, artist.cover_art.as_deref());
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    buttons.append(&play);
    buttons.append(&shuffle);
    buttons.append(&radio_pill);
    buttons.append(&favourite);
    album_count.set_hexpand(true);
    album_count.set_margin_start(8);
    buttons.append(&album_count);
    let top = gtk::Box::new(gtk::Orientation::Vertical, 16);
    top.append(&hero.root);
    top.append(&buttons);
    body.append(&top);
    let panels = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    panels.set_halign(gtk::Align::Start);
    let listening = crate::pages::stats::panel(
        env,
        music_engine::insights::ListeningSubject::artist(&artist.name, Some(&artist.id), artist.cover_art.as_deref()),
    );
    listening.set_valign(gtk::Align::Start);
    panels.append(&listening);
    let score = crate::pages::opinions::panel(
        env,
        music_engine::opinions::Item::artist(&artist.id, &artist.name, artist.cover_art.as_deref()),
        crate::pages::opinions::RankScope::Artist {
            id: artist.id.clone(),
            name: artist.name.clone(),
        },
        Rc::new(|| 0),
    );
    score.set_valign(gtk::Align::Start);
    panels.append(&score);
    body.append(&panels);
    let popular_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let shelves = gtk::Box::new(gtk::Orientation::Vertical, 28);
    let kind_shelves = gtk::Box::new(gtk::Orientation::Vertical, 28);
    shelves.append(&kind_shelves);
    body.append(&popular_box);
    body.append(&shelves);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(20);
    body.set_margin_bottom(20);
    let page = page::make(
        &artist.name,
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: false,
            tag: None,
        },
    );
    set_page_cover(&page.page, artist.cover_art.as_deref());

    let show: Rc<dyn Fn(&ArtistDetail)> = {
        let (env, ac, hero, page_ref, ks, artist) = (
            env.clone(),
            album_count.clone(),
            hero.clone(),
            page.page.clone(),
            kind_shelves.clone(),
            artist.clone(),
        );
        Rc::new(move |detail: &ArtistDetail| {
            ac.set_text(
                &detail
                    .album_count
                    .map(|c| {
                        if c == 1 {
                            "1 album".to_string()
                        } else {
                            format!("{c} albums")
                        }
                    })
                    .unwrap_or_default(),
            );
            if let Some(cover) = &detail.cover_art {
                hero.show(&env, Some(cover));
                if page_cover(&page_ref).is_none() {
                    set_page_cover(&page_ref, Some(cover));
                }
            }
            while let Some(c) = ks.first_child() {
                ks.remove(&c);
            }
            for (kind, albums) in LibraryFacets::by_release_kind(&detail.album.clone().unwrap_or_default()) {
                ks.append(&album_shelf(&env, kind.title(), &artist.name, &albums));
            }
        })
    };
    if let Some(saved) = app.cache.load::<ArtistDetail>(&CacheKey::artist(&artist.id)) {
        show(&saved);
    }
    let starred_on_server = Rc::new(Cell::new(false));
    let (a2, id, sos) = (app.clone(), artist.id.clone(), starred_on_server.clone());
    favourite.connect_clicked(move |_| {
        let starred = a2.user_state.is_starred_id(&id, sos.get());
        UserStateStore::toggle_star_id(&a2, &id, StarKind::Artist, starred);
    });
    let (a2, id, sos) = (app.clone(), artist.id.clone(), starred_on_server.clone());
    env.hub.watch(&favourite, move |b, _| {
        let starred = a2.user_state.is_starred_id(&id, sos.get());
        if starred {
            b.add_css_class("accent");
        } else {
            b.remove_css_class("accent");
        }
        b.set_tooltip_text(Some(if starred { "Remove Favourite" } else { "Favourite" }));
    });
    // The detail, then the popular songs, then the rest.
    let (e, a, sh, sos) = (env.clone(), artist.clone(), show.clone(), starred_on_server.clone());
    let (pb, sv, pl, play2, shuffle2) = (
        popular_box.clone(),
        shelves.clone(),
        popular.clone(),
        play.clone(),
        shuffle.clone(),
    );
    let a3 = app.clone();
    let id = artist.id.clone();
    env.load(
        async move {
            let client = a3.tasks_client();
            let id2 = id.clone();
            let c2 = client.clone_for_tasks();
            let detail = a3
                .cached::<ArtistDetail, _, _>(&CacheKey::artist(&id), move || {
                    let client = c2.clone_for_tasks();
                    let id = id2.clone();
                    async move { client.artist_detail(&id).await.map_err(|e| e.message()) }
                })
                .await?;
            // An artist in both libraries: the page as the library chosen holds it.
            let scope = a3.library_scope();
            Some(music_engine::station_service::artist_in_scope(&a3, detail, &scope).await)
        },
        move |detail| {
            if let Some(detail) = &detail {
                sh(detail);
                sos.set(detail.starred.is_some());
                e.hub.update(|_| {});
            }
            let own: HashSet<String> = detail
                .as_ref()
                .and_then(|d| d.album.clone())
                .unwrap_or_default()
                .into_iter()
                .map(|a| a.id)
                .collect();
            load_songs(&e, &a, own, pb, sv, pl, play2, shuffle2);
        },
    );
    // Made and wired as in Swift, which never puts it in the header: Radio is the pill.
    let _ = radio;
    page
}

#[allow(clippy::too_many_arguments)]
fn load_songs(
    env: &Env,
    artist: &Rc<ArtistRef>,
    own: HashSet<String>,
    popular_box: gtk::Box,
    shelves: gtk::Box,
    popular: Rc<RefCell<Vec<Song>>>,
    play: gtk::Button,
    shuffle: gtk::Button,
) {
    let (app, id, name) = (env.app.clone(), artist.id.clone(), artist.name.clone());
    let (e, a) = (env.clone(), artist.clone());
    env.load(
        async move {
            let client = app.tasks_client();
            let (id2, c2) = (id.clone(), client.clone_for_tasks());
            let key = CacheKey::artist_songs(&id);
            let catalogue = app.cached::<Vec<Song>, _, _>(&key, move || {
                let client = c2.clone_for_tasks();
                let id = id2.clone();
                async move { client.artist_songs(&id).await.map_err(|e| e.message()) }
            });
            let (chart, catalogue) = tokio::join!(client.top_songs(&name, 50), catalogue);
            let scope = app.library_scope();
            let (chart, catalogue) = tokio::join!(
                music_engine::station_service::keeping(&app, chart.unwrap_or_default(), &scope),
                music_engine::station_service::keeping(&app, catalogue.unwrap_or_default(), &scope)
            );
            LibraryFacets::popular(&chart, &catalogue)
        },
        move |songs| {
            if !songs.is_empty() {
                *popular.borrow_mut() = songs.clone();
                play.set_sensitive(true);
                shuffle.set_sensitive(true);
                show_popular(&e, &songs, &a.name, &popular_box);
            }
            load_more(&e, &a, own, shelves);
        },
    );
}

fn load_more(env: &Env, artist: &Rc<ArtistRef>, own: HashSet<String>, shelves: gtk::Box) {
    let (app, id, name) = (env.app.clone(), artist.id.clone(), artist.name.clone());
    let (e, a) = (env.clone(), artist.clone());
    env.load(
        async move {
            let client = app.tasks_client();
            let (info, found, sonic, record) = tokio::join!(
                client.artist_info(&id, 15),
                client.search_in(&name, 0, 0, 200, &music_core::cache::LibraryScope::All),
                app.sonic.similar_artists(&app, &id, 15),
                music_engine::about::artist(&app, &id, &name)
            );
            let about = match record {
                music_engine::about::AboutAnswer::About(found) => Some(found),
                _ => None,
            };
            let appears_on = LibraryFacets::appears_on(&found.ok().and_then(|r| r.song).unwrap_or_default(), &id, &own);
            (info.ok(), appears_on, sonic.unwrap_or_default(), about)
        },
        move |(info, appears_on, sonic, about)| {
            if !appears_on.is_empty() {
                shelves.append(&album_shelf(&e, "Appears On", &a.name, &appears_on));
            }
            load_missing(&e, &a, &shelves);
            if !sonic.is_empty() {
                shelves.append(&shelf(
                    "Sonically Similar",
                    None,
                    None,
                    sonic.iter().map(|x| artist_card(&e, x, 96)).collect(),
                ));
            }
            let similar: Vec<_> = info
                .as_ref()
                .and_then(|i| i.similar_artist.clone())
                .unwrap_or_default()
                .into_iter()
                .filter(|x| !x.id.is_empty())
                .collect();
            if !similar.is_empty() {
                shelves.append(&shelf(
                    "Similar Artists",
                    None,
                    None,
                    similar.iter().map(|x| artist_card(&e, x, 96)).collect(),
                ));
            }
            // Who the artist is; else the server agents' biography, when they have one.
            let about_group = about.as_ref().and_then(|about| {
                crate::record_about::group(&e, about, music_engine::about::RecordKind::Artist, &a.name, None)
            });
            if let Some(group) = about_group {
                shelves.append(&group);
            } else if let Some(biography) = info.and_then(|i| i.plain_biography()) {
                let group = adw::PreferencesGroup::new();
                group.set_title("About");
                let text = label(&biography, &["dim"]);
                text.set_wrap(true);
                text.set_selectable(true);
                {
                    let m = &text;
                    m.set_margin_start(12);
                    m.set_margin_end(12);
                    m.set_margin_top(12);
                    m.set_margin_bottom(12);
                }
                group.add(&text);
                shelves.append(&group);
            }
        },
    );
}

/// The artist's own albums and EPs the library does not have, from MusicBrainz, each one
/// tap from being got. Shown only when there are some: never while the request service
/// is away.
fn load_missing(env: &Env, artist: &Rc<ArtistRef>, shelves: &gtk::Box) {
    let (app, id, name) = (env.app.clone(), artist.id.clone(), artist.name.clone());
    let (e, a, shelves) = (env.clone(), artist.clone(), shelves.clone());
    env.load(
        async move {
            app.grab.refresh_availability(&app, false).await;
            if !app.grab.is_available() || name.is_empty() {
                return None;
            }
            let found = app.sonic.client(&app).catalog_artist(&id, &name).await.ok()?;
            Some(
                found
                    .albums
                    .into_iter()
                    .filter(|record| !record.have)
                    .collect::<Vec<_>>(),
            )
        },
        move |missing| {
            if let Some(missing) = missing.filter(|missing| !missing.is_empty()) {
                shelves.append(&crate::pages::requests::missing_albums(&e, &a.name, &missing));
            }
        },
    );
}

fn show_popular(env: &Env, songs: &[Song], artist: &str, container: &gtk::Box) {
    while let Some(c) = container.first_child() {
        container.remove(&c);
    }
    container.append(&label("Top Songs", &["shelf-title"]));
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("track-list");
    container.append(&list);
    let songs = Rc::new(songs.to_vec());
    let shown = Rc::new(Cell::new(0usize));
    let show: Rc<dyn Fn(usize)> = {
        let (env, list, songs, shown, artist) = (
            env.clone(),
            list.clone(),
            songs.clone(),
            shown.clone(),
            artist.to_string(),
        );
        Rc::new(move |count: usize| {
            let count = count.min(songs.len());
            while shown.get() > count {
                if let Some(row) = list.row_at_index(shown.get() as i32 - 1) {
                    list.remove(&row);
                }
                shown.set(shown.get() - 1);
            }
            for index in shown.get()..count {
                let row = SongRowView::new(&env, RowStyle::Artwork);
                row.bind(&songs[index], None, None, None);
                let item = gtk::ListBoxRow::new();
                item.set_child(Some(&row.root));
                let (e, s, a) = (env.clone(), songs.clone(), artist.clone());
                item.connect_activate(move |_| e.play(s.to_vec(), index, &a, false));
                list.append(&item);
            }
            shown.set(count.max(shown.get()));
        })
    };
    list.connect_row_activated(|_, row| row.emit_activate());
    show(POPULAR_STEP);
    if songs.len() <= POPULAR_STEP {
        return;
    }
    let more = gtk::Button::with_label("");
    more.add_css_class("flat");
    more.set_halign(gtk::Align::Start);
    let relabel = {
        let (more, songs, shown) = (more.clone(), songs.clone(), shown.clone());
        move || {
            let hidden = songs.len() as i64 - shown.get() as i64;
            more.set_label(&if hidden <= 0 {
                "Show Less".to_string()
            } else {
                format!("Show {} More", (POPULAR_STEP as i64).min(hidden))
            });
        }
    };
    relabel();
    let (s, sh, l, songs2) = (show.clone(), shown.clone(), list.clone(), songs.clone());
    more.connect_clicked(move |_| {
        if sh.get() >= songs2.len() {
            // Shortened, and the page moved up by what went, so the button stays put.
            let removed: f64 = (POPULAR_STEP..sh.get())
                .filter_map(|i| l.row_at_index(i as i32))
                .map(|r| r.height() as f64)
                .sum();
            s(POPULAR_STEP);
            if removed > 0.0
                && let Some(page) = l
                    .parent()
                    .and_then(|p| p.ancestor(gtk::ScrolledWindow::static_type()))
                    .and_then(|w| w.downcast::<gtk::ScrolledWindow>().ok())
            {
                let a = page.vadjustment();
                a.set_value((a.value() - removed).max(0.0));
            }
        } else {
            s(sh.get() + POPULAR_STEP);
        }
        relabel();
    });
    container.append(&more);
}

fn album_shelf(env: &Env, title: &str, artist: &str, albums: &[Album]) -> gtk::Widget {
    let more: Option<Box<dyn Fn()>> = if albums.len() > 2 {
        let (e, t, a) = (env.clone(), format!("{artist} · {title}"), albums.to_vec());
        Some(Box::new(move || {
            e.open(Destination::AlbumCollection {
                title: t.clone(),
                albums: a.clone(),
            })
        }))
    } else {
        None
    };
    shelf(
        title,
        None,
        more,
        albums.iter().map(|a| album_card(env, a, CARD_SIDE)).collect(),
    )
}
