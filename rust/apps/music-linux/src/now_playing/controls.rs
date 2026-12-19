//! The pieces of the player: the video switch, the top bar, the title, the codec line, the strips and the transport.

use super::*;

// MARK: - Pieces

pub(super) const VIDEO_PAGE: &str = "video";

/// YouTube Music's Song | Video switch, under where the music is playing from. A right click
/// is Change Video. Under it, why the cover shows when Video is chosen. (Swift:
/// `NowPlaying.videoSwitch`.)
pub(super) fn video_switch(env: &Env) -> gtk::Box {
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
pub(super) fn top_bar(env: &Env) -> (gtk::Widget, gtk::Box, Vec<gtk::Widget>) {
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
pub(super) fn title_block(env: &Env) -> gtk::Box {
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

/// The codec line: the signal path's light and the format on the left of the track's score,
/// the rate and depth on the right, then what else is worth knowing.
pub(super) fn codec_row(env: &Env) -> gtk::Widget {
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
    let format_side = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    format_side.set_hexpand(true);
    format_side.set_halign(gtk::Align::End);
    format_side.append(&super::signal_path::light(env));
    format_side.append(&format);
    row.append(&format_side);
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

pub(super) fn strip(icon: &str, label: &gtk::Label, buttons: &[&gtk::Button]) -> gtk::Revealer {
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

pub(super) fn strip_button(title: &str) -> gtk::Button {
    let b = gtk::Button::with_label(title);
    b.add_css_class("flat");
    b.add_css_class("caption-heading");
    b
}

/// Shown for a few seconds when playback started part-way through a long track.
pub(super) fn resume_strip(env: &Env) -> gtk::Widget {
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
pub(super) fn unreachable_strip(env: &Env) -> gtk::Widget {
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
pub(super) fn trouble_strip(env: &Env) -> gtk::Widget {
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
pub(super) fn transport(env: &Env) -> (gtk::Box, gtk::Button, gtk::Button) {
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
pub(super) fn dj_button(env: &Env) -> gtk::MenuButton {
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
