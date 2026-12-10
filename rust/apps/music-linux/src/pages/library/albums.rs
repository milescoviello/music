//! The album lists: sorted, by genre, by decade, and a collection of albums.

use super::*;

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
            let client = app.tasks_client();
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

pub(super) fn album_collection_grid(env: &Env, albums: &[Album], empty: &str) -> gtk::Widget {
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
