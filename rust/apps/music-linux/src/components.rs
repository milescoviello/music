//! The pieces pages are built from: song rows, album cards, shelves, tile grids.
//! (Swift: `Rows.swift` -- `SongRowView`, `SongList`, `AlbumCardView`, `Cards`, `Shelf` --
//! and `TileGrid`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use music_core::models::{Album, Artist, Playlist, Song};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::{Destination, Env};

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    for c in classes {
        l.add_css_class(c);
    }
    l.set_xalign(0.0);
    l
}

/// Ellipsized, and free to shrink below its text's width.
pub fn ellipsized(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_max_width_chars(1);
    l
}

pub fn button(text: &str, classes: &[&str], action: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    for c in classes {
        b.add_css_class(c);
    }
    b.connect_clicked(move |_| action());
    b
}

pub fn icon_button(icon: &str, classes: &[&str], tooltip: &str, action: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    for c in classes {
        b.add_css_class(c);
    }
    if !tooltip.is_empty() {
        b.set_tooltip_text(Some(tooltip));
    }
    b.connect_clicked(move |_| action());
    b
}

fn icon(name: &str, size: i32, classes: &[&str]) -> gtk::Image {
    let i = gtk::Image::from_icon_name(name);
    i.set_pixel_size(size);
    for c in classes {
        i.add_css_class(c);
    }
    i
}

pub fn duration_text(seconds: i64) -> String {
    let (m, s) = (seconds / 60, seconds % 60);
    if m >= 60 {
        format!("{}:{:02}:{:02}", m / 60, m % 60, s)
    } else {
        format!("{m}:{s:02}")
    }
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

// MARK: Song rows

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStyle {
    Numbered,
    Artwork,
}

/// A song in a list: its cover or number, title, artist (and album), the downloaded and
/// loved marks, and its length. The song playing shows in red wherever it is listed.
#[derive(Clone)]
pub struct SongRowView {
    pub root: gtk::Box,
    style: RowStyle,
    number: gtk::Label,
    playing: gtk::Image,
    artwork: Option<ArtworkView>,
    title: gtk::Label,
    subtitle: gtk::Label,
    downloaded: gtk::Image,
    heart: gtk::Image,
    trailing: gtk::Label,
    song: Rc<RefCell<Option<Song>>>,
    env: Env,
    /// The list's own items, before the song's (a playlist's Move and Remove).
    pub own_items: Rc<RefCell<Option<Box<dyn Fn(&Song) -> Vec<crate::menus::Item>>>>>,
}

impl SongRowView {
    pub fn new(env: &Env, style: RowStyle) -> SongRowView {
        let number = label("", &["song-number"]);
        number.set_xalign(1.0);
        number.set_width_chars(3);
        let playing = icon("audio-volume-high-symbolic", 14, &["accent"]);
        playing.set_visible(false);
        let artwork = (style == RowStyle::Artwork).then(|| ArtworkView::new(Some(40), Shape::Thumb));
        let leading: gtk::Widget = match &artwork {
            Some(a) => a.root.clone().upcast(),
            None => {
                // Play in the number's place under the pointer, as a click there plays.
                let hover_play = icon("media-playback-start-symbolic", 14, &[]);
                hover_play.set_halign(gtk::Align::End);
                hover_play.set_opacity(0.0);
                playing.set_halign(gtk::Align::End);
                let overlay = gtk::Overlay::new();
                overlay.set_child(Some(&number));
                overlay.add_overlay(&playing);
                overlay.add_overlay(&hover_play);
                overlay.set_size_request(28, -1);
                let hover = gtk::EventControllerMotion::new();
                let (n, p, h) = (number.clone(), playing.clone(), hover_play.clone());
                hover.connect_enter(move |_, _, _| {
                    if !p.is_visible() {
                        h.set_opacity(1.0);
                        n.set_opacity(0.0);
                    }
                });
                let (n, h) = (number.clone(), hover_play.clone());
                hover.connect_leave(move |_| {
                    h.set_opacity(0.0);
                    n.set_opacity(1.0);
                });
                overlay.add_controller(hover);
                overlay.upcast()
            }
        };
        let title = ellipsized("", &["title"]);
        let subtitle = ellipsized("", &["caption", "dim"]);
        let downloaded = icon("folder-download-symbolic", 14, &["accent"]);
        downloaded.set_tooltip_text(Some("Downloaded"));
        let heart = icon("music-heart-symbolic", 14, &["accent"]);
        let trailing = label("", &["song-meta"]);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.append(&title);
        names.append(&subtitle);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.append(&leading);
        root.append(&names);
        root.append(&downloaded);
        root.append(&heart);
        root.append(&trailing);
        root.add_css_class("song-row");
        root.set_margin_top(2);
        root.set_margin_bottom(2);
        let row = SongRowView {
            root,
            style,
            number,
            playing,
            artwork,
            title,
            subtitle,
            downloaded,
            heart,
            trailing,
            song: Rc::new(RefCell::new(None)),
            env: env.clone(),
            own_items: Rc::new(RefCell::new(None)),
        };
        let (e, s, own) = (env.clone(), row.song.clone(), row.own_items.clone());
        crate::menus::context_menu(&row.root, move || {
            let song = s.borrow().clone()?;
            let mut sections = crate::actions::song(&e, &song, true, true, true);
            if let Some(items) = own.borrow().as_ref().map(|f| f(&song)).filter(|i| !i.is_empty()) {
                sections.insert(0, items);
            }
            Some(sections)
        });
        // The marks follow the player and the hub, so the song playing, a download or the
        // server going quiet shows in every row without the list being rebuilt.
        let r = row.clone();
        env.playback.watch(&row.root, move |_, _| r.refresh_marks());
        let r = row.clone();
        env.hub.watch(&row.root, move |_, _| r.refresh_marks());
        row
    }

    pub fn bind(&self, song: &Song, position: Option<usize>, trailing: Option<&str>, album_artist: Option<&str>) {
        *self.song.borrow_mut() = Some(song.clone());
        self.title.set_text(&song.title);
        match self.style {
            RowStyle::Numbered => {
                let artist = song.artist.as_deref().unwrap_or("");
                self.subtitle
                    .set_text(if Some(artist) == album_artist { "" } else { artist });
                let n = position
                    .map(|p| p.to_string())
                    .or_else(|| song.track.map(|t| t.to_string()))
                    .unwrap_or_default();
                self.number.set_text(&n);
            }
            RowStyle::Artwork => {
                let parts: Vec<&str> = [song.artist.as_deref(), song.album.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect();
                self.subtitle.set_text(&parts.join(" — "));
                if let Some(a) = &self.artwork {
                    a.show(
                        &self.env,
                        song.cover_art.as_deref(),
                        Size::Thumb,
                        song.album.as_deref().unwrap_or(&song.title),
                    );
                }
            }
        }
        self.subtitle.set_visible(!self.subtitle.text().is_empty());
        let text = trailing
            .map(String::from)
            .or_else(|| song.duration.map(duration_text))
            .unwrap_or_default();
        self.trailing.set_text(&text);
        self.refresh_marks();
    }

    pub fn song(&self) -> Option<Song> {
        self.song.borrow().clone()
    }

    fn refresh_marks(&self) {
        let Some(song) = self.song.borrow().clone() else { return };
        let app = &self.env.app;
        self.downloaded
            .set_visible(app.downloads_center.is_downloaded(app, &song));
        self.heart.set_visible(app.user_state.song_starred(&song));
        let is_current = self.env.playback.with(|p| {
            p.current
                .as_ref()
                .is_some_and(|c| music_engine::models::is_same_recording(&song, c))
        });
        set_class(&self.title, "current", is_current);
        set_class(&self.title, "accent", is_current);
        // With no server, a song neither downloaded nor cached can't play: dimmed, so the
        // ones that can stand out.
        let dim = app.is_server_unreachable()
            && app.download_path_of(&song.id).is_none()
            && app.stream_cache.any_file(&song.id).is_none();
        self.root.set_opacity(if dim { 0.4 } else { 1.0 });
        if self.style == RowStyle::Numbered {
            self.playing.set_visible(is_current);
            self.number.set_visible(!is_current);
        }
    }
}

/// A short list of songs; a click plays the list from that song.
pub fn song_list(
    env: &Env,
    songs: &[Song],
    source: &str,
    style: RowStyle,
    trailing: Option<&dyn Fn(&Song) -> Option<String>>,
) -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let songs: Rc<Vec<Song>> = Rc::new(songs.to_vec());
    for song in songs.iter() {
        let row = SongRowView::new(env, style);
        let text = trailing.and_then(|t| t(song));
        row.bind(song, None, text.as_deref(), None);
        let item = gtk::ListBoxRow::new();
        item.set_child(Some(&row.root));
        list.append(&item);
    }
    let (e, source) = (env.clone(), source.to_string());
    list.connect_row_activated(move |_, row| {
        let index = row.index().max(0) as usize;
        e.play(songs.to_vec(), index, &source, false);
    });
    list
}

// MARK: Cards

pub const CARD_SIDE: i32 = 196;

#[derive(Clone)]
pub struct AlbumCardView {
    pub root: gtk::Box,
    artwork: ArtworkView,
    title: gtk::Label,
    subtitle: gtk::Label,
    env: Env,
    pub album: Rc<RefCell<Option<Album>>>,
}

impl AlbumCardView {
    pub fn new(env: &Env, side: i32) -> AlbumCardView {
        let artwork = ArtworkView::new(Some(side), Shape::Card);
        let title = ellipsized("", &["card-title"]);
        title.set_hexpand(true);
        let subtitle = ellipsized("", &["card-subtitle"]);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.append(&artwork.root);
        root.append(&title);
        root.append(&subtitle);
        root.set_size_request(side, -1);
        root.set_halign(gtk::Align::Center);
        AlbumCardView {
            root,
            artwork,
            title,
            subtitle,
            env: env.clone(),
            album: Rc::new(RefCell::new(None)),
        }
    }

    pub fn bind_text(&self, title: &str, subtitle: Option<&str>, cover: Option<&str>) {
        self.title.set_text(title);
        self.subtitle.set_text(subtitle.unwrap_or(""));
        self.subtitle.set_visible(subtitle.is_some_and(|s| !s.is_empty()));
        self.artwork.show(&self.env, cover, Size::Card, title);
    }

    pub fn bind(&self, album: &Album) {
        *self.album.borrow_mut() = Some(album.clone());
        // The edition apart, before the artist: two editions of a record looked the same
        // once the name was cut off (`AlbumEdition`).
        let (title, edition) = music_core::search::AlbumEdition::split(&album.name);
        let detail: Vec<&str> = [edition.as_deref(), album.artist.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let detail = detail.join(" · ");
        self.bind_text(
            &title,
            (!detail.is_empty()).then_some(detail.as_str()),
            album.cover_art.as_deref(),
        );
    }
}

fn card_button(child: &impl IsA<gtk::Widget>, action: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(child));
    b.add_css_class("card-button");
    b.add_css_class("flat");
    b.connect_clicked(move |_| action());
    b
}

pub fn album_card(env: &Env, album: &Album, side: i32) -> gtk::Widget {
    let card = AlbumCardView::new(env, side);
    card.bind(album);
    let (e, a) = (env.clone(), album.clone());
    let button = card_button(&card.root, move || e.open(Destination::album(&a)));
    let (e, a) = (env.clone(), album.clone());
    crate::menus::context_menu(&button, move || Some(crate::actions::album(&e, &a)));
    button.upcast()
}

/// Every album in a grid that builds only the cards on screen. (Swift: `Cards.albumGrid`.)
pub fn album_grid(env: &Env) -> crate::item_list::ItemList<Album> {
    let e = env.clone();
    let e2 = env.clone();
    crate::item_list::ItemList::new(
        crate::item_list::Layout::Grid {
            min_columns: 2,
            max_columns: 12,
        },
        move || {
            let card = AlbumCardView::new(&e, CARD_SIDE);
            let (env, album) = (e.clone(), card.album.clone());
            crate::menus::context_menu(&card.root, move || {
                album.borrow().as_ref().map(|a| crate::actions::album(&env, a))
            });
            (card.root.clone().upcast(), card)
        },
        |card: &AlbumCardView, album: &Album, _| card.bind(album),
        Some(Box::new(move |album: &Album, _, _| e2.open(Destination::album(album)))),
    )
}

/// A long list of songs, built as it scrolls; a click plays the list from there.
pub fn long_song_list(env: &Env, source: &str, style: RowStyle) -> crate::item_list::ItemList<Song> {
    let e = env.clone();
    let (e2, source) = (env.clone(), source.to_string());
    crate::item_list::ItemList::new(
        crate::item_list::Layout::List,
        move || {
            let row = SongRowView::new(&e, style);
            (row.root.clone().upcast(), row)
        },
        |row: &SongRowView, song: &Song, _| row.bind(song, None, None, None),
        Some(Box::new(move |_, index, all: &[Song]| {
            e2.play(all.to_vec(), index, &source, false)
        })),
    )
}

/// A centred spinner, as the pages show while they load.
pub fn spinner(side: i32) -> gtk::Widget {
    let s = libadwaita::Spinner::new();
    s.set_size_request(side, side);
    s.set_halign(gtk::Align::Center);
    s.set_valign(gtk::Align::Center);
    s.upcast()
}

pub fn playlist_card(env: &Env, playlist: &Playlist, side: i32) -> gtk::Widget {
    let card = AlbumCardView::new(env, side);
    let songs = playlist.song_count.map(|n| format!("{n} songs"));
    card.bind_text(&playlist.name, songs.as_deref(), playlist.cover_art.as_deref());
    let (e, p) = (env.clone(), playlist.clone());
    card_button(&card.root, move || e.open(Destination::playlist(&p))).upcast()
}

pub fn artist_card(env: &Env, artist: &Artist, side: i32) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(side), Shape::Round);
    artwork.show(env, artist.cover_art.as_deref(), Size::Card, &artist.name);
    let name = ellipsized(&artist.name, &["card-title"]);
    name.set_xalign(0.5);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&artwork.root);
    column.append(&name);
    column.set_size_request(side, -1);
    let (e, id, n, c) = (
        env.clone(),
        artist.id.clone(),
        artist.name.clone(),
        artist.cover_art.clone(),
    );
    let button = card_button(&column, move || {
        e.open(Destination::Artist {
            id: id.clone(),
            name: n.clone(),
            cover_art: c.clone(),
        })
    });
    let (e, a) = (env.clone(), artist.clone());
    crate::menus::context_menu(&button, move || Some(crate::actions::artist(&e, &a)));
    button.upcast()
}

// MARK: Shelves

/// A titled row of cards that scrolls sideways, with "See All" when there is more.
pub fn shelf(title: &str, subtitle: Option<&str>, more: Option<Box<dyn Fn()>>, cards: Vec<gtk::Widget>) -> gtk::Widget {
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 0);
    titles.append(&label(title, &["shelf-title"]));
    if let Some(s) = subtitle {
        titles.append(&label(s, &["caption", "dim"]));
    }
    titles.set_hexpand(true);
    header.append(&titles);
    if let Some(more) = more {
        header.append(&button("See All", &["flat", "see-all"], more));
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    for card in &cards {
        row.append(card);
    }
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&row));
    scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
    scroller.set_propagate_natural_height(true);
    passes_wheel_to_page(&scroller);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.append(&header);
    column.append(&scroller);
    column.upcast()
}

/// A wheel turned over a shelf scrolls the page, as everywhere else; sideways scrolling
/// (a touchpad's, shift-wheel) still moves the shelf.
pub fn passes_wheel_to_page(shelf: &gtk::ScrolledWindow) {
    let controller = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    let s = shelf.clone();
    controller.connect_scroll(move |c, dx, dy| {
        if dx != 0.0 || dy == 0.0 {
            return glib::Propagation::Proceed;
        }
        let Some(page) = s
            .parent()
            .and_then(|p| p.ancestor(gtk::ScrolledWindow::static_type()))
            .and_then(|w| w.downcast::<gtk::ScrolledWindow>().ok())
        else {
            return glib::Propagation::Proceed;
        };
        let adjustment = page.vadjustment();
        let page_size = adjustment.page_size();
        // A wheel's notch is GTK's own step; a touchpad's delta is already in pixels.
        let step = if c.unit() == gtk::gdk::ScrollUnit::Wheel {
            page_size.powf(2.0 / 3.0)
        } else {
            1.0
        };
        let upper = adjustment.upper() - page_size;
        adjustment.set_value((adjustment.value() + dy * step).clamp(0.0, upper.max(0.0)));
        glib::Propagation::Stop
    });
    shelf.add_controller(controller);
}

// MARK: Tile grid

/// Tiles in as many equal columns as fit at `tile_width` each, up to `max_columns`.
pub fn tile_grid(tiles: Vec<gtk::Widget>, tile_width: i32, max_columns: usize) -> gtk::Box {
    let grid = gtk::Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(10);
    grid.set_column_homogeneous(true);
    let columns = Rc::new(Cell::new(0usize));
    let tiles = Rc::new(tiles);
    let arrange = {
        let (grid, columns, tiles) = (grid.clone(), columns.clone(), tiles.clone());
        move |wanted: usize| {
            if wanted == columns.get() {
                return;
            }
            columns.set(wanted);
            for tile in tiles.iter() {
                if tile.parent().is_some() {
                    grid.remove(tile);
                }
            }
            for (index, tile) in tiles.iter().enumerate() {
                grid.attach(tile, (index % wanted) as i32, (index / wanted) as i32, 1, 1);
            }
        }
    };
    arrange(1);
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&crate::widths::sizer(move |width| {
        arrange((width / tile_width).clamp(1, max_columns as i32) as usize)
    }));
    root.append(&grid);
    root
}

/// Runs `f` each time `widget` comes into view in the page that scrolls it (and when it is
/// shown already in view): the end of a shelf asking for more.
pub fn on_scrolled_into_view(widget: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let widget = widget.as_ref().clone();
    let f = Rc::new(f);
    let was_visible = Rc::new(Cell::new(false));
    let check: Rc<dyn Fn()> = {
        let (widget, f, was) = (widget.clone(), f.clone(), was_visible.clone());
        Rc::new(move || {
            let mut visible = widget.is_mapped();
            let mut ancestor = widget.parent();
            while visible {
                let Some(a) = ancestor.clone() else { break };
                if let Some(scroller) = a.downcast_ref::<gtk::ScrolledWindow>() {
                    match widget.compute_bounds(scroller) {
                        Some(b) => {
                            let (w, h) = (scroller.width() as f32, scroller.height() as f32);
                            visible = b.x() < w && b.x() + b.width() > 0.0 && b.y() < h && b.y() + b.height() > 0.0;
                        }
                        None => visible = false,
                    }
                }
                ancestor = a.parent();
            }
            if visible && !was.get() {
                f();
            }
            was.set(visible);
        })
    };
    let c = check.clone();
    widget.connect_map(move |w| {
        let mut ancestor = w.parent();
        while let Some(a) = ancestor {
            if let Some(scroller) = a.downcast_ref::<gtk::ScrolledWindow>() {
                for adjustment in [scroller.hadjustment(), scroller.vadjustment()] {
                    let c = c.clone();
                    adjustment.connect_value_changed(move |_| c());
                }
            }
            ancestor = a.parent();
        }
        let c = c.clone();
        glib::idle_add_local_once(move || c());
    });
}

/// A size as Foundation's `ByteCountFormatter` writes a file's: decimal units, "2.61 GB",
/// "312.4 MB", "48 KB" -- two places for GB and up, one for MB, none for KB, trailing
/// zeros dropped.
pub fn file_size(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b < 1000.0 {
        return if bytes == 1 {
            "1 byte".into()
        } else {
            format!("{bytes} bytes")
        };
    }
    let (value, unit, places) = if b >= 1e12 {
        (b / 1e12, "TB", 2)
    } else if b >= 1e9 {
        (b / 1e9, "GB", 2)
    } else if b >= 1e6 {
        (b / 1e6, "MB", 1)
    } else {
        (b / 1e3, "KB", 0)
    };
    let mut text = format!("{value:.places$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    format!("{text} {unit}")
}

/// A row's way on: the dim chevron Swift's `.chevron()` adds.
pub fn chevron() -> gtk::Image {
    let image = gtk::Image::from_icon_name("go-next-symbolic");
    image.add_css_class("row-chevron");
    image
}
