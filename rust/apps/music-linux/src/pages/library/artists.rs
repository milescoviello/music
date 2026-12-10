//! The artist list. (Swift: `ArtistList`.)

use super::*;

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
                let client = app.tasks_client();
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
