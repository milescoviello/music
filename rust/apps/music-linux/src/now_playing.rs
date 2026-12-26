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
use crate::face_view::FaceView;
use crate::menus::{self, Item};
use crate::queue_pane::{QueuePane, Tab};

mod backdrop;
mod controls;
mod layout;
mod menu;
mod signal_path;

use backdrop::*;
pub use controls::repeat_tooltip;
use controls::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Artwork,
    Lyrics,
    Visualizer,
    Analysis,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Artwork => "artwork",
            Mode::Lyrics => "lyrics",
            Mode::Visualizer => "visualizer",
            Mode::Analysis => "analysis",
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
const SKIN_PAGE: &str = "skin";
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
    skin: Rc<FaceView>,
    poster_frame: gtk::ScrolledWindow,
    side: gtk::Box,
    side_spacers: Vec<gtk::Box>,
    info_clamp: adw::Clamp,
    info: gtk::Box,
    seek: gtk::Widget,
    /// The seek bar's sections, shown in Analysis mode only.
    sections: crate::seek_bar::Sections,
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
        let analysis = crate::analysis_pane::AnalysisPane::new(env);
        poster.add_named(&analysis.root, Some(Mode::Analysis.name()));
        // The song's video, in the cover's place while the switch is on Video.
        poster.add_named(&crate::video_window::song_video_pane(env), Some(VIDEO_PAGE));
        let skin = FaceView::new(env, Size::Full);
        poster.add_named(&skin.area, Some(SKIN_PAGE));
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

        let sections = crate::seek_bar::Sections::default();
        let seek = crate::seek_bar::make(env, sections.clone());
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
            skin,
            poster_frame,
            side,
            side_spacers,
            info_clamp,
            info,
            seek,
            sections,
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
        crate::reactive::keep(
            &view.root,
            (view.clone(), backdrop, lyrics, visualizer.clone(), analysis),
        );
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
                v.arrange();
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
        let weak = Rc::downgrade(&view);
        crate::skins::choice(env).watch(&view.poster, move |_, _| {
            if let Some(v) = weak.upgrade() {
                v.put_on_skin();
            }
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

    fn shows_video(&self) -> bool {
        let video = &self.env.app.video;
        self.mode.get() == Mode::Artwork && video.wants_video() && video.is_standing_in()
    }

    fn shows_skin(&self) -> bool {
        self.mode.get() == Mode::Artwork && self.skin.has_face() && !self.shows_video()
    }

    fn put_on_skin(self: &Rc<Self>) {
        let chosen = crate::skins::choice(&self.env).get();
        self.skin.show(chosen.and_then(|id| crate::skins::open(&self.env, &id)));
        self.arrange();
        self.refresh_mode();
    }

    fn refresh_mode(&self) {
        let mode = self.mode.get();
        self.sections.set(mode == Mode::Analysis);
        self.poster.set_visible_child_name(match () {
            () if self.shows_video() => VIDEO_PAGE,
            () if self.shows_skin() => SKIN_PAGE,
            () => mode.name(),
        });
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
}
