use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita::prelude::*;
use music_core::models::{PlaylistDetail, Song};
use music_core::song_order::{SongOrder, SongSort};
use music_engine::app::App;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{RowStyle, SongRowView, label};
use crate::download_button::DownloadButton;
use crate::env::Env;
use crate::item_list::{ItemList, Layout};
use crate::menus::{self, Item, action};
use crate::page::{self, Loader, Page, PageOptions};
use crate::pages::album::pill;
use crate::selection::TrackSelection;

mod sorting;
mod suggestions;

use suggestions::SuggestionsSection;

/// A smart playlist can be the whole library: past this many rows they are built as they scroll in.
const LONG_LIST: usize = 400;

pub struct PlaylistRef {
    pub id: String,
    pub name: String,
    pub cover_art: Option<String>,
}

fn stamp(app: &App, id: &str) -> Option<String> {
    app.playlist_store
        .playlists()
        .into_iter()
        .find(|p| p.id == id)
        .map(|p| {
            format!(
                "{}\u{1F}{}\u{1F}{}",
                p.name,
                p.song_count.unwrap_or(0),
                p.changed.unwrap_or_default()
            )
        })
}

pub fn make(env: &Env, playlist: PlaylistRef) -> Page {
    let app = env.app.clone();
    let loader = Loader::new();
    let songs: Rc<RefCell<Vec<Song>>> = Rc::new(RefCell::new(Vec::new()));
    let selection = TrackSelection::new();
    let download = DownloadButton::new(env, &playlist.id, &playlist.name, songs.clone());
    let suggestions = SuggestionsSection::new(env, &playlist.id);
    let current = Rc::new(RefCell::new(playlist));
    let shown: Shown = Rc::new(RefCell::new(None));
    let (e, s, c) = (env.clone(), songs.clone(), current.clone());
    let menu = menus::menu_button("view-more-symbolic", &["flat"], "", move || {
        let list = s.borrow().clone();
        let p = c.borrow();
        let mut sections = vec![crate::actions::queue_items(&e, &list)];
        let (app, l2, name) = (e.app.clone(), list.clone(), p.name.clone());
        sections.push(vec![action("Start Radio", move || {
            crate::pages::album::start_radio(&app, &name, &l2)
        })]);
        let (e2, id) = (e.clone(), p.id.clone());
        let mut cover = vec![action("Choose Cover…", move || {
            let (e3, id) = (e2.clone(), id.clone());
            crate::playlist_artwork::pick_image("Choose a Cover", move |data| {
                crate::playlist_artwork::set_image(&e3, &data, &id)
            });
        })];
        if crate::playlist_artwork::has_custom(&e, &p.id) {
            let (e2, id) = (e.clone(), p.id.clone());
            cover.push(Item::Destructive(
                "Remove Cover".into(),
                Rc::new(move || crate::playlist_artwork::remove(&e2, &id)),
            ));
        }
        sections.push(cover);
        if let Some(found) = e.app.playlist_store.playlists().into_iter().find(|x| x.id == p.id) {
            let e2 = e.clone();
            sections.push(vec![action("Rename…", move || {
                crate::actions::edit_playlist(&e2, &found)
            })]);
        }
        sections
    });
    let title = current.borrow().name.clone();
    let page = page::make(
        &title,
        &suggestions.below(&loader.bin),
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: false,
            tag: None,
        },
    );
    page.header.pack_end(&menu);
    let sort = sorting::button(env, current.clone(), shown.clone());
    page.header.pack_end(&sort);
    page.header.pack_end(&download.root);
    page.header.pack_end(&selection.button());

    let load: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let reload: Rc<dyn Fn()> = {
        // Weak: the page's rows hold this too, and would keep a closed page alive.
        let again = Rc::downgrade(&load);
        Rc::new(move || {
            if let Some(load) = again.upgrade().and_then(|l| l.borrow().clone()) {
                load();
            }
        })
    };
    let (e, bin, d, c) = (env.clone(), loader.bin.downgrade(), download.clone(), current.clone());
    let show: Rc<dyn Fn(PlaylistDetail, bool)> = Rc::new(move |detail, saved| {
        let Some(bin) = bin.upgrade() else { return };
        let order = e.app.song_order(&c.borrow().id);
        let rows = Rows::new(&detail, order);
        *songs.borrow_mut() = rows.songs.to_vec();
        d.songs_changed();
        selection.end();
        let body = content(
            &e,
            &c.borrow(),
            &detail,
            rows,
            saved,
            &selection,
            songs.clone(),
            reload.clone(),
        );
        bin.set_child(Some(&body));
    });
    let (e, bin, c) = (env.clone(), loader.bin.downgrade(), current.clone());
    *load.borrow_mut() = Some(Rc::new(move || {
        let (app, id) = (e.app.clone(), c.borrow().id.clone());
        let (bin, show, shown, suggestions, sort) = (
            bin.clone(),
            show.clone(),
            shown.clone(),
            suggestions.clone(),
            sort.downgrade(),
        );
        e.load(async move { app.playlist(&id).await }, move |(detail, saved)| {
            let Some(detail) = detail else {
                if let Some(bin) = bin.upgrade() {
                    bin.set_child(Some(&Loader::offline()));
                }
                return;
            };
            show(detail.clone(), saved);
            suggestions.playlist_loaded(detail.songs());
            if let Some(sort) = sort.upgrade() {
                sort.set_sensitive(detail.songs().len() > 1);
            }
            let again = show.clone();
            *shown.borrow_mut() = Some(Loaded {
                has_dates: detail.added_order.is_some(),
                rearrange: Rc::new(move || again(detail.clone(), saved)),
            });
        });
    }));
    let load = move || {
        let load = load.borrow().clone();
        if let Some(load) = load {
            load();
        }
    };
    load();
    let last = Cell::new(env.hub.with(|h| h.server_returns));
    let seen = Rc::new(RefCell::new(stamp(&app, &current.borrow().id)));
    let (a, c, p) = (app.clone(), current.clone(), page.page.clone());
    env.hub.watch(&loader.bin, move |_, hub| {
        if last.replace(hub.server_returns) != hub.server_returns {
            load();
            return;
        }
        let id = c.borrow().id.clone();
        let now = stamp(&a, &id);
        if now != *seen.borrow() && now.is_some() {
            *seen.borrow_mut() = now;
            if let Some(entry) = a.playlist_store.playlists().into_iter().find(|x| x.id == id) {
                c.borrow_mut().name = entry.name.clone();
                p.set_title(&entry.name);
            }
            load();
        }
    });
    page
}

struct Loaded {
    has_dates: bool,
    rearrange: Rc<dyn Fn()>,
}

type Shown = Rc<RefCell<Option<Loaded>>>;

#[derive(Clone)]
struct Rows {
    songs: Rc<Vec<Song>>,
    places: Rc<Vec<usize>>,
    can_move: bool,
}

impl Rows {
    fn new(detail: &PlaylistDetail, order: SongOrder) -> Rows {
        let places = order.places(detail);
        Rows {
            songs: Rc::new(places.iter().map(|place| detail.songs()[*place].clone()).collect()),
            places: Rc::new(places),
            can_move: order.by == SongSort::Own,
        }
    }
}

fn content(
    env: &Env,
    playlist: &PlaylistRef,
    detail: &PlaylistDetail,
    rows: Rows,
    saved: bool,
    selection: &TrackSelection,
    all: Rc<RefCell<Vec<Song>>>,
    reload: Rc<dyn Fn()>,
) -> gtk::Box {
    let app = env.app.clone();
    let songs = rows.songs.clone();
    let playable = if saved {
        app.playable_here(songs.to_vec())
    } else {
        songs.to_vec()
    };
    let artwork = ArtworkView::new(Some(200), Shape::Player);
    let (e, a, cover, id, name) = (
        env.clone(),
        artwork.clone(),
        detail.cover_art.clone().or_else(|| playlist.cover_art.clone()),
        playlist.id.clone(),
        playlist.name.clone(),
    );
    env.hub.watch(&artwork.root, move |_, _| {
        a.show_playlist(&e, cover.as_deref(), &id, Size::Full, &name)
    });
    let mut subtitle = Vec::new();
    if let Some(count) = detail.song_count {
        subtitle.push(format!("{count} songs"));
    }
    if let Some(d) = detail.duration {
        subtitle.push(crate::pages::library::long_duration(d));
    }
    let words = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let title = label(&playlist.name, &["hero-title"]);
    title.set_wrap(true);
    words.append(&title);
    if let Some(comment) = detail.comment.as_ref().filter(|c| !c.is_empty()) {
        let l = label(comment, &["dim"]);
        l.set_wrap(true);
        words.append(&l);
    }
    words.append(&label(&subtitle.join(" · "), &["caption", "dim"]));
    let (e, p, n) = (env.clone(), playable.clone(), playlist.name.clone());
    let play = pill(
        "Play",
        "media-playback-start-symbolic",
        &["suggested-action", "pill"],
        move || e.play(p.clone(), 0, &n, false),
    );
    let (e, p, n) = (env.clone(), playable.clone(), playlist.name.clone());
    let shuffle = pill(
        "Shuffle",
        "media-playlist-shuffle-symbolic",
        &["pill", "glass-pill"],
        move || e.play(p.clone(), 0, &n, true),
    );
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.append(&play);
    buttons.append(&shuffle);
    buttons.set_margin_top(12);
    words.append(&buttons);
    words.set_valign(gtk::Align::End);
    words.set_hexpand(true);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    header.append(&artwork.root);
    header.append(&words);
    let (h, art) = (header.clone(), artwork.root.clone());
    let sizer = crate::widths::sizer(move |width| {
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
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&sizer);
    body.append(&header);
    body.append(&selection.bar(env, all, &playlist.name));
    let pid = playlist.id.clone();
    if songs.len() > LONG_LIST {
        #[derive(Clone)]
        struct Cell2 {
            row: SongRowView,
            index: Rc<Cell<usize>>,
            check: crate::selection::SelectionCheck,
        }
        let (e, sel, s, a, id, r) = (
            env.clone(),
            selection.clone(),
            rows.clone(),
            app.clone(),
            pid.clone(),
            reload.clone(),
        );
        let (sel2, e2, s2, n) = (selection.clone(), env.clone(), songs.clone(), playlist.name.clone());
        let list: ItemList<Song> = ItemList::new(
            Layout::List,
            move || {
                let row = SongRowView::new(&e, RowStyle::Artwork);
                let index = Rc::new(Cell::new(0usize));
                let (a, s, id, r, i) = (a.clone(), s.clone(), id.clone(), r.clone(), index.clone());
                *row.own_items.borrow_mut() =
                    Some(Box::new(move |song| own_items(&a, &id, &s, song, i.get(), r.clone())));
                let holder = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                let check = crate::selection::SelectionCheck::new(&sel);
                holder.append(&check.root);
                holder.append(&row.root);
                row.root.set_hexpand(true);
                (holder.upcast(), Cell2 { row, index, check })
            },
            |cell: &Cell2, song: &Song, index| {
                cell.index.set(index);
                cell.row.bind(song, None, None, None);
                cell.check.bind(song);
            },
            Some(Box::new(move |song: &Song, index, _| {
                sel2.activate(song, || e2.play(s2.to_vec(), index, &n, false))
            })),
        );
        list.set(songs.to_vec());
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&list.view));
        scroller.set_size_request(-1, 600);
        scroller.set_vexpand(true);
        crate::reactive::keep(&scroller, list);
        body.append(&scroller);
    } else {
        let list = gtk::ListBox::new();
        let actions = crate::row_actions::RowActions::on(&list);
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        for (index, song) in songs.iter().enumerate() {
            let row = SongRowView::new(env, RowStyle::Artwork);
            row.bind(song, None, None, None);
            let (a, s, id, r) = (app.clone(), rows.clone(), pid.clone(), reload.clone());
            *row.own_items.borrow_mut() = Some(Box::new(move |song| own_items(&a, &id, &s, song, index, r.clone())));
            let wrapper = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            row.root.set_hexpand(true);
            wrapper.append(&row.root);
            let item = gtk::ListBoxRow::new();
            item.set_child(Some(&selection.row(&wrapper, song)));
            if rows.can_move {
                let (a, s, id, r) = (app.clone(), songs.clone(), pid.clone(), reload.clone());
                draggable(&item, index, move |from| {
                    if from == index {
                        return false;
                    }
                    move_song(
                        &a,
                        &id,
                        &s,
                        from,
                        if from < index { index + 1 } else { index },
                        r.clone(),
                    );
                    true
                });
            }
            let (sel, e, s, song, name) = (
                selection.clone(),
                env.clone(),
                songs.clone(),
                song.clone(),
                playlist.name.clone(),
            );
            actions.add(&item, move || {
                sel.activate(&song, || e.play(s.to_vec(), index, &name, false))
            });
            list.append(&item);
        }
        if songs.is_empty() {
            let empty = label("This playlist is empty.", &["dim"]);
            {
                let m = &empty;
                m.set_margin_start(24);
                m.set_margin_end(24);
                m.set_margin_top(24);
                m.set_margin_bottom(24);
            }
            list.set_placeholder(Some(&empty));
        }
        body.append(&list);
    }
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    body
}

fn draggable(row: &gtk::ListBoxRow, index: usize, on_drop: impl Fn(usize) -> bool + 'static) {
    let source = gtk::DragSource::new();
    source.set_actions(gtk::gdk::DragAction::MOVE);
    source.connect_prepare(move |_, _, _| Some(gtk::gdk::ContentProvider::for_value(&index.to_string().to_value())));
    row.add_controller(source);
    let target = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
    target.connect_drop(move |_, value, _, _| {
        value
            .get::<String>()
            .ok()
            .and_then(|t| t.parse::<usize>().ok())
            .map(&on_drop)
            .unwrap_or(false)
    });
    row.add_controller(target);
}

fn own_items(
    app: &Arc<App>,
    playlist_id: &str,
    rows: &Rows,
    song: &Song,
    index: usize,
    reload: Rc<dyn Fn()>,
) -> Vec<Item> {
    let mut own = Vec::new();
    let mover = |to: usize| {
        let (a, id, s, r) = (app.clone(), playlist_id.to_string(), rows.songs.clone(), reload.clone());
        move || move_song(&a, &id, &s, index, to, r.clone())
    };
    if rows.can_move && index > 0 {
        own.push(action("Move to Top", mover(0)));
        own.push(action("Move Up", mover(index - 1)));
    }
    if rows.can_move && index + 1 < rows.songs.len() {
        own.push(action("Move Down", mover(index + 2)));
        own.push(action("Move to Bottom", mover(rows.songs.len())));
    }
    let (a, id, s, r) = (app.clone(), playlist_id.to_string(), song.clone(), reload);
    let place = rows.places[index];
    own.push(Item::Destructive(
        "Remove from Playlist".into(),
        Rc::new(move || {
            let (a2, id, s, r) = (a.clone(), id.clone(), s.clone(), r.clone());
            let (tx, rx) = async_channel::bounded::<bool>(1);
            a.runtime.spawn(async move {
                let _ = tx.send(a2.playlist_store.remove(&a2, &s, place, &id).await).await;
            });
            glib::spawn_future_local(async move {
                if rx.recv().await == Ok(true) {
                    r();
                }
            });
        }),
    ));
    own
}

fn move_song(app: &Arc<App>, playlist_id: &str, songs: &Rc<Vec<Song>>, from: usize, to: usize, reload: Rc<dyn Fn()>) {
    let Some(song) = songs.get(from).cloned() else {
        return;
    };
    let anchor = songs.get(to).cloned();
    let (a, id) = (app.clone(), playlist_id.to_string());
    let (tx, rx) = async_channel::bounded::<()>(1);
    app.runtime.spawn(async move {
        a.playlist_store
            .move_song(&a, &song, from, anchor.as_ref().map(|x| (x, to)), &id)
            .await;
        let _ = tx.send(()).await;
    });
    glib::spawn_future_local(async move {
        if rx.recv().await.is_ok() {
            reload();
        }
    });
}
