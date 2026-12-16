//! Favourites, the server's folders, and the facets: compilations, soundtracks, live, singles, labels, moods.

use super::*;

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
                let client = app.tasks_client();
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
                    let actions = crate::row_actions::RowActions::on(&list);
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
                        actions.add(&row, move || {
                            e2.open(Destination::Folder(Some((id.clone(), n.clone()))))
                        });
                        list.append(&row);
                    }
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
