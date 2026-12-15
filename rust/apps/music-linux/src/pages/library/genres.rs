//! The genres, one genre's albums and songs, and every track.

use super::*;

fn genre_radio(env: &Env, genre: &str) {
    let (app, genre) = (env.app.clone(), genre.to_string());
    let a = app.clone();
    app.runtime.spawn(async move {
        let client = a.tasks_client();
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
                let client = app.tasks_client();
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
                genres.sort_by_key(|item| std::cmp::Reverse(item.album_count.unwrap_or(0)));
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
            music_engine::voices::VoicesService::refresh_soon(&env.app);
            let (state, list, stack, app) = (state.clone(), list.clone(), stack.clone(), env.app.clone());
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
                // Every song fetched counts for the paging; those the instrumental filter
                // leaves out are not shown.
                list.set(
                    s.songs
                        .iter()
                        .filter(|song| app.sonic.voices.keeps(&song.id) != Some(false))
                        .cloned()
                        .collect(),
                );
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
