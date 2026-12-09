//! The full player: Plexamp's desktop player, laid out the way Plexamp lays it out for the
//! window it is in, in Plexamp's units (its desktop draws at a zoom of 0.8).
//!
//! - Portrait (narrower than tall, or under 500 across): the cover on top, then the seekbar,
//!   artist, title and album, the codec line, the transport, the volume and a toolbar; Up
//!   Next fills the window below, or is a scroll away.
//! - Landscape (wider than tall, up to 680 high): the cover on the left as tall as the
//!   window, everything else beside it; the queue below.
//! - Side by side (wider than tall and taller than 680): the player in the left half and the
//!   queue filling the right.
//!
//! What does not fit goes, least important first: the volume, the codec line, the toolbar,
//! then the cover shrinks, then the seekbar and the title. (Swift: `NowPlaying`, `Backdrop`.)

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;

use music_core::models::Song;
use music_engine::models::RepeatMode;
use music_engine::player_settings::Background;
use music_engine::runtime::PlaybackSnapshot;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::{Destination, Env};
use crate::menus::{self, Item};
use crate::queue_pane::{QueuePane, Tab};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Artwork,
    Lyrics,
    Visualizer,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Artwork => "artwork",
            Mode::Lyrics => "lyrics",
            Mode::Visualizer => "visualizer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Portrait,
    Landscape,
    SideBySide,
}

/// Plexamp's desktop zoom: its pixels to ours.
pub const ZOOM: f64 = 0.8;
/// Plexamp's `MARGIN` and `SPACER`, 15 of its pixels.
const MARGIN: f64 = 15.0;
const SHOWS_QUEUE_KEY: &str = "player.showsQueue";
const VISUALIZER_KEY: &str = "player.visualizerEnabled";
/// Points between the cover and the seekbar under it, stacked.
const BELOW_POSTER: f64 = 8.0;

fn css(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn margins(widget: &impl IsA<gtk::Widget>, top: i32, bottom: i32, start: i32, end: i32) {
    widget.set_margin_top(top);
    widget.set_margin_bottom(bottom);
    widget.set_margin_start(start);
    widget.set_margin_end(end);
}

fn natural_height(widget: &impl IsA<gtk::Widget>, width: i32) -> f64 {
    widget.measure(gtk::Orientation::Vertical, width).1 as f64
}

fn spacer() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.set_vexpand(true);
    b
}

fn clamp(child: &impl IsA<gtk::Widget>, maximum: i32, threshold: i32) -> adw::Clamp {
    let c = adw::Clamp::new();
    c.set_child(Some(child));
    c.set_maximum_size(maximum);
    c.set_tightening_threshold(threshold);
    c
}

fn small_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.add_css_class("flat");
    b.add_css_class("np-small");
    if !tooltip.is_empty() {
        b.set_tooltip_text(Some(tooltip));
    }
    b
}

pub struct NowPlaying {
    pub root: gtk::Overlay,
    env: Env,
    mode: Cell<Mode>,
    layout: Cell<Option<Layout>>,
    size: Cell<(i32, i32)>,
    shows_queue_column: Cell<bool>,
    opens_lyrics: Cell<bool>,
    top_bar: gtk::Widget,
    top_source: gtk::Box,
    window_buttons: Vec<gtk::Widget>,
    scroller: gtk::ScrolledWindow,
    main_row: gtk::Box,
    player_box: gtk::Box,
    poster_column: gtk::Box,
    poster_pad: gtk::Box,
    poster_cell: gtk::Overlay,
    poster: gtk::Stack,
    poster_frame: gtk::ScrolledWindow,
    side: gtk::Box,
    side_spacers: Vec<gtk::Box>,
    info_clamp: adw::Clamp,
    info: gtk::Box,
    seek: gtk::Widget,
    title_block: gtk::Box,
    codec: gtk::Widget,
    controls_clamp: adw::Clamp,
    transport_row: gtk::Box,
    inline_shuffle: gtk::Button,
    inline_repeat: gtk::Button,
    volume: gtk::Box,
    toolbar: gtk::Box,
    side_toolbar: gtk::Box,
    toolbar_shuffle: gtk::Button,
    toolbar_repeat: gtk::Button,
    queue_pane: Rc<QueuePane>,
    queue_column: adw::Bin,
    queue_dock: adw::Bin,
    mode_buttons: RefCell<Vec<(Mode, gtk::Button)>>,
    queue_toggle: RefCell<Option<gtk::Button>>,
}

impl NowPlaying {
    pub fn new(env: &Env) -> Rc<NowPlaying> {
        let backdrop = PlayerBackdrop::new(env);
        let root = gtk::Overlay::new();
        root.set_child(Some(&backdrop.root));
        root.add_css_class("now-playing");

        // The cover and its flip sides.
        let artwork = ArtworkView::new(None, Shape::Player);
        let poster = gtk::Stack::new();
        poster.set_transition_type(gtk::StackTransitionType::Crossfade);
        poster.add_named(&artwork.root, Some(Mode::Artwork.name()));
        let lyrics = crate::lyrics_pane::LyricsPane::new(env);
        poster.add_named(&lyrics.root, Some(Mode::Lyrics.name()));
        let visualizer = crate::visualizer_pane::VisualizerPane::new(env);
        poster.add_named(&visualizer.root, Some(Mode::Visualizer.name()));
        // The song's video, in the cover's place while the switch is on Video.
        poster.add_named(&crate::video_window::song_video_pane(env), Some(VIDEO_PAGE));
        let poster_frame = gtk::ScrolledWindow::new();
        poster_frame.set_child(Some(&poster));
        poster_frame.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
        poster_frame.set_propagate_natural_width(true);
        poster_frame.set_propagate_natural_height(true);
        poster_frame.set_halign(gtk::Align::Center);
        poster_frame.set_valign(gtk::Align::Center);
        let poster_cell = gtk::Overlay::new();
        poster_cell.set_child(Some(&poster_frame));
        let poster_pad = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let poster_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        poster_column.append(&poster_pad);
        poster_column.append(&poster_cell);

        let seek = crate::seek_bar::make(env, true);
        let title_block = title_block(env);
        let codec = codec_row(env);
        let resume = resume_strip(env);
        let unreachable = unreachable_strip(env);
        let trouble = trouble_strip(env);
        let (transport_row, inline_shuffle, inline_repeat) = transport(env);
        let volume = crate::player_bar::volume_row(env);
        let queue_pane = QueuePane::new(env);
        let toolbar_shuffle = crate::player_bar::shuffle_button(env);
        let toolbar_repeat = crate::player_bar::repeat_button(env);

        let info = gtk::Box::new(gtk::Orientation::Vertical, 0);
        info.append(&seek);
        info.append(&title_block);
        info.append(&codec);
        info.append(&resume);
        info.append(&unreachable);
        info.append(&trouble);
        info.append(&crate::play_on::banner(env));
        let info_clamp = clamp(&info, 400, 300);
        let controls = gtk::Box::new(gtk::Orientation::Vertical, 0);
        controls.append(&transport_row);
        controls.append(&volume);
        let controls_clamp = clamp(&controls, 440, 300);
        let side_spacers: Vec<gtk::Box> = (0..4).map(|_| spacer()).collect();
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let side_toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
        side.append(&side_spacers[0]);
        side.append(&info_clamp);
        side.append(&side_spacers[1]);
        side.append(&controls_clamp);
        side.append(&side_spacers[2]);
        side.append(&toolbar);
        side.append(&side_toolbar);
        side.append(&side_spacers[3]);
        let player_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        player_box.append(&poster_column);
        player_box.append(&side);
        let queue_column = adw::Bin::new();
        queue_column.set_hexpand(true);
        queue_column.set_vexpand(true);
        let queue_dock = adw::Bin::new();
        let main_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        main_row.append(&player_box);
        main_row.append(&queue_column);
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&main_row);
        page.append(&queue_dock);

        // One scroller for the whole player, as Plexamp's: in a short window the queue is a
        // scroll away under it.
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&page));
        scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::Automatic);
        scroller.set_hexpand(true);
        scroller.set_vexpand(true);
        scroller.set_overlay_scrolling(true);
        if let Some(viewport) = scroller.child().and_then(|c| c.downcast::<gtk::Viewport>().ok()) {
            viewport.set_scroll_to_focus(false);
        }
        root.add_overlay(&scroller);

        let (top_bar, top_source, window_buttons) = top_bar(env);
        root.add_overlay(&top_bar);
        // Draws nothing: told the player's size, which decides the layout.
        let sizer = gtk::DrawingArea::new();
        sizer.set_hexpand(true);
        sizer.set_vexpand(true);
        sizer.set_can_target(false);
        root.add_overlay(&sizer);

        let shows_queue_column = env.app.settings.bool_or(SHOWS_QUEUE_KEY, true);
        let view = Rc::new(NowPlaying {
            root,
            env: env.clone(),
            mode: Cell::new(Mode::Artwork),
            layout: Cell::new(None),
            size: Cell::new((0, 0)),
            shows_queue_column: Cell::new(shows_queue_column),
            opens_lyrics: Cell::new(false),
            top_bar,
            top_source,
            window_buttons,
            scroller,
            main_row,
            player_box,
            poster_column,
            poster_pad,
            poster_cell,
            poster,
            poster_frame,
            side,
            side_spacers,
            info_clamp,
            info,
            seek,
            title_block,
            codec,
            controls_clamp,
            transport_row,
            inline_shuffle,
            inline_repeat,
            volume,
            toolbar,
            side_toolbar,
            toolbar_shuffle,
            toolbar_repeat,
            queue_pane,
            queue_column,
            queue_dock,
            mode_buttons: RefCell::new(Vec::new()),
            queue_toggle: RefCell::new(None),
        });
        crate::reactive::keep(&view.root, (view.clone(), backdrop, lyrics, visualizer.clone()));
        let weak = Rc::downgrade(&view);
        *view.queue_pane.on_tab_changed.borrow_mut() = Some(Box::new(move || {
            if let Some(v) = weak.upgrade() {
                v.refresh_mode();
            }
        }));
        view.build_toolbars();
        // The video standing in, or giving way: the cover's place follows.
        let weak = Rc::downgrade(&view);
        let seen = Cell::new(u64::MAX);
        env.hub.observe(move |hub| {
            let Some(v) = weak.upgrade() else {
                return false;
            };
            if seen.replace(hub.video) != hub.video {
                v.refresh_mode();
            }
            true
        });

        // Plexamp's cover is the visualiser's other side: a click turns it over.
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&view);
        click.connect_released(move |_, _, _, _| {
            if let Some(v) = weak.upgrade() {
                v.select(Mode::Visualizer);
            }
        });
        artwork.root.add_controller(click);
        let weak = Rc::downgrade(&view);
        *visualizer.on_close.borrow_mut() = Some(Box::new(move || {
            if let Some(v) = weak.upgrade() {
                v.select(Mode::Artwork);
            }
        }));
        let weak = Rc::downgrade(&view);
        sizer.connect_resize(move |_, width, height| {
            // Applied after this allocation rather than during it: the layout changes size
            // requests, which GTK takes on the next pass.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(v) = weak.upgrade() {
                    v.resize(width, height);
                }
            });
        });
        let shown = RefCell::new(None::<Option<String>>);
        let e = env.clone();
        let root = artwork.root.clone();
        env.playback.watch(&root, move |_, s| {
            let cover = s.current.as_ref().and_then(|c| c.cover_art.clone());
            if shown.borrow().as_ref() == Some(&cover) {
                return;
            }
            *shown.borrow_mut() = Some(cover.clone());
            let fallback = s.current.as_ref().and_then(|c| c.album.clone()).unwrap_or_default();
            artwork.show(&e, cover.as_deref(), Size::Full, &fallback);
        });
        view.select(if env.app.settings.bool_or(VISUALIZER_KEY, false) {
            Mode::Visualizer
        } else {
            Mode::Artwork
        });
        view
    }

    fn weak(self: &Rc<Self>) -> Weak<NowPlaying> {
        Rc::downgrade(self)
    }

    // MARK: Layout

    fn resize(self: &Rc<Self>, width: i32, height: i32) {
        if width <= 0 || height <= 0 || (width, height) == self.size.get() {
            return;
        }
        self.size.set((width, height));
        self.arrange();
    }

    /// The space above the cover in portrait: always under the whole strip, with a little air.
    fn poster_pad_height(bar: f64, w: f64, h: f64) -> f64 {
        let full_bleed = w < 300.0 || (h > 700.0 && w < 350.0);
        if full_bleed {
            return 0.0;
        }
        (30.0 * ZOOM).max(bar + 10.0 * ZOOM)
    }

    fn spacers(&self, flexible: [bool; 4], fixed: [i32; 4]) {
        for (index, spacer) in self.side_spacers.iter().enumerate() {
            spacer.set_vexpand(flexible[index]);
            spacer.set_size_request(-1, fixed[index]);
        }
    }

    /// The seekbar above the title in portrait and side by side, below it in landscape.
    fn reorder(&self, seek_first: bool) {
        if seek_first {
            self.info.reorder_child_after(&self.seek, None::<&gtk::Widget>);
        } else {
            self.info.reorder_child_after(&self.seek, Some(&self.title_block));
        }
    }

    /// Plexamp's choice of layout and every size in it, from the window's size; then whatever
    /// still does not fit, dropped least important first.
    fn arrange(self: &Rc<Self>) {
        let (sw, sh) = self.size.get();
        if sw <= 0 || sh <= 0 {
            return;
        }
        let z = ZOOM;
        let width = sw as f64;
        let height = sh as f64;
        let w = width / z;
        let h = height / z;
        let m = MARGIN;
        let bar = natural_height(&self.top_bar, sw).max(28.0);

        let layout = if w > 500.0 && w / h > 1.0 {
            if h > 680.0 {
                Layout::SideBySide
            } else {
                Layout::Landscape
            }
        } else {
            Layout::Portrait
        };
        let changed = Some(layout) != self.layout.get();
        self.layout.set(Some(layout));
        if self.opens_lyrics.get() {
            self.opens_lyrics.set(false);
            if layout == Layout::SideBySide {
                if !self.shows_queue_column.get() {
                    self.shows_queue_column.set(true);
                    self.env.app.settings.set(SHOWS_QUEUE_KEY, true);
                }
                self.queue_pane.select(Tab::Lyrics);
                if self.mode.get() == Mode::Lyrics {
                    self.mode.set(Mode::Artwork);
                }
            } else {
                self.mode.set(Mode::Lyrics);
            }
        }
        let mode = self.mode.get();

        for piece in [
            self.seek.upcast_ref::<gtk::Widget>(),
            self.title_block.upcast_ref(),
            self.codec.upcast_ref(),
            self.transport_row.upcast_ref(),
            self.toolbar.upcast_ref(),
            self.side_toolbar.upcast_ref(),
            self.poster_cell.upcast_ref(),
        ] {
            piece.set_visible(true);
        }
        let mut poster_size: f64;
        let mut wide: f64;
        let block: f64;
        match layout {
            Layout::Portrait => {
                let full_bleed = w < 300.0 || (h > 700.0 && w < 350.0);
                poster_size = (if full_bleed { w } else { (w - 70.0).min(300.0) }) * z;
                block = h.min(700.0) * z;
                let mut room = h - poster_size / z;
                if w <= 300.0 {
                    room += 40.0;
                }
                self.seek.set_visible(room > 220.0);
                self.title_block.set_visible(room > 135.0);
                self.codec.set_visible(room > 245.0);
                self.volume.set_visible(h >= 675.0);
                self.side_toolbar.set_visible(false);
                wide = match mode {
                    Mode::Visualizer => width,
                    Mode::Lyrics => width - 2.0 * m * z,
                    Mode::Artwork => poster_size,
                };
                self.player_box.set_orientation(gtk::Orientation::Vertical);
                self.player_box.set_size_request(-1, block as i32);
                self.player_box.set_hexpand(true);
                self.player_box.set_halign(gtk::Align::Fill);
                self.player_box.set_valign(gtk::Align::Fill);
                self.poster_column.set_halign(gtk::Align::Fill);
                self.poster_column.set_valign(gtk::Align::Start);
                self.poster_pad.set_vexpand(false);
                self.poster_pad
                    .set_size_request(-1, Self::poster_pad_height(bar, w, h) as i32);
                self.poster_cell.set_halign(gtk::Align::Center);
                margins(&self.poster_cell, 0, (BELOW_POSTER * z) as i32, 0, 0);
                self.side.set_vexpand(true);
                self.side.set_hexpand(true);
                self.side.set_valign(gtk::Align::Fill);
                self.spacers([true, true, true, false], [0, 0, 0, 0]);
                self.info_clamp.set_maximum_size((500.0 * z) as i32);
                self.controls_clamp.set_maximum_size(width as i32);
                self.volume.set_size_request((width * 0.75).min(500.0 * z) as i32, -1);
                margins(&self.volume, (m * z) as i32, 0, 0, 0);
                margins(&self.toolbar, 0, (10.0 * z) as i32, (m * z) as i32, (m * z) as i32);
                self.reorder(true);
                css(&self.title_block, "large", false);
            }
            Layout::Landscape => {
                let tiny = h <= 100.0;
                poster_size = (if h > 100.0 { (w - 250.0).min(h - 4.0 * m) } else { h }) * z;
                // Clear of the window controls over the top.
                poster_size = poster_size.min(height - 2.0 * bar);
                block = height;
                wide = poster_size;
                self.seek.set_visible(h > 150.0);
                self.codec.set_visible(h > 200.0);
                self.volume.set_visible(h > 420.0);
                self.toolbar.set_visible(h > 325.0);
                self.side_toolbar.set_visible(false);
                self.player_box.set_orientation(gtk::Orientation::Horizontal);
                self.player_box.set_size_request(-1, block as i32);
                self.player_box.set_hexpand(true);
                self.player_box.set_halign(gtk::Align::Fill);
                self.player_box.set_valign(gtk::Align::Fill);
                self.poster_column.set_halign(gtk::Align::Start);
                self.poster_column.set_valign(gtk::Align::Center);
                self.poster_pad.set_vexpand(false);
                self.poster_pad.set_size_request(-1, 0);
                self.poster_cell.set_halign(gtk::Align::End);
                margins(
                    &self.poster_cell,
                    0,
                    0,
                    (m * z) as i32,
                    if tiny { 0 } else { (m * z) as i32 },
                );
                self.side.set_vexpand(true);
                self.side.set_hexpand(true);
                self.side.set_valign(gtk::Align::Fill);
                self.spacers([true, true, true, false], [0, 0, 0, (m * z) as i32]);
                self.info_clamp.set_maximum_size((500.0 * z) as i32);
                self.controls_clamp.set_maximum_size((500.0 * z) as i32);
                self.volume
                    .set_size_request((width - poster_size - 5.0 * m * z).min(500.0 * z).max(120.0) as i32, -1);
                margins(&self.volume, (m * z / 2.0) as i32, 0, 0, 0);
                margins(&self.toolbar, 0, (10.0 * z) as i32, (m * z) as i32, (m * z) as i32);
                self.reorder(false);
                css(&self.title_block, "large", false);
            }
            Layout::SideBySide => {
                poster_size = (h / 2.5).round() * z;
                block = height;
                // The visualiser spans the half at the cover's height.
                wide = if mode == Mode::Visualizer {
                    width / 2.0 - 2.0 * m * z
                } else {
                    poster_size
                };
                self.volume.set_visible(true);
                self.toolbar.set_visible(false);
                self.player_box.set_orientation(gtk::Orientation::Vertical);
                self.player_box.set_size_request((width / 2.0) as i32, block as i32);
                let column = self.shows_queue_column.get();
                // Hidden, the queue leaves the player centred in the window.
                self.player_box.set_hexpand(!column);
                self.player_box.set_valign(gtk::Align::Fill);
                self.player_box
                    .set_halign(if column { gtk::Align::Start } else { gtk::Align::Center });
                self.poster_column.set_halign(gtk::Align::Fill);
                self.poster_column.set_valign(gtk::Align::Start);
                self.poster_pad.set_vexpand(false);
                self.poster_pad.set_size_request(-1, bar as i32);
                self.poster_cell.set_halign(gtk::Align::Center);
                margins(&self.poster_cell, 0, 0, 0, 0);
                self.side.set_vexpand(false);
                self.side.set_hexpand(true);
                self.side.set_valign(gtk::Align::Start);
                self.spacers([false, false, false, false], [(m * z) as i32, (m * z) as i32, 0, 0]);
                self.info_clamp.set_maximum_size((500.0 * z) as i32);
                self.controls_clamp.set_maximum_size((width / 2.0) as i32);
                self.volume
                    .set_size_request((width / 2.0 - 4.0 * m * z).min(500.0 * z) as i32, -1);
                margins(&self.volume, (m * z) as i32, 0, 0, 0);
                margins(&self.side_toolbar, 0, 0, 0, 0);
                self.reorder(true);
                css(&self.title_block, "large", true);
            }
        }
        // Shuffle and repeat beside the transport only side by side; otherwise at the ends of
        // the toolbar, and gone from it under 310 across.
        let extra = layout == Layout::SideBySide;
        self.inline_shuffle.set_visible(extra);
        self.inline_repeat.set_visible(extra);
        self.toolbar_shuffle.set_visible(!extra && w >= 310.0);
        self.toolbar_repeat.set_visible(!extra && w >= 310.0);
        css(&self.transport_row, "roomy", layout == Layout::Portrait);

        // Fit. In the stacked layouts the cover shares the block's height with the rest; in
        // landscape it stands beside them and needs only width.
        let stacked = layout != Layout::Landscape;
        let side_width = match layout {
            Layout::Landscape => (width - poster_size - 3.0 * m * z).max(1.0) as i32,
            Layout::SideBySide => (width / 2.0) as i32,
            Layout::Portrait => sw,
        };
        let poster_top = match layout {
            Layout::Portrait => Self::poster_pad_height(bar, w, h),
            Layout::SideBySide => bar,
            Layout::Landscape => 0.0,
        };
        let minimum_poster = 100.0;
        let below = if layout == Layout::Portrait {
            BELOW_POSTER * z
        } else {
            0.0
        };
        margins(
            &self.side,
            if layout == Layout::Landscape { bar as i32 } else { 0 },
            0,
            0,
            0,
        );
        if !stacked && (poster_size < minimum_poster || width - poster_size - 3.0 * m * z < 240.0) {
            self.poster_cell.set_visible(false);
        }
        let needed = |me: &NowPlaying, poster_size: f64| -> f64 {
            let rest = natural_height(&me.side, side_width);
            if stacked && me.poster_cell.is_visible() {
                poster_top + poster_size + below + rest
            } else {
                rest
            }
        };
        let available = block;
        let shrink_wide = |mode: Mode, room: f64| {
            mode != Mode::Visualizer && (mode != Mode::Lyrics || layout != Layout::Portrait) && room > 0.0
        };
        // A little off the cover, a tenth at most, before any of the controls under it go.
        if stacked && self.poster_cell.is_visible() && needed(self, poster_size) > available {
            let room = available - poster_top - below - natural_height(&self.side, side_width);
            if room >= minimum_poster.max(poster_size * 0.9) {
                poster_size = room;
                if shrink_wide(mode, room) {
                    wide = room;
                }
            }
        }
        for piece in [
            self.volume.upcast_ref::<gtk::Widget>(),
            self.codec.upcast_ref(),
            self.toolbar.upcast_ref(),
        ] {
            if needed(self, poster_size) > available {
                piece.set_visible(false);
            }
        }
        if stacked && self.poster_cell.is_visible() && needed(self, poster_size) > available {
            let room = available - poster_top - below - natural_height(&self.side, side_width);
            if room >= minimum_poster {
                poster_size = room;
                if shrink_wide(mode, room) {
                    wide = room;
                }
            } else {
                self.poster_cell.set_visible(false);
            }
        }
        for piece in [self.seek.upcast_ref::<gtk::Widget>(), self.title_block.upcast_ref()] {
            if needed(self, poster_size) > available {
                piece.set_visible(false);
            }
        }
        if layout == Layout::SideBySide {
            let third = ((available - needed(self, poster_size)) / 3.0).max(0.0);
            self.poster_pad.set_size_request(-1, third.max(bar) as i32);
            self.side_spacers[2].set_size_request(-1, third as i32);
            self.side_spacers[3].set_size_request(-1, third as i32);
        }

        let square = poster_size.max(40.0) as i32;
        let across = wide.max(square as f64) as i32;
        self.poster.set_size_request(across, square);
        self.place_source(layout, across as f64 + 2.0 * m * z);
        self.poster_frame.set_min_content_width(across);
        self.poster_frame.set_max_content_width(across);
        self.poster_frame.set_min_content_height(square);
        self.poster_frame.set_max_content_height(square);

        self.place_queue(layout, changed, height, block);
        // A new layout starts at the top.
        if changed {
            let s = self.scroller.clone();
            glib::idle_add_local_once(move || s.vadjustment().set_value(0.0));
        }
        self.refresh_mode();
    }

    /// "Playing From" over the player, clear of the window's buttons.
    fn place_source(&self, layout: Layout, column: f64) {
        let clear = self
            .window_buttons
            .iter()
            .map(|b| b.measure(gtk::Orientation::Horizontal, -1).1)
            .max()
            .unwrap_or(0)
            + 12;
        let (sw, _) = self.size.get();
        let source = &self.top_source;
        if layout == Layout::SideBySide && self.shows_queue_column.get() {
            source.set_hexpand(false);
            source.set_halign(gtk::Align::Start);
            source.set_size_request(sw / 2, -1);
            margins(source, 4, 4, 0, 0);
        } else if layout == Layout::Landscape && self.poster_cell.is_visible() {
            source.set_hexpand(false);
            source.set_halign(gtk::Align::Start);
            source.set_size_request(column as i32, -1);
            margins(source, 4, 4, 0, 0);
        } else {
            source.set_hexpand(true);
            source.set_halign(gtk::Align::Fill);
            source.set_size_request(-1, -1);
            margins(source, 4, 4, clear, clear);
        }
    }

    /// The queue beside the player side by side, otherwise under it.
    fn place_queue(&self, layout: Layout, changed: bool, window_height: f64, block: f64) {
        let pane = &self.queue_pane.root;
        if changed {
            adw::prelude::BinExt::set_child(&self.queue_column, None::<&gtk::Widget>);
            adw::prelude::BinExt::set_child(&self.queue_dock, None::<&gtk::Widget>);
            if layout == Layout::SideBySide {
                adw::prelude::BinExt::set_child(&self.queue_column, Some(pane));
            } else {
                adw::prelude::BinExt::set_child(&self.queue_dock, Some(pane));
            }
        }
        let (sw, _) = self.size.get();
        self.queue_column
            .set_visible(layout == Layout::SideBySide && self.shows_queue_column.get());
        let top = if layout == Layout::SideBySide {
            natural_height(&self.top_bar, sw).max(28.0) as i32
        } else {
            0
        };
        margins(&self.queue_column, top, 0, (MARGIN * ZOOM) as i32, 0);
        self.queue_dock.set_visible(layout != Layout::SideBySide);
        let below = window_height - block;
        let dock = if below >= 200.0 { below } else { window_height };
        self.queue_dock.set_size_request(-1, dock as i32);
        self.main_row.set_size_request(
            -1,
            if layout == Layout::SideBySide {
                window_height as i32
            } else {
                block as i32
            },
        );
    }

    // MARK: Modes

    fn select(self: &Rc<Self>, target: Mode) {
        // Side by side, the lyrics are a tab beside the cover, which stays.
        if target == Mode::Lyrics && self.layout.get() == Some(Layout::SideBySide) {
            if !self.shows_queue_column.get() {
                self.toggle_queue_column();
            }
            // A second press puts Up Next back.
            let back = self.queue_pane.shows_lyrics() && self.shows_queue_column.get();
            self.queue_pane.select(if back { Tab::UpNext } else { Tab::Lyrics });
            if self.mode.get() == Mode::Lyrics {
                self.mode.set(Mode::Artwork);
            }
            self.arrange();
            return;
        }
        self.mode.set(target);
        // Lyrics are for the track at hand; only the visualiser is remembered.
        if target != Mode::Lyrics {
            self.env.app.settings.set(VISUALIZER_KEY, target == Mode::Visualizer);
        }
        self.arrange();
        self.refresh_mode();
    }

    /// From the player bar: the player, showing `target`. The lyrics wait for the layout.
    pub fn open(self: &Rc<Self>, target: Mode) {
        if target == Mode::Lyrics && self.layout.get().is_none() {
            self.opens_lyrics.set(true);
        } else {
            self.select(target);
        }
        self.env.shows_player.set(true);
    }

    /// From the player bar: the player, with Up Next beside it.
    pub fn open_queue(self: &Rc<Self>) {
        if !self.shows_queue_column.get() {
            self.toggle_queue_column();
        }
        self.env.shows_player.set(true);
    }

    fn toggle_queue_column(self: &Rc<Self>) {
        let now = !self.shows_queue_column.get();
        self.shows_queue_column.set(now);
        self.env.app.settings.set(SHOWS_QUEUE_KEY, now);
        self.arrange();
    }

    fn refresh_mode(&self) {
        let mode = self.mode.get();
        // The song's video is in the cover's place.
        let video = &self.env.app.video;
        let shows_video = mode == Mode::Artwork && video.wants_video() && video.is_standing_in();
        self.poster
            .set_visible_child_name(if shows_video { VIDEO_PAGE } else { mode.name() });
        let lyrics_beside = self.layout.get() == Some(Layout::SideBySide)
            && self.shows_queue_column.get()
            && self.queue_pane.shows_lyrics();
        for (candidate, button) in self.mode_buttons.borrow().iter() {
            css(
                button,
                "selected",
                *candidate == mode || (*candidate == Mode::Lyrics && lyrics_beside),
            );
        }
        if let Some(q) = self.queue_toggle.borrow().as_ref() {
            css(q, "selected", self.shows_queue_column.get());
        }
    }

    // MARK: Menu

    /// End of Album is offered only when everything up next is from one album.
    fn album_playing(&self) -> Option<String> {
        let (current, count) = self.env.playback.with(|s| (s.current.clone(), s.up_next_count));
        let album = current?.album_id?;
        if count == 0 || count >= 200 {
            return None;
        }
        let app = self.env.app.clone();
        let wanted = album.clone();
        let all = self.env.engine.ask(move |e| {
            let q = e.playback.queue();
            q.upcoming(200)
                .iter()
                .all(|s| s.album_id.as_deref() == Some(wanted.as_str()))
        })?;
        let _ = app;
        all.then_some(album)
    }

    fn menu(self: &Rc<Self>) -> Vec<Vec<Item>> {
        let env = &self.env;
        let Some(song) = env.playback.with(|s| s.current.clone()) else {
            return Vec::new();
        };
        // No queue items: this song is already playing.
        let mut sections = crate::actions::song(env, &song, false, true, false);
        let mut jumps = Vec::new();
        let (e, s) = (env.clone(), song.clone());
        jumps.push(menus::action("About This Song", move || {
            crate::song_about::present(&e, &s)
        }));
        let (e, s) = (env.clone(), song.clone());
        jumps.push(menus::action("Show Similar Tracks", move || {
            crate::similar_tracks::present(&e, &s)
        }));
        let (e, s) = (env.clone(), song.clone());
        jumps.push(menus::action("Sonic Adventure…", move || {
            e.shows_player.set(false);
            e.open(Destination::SonicAdventure(Box::new(s.clone())));
        }));
        // This song against the rest of the queue, two at a time.
        let e = env.clone();
        jumps.push(menus::action("Rank Against the Queue", move || {
            e.shows_player.set(false);
            e.open(Destination::Rank(crate::pages::opinions::RankScope::Queue.raw()));
        }));
        // Another video for the song, or back to the automatic pick.
        if music_engine::video_service::VideoService::is_available(&env.app) {
            let (e, s) = (env.clone(), song.clone());
            jumps.push(menus::action("Change Video\u{2026}", move || {
                crate::pages::video::change_video(&e, &s)
            }));
        }
        sections.push(jumps);

        // What Plexamp's queue menu holds, here with the rest.
        let (count, source, up_next) = env.playback.with(|s| (s.count, s.source.clone(), s.up_next_count));
        let mut queue_items = Vec::new();
        if count > 0 {
            let e = env.clone();
            queue_items.push(menus::action("Save Play Queue as Playlist…", move || {
                let e2 = e.clone();
                let source = source.clone();
                let app = e.app.clone();
                e.load(
                    async move {
                        app.engine_ask(|en| {
                            let q = en.playback.queue();
                            q.order
                                .iter()
                                .filter_map(|i| q.tracks.get(*i).cloned())
                                .collect::<Vec<Song>>()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    move |songs| {
                        crate::actions::new_playlist(&e2, &songs, &source);
                    },
                );
            }));
        } else {
            queue_items.push(Item::Disabled("Save Play Queue as Playlist…".into()));
        }
        if up_next > 0 {
            let e = env.clone();
            queue_items.push(Item::Destructive(
                "Clear Play Queue".into(),
                Rc::new(move || {
                    let e = e.clone();
                    crate::dialogs::alert(
                        "Clear Play Queue?",
                        Some("The track playing keeps playing."),
                        &[
                            ("cancel", "Cancel", adw::ResponseAppearance::Default),
                            ("clear", "Clear Play Queue", adw::ResponseAppearance::Destructive),
                        ],
                        None,
                        None,
                        move |r| {
                            if r == "clear" {
                                e.command(|p| p.clear_queue());
                            }
                        },
                    );
                }),
            ));
        } else {
            queue_items.push(Item::Disabled("Clear Play Queue".into()));
        }
        sections.push(queue_items);

        let speed = env.playback.with(|s| s.speed);
        let mut sleep = Vec::new();
        let app = env.app.clone();
        if app.sleep_timer.lock().unwrap().is_armed() {
            let a = app.clone();
            sleep.push(menus::action("Turn Off", move || a.cancel_sleep()));
        }
        for minutes in music_engine::sleep_timer::SleepTimer::MINUTE_OPTIONS {
            let a = app.clone();
            sleep.push(menus::action(
                &if minutes == 60 {
                    "1 Hour".to_string()
                } else {
                    format!("{minutes} Minutes")
                },
                move || a.arm_sleep(minutes),
            ));
        }
        let a = app.clone();
        sleep.push(menus::action("End of Track", move || a.arm_sleep_end_of_track()));
        if let Some(album) = self.album_playing() {
            let a = app.clone();
            sleep.push(menus::action("End of Album", move || a.arm_sleep_end_of_album(&album)));
        }
        let speed_options: Vec<(String, String)> = (5..=20)
            .map(|n| (n.to_string(), format!("{:.1}×", n as f64 / 10.0)))
            .collect();
        let e = env.clone();
        let speed_choice = menus::choice(
            &if speed == 1.0 {
                "Playback Speed".to_string()
            } else {
                format!("Playback Speed — {:.1}×", speed)
            },
            speed_options,
            &((speed * 10.0).round() as i64).to_string(),
            move |id| {
                let value = id.parse::<f32>().unwrap_or(10.0) / 10.0;
                e.command(move |p| p.set_speed(value));
            },
        );
        let keeps = app.player_settings().keeps_screen_on;
        let e = env.clone();
        let label = app.sleep_label();
        let weak = self.weak();
        sections.push(vec![
            crate::queue_pane::dj_choice(env),
            speed_choice,
            menus::toggle("Keep Screen On", keeps, move |on| crate::screen_awake::set(&e, on)),
            Item::Submenu(
                label
                    .map(|l| format!("Sleep Timer — {l}"))
                    .unwrap_or_else(|| "Sleep Timer".into()),
                vec![sleep],
            ),
            menus::action("Select Visualizer…", move || {
                if let Some(v) = weak.upgrade() {
                    v.select_visualizer();
                }
            }),
        ]);
        sections
    }

    fn select_visualizer(self: &Rc<Self>) {
        let weak = self.weak();
        crate::visualizer_pane::present_picker(&self.env, move || {
            if let Some(v) = weak.upgrade() {
                v.select(Mode::Visualizer);
            }
        });
    }

    // MARK: Toolbars

    /// Plexamp's two toolbars. Under the player: the menu, the Guest DJ and shuffle on the
    /// left, the way down in the middle, repeat and the cover's flip sides on the right. Side
    /// by side, one row under the controls.
    fn build_toolbars(self: &Rc<Self>) {
        let mode_button = |target: Mode, icon: &str, name: &str| -> gtk::Button {
            let b = small_button(icon, name);
            b.add_css_class("mode-button");
            let weak = self.weak();
            b.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    let next = if v.mode.get() == target { Mode::Artwork } else { target };
                    v.select(next);
                }
            });
            b
        };
        let menu_button = || -> gtk::MenuButton {
            let weak = self.weak();

            menus::menu_button(
                "view-more-horizontal-symbolic",
                &["flat", "np-small"],
                "More",
                move || weak.upgrade().map(|v| v.menu()).unwrap_or_default(),
            )
        };
        let close_button = || -> gtk::Button {
            let b = small_button("go-down-symbolic", "Close Player");
            let e = self.env.clone();
            b.connect_clicked(move |_| e.shows_player.set(false));
            b
        };
        let lyrics = mode_button(Mode::Lyrics, "music-lyrics-symbolic", "Lyrics");
        let visualizer = mode_button(Mode::Visualizer, "music-waveform-symbolic", "Visualizer");
        let side_lyrics = mode_button(Mode::Lyrics, "music-lyrics-symbolic", "Lyrics");
        let side_visualizer = mode_button(Mode::Visualizer, "music-waveform-symbolic", "Visualizer");
        *self.mode_buttons.borrow_mut() = vec![
            (Mode::Lyrics, lyrics.clone()),
            (Mode::Visualizer, visualizer.clone()),
            (Mode::Lyrics, side_lyrics.clone()),
            (Mode::Visualizer, side_visualizer.clone()),
        ];

        let start = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        start.append(&menu_button());
        start.append(&dj_button(&self.env));
        start.append(&self.toolbar_shuffle);
        start.set_hexpand(true);
        start.set_halign(gtk::Align::Start);
        self.toolbar.append(&start);
        self.toolbar.append(&close_button());
        let end = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        end.append(&self.toolbar_repeat);
        end.append(&lyrics);
        end.append(&visualizer);
        end.append(&crate::play_on::button(&self.env));
        end.set_hexpand(true);
        end.set_halign(gtk::Align::End);
        self.toolbar.append(&end);
        self.toolbar.add_css_class("np-toolbar");

        let queue = small_button("view-list-symbolic", "Up Next");
        let weak = self.weak();
        queue.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.toggle_queue_column();
            }
        });
        *self.queue_toggle.borrow_mut() = Some(queue.clone());
        self.side_toolbar.append(&side_lyrics);
        self.side_toolbar.append(&side_visualizer);
        self.side_toolbar.append(&dj_button(&self.env));
        self.side_toolbar.append(&menu_button());
        self.side_toolbar.append(&crate::play_on::button(&self.env));
        self.side_toolbar.append(&queue);
        self.side_toolbar.append(&close_button());
        self.side_toolbar.add_css_class("np-toolbar");
        self.side_toolbar.set_halign(gtk::Align::Center);
        for child in [
            side_lyrics.upcast_ref::<gtk::Widget>(),
            side_visualizer.upcast_ref(),
            queue.upcast_ref(),
        ] {
            child.set_margin_start(6);
            child.set_margin_end(6);
        }
    }
}

// MARK: - Pieces

const VIDEO_PAGE: &str = "video";

/// YouTube Music's Song | Video switch, under where the music is playing from. A right click
/// is Change Video. Under it, why the cover shows when Video is chosen. (Swift:
/// `NowPlaying.videoSwitch`.)
fn video_switch(env: &Env) -> gtk::Box {
    let song_button = gtk::ToggleButton::with_label("Song");
    let video_button = gtk::ToggleButton::with_label("Video");
    video_button.set_group(Some(&song_button));
    let app = env.app.clone();
    let sync = {
        let (app, song_button, video_button) = (app.clone(), song_button.clone(), video_button.clone());
        Rc::new(move || {
            let wants = app.video.wants_video();
            if song_button.is_active() == wants {
                song_button.set_active(!wants);
            }
            if video_button.is_active() != wants {
                video_button.set_active(wants);
            }
        })
    };
    {
        let (app, sync) = (app.clone(), sync.clone());
        song_button.connect_toggled(move |b| {
            if b.is_active() && app.video.wants_video() {
                let a = app.clone();
                app.runtime.spawn(async move { a.video.set_wants_video(&a, false) });
            }
            let sync = sync.clone();
            glib::idle_add_local_once(move || sync());
        });
    }
    {
        let (app, sync) = (app.clone(), sync.clone());
        video_button.connect_toggled(move |b| {
            if b.is_active() && !app.video.wants_video() {
                let a = app.clone();
                app.runtime.spawn(async move { a.video.set_wants_video(&a, true) });
            }
            let sync = sync.clone();
            glib::idle_add_local_once(move || sync());
        });
    }
    let pill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    pill.append(&song_button);
    pill.append(&video_button);
    pill.add_css_class("video-switch");
    pill.set_halign(gtk::Align::Center);
    {
        let e = env.clone();
        menus::context_menu(&pill, move || {
            let song = e.playback.with(|s| s.current.clone())?;
            if !music_engine::video_service::VideoService::is_available(&e.app) {
                return None;
            }
            let e2 = e.clone();
            Some(vec![vec![menus::action("Change Video\u{2026}", move || {
                crate::pages::video::change_video(&e2, &song)
            })]])
        });
    }
    let note = gtk::Label::new(None);
    note.add_css_class("video-note");
    note.set_xalign(0.5);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.append(&pill);
    column.append(&note);
    let refresh = {
        let (app, sync, column, note) = (app.clone(), sync.clone(), column.clone(), note.clone());
        let e = env.clone();
        Rc::new(move || {
            sync();
            let video = &app.video;
            let available = music_engine::video_service::VideoService::is_available(&app);
            let has_song = e.playback.with(|s| s.current.is_some());
            column.set_visible((available || video.wants_video()) && has_song);
            let mut text = "";
            if video.wants_video() {
                if !available {
                    text = "Videos aren't reachable right now";
                } else {
                    match video.showing() {
                        music_engine::video_service::Showing::NoVideo => text = "No video for this song",
                        music_engine::video_service::Showing::Failed(_) => {
                            text = "The video wouldn't play \u{b7} playing the song"
                        }
                        _ => {}
                    }
                }
            }
            note.set_text(text);
            note.set_visible(!text.is_empty());
        })
    };
    {
        let refresh = refresh.clone();
        env.hub.watch(&column, move |_, _| refresh());
    }
    {
        let refresh = refresh.clone();
        env.playback.watch(&note, move |_, _| refresh());
    }
    column
}

/// The window's buttons at the ends, "Playing From" and where the queue came from between
/// them, on a strip that drags the window as a header bar does.
fn top_bar(env: &Env) -> (gtk::Widget, gtk::Box, Vec<gtk::Widget>) {
    let heading = gtk::Label::new(Some("Playing From"));
    heading.add_css_class("np-source-heading");
    heading.set_xalign(0.5);
    let source = gtk::Label::new(None);
    source.add_css_class("np-source");
    source.set_ellipsize(gtk::pango::EllipsizeMode::End);
    source.set_xalign(0.5);
    source.set_max_width_chars(40);
    let from = gtk::Box::new(gtk::Orientation::Vertical, 0);
    from.append(&heading);
    from.append(&source);
    from.append(&video_switch(env));
    from.set_hexpand(true);
    from.set_halign(gtk::Align::Center);
    from.set_valign(gtk::Align::Center);
    env.playback.watch(&from, move |from, s| {
        source.set_text(if s.source.is_empty() { "Queue" } else { &s.source });
        from.set_visible(s.current.is_some());
    });
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let buttons: Vec<gtk::Widget> = vec![
        gtk::WindowControls::new(gtk::PackType::Start).upcast(),
        gtk::WindowControls::new(gtk::PackType::End).upcast(),
    ];
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    controls.append(&buttons[0]);
    controls.append(&spacer);
    controls.append(&buttons[1]);
    margins(&controls, 4, 4, 6, 6);
    let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    holder.append(&from);
    holder.set_hexpand(true);
    holder.set_halign(gtk::Align::Fill);
    holder.set_valign(gtk::Align::Start);
    holder.set_margin_top(4);
    holder.set_margin_bottom(4);
    let layered = gtk::Overlay::new();
    layered.set_child(Some(&controls));
    layered.add_overlay(&holder);
    // Measured with the source block, which is taller than the buttons.
    layered.set_measure_overlay(&holder, true);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&layered));
    handle.set_valign(gtk::Align::Start);
    handle.set_hexpand(true);
    (handle.upcast(), holder, buttons)
}

/// Plexamp's three lines, centred: the artist, the title in bold, the album and its year
/// dimmer. The artist and album lead to their pages; the title to what the song is about.
fn title_block(env: &Env) -> gtk::Box {
    let artist = gtk::Button::with_label("");
    let album = gtk::Button::with_label("");
    for (b, class) in [(&artist, "np-artist"), (&album, "np-album")] {
        b.add_css_class("flat");
        b.add_css_class("link-button");
        b.add_css_class(class);
        b.set_halign(gtk::Align::Center);
    }
    let title = gtk::Label::new(None);
    title.add_css_class("np-title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_xalign(0.5);
    title.set_tooltip_text(Some("About this song"));
    let click = gtk::GestureClick::new();
    let e = env.clone();
    click.connect_released(move |_, _, _, _| {
        if let Some(song) = e.playback.with(|s| s.current.clone()) {
            crate::song_about::present(&e, &song);
        }
    });
    title.add_controller(click);
    let e = env.clone();
    artist.connect_clicked(move |_| {
        let Some(song) = e.playback.with(|s| s.current.clone()) else {
            return;
        };
        if let (Some(id), Some(name)) = (song.artist_id.clone(), song.artist.clone()) {
            e.shows_player.set(false);
            e.open(Destination::Artist {
                id,
                name,
                cover_art: None,
            });
        }
    });
    let e = env.clone();
    album.connect_clicked(move |_| {
        let Some(song) = e.playback.with(|s| s.current.clone()) else {
            return;
        };
        if let (Some(id), Some(name)) = (song.album_id.clone(), song.album.clone()) {
            e.shows_player.set(false);
            e.open(Destination::Album {
                id,
                name,
                artist: song.artist.clone(),
                cover_art: song.cover_art.clone(),
            });
        }
    });
    let block = gtk::Box::new(gtk::Orientation::Vertical, 0);
    block.append(&artist);
    block.append(&title);
    block.append(&album);
    block.add_css_class("np-meta");
    margins(&block, 4, 4, 18, 18);
    let shown = RefCell::new(String::new());
    env.playback.watch(&block, move |_, s| {
        let Some(song) = &s.current else { return };
        let key = format!("{}|{}|{:?}|{:?}", song.id, song.title, song.artist, song.album);
        if *shown.borrow() == key {
            return;
        }
        *shown.borrow_mut() = key;
        title.set_text(&song.title);
        artist.set_label(song.artist.as_deref().unwrap_or(""));
        artist.set_visible(song.artist.is_some());
        let year = song.year.map(|y| format!(" ({y})")).unwrap_or_default();
        album.set_label(&song.album.as_ref().map(|a| format!("{a}{year}")).unwrap_or_default());
        album.set_visible(song.album.is_some());
        // Each time: setting a button's text gives it a new label.
        for b in [&artist, &album] {
            if let Some(l) = b.child().and_then(|c| c.downcast::<gtk::Label>().ok()) {
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            }
        }
    });
    block
}

/// Plexamp's codec line: the format on the left of the track's score, the rate and depth on
/// the right, then what else is worth knowing.
fn codec_row(env: &Env) -> gtk::Widget {
    let format = gtk::Label::new(None);
    format.add_css_class("np-codec");
    format.set_xalign(1.0);
    format.set_hexpand(true);
    let detail = gtk::Label::new(None);
    detail.add_css_class("np-codec");
    detail.set_xalign(0.0);
    detail.set_hexpand(true);
    detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let e = env.clone();
    let stars = crate::pages::opinions::score_button(env, Rc::new(move || e.playback.with(|s| s.current.clone())));
    let heart = gtk::Button::from_icon_name("music-heart-symbolic");
    heart.add_css_class("flat");
    heart.add_css_class("np-heart");
    let e = env.clone();
    heart.connect_clicked(move |_| {
        if let Some(song) = e.playback.with(|s| s.current.clone()) {
            music_engine::user_state::UserStateStore::toggle_song(&e.app, &song);
        }
    });
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&format);
    row.append(&stars);
    row.append(&heart);
    row.append(&detail);
    margins(&row, 4, 4, 12, 12);
    let refresh = {
        let (env, format, detail, heart) = (env.clone(), format.clone(), detail.clone(), heart.clone());
        Rc::new(move |s: &PlaybackSnapshot| {
            let Some(song) = &s.current else { return };
            let app = &env.app;
            let quality = app.quality(song);
            let mut parts = quality.split(" · ").map(str::to_string);
            format.set_text(&parts.next().unwrap_or_default());
            let mut rest: Vec<String> = parts.collect();
            if app.downloads_center.is_downloaded_id(app, &song.id) {
                rest.push("Downloaded".into());
            }
            // All time: every device's, every import's, both libraries' copies.
            let count = music_engine::play_counts::song(song);
            if count > 0 {
                rest.push(format!("{count} {}", if count == 1 { "play" } else { "plays" }));
            }
            if s.count > 1 {
                rest.push(format!("{} of {}", s.position + 1, s.count));
            }
            if let Some(dj) = app.guest_dj.dj() {
                rest.push(format!("✦ {}", dj.name()));
            }
            if s.speed != 1.0 {
                rest.push(format!("{:.1}×", s.speed));
            }
            if let Some(timer) = app.sleep_label() {
                rest.push(format!("☾ {timer}"));
            }
            if app.player_settings().keeps_screen_on {
                rest.push("Screen on".into());
            }
            let text = rest.join(" · ");
            if detail.text() != text {
                detail.set_text(&text);
            }
            let starred = app.user_state.song_starred(song);
            css(&heart, "filled", starred);
            heart.set_tooltip_text(Some(if starred { "Remove Favourite" } else { "Favourite" }));
        })
    };
    let r = refresh.clone();
    env.playback.watch(&row, move |_, s| r(s));
    let (r, e) = (refresh, env.clone());
    env.hub.watch(&row, move |_, _| e.playback.with(|s| r(s)));
    row.upcast()
}

fn strip(icon: &str, label: &gtk::Label, buttons: &[&gtk::Button]) -> gtk::Revealer {
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size(14);
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    strip.append(&image);
    strip.append(label);
    for b in buttons {
        strip.append(*b);
    }
    strip.add_css_class("resume-strip");
    strip.set_halign(gtk::Align::Center);
    // A slide, not a crossfade: a crossfading revealer keeps its height while hidden.
    let revealer = gtk::Revealer::new();
    revealer.set_child(Some(&strip));
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    revealer
}

fn strip_button(title: &str) -> gtk::Button {
    let b = gtk::Button::with_label(title);
    b.add_css_class("flat");
    b.add_css_class("caption-heading");
    b
}

/// Shown for a few seconds when playback started part-way through a long track.
fn resume_strip(env: &Env) -> gtk::Widget {
    let label = gtk::Label::new(None);
    label.add_css_class("caption");
    let start_over = strip_button("Start Over");
    let e = env.clone();
    start_over.connect_clicked(move |_| e.command(|p| p.start_over()));
    let revealer = strip("document-open-recent-symbolic", &label, &[&start_over]);
    let hidden_for = Rc::new(RefCell::new(None::<String>));
    let h = hidden_for.clone();
    env.playback.watch(&revealer, move |revealer, s| {
        let (Some(seconds), Some(song)) = (s.resumed_from, &s.current) else {
            revealer.set_reveal_child(false);
            return;
        };
        if h.borrow().as_deref() == Some(song.id.as_str()) {
            revealer.set_reveal_child(false);
            return;
        }
        label.set_text(&format!("Resumed from {}", crate::seek_bar::clock(seconds)));
        if !revealer.reveals_child() {
            revealer.set_reveal_child(true);
            let (r, h, id) = (revealer.clone(), h.clone(), song.id.clone());
            glib::timeout_add_seconds_local_once(8, move || {
                *h.borrow_mut() = Some(id);
                r.set_reveal_child(false);
            });
        }
    });
    revealer.upcast()
}

/// Shown while the track playing could not be fetched because the server did not answer.
fn unreachable_strip(env: &Env) -> gtk::Widget {
    let label = gtk::Label::new(None);
    label.add_css_class("caption");
    let retry = strip_button("Try Again");
    let e = env.clone();
    retry.connect_clicked(move |_| e.command(|p| p.play(false)));
    let revealer = strip("network-offline-symbolic", &label, &[&retry]);
    env.playback.watch(&revealer, move |revealer, s| {
        let showing = s.unreachable.is_some() && s.unreachable.as_deref() == s.current.as_ref().map(|c| c.id.as_str());
        if !showing {
            revealer.set_reveal_child(false);
            return;
        }
        // Playing here means a try is under way.
        label.set_text(if s.is_playing {
            "Trying the server again…"
        } else {
            "Can't reach the server"
        });
        retry.set_visible(!s.is_playing);
        revealer.set_reveal_child(true);
    });
    revealer.upcast()
}

/// A song that would not play though the server answered.
fn trouble_strip(env: &Env) -> gtk::Widget {
    use music_engine::controller::TroubleStep;
    let label = gtk::Label::new(None);
    label.add_css_class("caption");
    let skip = strip_button("Skip");
    let retry = strip_button("Try Again");
    let e = env.clone();
    skip.connect_clicked(move |_| e.command(|p| p.next()));
    let e = env.clone();
    retry.connect_clicked(move |_| e.command(|p| p.play(false)));
    let revealer = strip("dialog-warning-symbolic", &label, &[&skip, &retry]);
    let e = env.clone();
    let dismissing = Rc::new(RefCell::new(None::<music_engine::controller::PlayTrouble>));
    env.playback.watch(&revealer, move |revealer, s| {
        let current = s.current.as_ref().map(|c| c.id.as_str());
        let Some((trouble, text)) = s.trouble.as_ref().and_then(|t| t.line(current).map(|l| (t.clone(), l))) else {
            revealer.set_reveal_child(false);
            return;
        };
        label.set_text(&text);
        skip.set_visible(trouble.step == TroubleStep::Retrying);
        retry.set_visible(trouble.step == TroubleStep::Stopped);
        revealer.set_reveal_child(true);
        if trouble.step == TroubleStep::Skipped && dismissing.borrow().as_ref() != Some(&trouble) {
            *dismissing.borrow_mut() = Some(trouble.clone());
            let e = e.clone();
            glib::timeout_add_seconds_local_once(8, move || e.command(move |p| p.dismiss_trouble(&trouble)));
        }
    });
    revealer.upcast()
}

/// Plexamp's transport: previous and next, and play in a circle tinted with the cover's
/// accent; side by side, shuffle and repeat either end; skip back and forward when asked.
fn transport(env: &Env) -> (gtk::Box, gtk::Button, gtk::Button) {
    let shuffle = crate::player_bar::shuffle_button(env);
    let repeat = crate::player_bar::repeat_button(env);
    let skip = |icon: &str| {
        let b = gtk::Button::from_icon_name(icon);
        b.add_css_class("flat");
        b.add_css_class("np-skip");
        b
    };
    let back = skip("media-seek-backward-symbolic");
    let previous = skip("media-skip-backward-symbolic");
    let play = gtk::Button::from_icon_name("media-playback-start-symbolic");
    play.add_css_class("np-play");
    let next = skip("media-skip-forward-symbolic");
    let forward = skip("media-seek-forward-symbolic");
    previous.set_tooltip_text(Some("Previous"));
    next.set_tooltip_text(Some("Next"));
    let e = env.clone();
    back.connect_clicked(move |_| {
        let seconds = e.app.player_settings().skip_back_seconds as f64;
        e.command(move |p| p.skip_by(-seconds));
    });
    let e = env.clone();
    forward.connect_clicked(move |_| {
        let seconds = e.app.player_settings().skip_forward_seconds as f64;
        e.command(move |p| p.skip_by(seconds));
    });
    let e = env.clone();
    previous.connect_clicked(move |_| e.command(|p| p.previous()));
    let e = env.clone();
    play.connect_clicked(move |_| e.command(|p| p.toggle_play_pause()));
    let e = env.clone();
    next.connect_clicked(move |_| e.command(|p| p.next()));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    for b in [&shuffle, &back, &previous, &play, &next, &forward, &repeat] {
        row.append(b);
        b.set_valign(gtk::Align::Center);
    }
    row.add_css_class("np-transport");
    row.set_halign(gtk::Align::Center);
    play.set_margin_start(8);
    play.set_margin_end(8);
    for b in [&shuffle, &repeat] {
        b.set_margin_start(12);
        b.set_margin_end(12);
    }
    let refresh = {
        let (e, back, forward, play, next) = (env.clone(), back.clone(), forward.clone(), play.clone(), next.clone());
        Rc::new(move |s: &PlaybackSnapshot| {
            play.set_icon_name(if s.is_playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
            play.set_tooltip_text(Some(if s.is_playing { "Pause" } else { "Play" }));
            // At the end, next goes on into Autoplay's songs: dimmed only with nowhere to go.
            next.set_opacity(if s.can_go_next { 1.0 } else { 0.4 });
            let settings = e.app.player_settings();
            back.set_visible(settings.shows_skip_buttons);
            forward.set_visible(settings.shows_skip_buttons);
            back.set_tooltip_text(Some(&format!("Back {} Seconds", settings.skip_back_seconds)));
            forward.set_tooltip_text(Some(&format!("Forward {} Seconds", settings.skip_forward_seconds)));
        })
    };
    let r = refresh.clone();
    env.playback.watch(&row, move |_, s| r(s));
    let (r, e) = (refresh, env.clone());
    env.hub.watch(&row, move |_, _| e.playback.with(|s| r(s)));
    (row, shuffle, repeat)
}

/// Plexamp's Guest DJ button: the DJs to choose from, the one playing lit.
fn dj_button(env: &Env) -> gtk::MenuButton {
    let e = env.clone();
    let button = menus::menu_button("starred-symbolic", &["flat", "np-small"], "Guest DJ", move || {
        vec![vec![crate::queue_pane::dj_choice(&e)]]
    });
    let e = env.clone();
    env.hub.watch(&button, move |b, _| {
        let dj = e.app.guest_dj.dj();
        css(b, "active", dj.is_some());
        b.set_tooltip_text(Some(
            &dj.map(|d| format!("Guest DJ — {}", d.name()))
                .unwrap_or_else(|| "Guest DJ".into()),
        ));
    });
    button
}

pub fn repeat_tooltip(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "Repeat: Off",
        RepeatMode::All => "Repeat: All",
        RepeatMode::One => "Repeat: One",
    }
}

// MARK: - Backdrop

/// The cover's colours behind the player, as Plexamp's desktop draws them. Ultrablur, the
/// default, is the window's own drifting backdrop showing through; Smooth and Flat are drawn
/// here. Drawn once per track and shape into a small image stretched to fill.
struct PlayerBackdrop {
    root: gtk::Overlay,
    picture: gtk::Picture,
    corners: RefCell<Option<Vec<(f64, f64, f64)>>>,
    aspect: Cell<f64>,
    env: Env,
}

thread_local! {
    static TINT: gtk::CssProvider = {
        let provider = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        provider
    };
}

impl PlayerBackdrop {
    fn new(env: &Env) -> Rc<PlayerBackdrop> {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Fill);
        let sizer = gtk::DrawingArea::new();
        sizer.set_hexpand(true);
        sizer.set_vexpand(true);
        sizer.set_can_target(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&picture));
        root.add_overlay(&sizer);
        root.add_css_class("backdrop");
        let backdrop = Rc::new(PlayerBackdrop {
            root,
            picture,
            corners: RefCell::new(None),
            aspect: Cell::new(1.6),
            env: env.clone(),
        });
        let weak = Rc::downgrade(&backdrop);
        sizer.connect_resize(move |_, width, height| {
            let Some(b) = weak.upgrade() else { return };
            if width <= 0 || height <= 0 {
                return;
            }
            let aspect = width as f64 / height as f64;
            // Only the shape matters to the image; small changes are not worth a redraw.
            if (aspect - b.aspect.get()).abs() / b.aspect.get() <= 0.03 {
                return;
            }
            b.aspect.set(aspect);
            b.redraw();
        });
        let weak = Rc::downgrade(&backdrop);
        let shown = RefCell::new(None::<(Option<String>, Background)>);
        let refresh = Rc::new(move |cover: Option<String>| {
            let Some(b) = weak.upgrade() else { return };
            let style = b.env.app.player_settings().background;
            if shown.borrow().as_ref() == Some(&(cover.clone(), style)) {
                return;
            }
            *shown.borrow_mut() = Some((cover.clone(), style));
            b.picture
                .set_opacity(if style == Background::Ultrablur { 0.0 } else { 1.0 });
            let Some(cover) = cover else { return };
            let weak = Rc::downgrade(&b);
            crate::backdrop::corners(&b.env, &cover, move |corners| {
                let (Some(b), Some(corners)) = (weak.upgrade(), corners) else {
                    return;
                };
                set_tint(&corners);
                *b.corners.borrow_mut() = Some(corners);
                b.redraw();
            });
        });
        let r = refresh.clone();
        env.playback.watch(&backdrop.root, move |_, s| {
            r(s.current.as_ref().and_then(|c| c.cover_art.clone()))
        });
        let e = env.clone();
        env.hub.watch(&backdrop.root, move |_, _| {
            refresh(
                e.playback
                    .with(|s| s.current.as_ref().and_then(|c| c.cover_art.clone())),
            )
        });
        backdrop
    }

    fn redraw(&self) {
        let Some(corners) = self.corners.borrow().clone() else {
            return;
        };
        let style = self.env.app.player_settings().background;
        if style == Background::Ultrablur {
            return;
        }
        self.picture
            .set_paintable(Some(&render(&corners, style, self.aspect.get())));
    }
}

fn render(colours: &[(f64, f64, f64)], style: Background, aspect: f64) -> gdk::Texture {
    let width = 160usize;
    let height = ((width as f64 / aspect).round() as usize).max(1);
    let (w, h) = (aspect, 1.0);
    let radius = (w * w + h * h).sqrt() * 0.8;
    let layers = [
        ((0.0, 0.0), colours[0]),
        ((w, 0.0), colours[1]),
        ((w, h), colours[2]),
        ((0.0, h), colours[3]),
    ];
    let mut pixels = vec![255u8; width * height * 4];
    for y in 0..height {
        let py = (y as f64 + 0.5) / height as f64 * h;
        for x in 0..width {
            let px = (x as f64 + 0.5) / width as f64 * w;
            let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
            match style {
                Background::Ultrablur => {
                    for ((cx, cy), c) in layers {
                        let distance = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt();
                        let alpha = if distance < radius {
                            0.8 * (1.0 - distance / radius)
                        } else {
                            0.0
                        };
                        r = c.0 * alpha + r * (1.0 - alpha);
                        g = c.1 * alpha + g * (1.0 - alpha);
                        b = c.2 * alpha + b * (1.0 - alpha);
                    }
                }
                Background::Smooth => {
                    let t = py / h;
                    r = (colours[0].0 * (1.0 - t) + colours[2].0 * t) * 0.8;
                    g = (colours[0].1 * (1.0 - t) + colours[2].1 * t) * 0.8;
                    b = (colours[0].2 * (1.0 - t) + colours[2].2 * t) * 0.8;
                }
                Background::Flat => {
                    (r, g, b) = (colours[0].0 * 0.5, colours[0].1 * 0.5, colours[0].2 * 0.5);
                }
            }
            let i = (y * width + x) * 4;
            pixels[i] = b.round().clamp(0.0, 255.0) as u8;
            pixels[i + 1] = g.round().clamp(0.0, 255.0) as u8;
            pixels[i + 2] = r.round().clamp(0.0, 255.0) as u8;
        }
    }
    let bytes = glib::Bytes::from_owned(pixels);
    gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::B8g8r8a8,
        &bytes,
        width * 4,
    )
    .upcast()
}

/// The play button's tint, Plexamp's `buttonOverlayColor`: the most saturated corner, its
/// lightness raised by 30 %, at 19 %.
fn set_tint(corners: &[(f64, f64, f64)]) {
    let Some(accent) = corners.iter().copied().max_by(|a, b| {
        crate::style::hsl(*a)
            .1
            .partial_cmp(&crate::style::hsl(*b).1)
            .unwrap_or(std::cmp::Ordering::Equal)
    }) else {
        return;
    };
    let (h, s, l) = crate::style::hsl(accent);
    let (r, g, b) = crate::style::from_hsl(h, s, (l * 1.3).min(1.0));
    let css = format!(
        ".now-playing .np-play {{ background-color: rgba({}, {}, {}, 0.19); }}",
        (r * 255.0) as i32,
        (g * 255.0) as i32,
        (b * 255.0) as i32
    );
    TINT.with(|p| p.load_from_string(&css));
}
