//! The video window: the picture, the transport, and the watch state. (Swift: `VideoWindow`
//! and `VideoSurfaceView` in VideoViews.swift.)
//!
//! A YouTube result being watched from search plays here. The surface shows the session's
//! pictures -- each frame the engine's video service hands over -- while the transport
//! plays, pauses and seeks. The window reads the watch state the service keeps; when that
//! state goes away (the watch closed another way, or a different video is opened), the
//! window closes itself. Closing it ends the watch, unless it was shrunk into the player
//! bar, which keeps it playing.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::video::Video;

use crate::components;
use crate::env::Env;
use crate::pages::video::add_video_to_library;

// The video the one open window is for, so a second open of the same one is ignored.
thread_local! {
    static OPEN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The open video's pictures as they come due, one look per frame of the display.
fn feed_frames(app: &std::sync::Arc<music_engine::app::App>, picture: &gtk::Picture) -> gtk::TickCallbackId {
    let app = app.clone();
    picture.add_tick_callback(move |picture, _| {
        if let Some(frame) = app.video.take_frame() {
            let bytes = glib::Bytes::from_owned(frame.pixels);
            let texture: gdk::Texture = gdk::MemoryTexture::new(
                frame.width as i32,
                frame.height as i32,
                gdk::MemoryFormat::R8g8b8,
                &bytes,
                frame.stride,
            )
            .upcast();
            picture.set_paintable(Some(&texture));
        }
        glib::ControlFlow::Continue
    })
}

/// The song's video in the cover's place: its pictures, a spinner while it waits, and a
/// button and a double click for full screen. Pictures are asked for only while it is on
/// screen. (Swift: `VideoSurfaceView` and `NowPlaying.videoPane`.)
pub fn song_video_pane(env: &Env) -> gtk::Widget {
    let app = env.app.clone();
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    let backing = adw::Bin::new();
    backing.set_child(Some(&picture));
    backing.add_css_class("video-surface");
    let root = gtk::Overlay::new();
    root.set_child(Some(&backing));
    let spinner = components::spinner(36);
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_can_target(false);
    root.add_overlay(&spinner);
    let full = components::icon_button(
        "view-fullscreen-symbolic",
        &["circular", "np-video-full"],
        "Full Screen",
        {
            let env = env.clone();
            move || present_song_video(&env)
        },
    );
    full.set_halign(gtk::Align::End);
    full.set_valign(gtk::Align::End);
    root.add_overlay(&full);
    let click = gtk::GestureClick::new();
    {
        let env = env.clone();
        click.connect_pressed(move |_, presses, _, _| {
            if presses == 2 {
                present_song_video(&env);
            }
        });
    }
    root.add_controller(click);
    let tick: Rc<RefCell<Option<gtk::TickCallbackId>>> = Rc::new(RefCell::new(None));
    {
        let (app, picture, spinner, tick) = (app.clone(), picture.clone(), spinner.clone(), tick.clone());
        root.connect_map(move |_| {
            if tick.borrow().is_some() {
                return;
            }
            app.video.attach_surface();
            let (a, s) = (app.clone(), spinner.clone());
            let id = picture.add_tick_callback(move |picture, _| {
                if let Some(frame) = a.video.take_frame() {
                    let bytes = glib::Bytes::from_owned(frame.pixels);
                    let texture: gdk::Texture = gdk::MemoryTexture::new(
                        frame.width as i32,
                        frame.height as i32,
                        gdk::MemoryFormat::R8g8b8,
                        &bytes,
                        frame.stride,
                    )
                    .upcast();
                    picture.set_paintable(Some(&texture));
                }
                let waiting =
                    a.video.progress().is_waiting || a.video.showing() == music_engine::video_service::Showing::Loading;
                s.set_visible(waiting);
                glib::ControlFlow::Continue
            });
            *tick.borrow_mut() = Some(id);
        });
    }
    {
        let (app, tick) = (app.clone(), tick.clone());
        root.connect_unmap(move |_| {
            if let Some(id) = tick.borrow_mut().take() {
                id.remove();
                app.video.detach_surface();
            }
        });
    }
    root.upcast()
}

fn clear_open(id: &str) {
    OPEN.with(|open| {
        if open.borrow().as_deref() == Some(id) {
            *open.borrow_mut() = None;
        }
    });
}

/// Open the video being watched in a window of its own. The watch is already started by
/// the caller; this only shows it. The keys and the click toggle full screen and the
/// controls, and the controls shrink the video into the player bar or close it.
pub fn present(env: &Env, video: &Video) {
    open(env, video, false);
}

/// The song's video standing in for its track, full screen: the player's own transport
/// (previous and next, the player's time), and back to the player. It closes itself when
/// the video gives way to a track.
pub fn present_song_video(env: &Env) {
    if let Some(video) = env.app.video.current() {
        open(env, &video, true);
    }
}

fn open(env: &Env, video: &Video, song_video: bool) {
    if OPEN.with(|open| open.borrow().as_deref() == Some(video.id.as_str())) {
        return;
    }
    OPEN.with(|open| *open.borrow_mut() = Some(video.id.clone()));

    let app = env.app.clone();
    let video_id = video.id.clone();

    // The window, in a slot so the poll and the controls can reach it (adw::Window is not
    // Clone). It is filled once it is built.
    let slot: Rc<RefCell<Option<adw::Window>>> = Rc::new(RefCell::new(None));

    // The picture, with a spinner while it waits on the streams.
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    feed_frames(&app, &picture);
    let spinner = components::spinner(36);
    let surface = gtk::Overlay::new();
    surface.set_child(Some(&picture));
    surface.add_overlay(&spinner);

    // The transport's words, over the bottom of the picture.
    let title = components::label(&video.title, &["video-window-title"]);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let subtitle = components::label(&video.channel, &["video-window-subtitle"]);
    subtitle.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.append(&title);
    words.append(&subtitle);
    words.set_hexpand(true);

    let elapsed = components::label("0:00", &["numeric", "video-time"]);
    let length = components::label("0:00", &["numeric", "video-time"]);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.1);
    scale.set_hexpand(true);

    // Play / pause, shared by the button and the keys.
    let toggle_play: Rc<dyn Fn()> = {
        let (app, env) = (app.clone(), env.clone());
        Rc::new(move || {
            if song_video {
                env.engine.send(|e| e.playback.toggle_play_pause());
            } else if app.video.progress().is_playing {
                app.video.pause();
            } else {
                app.video.play();
            }
        })
    };
    let play_button = gtk::Button::from_icon_name("media-playback-start-symbolic");
    play_button.add_css_class("circular");
    play_button.add_css_class("video-play");
    {
        let toggle = toggle_play.clone();
        play_button.connect_clicked(move |_| toggle());
    }

    // Seek by a number of seconds -- the keys use +/-5, the buttons +/-10.
    let seek_by: Rc<dyn Fn(f64)> = {
        let (app, env) = (app.clone(), env.clone());
        Rc::new(move |delta: f64| {
            let target = (app.video.progress().elapsed + delta).max(0.0);
            let (app, env) = (app.clone(), env.clone());
            env.load(async move { app.video.seek(&app, target).await }, |_| {});
        })
    };
    let seek_button = |icon: &str, tip: &str, delta: f64| {
        let seek = seek_by.clone();
        components::icon_button(icon, &["flat", "circular"], tip, move || seek(delta))
    };
    let (back, forward) = if song_video {
        let (e1, e2) = (env.clone(), env.clone());
        (
            components::icon_button(
                "media-skip-backward-symbolic",
                &["flat", "circular"],
                "Previous",
                move || e1.engine.send(|e| e.playback.previous()),
            ),
            components::icon_button(
                "media-skip-forward-symbolic",
                &["flat", "circular"],
                "Next",
                move || e2.engine.send(|e| e.playback.next()),
            ),
        )
    } else {
        (
            seek_button("media-seek-backward-symbolic", "Back 10 Seconds", -10.0),
            seek_button("media-seek-forward-symbolic", "Forward 10 Seconds", 10.0),
        )
    };

    // The ends: add to library, shrink into the player bar, close.
    let add = {
        let (env, video) = (env.clone(), video.clone());
        components::icon_button(
            "list-add-symbolic",
            &["flat", "circular"],
            "Add to Library",
            move || add_video_to_library(&env, &video),
        )
    };
    let shrink: Rc<dyn Fn()> = {
        let (app, slot) = (app.clone(), slot.clone());
        Rc::new(move || {
            if !song_video {
                app.video.minimize_watching();
            }
            if let Some(window) = slot.borrow().as_ref() {
                window.close();
            }
        })
    };
    let shrink_button = {
        let shrink = shrink.clone();
        components::icon_button(
            "view-restore-symbolic",
            &["flat", "circular"],
            if song_video {
                "Back to the Player"
            } else {
                "Shrink into the Player Bar"
            },
            move || shrink(),
        )
    };
    let close: Rc<dyn Fn()> = {
        let slot = slot.clone();
        Rc::new(move || {
            if let Some(window) = slot.borrow().as_ref() {
                window.close();
            }
        })
    };
    let close_button = {
        let close = close.clone();
        components::icon_button(
            "window-close-symbolic",
            &["flat", "circular"],
            "Close Video",
            move || close(),
        )
    };

    // Out of full screen is leaving, so one button back into the app -- and for a watched
    // one, a second that ends it.
    let ends = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    if !song_video {
        ends.append(&add);
    }
    ends.append(&shrink_button);
    if !song_video {
        ends.append(&close_button);
    }
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    title_row.append(&words);
    title_row.append(&ends);

    let controls_row = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    controls_row.append(&back);
    controls_row.append(&play_button);
    controls_row.append(&forward);
    controls_row.set_halign(gtk::Align::Center);
    let time_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    time_row.append(&elapsed);
    time_row.append(&scale);
    time_row.append(&length);

    let transport = gtk::Box::new(gtk::Orientation::Vertical, 6);
    transport.append(&title_row);
    transport.append(&time_row);
    transport.append(&controls_row);
    {
        let m = &transport;
        m.set_margin_start(24);
        m.set_margin_end(24);
        m.set_margin_top(16);
        m.set_margin_bottom(16);
    }
    transport.add_css_class("video-controls");
    transport.set_valign(gtk::Align::End);

    // The controls hide while the video plays; a click or a key brings them back.
    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    revealer.set_reveal_child(true);
    revealer.set_child(Some(&transport));
    revealer.set_valign(gtk::Align::End);

    // A generation counter stands in for a cancellable timer: each show re-arms, and a
    // stale one finds its generation spent and does nothing.
    let generation = Rc::new(Cell::new(0u64));
    let arm_hide: Rc<dyn Fn()> = {
        let (app, revealer, generation) = (app.clone(), revealer.clone(), generation.clone());
        Rc::new(move || {
            generation.set(generation.get() + 1);
            let mine = generation.get();
            let (app, revealer, generation) = (app.clone(), revealer.clone(), generation.clone());
            let _ = glib::timeout_add_local(Duration::from_secs(3), move || {
                if generation.get() == mine && app.video.progress().is_playing {
                    revealer.set_reveal_child(false);
                }
                glib::ControlFlow::Break
            });
        })
    };
    let show_controls: Rc<dyn Fn()> = {
        let (revealer, arm_hide) = (revealer.clone(), arm_hide.clone());
        Rc::new(move || {
            revealer.set_reveal_child(true);
            arm_hide();
        })
    };
    let hide_controls: Rc<dyn Fn()> = {
        let (revealer, generation) = (revealer.clone(), generation.clone());
        Rc::new(move || {
            revealer.set_reveal_child(false);
            generation.set(generation.get() + 1);
        })
    };
    let toggle_controls: Rc<dyn Fn()> = {
        let (revealer, show_controls, hide_controls) = (revealer.clone(), show_controls.clone(), hide_controls.clone());
        Rc::new(move || {
            if revealer.reveals_child() {
                hide_controls();
            } else {
                show_controls();
            }
        })
    };

    // Full screen toggles between full screen and the window over the app.
    let toggle_fullscreen: Rc<dyn Fn()> = {
        let slot = slot.clone();
        Rc::new(move || {
            if let Some(window) = slot.borrow().as_ref() {
                if window.is_fullscreen() {
                    window.unfullscreen();
                } else {
                    window.fullscreen();
                }
            }
        })
    };

    // The keys, caught before the focused widget: space on a focused button would press it
    // rather than play or pause.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (toggle_play, seek_by, toggle_fullscreen, show_controls, shrink) = (
            toggle_play.clone(),
            seek_by.clone(),
            toggle_fullscreen.clone(),
            show_controls.clone(),
            shrink.clone(),
        );
        keys.connect_key_pressed(move |_controller, key, _keycode, _state| {
            let handled = match key {
                gdk::Key::space | gdk::Key::k | gdk::Key::K => {
                    toggle_play();
                    true
                }
                gdk::Key::Escape => {
                    shrink();
                    true
                }
                gdk::Key::Left => {
                    seek_by(-5.0);
                    true
                }
                gdk::Key::Right => {
                    seek_by(5.0);
                    true
                }
                gdk::Key::f | gdk::Key::F | gdk::Key::F11 => {
                    toggle_fullscreen();
                    true
                }
                _ => false,
            };
            if handled {
                show_controls();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }

    // Clicking the picture shows or hides the controls; a double click is full screen.
    let click = gtk::GestureClick::new();
    {
        let (toggle_controls, toggle_fullscreen) = (toggle_controls.clone(), toggle_fullscreen.clone());
        click.connect_pressed(move |_gesture, presses, _x, _y| {
            if presses == 2 {
                toggle_fullscreen();
            } else if presses == 1 {
                toggle_controls();
            }
        });
    }
    surface.add_controller(click);

    let error = components::label("", &["video-error"]);
    error.set_justify(gtk::Justification::Center);
    error.set_halign(gtk::Align::Center);
    error.set_valign(gtk::Align::Center);
    error.set_can_target(false);

    let layers = gtk::Overlay::new();
    layers.set_child(Some(&surface));
    layers.add_overlay(&error);
    layers.add_overlay(&revealer);

    let window = adw::Window::new();
    window.set_title(Some(video.title.as_str()));
    window.set_default_size(1120, 660);
    window.add_css_class("video-window");
    window.set_content(Some(&layers));
    window.add_controller(keys);

    // The window is going: the watch ends and the pictures stop -- unless it was shrunk
    // into the player bar, which keeps it playing.
    {
        let (app, video_id) = (app.clone(), video_id.clone());
        window.connect_close_request(move |_| {
            if !song_video && !app.video.is_watching_minimized() {
                app.video.stop_watching(&app);
            }
            app.video.detach_surface();
            clear_open(&video_id);
            glib::Propagation::Proceed
        });
    }

    *slot.borrow_mut() = Some(window);
    if let Some(window) = slot.borrow().as_ref() {
        window.present();
    }

    // The surface is on screen: pictures are decoded and shown.
    app.video.attach_surface();

    // Every couple of hundred milliseconds: the failure and the end, a picture, and the
    // time. When the watch goes away, the window closes itself.
    let last_playing = Rc::new(Cell::new(false));
    let poll = glib::timeout_add_local(Duration::from_millis(200), {
        let (env, title, subtitle) = (env.clone(), title.clone(), subtitle.clone());
        let (
            app,
            video_id,
            slot,
            picture,
            spinner,
            play_button,
            elapsed,
            length,
            scale,
            error,
            show_controls,
            arm_hide,
            last_playing,
        ) = (
            app.clone(),
            video_id.clone(),
            slot.clone(),
            picture,
            spinner,
            play_button,
            elapsed,
            length,
            scale,
            error,
            show_controls.clone(),
            arm_hide.clone(),
            last_playing.clone(),
        );
        move || {
            let progress = app.video.progress();
            let _ = &picture;
            spinner.set_visible(progress.is_waiting && (song_video || app.video.watching().is_some()));
            let playing = if song_video {
                env.playback.with(|s| s.is_playing)
            } else {
                progress.is_playing
            };
            if song_video {
                title.set_label(
                    &env.playback
                        .with(|s| s.current.as_ref().map(|c| c.title.clone()))
                        .or_else(|| app.video.current().map(|v| v.title))
                        .unwrap_or_default(),
                );
                subtitle.set_label(
                    &env.playback
                        .with(|s| s.current.as_ref().and_then(|c| c.artist.clone()))
                        .unwrap_or_default(),
                );
            }
            play_button.set_icon_name(if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
            elapsed.set_label(&components::duration_text(progress.elapsed.round() as i64));
            length.set_label(&components::duration_text(progress.duration.round() as i64));
            let total = progress.duration.max(1.0);
            scale.set_range(0.0, total);
            scale.set_value(progress.elapsed.min(total));
            let message = if song_video {
                String::new()
            } else {
                app.video
                    .watch_error()
                    .map(|why| format!("This video won't play.\n{why}"))
                    .unwrap_or_default()
            };
            error.set_label(&message);
            error.set_visible(!message.is_empty());
            if playing != last_playing.get() {
                last_playing.set(playing);
                if playing {
                    arm_hide();
                } else {
                    show_controls();
                }
            }
            // The song's video gave way to its track, or the watch ended: nothing to show.
            let still = if song_video {
                app.video.is_standing_in()
            } else {
                app.video
                    .watching()
                    .map(|watching| watching.id == video_id)
                    .unwrap_or(false)
            };
            if !still {
                if let Some(window) = slot.borrow().as_ref() {
                    window.close();
                }
                clear_open(&video_id);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        }
    });
    let _ = poll;
}
