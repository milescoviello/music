//! The player's menu and its toolbars.

use super::*;

impl NowPlaying {
    /// End of Album is offered only when everything up next is from one album.
    pub(super) fn album_playing(&self) -> Option<String> {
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

    pub(super) fn menu(self: &Rc<Self>) -> Vec<Vec<Item>> {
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
        jumps.push(menus::action("Time Words\u{2026}", move || {
            crate::word_timing_window::present(&e, &s)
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

    pub(super) fn select_visualizer(self: &Rc<Self>) {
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
    pub(super) fn build_toolbars(self: &Rc<Self>) {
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
        let analysis = mode_button(Mode::Analysis, "music-chart-symbolic", "Analysis");
        let side_analysis = mode_button(Mode::Analysis, "music-chart-symbolic", "Analysis");
        *self.mode_buttons.borrow_mut() = vec![
            (Mode::Lyrics, lyrics.clone()),
            (Mode::Visualizer, visualizer.clone()),
            (Mode::Analysis, analysis.clone()),
            (Mode::Lyrics, side_lyrics.clone()),
            (Mode::Visualizer, side_visualizer.clone()),
            (Mode::Analysis, side_analysis.clone()),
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
        end.append(&analysis);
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
        self.side_toolbar.append(&side_analysis);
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
            side_analysis.upcast_ref(),
            queue.upcast_ref(),
        ] {
            child.set_margin_start(6);
            child.set_margin_end(6);
        }
    }
}
