//! The Library: its tabs, and every list of the library -- albums, artists, playlists,
//! genres, tracks, favourites, folders, facets. (Swift: `LibraryHub`, `AlbumList`,
//! `ArtistList`, `PlaylistList`, `LibraryLists`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::cache::CacheKey;
use music_core::genre::NameOrder;
use music_core::models::{Album, Artist, Genre, Playlist, Song, Starred2};
use music_core::search::SearchRanking;
use music_engine::library_index::Readiness;
use music_engine::playlists::Sort as PlaylistSort;
use music_engine::station_service::{self, StationService};
use music_engine::stations::Station;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{
    self, CARD_SIDE, RowStyle, album_card, artist_card, ellipsized, label, shelf, song_list, spinner,
};
use crate::env::{Destination, Env};
use crate::item_list::{ItemList, Layout, on_near_end};
use crate::menus;
use crate::page::{self, Loader, Page, PageOptions, status};
use crate::pages::home::scope_menu;

const TAB_KEY: &str = "library.tab";

fn whole(title: &str, content: &impl IsA<gtk::Widget>) -> Page {
    page::make(
        title,
        content,
        PageOptions {
            scrolls: false,
            clamp: None,
            heading: false,
            tag: None,
        },
    )
}

fn scrolling(title: &str, content: &impl IsA<gtk::Widget>) -> Page {
    page::make(
        title,
        content,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    )
}

fn margins(w: &impl IsA<gtk::Widget>, h: i32, v: i32) {
    w.set_margin_start(h);
    w.set_margin_end(h);
    w.set_margin_top(v);
    w.set_margin_bottom(v);
}

fn stack() -> gtk::Stack {
    let s = gtk::Stack::new();
    s.set_vexpand(true);
    s
}

/// A row that opens something, with a chevron. (Swift: `ActionRow(...).chevron()`.)
fn link_row(title: &str, icon: Option<&str>, suffix: Option<&str>, open: impl Fn() + 'static) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if let Some(icon) = icon {
        row.add_prefix(&gtk::Image::from_icon_name(icon));
    }
    if let Some(text) = suffix {
        row.add_suffix(&label(text, &["song-meta"]));
    }
    row.add_suffix(&crate::components::chevron());
    row.set_activatable(true);
    row.connect_activated(move |_| open());
    row
}

fn boxed_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}

// MARK: The hub

pub fn hub(env: &Env) -> Page {
    type Make = fn(&Env) -> Page;
    let tabs: Vec<(&'static str, &'static str, Make)> = vec![
        ("playlists", "Playlists", playlist_list as Make),
        ("artists", "Artists", artist_list as Make),
        ("albums", "Albums", |e| album_list(e, "alphabeticalByName", None, None)),
        ("tracks", "Tracks", tracks_page as Make),
        ("genres", "Genres", genre_list as Make),
        ("more", "More", more as Make),
    ];
    let tabs = Rc::new(tabs);
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::None);
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    let built: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
    let switchers: Rc<RefCell<Vec<Vec<gtk::ToggleButton>>>> = Rc::new(RefCell::new(Vec::new()));
    let choose: Rc<RefCell<Option<Rc<dyn Fn(&'static str)>>>> = Rc::new(RefCell::new(None));
    let f: Rc<dyn Fn(&'static str)> = {
        let (env, stack, tabs, built, switchers, choose) = (
            env.clone(),
            stack.clone(),
            tabs.clone(),
            built.clone(),
            switchers.clone(),
            choose.clone(),
        );
        Rc::new(move |name: &'static str| {
            if !built.borrow().contains(&name) {
                if let Some((_, _, make)) = tabs.iter().find(|t| t.0 == name) {
                    built.borrow_mut().push(name);
                    let page = make(&env);
                    let toggles: Vec<gtk::ToggleButton> = tabs
                        .iter()
                        .map(|(other, title, _)| {
                            let t = gtk::ToggleButton::with_label(title);
                            t.add_css_class("flat");
                            t.add_css_class("library-tab");
                            let (c, other) = (choose.clone(), *other);
                            t.connect_toggled(move |b| {
                                if b.is_active() {
                                    if let Some(f) = c.borrow().clone() {
                                        f(other);
                                    }
                                }
                            });
                            t
                        })
                        .collect();
                    for t in toggles.iter().skip(1) {
                        t.set_group(Some(&toggles[0]));
                    }
                    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                    strip.add_css_class("library-tabs");
                    for t in &toggles {
                        strip.append(t);
                    }
                    let scroller = gtk::ScrolledWindow::new();
                    scroller.set_child(Some(&strip));
                    scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
                    scroller.set_propagate_natural_width(true);
                    page.header.set_title_widget(Some(&scroller));
                    switchers.borrow_mut().push(toggles);
                    env.add_nav_buttons(&page.header);
                    stack.add_named(&page.page, Some(name));
                }
            }
            for toggles in switchers.borrow().iter() {
                for (toggle, tab) in toggles.iter().zip(tabs.iter()) {
                    if toggle.is_active() != (tab.0 == name) {
                        toggle.set_active(tab.0 == name);
                    }
                }
            }
            stack.set_visible_child_name(name);
            env.app.settings.set(TAB_KEY, name.to_string());
        })
    };
    *choose.borrow_mut() = Some(f.clone());
    let remembered = env.app.settings.string(TAB_KEY);
    let first = tabs
        .iter()
        .find(|t| Some(t.0) == remembered.as_deref())
        .map(|t| t.0)
        .unwrap_or("albums");
    f(first);
    let page = adw::NavigationPage::new(&stack, "Library");
    page.set_tag(Some("library"));
    // The tabs carry their own headers; this one is never shown.
    Page {
        page,
        header: adw::HeaderBar::new(),
        scroller: None,
    }
}

fn more(env: &Env) -> Page {
    let app = env.app.clone();
    let row = |title: &str, icon: &str, destination: Destination| {
        let e = env.clone();
        link_row(title, Some(icon), None, move || e.open(destination.clone()))
    };
    let main = adw::PreferencesGroup::new();
    main.add(&row("Stations", "network-wireless-symbolic", Destination::Stations));
    let facets = adw::PreferencesGroup::new();
    for (raw, title, icon) in [
        ("compilations", "Compilations", "view-dual-symbolic"),
        ("soundtracks", "Soundtracks", "camera-video-symbolic"),
        ("live", "Live", "audio-input-microphone-symbolic"),
        ("singles", "Singles & EPs", "media-optical-symbolic"),
        ("labels", "Record Labels", "music-tag-symbolic"),
        ("moods", "Moods", "face-smile-symbolic"),
    ] {
        facets.add(&row(title, icon, Destination::LibraryFacet(raw.into())));
    }
    facets.add(&row("Folders", "folder-symbolic", Destination::Folder(None)));
    let downloads = row("Downloads", "folder-download-symbolic", Destination::Downloads);
    let count = label("", &["dim"]);
    downloads.add_suffix(&count);
    let a = app.clone();
    env.hub.watch(&count, move |c, _| {
        let total = a.downloads.lock().unwrap().catalog().entries.len();
        c.set_text(&if total > 0 { total.to_string() } else { String::new() });
    });
    let more = adw::PreferencesGroup::new();
    more.add(&row("Favourites", "music-heart-symbolic", Destination::Favorites));
    more.add(&downloads);
    more.add(&row("Stats", "x-office-spreadsheet-symbolic", Destination::Stats));
    more.add(&row(
        "Rank Songs",
        "view-sort-descending-symbolic",
        Destination::Rank("all".into()),
    ));
    let recent = gtk::FlowBox::new();
    recent.set_column_spacing(12);
    recent.set_row_spacing(12);
    recent.set_min_children_per_line(2);
    recent.set_max_children_per_line(6);
    recent.set_homogeneous(true);
    recent.set_selection_mode(gtk::SelectionMode::None);
    let recent_group = adw::PreferencesGroup::new();
    recent_group.set_title("Recently Added");
    let e = env.clone();
    recent_group.set_header_suffix(Some(&components::button("See All", &["flat", "see-all"], move || {
        e.open(Destination::Albums("newest".into()))
    })));
    recent_group.add(&recent);
    recent_group.set_visible(false);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    content.append(&main);
    content.append(&facets);
    content.append(&more);
    content.append(&recent_group);
    margins(&content, 12, 24);
    let (e, rg, rf) = (env.clone(), recent_group.clone(), recent.clone());
    let last_scope = Rc::new(Cell::new(u64::MAX));
    env.hub.watch(&content, move |_, hub| {
        if last_scope.replace(hub.scope) == hub.scope {
            return;
        }
        let (client, scope) = (e.client(), e.app.library_scope());
        let (e2, rg, rf) = (e.clone(), rg.clone(), rf.clone());
        e.load(
            async move {
                client
                    .albums_in("newest", 12, 0, &scope, None)
                    .await
                    .unwrap_or_default()
            },
            move |albums| {
                while let Some(child) = rf.first_child() {
                    rf.remove(&child);
                }
                for album in &albums {
                    rf.append(&album_card(&e2, album, CARD_SIDE));
                }
                rg.set_visible(!albums.is_empty());
            },
        );
    });
    let page = scrolling("More", &content);
    page.header.pack_end(&scope_menu(env));
    page
}

// MARK: Albums

const ALBUM_PAGE: i64 = 100;
const DOWNLOADED_ONLY: &str = "library.downloadedOnly";

struct AlbumListState {
    env: Env,
    genre: Option<String>,
    decade: Option<i64>,
    sort: RefCell<String>,
    grid: ItemList<Album>,
    stack: gtk::Stack,
    status: adw::Bin,
    albums: RefCell<Vec<Album>>,
    loading: Cell<bool>,
    can_load_more: Cell<bool>,
    generation: Cell<u64>,
}

pub const ALBUM_SORTS: [(&str, &str); 5] = [
    ("recent", "Recently Played"),
    ("newest", "Recently Added"),
    ("frequent", "Most Played"),
    ("alphabeticalByName", "A–Z"),
    ("random", "Random"),
];

pub fn album_list(env: &Env, sort: &str, genre: Option<&str>, decade: Option<i64>) -> Page {
    let state = album_list_state(env, sort, genre, decade);
    let title = genre
        .map(String::from)
        .or_else(|| decade.map(|d| format!("{d}s")))
        .unwrap_or_else(|| "Albums".into());
    let page = whole(&title, &state.stack);
    if genre.is_none() && decade.is_none() {
        let s = state.clone();
        let sort_button = menus::menu_button("view-sort-descending-symbolic", &["flat"], "Sort", move || {
            let current = s.sort.borrow().clone();
            let (a, b) = (s.clone(), s.clone());
            let on = a.env.app.settings.bool_or(DOWNLOADED_ONLY, false);
            vec![
                vec![menus::choice(
                    "Sort",
                    ALBUM_SORTS
                        .iter()
                        .map(|(r, t)| (r.to_string(), t.to_string()))
                        .collect(),
                    &current,
                    move |raw| {
                        *a.sort.borrow_mut() = raw;
                        reload_albums(&a);
                    },
                )],
                vec![menus::toggle("Downloaded Only", on, move |on| {
                    b.env.app.settings.set(DOWNLOADED_ONLY, on);
                    reload_albums(&b);
                })],
            ]
        });
        page.header.pack_end(&sort_button);
        page.header.pack_end(&scope_menu(env));
    }
    page
}

pub fn embedded_albums(env: &Env, genre: &str) -> gtk::Widget {
    album_list_state(env, "newest", Some(genre), None)
        .stack
        .clone()
        .upcast()
}

fn album_list_state(env: &Env, sort: &str, genre: Option<&str>, decade: Option<i64>) -> Rc<AlbumListState> {
    let grid = components::album_grid(env);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&grid.view));
    scroller.set_vexpand(true);
    let stack = stack();
    stack.add_named(&scroller, Some("grid"));
    stack.add_named(&spinner(32), Some("loading"));
    let status = adw::Bin::new();
    stack.add_named(&status, Some("status"));
    let state = Rc::new(AlbumListState {
        env: env.clone(),
        genre: genre.map(String::from),
        decade,
        sort: RefCell::new(sort.to_string()),
        grid,
        stack,
        status,
        albums: RefCell::new(Vec::new()),
        loading: Cell::new(false),
        can_load_more: Cell::new(true),
        generation: Cell::new(0),
    });
    crate::reactive::keep(&state.stack, state.clone());
    let weak = Rc::downgrade(&state);
    on_near_end(&scroller, 600.0, move || {
        if let Some(s) = weak.upgrade() {
            load_more_albums(&s);
        }
    });
    let weak = Rc::downgrade(&state);
    let last = Rc::new(Cell::new((u64::MAX, false)));
    let last_downloads = Rc::new(Cell::new(u64::MAX));
    env.hub.watch(&state.stack, move |_, hub| {
        let Some(s) = weak.upgrade() else { return };
        let key = (hub.scope, hub.server_silent);
        if last.replace(key) != key {
            reload_albums(&s);
        } else if last_downloads.replace(hub.downloads) != hub.downloads && filtering_to_downloads(&s) {
            show_downloaded(&s);
        }
    });
    state
}

fn filtering_to_downloads(s: &AlbumListState) -> bool {
    s.env.app.settings.bool_or(DOWNLOADED_ONLY, false) || s.env.app.is_server_unreachable()
}

fn show_downloaded(s: &AlbumListState) {
    let mut downloaded = s.env.app.downloads.lock().unwrap().catalog().downloaded_albums();
    if let Some(genre) = &s.genre {
        downloaded.retain(|a| music_core::genre::album_has_genre(a, genre));
    }
    let empty = downloaded.is_empty();
    s.grid.set(downloaded);
    if empty {
        s.status.set_child(Some(&status(
            "folder-download-symbolic",
            "Nothing Downloaded",
            Some("Albums you download appear here, and play with no server at all."),
        )));
        s.stack.set_visible_child_name("status");
    } else {
        s.stack.set_visible_child_name("grid");
    }
}

fn reload_albums(s: &Rc<AlbumListState>) {
    s.generation.set(s.generation.get() + 1);
    s.albums.borrow_mut().clear();
    s.can_load_more.set(true);
    s.loading.set(false);
    if filtering_to_downloads(s) {
        show_downloaded(s);
        return;
    }
    s.grid.set(Vec::new());
    s.stack.set_visible_child_name("loading");
    if *s.sort.borrow() == "alphabeticalByName" && s.genre.is_none() && s.decade.is_none() {
        load_alphabetical(s);
    } else {
        load_more_albums(s);
    }
}

fn load_alphabetical(s: &Rc<AlbumListState>) {
    s.loading.set(true);
    let current = s.generation.get();
    let app = s.env.app.clone();
    let scope = app.library_scope();
    let weak = Rc::downgrade(s);
    let (a, sc) = (app.clone(), scope.clone());
    s.env
        .load(async move { a.library_index.ensure_loaded(&a, &sc).await }, move |_| {
            let Some(s) = weak.upgrade() else { return };
            if s.generation.get() != current {
                return;
            }
            s.loading.set(false);
            let albums = app.library_index.albums();
            if app.library_index.readiness(&scope) != Readiness::Ready || albums.is_empty() {
                load_more_albums(&s);
                return;
            }
            *s.albums.borrow_mut() = albums.to_vec();
            s.can_load_more.set(false);
            s.grid.set(NameOrder::sorted(&albums));
            s.stack.set_visible_child_name("grid");
        });
}

fn load_more_albums(s: &Rc<AlbumListState>) {
    if s.loading.get() || !s.can_load_more.get() || filtering_to_downloads(s) {
        return;
    }
    s.loading.set(true);
    let current = s.generation.get();
    let offset = s.albums.borrow().len() as i64;
    let app = s.env.app.clone();
    let (sort, genre, decade, scope) = (s.sort.borrow().clone(), s.genre.clone(), s.decade, app.library_scope());
    let weak = Rc::downgrade(s);
    s.env.load(
        async move {
            let client = app.client.read().unwrap().clone_for_tasks();
            if let Some(decade) = decade {
                return client
                    .albums_by_year(decade, decade + 9, ALBUM_PAGE, offset, &scope)
                    .await
                    .ok();
            }
            if offset == 0 && genre.is_none() {
                app.begin_load_pass();
                let (sort2, scope2) = (sort.clone(), scope.clone());
                return app
                    .cached::<Vec<Album>, _, _>(&CacheKey::album_list(&sort, &scope.cache_key()), move || {
                        let client = client.clone_for_tasks();
                        let (sort, scope) = (sort2.clone(), scope2.clone());
                        async move {
                            client
                                .albums_in(&sort, 100, 0, &scope, None)
                                .await
                                .map_err(|e| e.message())
                        }
                    })
                    .await;
            }
            client
                .albums_in(&sort, ALBUM_PAGE, offset, &scope, genre.as_deref())
                .await
                .ok()
        },
        move |page| {
            let Some(s) = weak.upgrade() else { return };
            if s.generation.get() != current {
                return;
            }
            s.loading.set(false);
            let Some(page) = page else {
                s.can_load_more.set(false);
                if s.albums.borrow().is_empty() {
                    s.status.set_child(Some(&Loader::offline()));
                    s.stack.set_visible_child_name("status");
                }
                return;
            };
            let count = page.len() as i64;
            s.albums.borrow_mut().extend(page);
            s.can_load_more.set(count == ALBUM_PAGE && *s.sort.borrow() != "random");
            let shown = SearchRanking::one_of_each_albums(&s.albums.borrow());
            let empty = s.albums.borrow().is_empty();
            s.grid.set(if *s.sort.borrow() == "alphabeticalByName" {
                NameOrder::sorted(&shown)
            } else {
                shown
            });
            if empty {
                s.status
                    .set_child(Some(&status("folder-music-symbolic", "No Albums", None)));
                s.stack.set_visible_child_name("status");
            } else {
                s.stack.set_visible_child_name("grid");
            }
        },
    );
}

pub fn album_collection(env: &Env, title: &str, albums: &[Album]) -> Page {
    whole(title, &album_collection_grid(env, albums, "No Albums"))
}

fn album_collection_grid(env: &Env, albums: &[Album], empty: &str) -> gtk::Widget {
    if albums.is_empty() {
        return status("media-optical-symbolic", empty, None);
    }
    let grid = components::album_grid(env);
    grid.set(albums.to_vec());
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&grid.view));
    scroller.set_vexpand(true);
    crate::reactive::keep(&scroller, grid);
    scroller.upcast()
}

// MARK: Artists

#[derive(Clone)]
struct ArtistRowCell {
    root: gtk::Box,
    artwork: ArtworkView,
    name: gtk::Label,
    heart: gtk::Image,
    count: gtk::Label,
    artist: Rc<RefCell<Option<Artist>>>,
}

impl ArtistRowCell {
    fn new(env: &Env) -> ArtistRowCell {
        let artwork = ArtworkView::new(Some(40), Shape::Round);
        let name = ellipsized("", &[]);
        name.set_hexpand(true);
        let heart = gtk::Image::from_icon_name("music-heart-symbolic");
        heart.set_pixel_size(14);
        heart.add_css_class("accent");
        let count = label("", &["song-meta"]);
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.append(&artwork.root);
        root.append(&name);
        root.append(&heart);
        root.append(&count);
        margins(&root, 12, 4);
        let cell = ArtistRowCell {
            root,
            artwork,
            name,
            heart,
            count,
            artist: Rc::new(RefCell::new(None)),
        };
        let (e, a) = (env.clone(), cell.artist.clone());
        menus::context_menu(&cell.root, move || {
            a.borrow().as_ref().map(|artist| crate::actions::artist(&e, artist))
        });
        let (c, app) = (cell.clone(), env.app.clone());
        env.hub.watch(&cell.root, move |_, _| {
            if let Some(artist) = c.artist.borrow().as_ref() {
                c.heart.set_visible(app.user_state.artist_starred(artist));
            }
        });
        cell
    }

    fn bind(&self, env: &Env, artist: &Artist) {
        *self.artist.borrow_mut() = Some(artist.clone());
        self.name.set_text(&artist.name);
        self.count
            .set_text(&artist.album_count.map(|c| c.to_string()).unwrap_or_default());
        self.artwork
            .show(env, artist.cover_art.as_deref(), Size::Thumb, &artist.name);
        self.heart.set_visible(env.app.user_state.artist_starred(artist));
    }
}

pub fn artist_list(env: &Env) -> Page {
    let app = env.app.clone();
    let filter = gtk::SearchEntry::new();
    filter.set_placeholder_text(Some("Filter artists"));
    let all: Rc<RefCell<Vec<Artist>>> = Rc::new(RefCell::new(Vec::new()));
    let sections: Rc<RefCell<Vec<(String, usize)>>> = Rc::new(RefCell::new(Vec::new()));
    let (e, e2) = (env.clone(), env.clone());
    let e3 = env.clone();
    let list: ItemList<Artist> = ItemList::new(
        Layout::List,
        move || {
            let cell = ArtistRowCell::new(&e);
            (cell.root.clone().upcast(), cell)
        },
        move |cell: &ArtistRowCell, artist: &Artist, _| cell.bind(&e2, artist),
        Some(Box::new(move |artist: &Artist, _, _| {
            e3.open(Destination::Artist {
                id: artist.id.clone(),
                name: artist.name.clone(),
                cover_art: artist.cover_art.clone(),
            })
        })),
    );
    // Its own column beside the list, not over it, where it hid the album counts.
    let rail = gtk::Box::new(gtk::Orientation::Vertical, 0);
    rail.add_css_class("alphabet-rail");
    rail.set_valign(gtk::Align::Center);
    rail.set_margin_start(4);
    rail.set_margin_end(4);
    rail.set_margin_top(8);
    rail.set_margin_bottom(8);
    let stack = stack();
    stack.add_named(&spinner(32), Some("loading"));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&list.view));
    scroller.set_hexpand(true);
    scroller.set_vexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.append(&scroller);
    row.append(&rail);
    stack.add_named(&row, Some("list"));
    let empty = adw::Bin::new();
    stack.add_named(&empty, Some("empty"));
    let apply: Rc<dyn Fn()> = {
        let (filter, all, sections, list, rail, stack, empty, scroller) = (
            filter.clone(),
            all.clone(),
            sections.clone(),
            list.clone(),
            rail.clone(),
            stack.clone(),
            empty.clone(),
            scroller.clone(),
        );
        Rc::new(move || {
            let text = filter.text().trim().to_lowercase();
            let shown: Vec<Artist> = if text.is_empty() {
                all.borrow().clone()
            } else {
                all.borrow()
                    .iter()
                    .filter(|a| a.name.to_lowercase().contains(&text))
                    .cloned()
                    .collect()
            };
            let none = shown.is_empty();
            list.set(shown);
            while let Some(child) = rail.first_child() {
                rail.remove(&child);
            }
            let total = all.borrow().len();
            rail.set_visible(text.is_empty() && total > 40);
            if rail.is_visible() {
                for (letter, first) in sections.borrow().iter() {
                    let (first, sc, count) = (*first, scroller.clone(), total);
                    rail.append(&components::button(letter, &["flat", "alphabet-letter"], move || {
                        let a = sc.vadjustment();
                        a.set_value(a.upper() * first as f64 / count.max(1) as f64);
                    }));
                }
            }
            if none {
                empty.set_child(Some(&status(
                    "avatar-default-symbolic",
                    if total == 0 { "No Artists" } else { "No Matches" },
                    None,
                )));
                stack.set_visible_child_name("empty");
            } else {
                stack.set_visible_child_name("list");
            }
        })
    };
    let a = apply.clone();
    filter.connect_search_changed(move |_| a());
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(600);
    clamp.set_child(Some(&filter));
    margins(&filter, 12, 12);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&clamp);
    body.append(&stack);
    crate::reactive::keep(&body, list);
    let last = Rc::new(Cell::new(u64::MAX));
    let (e, st) = (env.clone(), stack.clone());
    env.hub.watch(&body, move |_, hub| {
        if last.replace(hub.scope) == hub.scope {
            return;
        }
        st.set_visible_child_name("loading");
        let (app, scope) = (e.app.clone(), e.app.library_scope());
        let (all, sections, apply) = (all.clone(), sections.clone(), apply.clone());
        e.load(
            async move {
                let client = app.client.read().unwrap().clone_for_tasks();
                app.begin_load_pass();
                let s2 = scope.clone();
                app.cached::<Vec<music_core::models::ArtistIndex>, _, _>(
                    &CacheKey::artist_index(&scope.cache_key()),
                    move || {
                        let client = client.clone_for_tasks();
                        let scope = s2.clone();
                        async move { client.artists(&scope).await.map_err(|e| e.message()) }
                    },
                )
                .await
                .unwrap_or_default()
            },
            move |indexes| {
                let mut position = 0;
                let mut found = Vec::new();
                let mut flat = Vec::new();
                for index in &indexes {
                    let artists = index.artist.clone().unwrap_or_default();
                    if !artists.is_empty() {
                        found.push((index.name.clone(), position));
                    }
                    position += artists.len();
                    flat.extend(artists);
                }
                *all.borrow_mut() = flat;
                *sections.borrow_mut() = found;
                apply();
            },
        );
    });
    let page = whole("Artists", &body);
    page.header.pack_end(&scope_menu(env));
    let _ = app;
    page
}

// MARK: Playlists

fn playlist_row(env: &Env, playlist: &Playlist) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(56), Shape::Thumb);
    artwork.show_playlist(
        env,
        playlist.cover_art.as_deref(),
        &playlist.id,
        Size::Thumb,
        &playlist.name,
    );
    let mut parts = Vec::new();
    if let Some(count) = playlist.song_count {
        parts.push(format!("{count} songs"));
    }
    if let Some(d) = playlist.duration {
        parts.push(long_duration(d));
    }
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    names.append(&ellipsized(&playlist.name, &[]));
    names.append(&label(&parts.join(" · "), &["caption", "dim"]));
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&artwork.root);
    row.append(&names);
    margins(&row, 12, 6);
    let (e, p) = (env.clone(), playlist.clone());
    menus::context_menu(&row, move || Some(crate::actions::playlist(&e, &p)));
    row.upcast()
}

pub fn long_duration(seconds: i64) -> String {
    let (h, m) = (seconds / 3600, seconds % 3600 / 60);
    if h > 0 {
        format!("{h} hr {m} min")
    } else {
        format!("{m} min")
    }
}

/// A row that can be dragged onto another of the same list (`prefix:index`), and dropped on.
fn draggable(row: &gtk::ListBoxRow, payload: String, on_drop: impl Fn(&str) -> bool + 'static) {
    let source = gtk::DragSource::new();
    source.set_actions(gtk::gdk::DragAction::MOVE);
    source.connect_prepare(move |_, _, _| Some(gtk::gdk::ContentProvider::for_value(&payload.to_value())));
    row.add_controller(source);
    let target = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
    target.connect_drop(move |_, value, _, _| value.get::<String>().map(|t| on_drop(&t)).unwrap_or(false));
    row.add_controller(target);
}

fn dropped(text: &str, prefix: &str) -> Option<usize> {
    text.strip_prefix(prefix)?.parse().ok()
}

pub fn playlist_list(env: &Env) -> Page {
    let app = env.app.clone();
    let pinned_heading = label("Pinned", &["heading"]);
    let pinned_list = boxed_list();
    let rest_heading = label("Playlists", &["heading"]);
    let list = boxed_list();
    let footer = label(
        "Playlists are shown from every library. Drag one to move it.",
        &["caption", "dim"],
    );
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for w in [
        pinned_heading.upcast_ref::<gtk::Widget>(),
        pinned_list.upcast_ref(),
        rest_heading.upcast_ref(),
        list.upcast_ref(),
        footer.upcast_ref(),
    ] {
        body.append(w);
    }
    margins(&body, 12, 24);
    let open_row = |list: &gtk::ListBox, env: &Env, playlist: &Playlist| -> gtk::ListBoxRow {
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&playlist_row(env, playlist)));
        row.set_activatable(true);
        let (e, p) = (env.clone(), playlist.clone());
        row.connect_activate(move |_| e.open(Destination::playlist(&p)));
        list.append(&row);
        row
    };
    let (e, pl, l, ph, rh, f) = (
        env.clone(),
        pinned_list.clone(),
        list.clone(),
        pinned_heading.clone(),
        rest_heading.clone(),
        footer.clone(),
    );
    env.hub.watch(&body, move |_, _| {
        let app = &e.app;
        let playlists = app.playlist_store.playlists();
        let split = app.arranged(&playlists);
        while let Some(c) = pl.first_child() {
            pl.remove(&c);
        }
        for (index, playlist) in split.pinned.iter().enumerate() {
            let row = open_row(&pl, &e, playlist);
            let (a, shown) = (app.clone(), split.pinned.clone());
            draggable(&row, format!("pinned:{index}"), move |text| {
                let Some(from) = dropped(text, "pinned:").filter(|f| *f != index) else {
                    return false;
                };
                a.move_pinned(from, if from < index { index + 1 } else { index }, &shown);
                true
            });
        }
        while let Some(c) = l.first_child() {
            l.remove(&c);
        }
        for (index, playlist) in split.rest.iter().enumerate() {
            let row = open_row(&l, &e, playlist);
            let (a, shown) = (app.clone(), split.rest.clone());
            // Moving one by hand makes the order his own: My Order in the sort menu.
            draggable(&row, format!("rest:{index}"), move |text| {
                let Some(from) = dropped(text, "rest:").filter(|f| *f != index) else {
                    return false;
                };
                a.move_rest(from, if from < index { index + 1 } else { index }, &shown);
                true
            });
        }
        ph.set_visible(!split.pinned.is_empty());
        pl.set_visible(!split.pinned.is_empty());
        rh.set_visible(!split.pinned.is_empty() && !split.rest.is_empty());
        if playlists.is_empty() {
            if app.playlist_store.is_loading() {
                let s = spinner(24);
                margins(&s, 24, 24);
                l.set_placeholder(Some(&s));
            } else {
                let page = adw::StatusPage::new();
                page.set_icon_name(Some("view-list-symbolic"));
                page.set_title("No Playlists");
                page.set_description(Some("Click + to make one, or add songs from any list."));
                page.add_css_class("compact");
                l.set_placeholder(Some(&page));
            }
        }
        f.set_visible(!playlists.is_empty());
    });
    let a = app.clone();
    env.load(async move { a.playlist_store.refresh_if_stale(&a, 60).await }, |_| {});
    let page = scrolling("Playlists", &body);
    let a = app.clone();
    let sort = menus::menu_button(
        "view-sort-descending-symbolic",
        &["flat"],
        "Sort Playlists",
        move || {
            let a = a.clone();
            vec![vec![menus::choice(
                "Sort",
                PlaylistSort::ALL
                    .iter()
                    .map(|s| (s.raw().to_string(), s.title().to_string()))
                    .collect(),
                a.playlist_sort().raw(),
                move |raw| {
                    if let Some(s) = PlaylistSort::from_raw(&raw) {
                        a.set_playlist_sort(s);
                    }
                },
            )]]
        },
    );
    let e = env.clone();
    let add = menus::menu_button("list-add-symbolic", &["flat"], "", move || {
        let e = e.clone();
        vec![vec![menus::action("New Playlist…", move || {
            crate::actions::new_playlist(&e, &[], "")
        })]]
    });
    let a = app.clone();
    let refresh = components::icon_button("view-refresh-symbolic", &["flat"], "Refresh", move || {
        let a2 = a.clone();
        a.runtime.spawn(async move { a2.playlist_store.load(&a2).await });
    });
    page.header.pack_end(&sort);
    page.header.pack_end(&add);
    page.header.pack_end(&refresh);
    page
}

// MARK: Genres

fn genre_radio(env: &Env, genre: &str) {
    let (app, genre) = (env.app.clone(), genre.to_string());
    let a = app.clone();
    app.runtime.spawn(async move {
        let client = a.client.read().unwrap().clone_for_tasks();
        let scope = a.library_scope();
        let mix = station_service::genre_mix(&client, &genre, &scope, 60).await;
        crate::actions::start_radio(&a, &format!("{genre} Radio"), mix, Some(Station::genre(&genre)));
    });
}

pub fn genre_list(env: &Env) -> Page {
    let loader = Loader::new();
    let last = Rc::new(Cell::new(u64::MAX));
    let (e, bin) = (env.clone(), loader.bin.clone());
    env.hub.watch(&loader.bin, move |_, hub| {
        if last.replace(hub.scope) == hub.scope {
            return;
        }
        let (app, scope) = (e.app.clone(), e.app.library_scope());
        let (e2, bin) = (e.clone(), bin.clone());
        e.load(
            async move {
                let client = app.client.read().unwrap().clone_for_tasks();
                app.begin_load_pass();
                let s2 = scope.clone();
                app.cached::<Vec<Genre>, _, _>(&CacheKey::genres(&scope.cache_key()), move || {
                    let client = client.clone_for_tasks();
                    let scope = s2.clone();
                    async move { client.genres(&scope).await.map_err(|e| e.message()) }
                })
                .await
            },
            move |genres| {
                let Some(mut genres) = genres else {
                    bin.set_child(Some(&Loader::offline()));
                    return;
                };
                if genres.is_empty() {
                    bin.set_child(Some(&status("applications-multimedia-symbolic", "No Genres", None)));
                    return;
                }
                genres.sort_by(|a, b| b.album_count.unwrap_or(0).cmp(&a.album_count.unwrap_or(0)));
                let list = boxed_list();
                for genre in genres {
                    let (e3, name) = (e2.clone(), genre.value.clone());
                    let row = link_row(
                        &genre.value,
                        None,
                        Some(&genre.album_count.map(|c| c.to_string()).unwrap_or_default()),
                        move || e3.open(Destination::Genre(name.clone())),
                    );
                    let (e4, name) = (e2.clone(), genre.value.clone());
                    menus::context_menu(&row, move || {
                        let (e5, n) = (e4.clone(), name.clone());
                        Some(vec![vec![menus::action("Genre Radio", move || genre_radio(&e5, &n))]])
                    });
                    list.append(&row);
                }
                margins(&list, 12, 24);
                bin.set_child(Some(&list));
            },
        );
    });
    let page = scrolling("Genres", &loader.bin);
    page.header.pack_end(&scope_menu(env));
    page
}

pub fn genre_page(env: &Env, genre: &str) -> Page {
    let stack = stack();
    stack.add_named(&embedded_albums(env, genre), Some("albums"));
    stack.add_named(&genre_songs(env, genre), Some("songs"));
    let albums = gtk::ToggleButton::with_label("Albums");
    let songs = gtk::ToggleButton::with_label("Songs");
    songs.set_group(Some(&albums));
    albums.set_active(true);
    let st = stack.clone();
    albums.connect_toggled(move |b| {
        if b.is_active() {
            st.set_visible_child_name("albums");
        }
    });
    let st = stack.clone();
    songs.connect_toggled(move |b| {
        if b.is_active() {
            st.set_visible_child_name("songs");
        }
    });
    let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    switcher.add_css_class("linked");
    switcher.append(&albums);
    switcher.append(&songs);
    let page = whole(genre, &stack);
    page.header.set_title_widget(Some(&switcher));
    let (e, g) = (env.clone(), genre.to_string());
    page.header.pack_end(&components::icon_button(
        "network-wireless-symbolic",
        &["flat"],
        "Genre Radio",
        move || genre_radio(&e, &g),
    ));
    page
}

/// A list paged from the server as it scrolls: `fetch(offset)` gives a page or nothing.
fn paged_songs(
    env: &Env,
    source: &str,
    page_size: usize,
    fetch: impl Fn(&Env, usize) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Vec<Song>>> + Send>> + 'static,
    empty: Option<gtk::Widget>,
) -> gtk::Widget {
    let list = components::long_song_list(env, source, RowStyle::Artwork);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&list.view));
    scroller.set_vexpand(true);
    let stack = stack();
    stack.add_named(&spinner(32), Some("loading"));
    stack.add_named(&scroller, Some("list"));
    if let Some(e) = &empty {
        stack.add_named(e, Some("empty"));
    }
    struct Paging {
        songs: Vec<Song>,
        fetched: usize,
        loading: bool,
        more: bool,
        generation: u64,
    }
    let state = Rc::new(RefCell::new(Paging {
        songs: Vec::new(),
        fetched: 0,
        loading: false,
        more: true,
        generation: 0,
    }));
    let fetch = Rc::new(fetch);
    let load_more: Rc<dyn Fn()> = {
        let (env, state, list, stack, fetch, has_empty) = (
            env.clone(),
            state.clone(),
            list.clone(),
            stack.clone(),
            fetch.clone(),
            empty.is_some(),
        );
        Rc::new(move || {
            let (offset, asked) = {
                let mut s = state.borrow_mut();
                if s.loading || !s.more {
                    return;
                }
                s.loading = true;
                (s.fetched, s.generation)
            };
            let (state, list, stack) = (state.clone(), list.clone(), stack.clone());
            env.load(fetch(&env, offset), move |page| {
                let mut s = state.borrow_mut();
                if s.generation != asked {
                    return;
                }
                s.loading = false;
                let Some(page) = page else {
                    if s.songs.is_empty() && has_empty {
                        stack.set_visible_child_name("empty");
                    }
                    return;
                };
                s.fetched += page.len();
                s.more = page.len() == page_size;
                let mut all = std::mem::take(&mut s.songs);
                all.extend(page);
                s.songs = SearchRanking::one_of_each_songs(&all);
                list.set(s.songs.clone());
                stack.set_visible_child_name(if s.songs.is_empty() && has_empty {
                    "empty"
                } else {
                    "list"
                });
            });
        })
    };
    let lm = load_more.clone();
    on_near_end(&scroller, 600.0, move || lm());
    let last = Rc::new(Cell::new(u64::MAX));
    let (st, l, sk, lm) = (state.clone(), list.clone(), stack.clone(), load_more.clone());
    env.hub.watch(&stack, move |_, hub| {
        if last.replace(hub.scope) == hub.scope {
            return;
        }
        {
            let mut s = st.borrow_mut();
            s.generation += 1;
            s.songs.clear();
            s.fetched = 0;
            s.more = true;
            s.loading = false;
        }
        l.set(Vec::new());
        sk.set_visible_child_name("loading");
        lm();
    });
    crate::reactive::keep(&stack, list);
    stack.upcast()
}

fn genre_songs(env: &Env, genre: &str) -> gtk::Widget {
    let genre = genre.to_string();
    paged_songs(
        env,
        &genre.clone(),
        100,
        move |env, offset| {
            let (client, scope, genre) = (env.client(), env.app.library_scope(), genre.clone());
            Box::pin(async move { client.songs_by_genre(&genre, 100, offset as i64, &scope).await.ok() })
        },
        None,
    )
}

pub fn tracks_page(env: &Env) -> Page {
    let empty = status(
        "view-list-symbolic",
        "No Tracks Listed",
        Some("This server does not list every track at once. Albums and Artists still have them all."),
    );
    let content = paged_songs(
        env,
        "Tracks",
        200,
        |env, offset| {
            let (client, scope) = (env.client(), env.app.library_scope());
            Box::pin(async move {
                client
                    .search_page("", 0, 0, 200, 0, 0, offset as i64, &scope)
                    .await
                    .ok()
                    .and_then(|r| r.song)
            })
        },
        Some(empty),
    );
    let page = whole("Tracks", &content);
    let a = env.app.clone();
    page.header.pack_end(&components::icon_button(
        "media-playlist-shuffle-symbolic",
        &["flat"],
        "Shuffle All Tracks",
        move || StationService::play(&a, Station::Library),
    ));
    page
}

// MARK: Favourites

pub fn favorites(env: &Env) -> Page {
    let loader = Loader::new();
    let songs: Rc<RefCell<Vec<Song>>> = Rc::new(RefCell::new(Vec::new()));
    let (e, s) = (env.clone(), songs.clone());
    let shuffle = components::icon_button(
        "media-playlist-shuffle-symbolic",
        &["flat"],
        "Shuffle Favourites",
        move || {
            let list = s.borrow().clone();
            if !list.is_empty() {
                e.play(list, 0, "Favourites", true);
            }
        },
    );
    let last = Rc::new(Cell::new((u64::MAX, u64::MAX)));
    let (e, bin, s) = (env.clone(), loader.bin.clone(), songs.clone());
    env.hub.watch(&loader.bin, move |_, hub| {
        let delivered = e
            .app
            .user_state
            .stars_delivered
            .load(std::sync::atomic::Ordering::SeqCst);
        if last.replace((hub.scope, delivered)) == (hub.scope, delivered) {
            return;
        }
        let (app, scope) = (e.app.clone(), e.app.library_scope());
        let (e2, bin, s) = (e.clone(), bin.clone(), s.clone());
        e.load(
            async move {
                let client = app.client.read().unwrap().clone_for_tasks();
                app.begin_load_pass();
                let s2 = scope.clone();
                app.cached::<Starred2, _, _>(&CacheKey::starred(&scope.cache_key()), move || {
                    let client = client.clone_for_tasks();
                    let scope = s2.clone();
                    async move { client.starred(&scope).await.map_err(|e| e.message()) }
                })
                .await
            },
            move |fetched| {
                let Some(fetched) = fetched else {
                    bin.set_child(Some(&Loader::offline()));
                    return;
                };
                let user = &e2.app.user_state;
                let songs: Vec<Song> = fetched
                    .song
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|x| user.song_starred(x))
                    .collect();
                let albums: Vec<Album> = fetched
                    .album
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|x| user.album_starred(x))
                    .collect();
                let artists: Vec<Artist> = fetched
                    .artist
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|x| user.artist_starred(x))
                    .collect();
                *s.borrow_mut() = songs.clone();
                if songs.is_empty() && albums.is_empty() && artists.is_empty() {
                    bin.set_child(Some(&status(
                        "music-heart-symbolic",
                        "No Favourites",
                        Some("Starred songs, albums and artists appear here."),
                    )));
                    return;
                }
                let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
                if !artists.is_empty() {
                    body.append(&shelf(
                        "Artists",
                        None,
                        None,
                        artists.iter().map(|a| artist_card(&e2, a, 96)).collect(),
                    ));
                }
                if !albums.is_empty() {
                    body.append(&shelf(
                        "Albums",
                        None,
                        None,
                        albums.iter().map(|a| album_card(&e2, a, CARD_SIDE)).collect(),
                    ));
                }
                if !songs.is_empty() {
                    body.append(&label("Songs", &["shelf-title"]));
                    body.append(&song_list(&e2, &songs, "Favourites", RowStyle::Artwork, None));
                }
                margins(&body, 12, 24);
                bin.set_child(Some(&body));
            },
        );
    });
    let page = scrolling("Favourites", &loader.bin);
    page.header.pack_end(&shuffle);
    page
}

// MARK: Folders

pub fn folder_page(env: &Env, folder: Option<(String, String)>) -> Page {
    let loader = Loader::new();
    let bin = loader.bin.clone();
    let title = folder.as_ref().map(|f| f.1.clone()).unwrap_or_else(|| "Folders".into());
    let client = env.client();
    let e = env.clone();
    match folder {
        Some((id, _)) => env.load(
            async move { client.music_directory(&id).await.ok() },
            move |directory| {
                let Some(directory) = directory else {
                    bin.set_child(Some(&Loader::offline()));
                    return;
                };
                let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
                let folders = directory.folders();
                let songs = directory.songs();
                if !folders.is_empty() {
                    let list = boxed_list();
                    for child in folders {
                        let artwork = ArtworkView::new(Some(40), Shape::Thumb);
                        artwork.show(&e, child.song.cover_art.as_deref(), Size::Thumb, &child.song.title);
                        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                        line.append(&artwork.root);
                        let name = ellipsized(&child.song.title, &[]);
                        name.set_hexpand(true);
                        line.append(&name);
                        line.append(&crate::components::chevron());
                        margins(&line, 12, 6);
                        let row = gtk::ListBoxRow::new();
                        row.set_child(Some(&line));
                        let (e2, id, n) = (e.clone(), child.song.id.clone(), child.song.title.clone());
                        row.connect_activate(move |_| e2.open(Destination::Folder(Some((id.clone(), n.clone())))));
                        list.append(&row);
                    }
                    list.connect_row_activated(|_, row| row.emit_activate());
                    body.append(&list);
                }
                if !songs.is_empty() {
                    body.append(&song_list(&e, &songs, &directory.name, RowStyle::Artwork, None));
                }
                if body.first_child().is_none() {
                    bin.set_child(Some(&status("folder-symbolic", "Empty Folder", None)));
                    return;
                }
                margins(&body, 12, 24);
                bin.set_child(Some(&body));
            },
        ),
        None => {
            let scope = env.app.library_scope();
            env.load(
                async move { client.folder_indexes(&scope).await.ok() },
                move |indexes| {
                    let Some(indexes) = indexes else {
                        bin.set_child(Some(&Loader::offline()));
                        return;
                    };
                    if indexes.is_empty() {
                        bin.set_child(Some(&status("folder-symbolic", "No Folders", None)));
                        return;
                    }
                    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
                    for index in indexes {
                        let group = adw::PreferencesGroup::new();
                        group.set_title(&glib::markup_escape_text(&index.name));
                        for entry in index.artist.unwrap_or_default() {
                            let (e2, id, n) = (e.clone(), entry.id.clone(), entry.name.clone());
                            group.add(&link_row(&entry.name, Some("folder-symbolic"), None, move || {
                                e2.open(Destination::Folder(Some((id.clone(), n.clone()))))
                            }));
                        }
                        body.append(&group);
                    }
                    margins(&body, 12, 24);
                    bin.set_child(Some(&body));
                },
            );
        }
    }
    scrolling(&title, &loader.bin)
}

// MARK: Facets

pub fn facet_page(env: &Env, facet: &str) -> Page {
    let title = match facet {
        "compilations" => "Compilations",
        "soundtracks" => "Soundtracks",
        "live" => "Live",
        "singles" => "Singles & EPs",
        "labels" => "Record Labels",
        _ => "Moods",
    };
    let slot = adw::Bin::new();
    slot.set_child(Some(&spinner(32)));
    let facet = facet.to_string();
    let last = Rc::new(Cell::new(u64::MAX));
    let (e, s) = (env.clone(), slot.clone());
    env.hub.watch(&slot, move |_, hub| {
        if last.replace(hub.scope) == hub.scope {
            return;
        }
        s.set_child(Some(&spinner(32)));
        let (app, scope) = (e.app.clone(), e.app.library_scope());
        let (e2, s2, facet) = (e.clone(), s.clone(), facet.clone());
        let (a, sc) = (app.clone(), scope.clone());
        e.load(async move { a.library_index.ensure_loaded(&a, &sc).await }, move |_| {
            match app.library_index.readiness(&scope) {
                Readiness::Loading => return,
                Readiness::Unavailable => {
                    s2.set_child(Some(&status(
                        "network-offline-symbolic",
                        "Couldn't Load the Library",
                        Some("It could not be fetched, and there is no saved copy."),
                    )));
                    return;
                }
                Readiness::Ready => {}
            }
            use music_core::facets::LibraryFacets;
            use music_core::models::ReleaseKind;
            let albums = app.library_index.albums();
            let widget = match facet.as_str() {
                "labels" => facet_groups(&e2, LibraryFacets::labels(&albums), "No record labels tagged"),
                "moods" => facet_groups(&e2, LibraryFacets::moods(&albums), "No moods tagged"),
                "compilations" => album_collection_grid(
                    &e2,
                    &LibraryFacets::of_kind(ReleaseKind::Compilation, &albums),
                    "No Albums",
                ),
                "soundtracks" => album_collection_grid(
                    &e2,
                    &LibraryFacets::of_kind(ReleaseKind::Soundtrack, &albums),
                    "No Albums",
                ),
                "live" => album_collection_grid(&e2, &LibraryFacets::of_kind(ReleaseKind::Live, &albums), "No Albums"),
                _ => album_collection_grid(
                    &e2,
                    &LibraryFacets::of_kind(ReleaseKind::SingleOrEP, &albums),
                    "No Albums",
                ),
            };
            s2.set_child(Some(&widget));
        });
    });
    whole(title, &slot)
}

fn facet_groups(env: &Env, groups: Vec<music_core::facets::Group>, empty: &str) -> gtk::Widget {
    if groups.is_empty() {
        return status(
            "music-tag-symbolic",
            empty,
            Some("Your server reads these from the files' tags."),
        );
    }
    let list = boxed_list();
    for group in groups {
        let (e, title, albums) = (env.clone(), group.name.clone(), group.albums.clone());
        list.append(&link_row(
            &group.name,
            None,
            Some(&group.albums.len().to_string()),
            move || {
                e.open(Destination::AlbumCollection {
                    title: title.clone(),
                    albums: albums.clone(),
                })
            },
        ));
    }
    margins(&list, 12, 24);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(900);
    clamp.set_child(Some(&list));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&clamp));
    scroller.set_vexpand(true);
    scroller.upcast()
}
