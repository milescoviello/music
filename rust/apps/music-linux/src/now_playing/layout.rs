//! Where everything on the player goes for the window's size and the mode: the arrangement, the source line and the queue column.

use super::*;

impl NowPlaying {
    pub(super) fn resize(self: &Rc<Self>, width: i32, height: i32) {
        if width <= 0 || height <= 0 || (width, height) == self.size.get() {
            return;
        }
        self.size.set((width, height));
        self.arrange();
    }

    /// The space above the cover in portrait: always under the whole strip, with a little air.
    pub(super) fn poster_pad_height(bar: f64, w: f64, h: f64) -> f64 {
        let full_bleed = w < 300.0 || (h > 700.0 && w < 350.0);
        if full_bleed {
            return 0.0;
        }
        (30.0 * ZOOM).max(bar + 10.0 * ZOOM)
    }

    pub(super) fn spacers(&self, flexible: [bool; 4], fixed: [i32; 4]) {
        for (index, spacer) in self.side_spacers.iter().enumerate() {
            spacer.set_vexpand(flexible[index]);
            spacer.set_size_request(-1, fixed[index]);
        }
    }

    /// The seekbar above the title in portrait and side by side, below it in landscape.
    pub(super) fn reorder(&self, seek_first: bool) {
        if seek_first {
            self.info.reorder_child_after(&self.seek, None::<&gtk::Widget>);
        } else {
            self.info.reorder_child_after(&self.seek, Some(&self.title_block));
        }
    }

    /// Plexamp's choice of layout and every size in it, from the window's size; then whatever
    /// still does not fit, dropped least important first.
    pub(super) fn arrange(self: &Rc<Self>) {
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
                    Mode::Lyrics | Mode::Analysis => width - 2.0 * m * z,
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
                wide = if matches!(mode, Mode::Visualizer | Mode::Analysis) {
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

        let skin_covers = self.shows_skin() && layout != Layout::Landscape;
        if skin_covers {
            for piece in [
                self.seek.upcast_ref::<gtk::Widget>(),
                self.title_block.upcast_ref(),
                self.codec.upcast_ref(),
                self.transport_row.upcast_ref(),
                self.volume.upcast_ref(),
            ] {
                piece.set_visible(false);
            }
        }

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
        if skin_covers {
            let rest = natural_height(&self.side, side_width);
            poster_size = (available - poster_top - below - rest).max(minimum_poster);
            wide = side_width as f64 - 2.0 * m * z;
        }
        let shrink_wide = |mode: Mode, room: f64| {
            !matches!(mode, Mode::Visualizer | Mode::Analysis)
                && (mode != Mode::Lyrics || layout != Layout::Portrait)
                && room > 0.0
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
        let across = if skin_covers { wide } else { wide.max(square as f64) } as i32;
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
    pub(super) fn place_source(&self, layout: Layout, column: f64) {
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
    pub(super) fn place_queue(&self, layout: Layout, changed: bool, window_height: f64, block: f64) {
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
}
