//! The music-video screens: a YouTube result's row, the Change Video sheet, and Search's
//! YouTube side. (Swift: `VideoViews` and `YouTubeResultsView` in
//! Linux/Sources/MusicLogic/UI/Video.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::models::Song;
use music_core::video::Video;
use music_engine::search_service::SearchService;
use music_engine::video_service::{Lookup, VideoService};

use crate::components;
use crate::env::Env;
use crate::page::status;

/// A YouTube thumbnail at a fixed 16:9 size, with the length in its corner.
pub fn video_thumbnail(env: &Env, video: &Video, width: i32) -> gtk::Widget {
    let height = width * 9 / 16;
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Cover);
    picture.set_size_request(width, height);
    let frame = gtk::ScrolledWindow::new();
    frame.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    frame.set_max_content_width(width);
    frame.set_max_content_height(height);
    frame.set_child(Some(&picture));
    let root = gtk::Overlay::new();
    root.set_child(Some(&frame));
    root.add_css_class("video-thumb");
    if let Some(length) = video.duration_text() {
        let label = components::label(&length, &["video-length"]);
        label.set_halign(gtk::Align::End);
        label.set_valign(gtk::Align::End);
        label.set_margin_end(4);
        label.set_margin_bottom(4);
        root.add_overlay(&label);
    }
    if let Some(url) = VideoService::client(&env.app).thumbnail_url(&video.id) {
        let picture = picture.clone();
        crate::artwork::load_url(env, url.as_str(), move |texture| {
            picture.set_paintable(texture.as_ref());
        });
    }
    root.upcast()
}

/// A video in a list: thumbnail, title, channel and length; the chosen one ringed, a note
/// under it, and an action of its own.
pub fn video_row(
    env: &Env,
    video: &Video,
    is_chosen: bool,
    note: Option<&str>,
    suffix: Option<gtk::Widget>,
    action: impl Fn() + 'static,
) -> gtk::Widget {
    let channel = if video.verified == Some(true) {
        format!("\u{2713} {}", video.channel)
    } else {
        video.channel.clone()
    };
    let mut parts: Vec<String> = Vec::new();
    if !channel.is_empty() {
        parts.push(channel);
    }
    if let Some(length) = video.duration_text() {
        parts.push(length);
    }
    let text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let title = components::label(
        &video.title,
        &[if is_chosen { "video-title-chosen" } else { "video-title" }],
    );
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_halign(gtk::Align::Start);
    text.append(&title);
    let caption = components::label(&parts.join(" \u{00B7} "), &["caption", "dim"]);
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    caption.set_halign(gtk::Align::Start);
    text.append(&caption);
    if let Some(note) = note {
        let note = components::label(note, &["caption", "accent"]);
        note.set_halign(gtk::Align::Start);
        text.append(&note);
    }
    text.set_hexpand(true);
    text.set_halign(gtk::Align::Fill);
    text.set_valign(gtk::Align::Center);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&video_thumbnail(env, video, 160));
    row.append(&text);
    if is_chosen {
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("accent");
        check.set_valign(gtk::Align::Center);
        row.append(&check);
    }
    {
        let m = &row;
        m.set_margin_start(6);
        m.set_margin_end(6);
        m.set_margin_top(4);
        m.set_margin_bottom(4);
    }
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.add_css_class("video-row");
    button.set_child(Some(&row));
    button.set_hexpand(true);
    button.connect_clicked(move |_| action());
    match suffix {
        None => button.upcast(),
        Some(suffix) => {
            suffix.set_valign(gtk::Align::Center);
            let box_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            box_row.append(&button);
            box_row.append(&suffix);
            box_row.upcast()
        }
    }
}

/// Add to Library for a video: the Add dialog for the song -- and its album after it, if
/// wanted -- got lossless from Soulseek by the server.
pub fn add_video_to_library(env: &Env, video: &Video) {
    let artist = video.artist.clone().unwrap_or_else(|| video.channel.clone());
    let title = video.song.clone().unwrap_or_else(|| video.title.clone());
    crate::pages::requests::show_add(
        env,
        music_core::grab::AddMusicItem::Song {
            artist,
            title,
            album: None,
            album_id: None,
            seconds: video.duration.map(|duration| duration.round() as i64),
            video_id: Some(video.id.clone()),
            cover: None,
        },
    );
}

/// Search's YouTube side: music videos and songs the library does not have. A result plays
/// in the video window; the add button gets it, lossless, through the Soulseek pipeline.
pub fn youtube_results(env: &Env, query: &str, found: Option<Vec<Video>>) -> gtk::Widget {
    if !VideoService::is_available(&env.app) {
        return status(
            "video-x-generic-symbolic",
            "YouTube Needs the Sonic Service",
            Some("Videos come through the service on the server. It isn't answering right now."),
        );
    }
    if query.is_empty() {
        return status(
            "video-x-generic-symbolic",
            "Search YouTube",
            Some("Music videos, and songs that aren't in your library yet. Play one, or add it to the library."),
        );
    }
    let Some(found) = found else {
        return status(
            "network-offline-symbolic",
            "Can\u{2019}t Reach YouTube",
            Some("The search didn't go through. Try again in a moment."),
        );
    };
    if found.is_empty() {
        return status(
            "system-search-symbolic",
            "No Results",
            Some(&format!("YouTube has nothing for \u{201C}{query}\u{201D}.")),
        );
    }
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for video in found {
        let add = components::icon_button("list-add-symbolic", &["flat", "circular"], "Add to Library\u{2026}", {
            let (env, video) = (env.clone(), video.clone());
            move || add_video_to_library(&env, &video)
        });
        // Playing a result: the search is noted, the watch started, and the video window
        // opened once the watch holds the video.
        let row = video_row(env, &video, false, None, Some(add.upcast()), {
            let (env, query, video) = (env.clone(), query.to_string(), video.clone());
            move || {
                SearchService::record(&env.app, &query);
                let (app, watching, shown) = (env.app.clone(), video.clone(), video.clone());
                let (loader, presenter) = (env.clone(), env.clone());
                loader.load(async move { app.video.watch(&app, &watching).await }, move |_| {
                    crate::video_window::present(&presenter, &shown)
                });
            }
        });
        crate::menus::context_menu(&row, {
            let (env, video) = (env.clone(), video.clone());
            move || {
                Some(vec![vec![crate::menus::action("Add to Library\u{2026}", {
                    let (env, video) = (env.clone(), video.clone());
                    move || add_video_to_library(&env, &video)
                })]])
            }
        });
        list.append(&row);
    }
    list.upcast()
}

/// Change Video: YouTube's results for the song, a search for anything typed, or a pasted
/// link. The choice is kept by the service, on every device. The player opens it (Swift's
/// NowPlaying does); the Rust player page comes with the player port.
#[allow(dead_code)]
pub fn change_video(env: &Env, song: &Song) {
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Search YouTube or paste a link"));
    entry.set_search_delay(400);
    let current = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let status_label = components::label("", &["dim"]);
    let stack = gtk::Stack::new();
    let spinner = components::spinner(32);
    spinner.set_valign(gtk::Align::Start);
    spinner.set_margin_top(36);
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&list, Some("results"));
    let generation = Rc::new(Cell::new(0u64));
    let dialog_slot: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));

    // What is playing now, if the service has found it.
    let show_current = {
        let (env, current, song) = (env.clone(), current.clone(), song.clone());
        Rc::new(move || {
            while let Some(child) = current.first_child() {
                current.remove(&child);
            }
            let Some(lookup) = env.app.video.lookup(&song.id) else {
                current.set_visible(false);
                return;
            };
            let Lookup::Found(matched) = lookup else {
                current.set_visible(false);
                return;
            };
            let Some(chosen) = matched.video else {
                current.set_visible(false);
                return;
            };
            current.set_visible(true);
            current.append(&components::label("Playing Now", &["heading"]));
            let note = if matched.manual {
                "Chosen by you"
            } else {
                "Picked automatically"
            };
            current.append(&video_row(&env, &chosen, true, Some(note), None, || {}));
            if matched.manual {
                let (env, song) = (env.clone(), song.clone());
                let back = components::button("Use the Automatic Pick", &["pill"], move || {
                    let (app, song) = (env.app.clone(), song.clone());
                    let env_cb = env.clone();
                    env.load(async move { app.video.use_automatic(&app, &song).await }, move |done| {
                        if !done {
                            env_cb.toast("Couldn't save the video choice.");
                        }
                    });
                });
                back.set_halign(gtk::Align::Start);
                current.append(&back);
            }
        })
    };
    show_current();

    let load: Rc<dyn Fn(String)> = {
        let (env, list, status_label, stack, generation, song, dialog_slot) = (
            env.clone(),
            list.clone(),
            status_label.clone(),
            stack.clone(),
            generation.clone(),
            song.clone(),
            dialog_slot.clone(),
        );
        Rc::new(move |text: String| {
            generation.set(generation.get() + 1);
            let current = generation.get();
            stack.set_visible_child_name("loading");
            let trimmed = text.trim().to_string();
            // The search owns one song and app; the rows get their own.
            let (search_song, search_app) = (song.clone(), env.app.clone());
            let (rows_song, rows_app, rows_env) = (song.clone(), env.app.clone(), env.clone());
            let (generation_cb, dialog_slot, list, status_label, stack) = (
                generation.clone(),
                dialog_slot.clone(),
                list.clone(),
                status_label.clone(),
                stack.clone(),
            );
            env.load(
                async move {
                    let query = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.as_str())
                    };
                    search_app.video.candidates(&search_app, &search_song, query).await
                },
                move |found| {
                    if generation_cb.get() != current {
                        return;
                    }
                    while let Some(child) = list.first_child() {
                        list.remove(&child);
                    }
                    let empty = found.is_empty();
                    let chosen = rows_app
                        .video
                        .lookup(&rows_song.id)
                        .and_then(|lookup| lookup.video().map(|video| video.id.clone()));
                    for video in found {
                        let is_chosen = chosen.as_deref() == Some(video.id.as_str());
                        let row_env = rows_env.clone();
                        let action_env = rows_env.clone();
                        let row = video_row(&row_env, &video, is_chosen, None, None, {
                            let (app, video, song, dialog_slot) = (
                                action_env.app.clone(),
                                video.clone(),
                                rows_song.clone(),
                                dialog_slot.clone(),
                            );
                            move || {
                                let (app, video, song) = (app.clone(), video.clone(), song.clone());
                                let (dialog_slot, env2, env3) =
                                    (dialog_slot.clone(), action_env.clone(), action_env.clone());
                                env2.load(
                                    async move { app.video.choose(&app, &song, &video).await },
                                    move |done| {
                                        if done {
                                            if let Some(dialog) = dialog_slot.borrow().as_ref() {
                                                dialog.close();
                                            }
                                        } else {
                                            env3.toast("Couldn't save the video choice.");
                                        }
                                    },
                                );
                            }
                        });
                        list.append(&row);
                    }
                    status_label.set_label(if empty {
                        "No videos found. Try other words, or paste a YouTube link."
                    } else {
                        ""
                    });
                    status_label.set_visible(empty);
                    stack.set_visible_child_name("results");
                },
            );
        })
    };
    entry.connect_search_changed(move |e| load(e.text().to_string()));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    {
        let m = &body;
        m.set_margin_start(16);
        m.set_margin_end(16);
        m.set_margin_top(16);
        m.set_margin_bottom(16);
    }
    body.append(&current);
    body.append(&entry);
    body.append(&status_label);
    body.append(&stack);
    let note = components::label(
        "Your choice is kept for this song on every device.",
        &["caption", "dim"],
    );
    body.append(&note);
    let scroller = gtk::ScrolledWindow::new();
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(640);
    clamp.set_child(Some(&body));
    scroller.set_child(Some(&clamp));
    scroller.set_vexpand(true);
    let dialog = crate::dialogs::sheet("Change Video", &scroller, 620, 680);
    *dialog_slot.borrow_mut() = Some(dialog);
    entry.grab_focus();
}
