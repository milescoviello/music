//! Downloads: the albums and playlists kept on this computer, how far each has come, and
//! each one's own page. (Swift: `DownloadsPage`, `DownloadFolderRow`, `DownloadFolderPage`.)

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::cache::CacheKey;
use music_engine::download_folders::{Folder, Kind, Sort};
use music_engine::downloads::DownloadCenter;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{RowStyle, SongRowView, ellipsized, icon_button, label, song_list};
use crate::env::{Destination, Env};
use crate::menus::{self, Item, action};
use crate::page::{self, Page, PageOptions, status};
use crate::pages::album::pill;
use crate::pages::library::long_duration;

const SORT_KEY: &str = "downloads.sort";
const ASCENDING_KEY: &str = "downloads.sortAscending";

fn sort_of(env: &Env) -> (Sort, bool) {
    let sort = if env.app.settings.string(SORT_KEY).as_deref() == Some("name") {
        Sort::Name
    } else {
        Sort::AddedAt
    };
    (sort, env.app.settings.bool_or(ASCENDING_KEY, true))
}

fn track_count_text(f: &Folder) -> String {
    let n = f.track_count();
    format!("{n} {}", if n == 1 { "track" } else { "tracks" })
}

fn cover_of(env: &Env, folder: &Folder) -> Option<String> {
    if folder.kind == Kind::Playlist {
        if let Some(p) = env
            .app
            .playlist_store
            .playlists()
            .into_iter()
            .find(|p| p.id == folder.key)
        {
            if p.cover_art.is_some() {
                return p.cover_art;
            }
        }
    }
    folder.cover_art.clone()
}

fn show_cover(env: &Env, view: &ArtworkView, folder: &Folder, size: Size) {
    let cover = cover_of(env, folder);
    if folder.kind == Kind::Playlist {
        view.show_playlist(env, cover.as_deref(), &folder.key, size, &folder.name);
    } else {
        view.show(env, cover.as_deref(), size, &folder.name);
    }
}

pub fn make(env: &Env) -> Page {
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some("Albums, Playlists, Songs"));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&entry);
    body.append(&content);
    for m in [&body] {
        m.set_margin_start(12);
        m.set_margin_end(12);
        m.set_margin_top(18);
        m.set_margin_bottom(18);
    }
    let fill: Rc<dyn Fn()> = {
        let (env, entry, content) = (env.clone(), entry.clone(), content.clone());
        Rc::new(move || {
            while let Some(c) = content.first_child() {
                content.remove(&c);
            }
            let app = &env.app;
            let folders = app.folders();
            let (sort, ascending) = sort_of(&env);
            let query = entry.text().trim().to_string();
            if folders.is_empty() {
                content.append(&status(
                    "folder-download-symbolic",
                    "No Downloads",
                    Some("Download an album, playlist or song to keep it on this computer."),
                ));
                return;
            }
            if !query.is_empty() {
                let results = folders.search(&query);
                if results.is_empty() {
                    content.append(&status(
                        "system-search-symbolic",
                        "No Results",
                        Some(&format!("Nothing downloaded matches \u{201C}{query}\u{201D}.")),
                    ));
                    return;
                }
                if !results.albums.is_empty() {
                    content.append(&section(
                        &env,
                        "Albums",
                        &folders.sorted(&results.albums, sort, ascending),
                    ));
                }
                if !results.playlists.is_empty() {
                    content.append(&section(
                        &env,
                        "Playlists",
                        &folders.sorted(&results.playlists, sort, ascending),
                    ));
                }
                if !results.songs.is_empty() {
                    content.append(&label("Songs", &["heading"]));
                    content.append(&song_list(&env, &results.songs, "Downloads", RowStyle::Artwork, None));
                }
                return;
            }
            let mut totals = vec![crate::components::file_size(folders.total_bytes)];
            if folders.total_duration > 0 {
                totals.push(long_duration(folders.total_duration));
            }
            let summary = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let n = folders.songs.len();
            summary.append(&label(
                &format!("{n} {}", if n == 1 { "track" } else { "tracks" }),
                &["heading"],
            ));
            summary.append(&label(&totals.join(" · "), &["caption", "dim"]));
            if app.network() == music_engine::context::Network::Offline {
                summary.append(&label("Offline — playing from this computer", &["caption", "accent"]));
            }
            let arriving = app.downloads_center.active_count();
            if app.is_server_unreachable() && arriving > 0 {
                summary.append(&label(
                    &format!(
                        "{arriving} {} waiting for the server",
                        if arriving == 1 { "download" } else { "downloads" }
                    ),
                    &["caption", "dim"],
                ));
            }
            content.append(&summary);
            let albums = folders.sorted(&folders.albums, sort, ascending);
            if !albums.is_empty() {
                content.append(&section(&env, "Albums", &albums));
            }
            let playlists = folders.sorted(&folders.playlists, sort, ascending);
            if !playlists.is_empty() {
                content.append(&section(&env, "Playlists", &playlists));
            }
        })
    };
    let f = fill.clone();
    entry.connect_search_changed(move |_| f());
    let f = fill.clone();
    let last = Rc::new(std::cell::Cell::new((u64::MAX, false)));
    env.hub.watch(&content, move |_, hub| {
        let key = (hub.downloads, hub.server_silent);
        if last.replace(key) != key {
            f();
        }
    });
    let (e, f) = (env.clone(), fill.clone());
    let menu = menus::menu_button("view-more-symbolic", &["flat"], "", move || {
        let folders = e.app.folders();
        let (sort, ascending) = sort_of(&e);
        let mut sections: Vec<Vec<Item>> = Vec::new();
        let play_all = |shuffled: bool| {
            let (e2, folders) = (e.clone(), folders.clone());
            move || {
                let songs = folders.play_all(sort, ascending);
                if !songs.is_empty() {
                    e2.play(songs, 0, "Downloads", shuffled);
                }
            }
        };
        if folders.is_empty() {
            sections.push(vec![
                Item::Disabled("Play All".into()),
                Item::Disabled("Shuffle All".into()),
            ]);
        } else {
            sections.push(vec![
                action("Play All", play_all(false)),
                action("Shuffle All", play_all(true)),
            ]);
        }
        let (e2, f2) = (e.clone(), f.clone());
        let options: Vec<(String, String)> = [Sort::AddedAt, Sort::Name]
            .iter()
            .map(|o| {
                (
                    o.raw().to_string(),
                    if *o == sort {
                        format!("{} {}", o.title(), if ascending { "↑" } else { "↓" })
                    } else {
                        o.title().to_string()
                    },
                )
            })
            .collect();
        sections.push(vec![menus::choice("Sort By", options, sort.raw(), move |raw| {
            if raw == sort.raw() {
                e2.app.settings.set(ASCENDING_KEY, !ascending);
            } else {
                e2.app.settings.set(SORT_KEY, raw);
            }
            f2();
        })]);
        if folders.is_empty() {
            sections.push(vec![Item::Disabled("Remove All…".into())]);
        } else {
            let (e2, total) = (e.clone(), folders.total_bytes);
            sections.push(vec![Item::Destructive(
                "Remove All…".into(),
                Rc::new(move || {
                    let a = e2.app.clone();
                    crate::dialogs::alert(
                        "Remove all downloads?",
                        Some("The music stays on your server. Only the copies on this computer are deleted."),
                        &[
                            ("cancel", "Cancel", adw::ResponseAppearance::Default),
                            (
                                "remove",
                                &format!("Remove {}", crate::components::file_size(total)),
                                adw::ResponseAppearance::Destructive,
                            ),
                        ],
                        None,
                        None,
                        move |r| {
                            if r == "remove" {
                                DownloadCenter::remove_all(&a);
                            }
                        },
                    );
                }),
            )]);
        }
        sections
    });
    let page = page::make(
        "Downloads",
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: true,
            tag: Some("downloads".into()),
        },
    );
    // Music being got from Soulseek: the other way songs arrive. Shown while it can be
    // asked for or anything is still open, with the count in its words.
    let view = env.app.grab.view();
    if view.is_available || !view.requests.is_empty() {
        let tooltip = if view.open_count > 0 {
            format!("Requests: {} open", view.open_count)
        } else {
            "Requests".to_string()
        };
        let e = env.clone();
        let button = icon_button("folder-download-symbolic", &["flat"], &tooltip, move || {
            e.open(Destination::Requests)
        });
        page.header.pack_end(&button);
    }
    page.header.pack_end(&menu);
    page
}

fn section(env: &Env, title: &str, folders: &[Folder]) -> gtk::Widget {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for folder in folders {
        let item = gtk::ListBoxRow::new();
        item.set_child(Some(&folder_row(env, folder)));
        let (e, id) = (env.clone(), folder.id.clone());
        item.connect_activate(move |_| e.open(Destination::DownloadFolder(id.clone())));
        list.append(&item);
    }
    list.connect_row_activated(|_, row| row.emit_activate());
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.append(&label(title, &["heading"]));
    column.append(&list);
    column.upcast()
}

fn folder_row(env: &Env, folder: &Folder) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(56), Shape::Thumb);
    show_cover(env, &artwork, folder, Size::Thumb);
    let cover = gtk::Overlay::new();
    cover.set_child(Some(&artwork.root));
    if folder.is_downloading() {
        let (fraction, remaining) = (folder.fraction_done(), folder.waiting.len());
        let ring = gtk::DrawingArea::new();
        ring.set_content_width(56);
        ring.set_content_height(56);
        ring.set_draw_func(move |_, cairo, width, height| {
            use std::f64::consts::PI;
            let (w, h) = (width as f64, height as f64);
            cairo.set_source_rgba(0.0, 0.0, 0.0, 0.5);
            let r = 6.0;
            cairo.new_sub_path();
            cairo.arc(w - r, r, r, -PI / 2.0, 0.0);
            cairo.arc(w - r, h - r, r, 0.0, PI / 2.0);
            cairo.arc(r, h - r, r, PI / 2.0, PI);
            cairo.arc(r, r, r, PI, 3.0 * PI / 2.0);
            cairo.close_path();
            let _ = cairo.fill();
            let radius = w.min(h) / 2.0 - 10.0;
            cairo.set_source_rgba(1.0, 1.0, 1.0, 0.25);
            cairo.arc(w / 2.0, h / 2.0, radius, 0.0, 2.0 * PI);
            cairo.set_line_width(4.0);
            let _ = cairo.stroke();
            cairo.set_source_rgb(0.98, 0.28, 0.36);
            cairo.arc(w / 2.0, h / 2.0, radius, -PI / 2.0, -PI / 2.0 + 2.0 * PI * fraction);
            let _ = cairo.stroke();
            let text = remaining.to_string();
            cairo.set_source_rgb(1.0, 1.0, 1.0);
            cairo.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
            cairo.set_font_size(11.0);
            let width = cairo.text_extents(&text).map(|e| e.x_advance()).unwrap_or(0.0);
            cairo.move_to((w - width) / 2.0, h / 2.0 + 4.0);
            let _ = cairo.show_text(&text);
        });
        cover.add_overlay(&ring);
    }
    let detail = if folder.is_downloading() {
        if folder.songs.is_empty() {
            "Waiting…".to_string()
        } else {
            format!(
                "{} of {} · {}",
                folder.songs.len(),
                folder.track_count(),
                crate::components::file_size(folder.byte_count)
            )
        }
    } else {
        format!(
            "{} · {}",
            crate::components::file_size(folder.byte_count),
            long_duration(folder.duration)
        )
    };
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    names.append(&ellipsized(&folder.name, &[]));
    names.append(&ellipsized(
        &folder.artist.clone().unwrap_or_else(|| track_count_text(folder)),
        &["caption", "dim"],
    ));
    names.append(&ellipsized(
        &detail,
        &[
            "caption",
            if folder.is_downloading() { "accent" } else { "dimmer" },
            "numeric",
        ],
    ));
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&cover);
    row.append(&names);
    row.set_margin_start(12);
    row.set_margin_end(12);
    row.set_margin_top(6);
    row.set_margin_bottom(6);
    let (e, f) = (env.clone(), folder.clone());
    menus::context_menu(&row, move || Some(folder_menu(&e, &f, Rc::new(|| {}))));
    row.upcast()
}

pub fn confirm_removal(env: &Env, folder: &Folder, removed: Rc<dyn Fn()>) {
    // TODO(playlist sync): "Offline & Library is set to keep it here" when it is kept in step.
    let (app, f) = (env.app.clone(), folder.clone());
    crate::dialogs::alert(
        &format!("Remove \u{201C}{}\u{201D} from this computer?", folder.name),
        Some("It stays on your server."),
        &[
            ("cancel", "Cancel", adw::ResponseAppearance::Default),
            ("remove", "Remove Download", adw::ResponseAppearance::Destructive),
        ],
        None,
        None,
        move |response| {
            if response != "remove" {
                return;
            }
            let folders = app.folders();
            let current = folders.folder(&f.id).cloned().unwrap_or_else(|| f.clone());
            let downloaded_as = app
                .downloads
                .lock()
                .unwrap()
                .catalog()
                .song_ids_downloaded_as(&current.key);
            if downloaded_as.is_empty() {
                DownloadCenter::remove(&app, &folders.song_ids_to_remove(&current));
            } else {
                DownloadCenter::remove_group(&app, &current.key, None);
            }
            removed();
        },
    );
}

pub fn folder_menu(env: &Env, folder: &Folder, removed: Rc<dyn Fn()>) -> Vec<Vec<Item>> {
    let mut sections = Vec::new();
    if !folder.songs.is_empty() {
        let (e1, s1, n1) = (env.clone(), folder.songs.clone(), folder.name.clone());
        let (e2, s2, n2) = (env.clone(), folder.songs.clone(), folder.name.clone());
        sections.push(vec![
            action("Play", move || e1.play(s1.clone(), 0, &n1, false)),
            action("Shuffle", move || e2.play(s2.clone(), 0, &n2, true)),
        ]);
        sections.push(crate::actions::queue_items(env, &folder.songs));
    }
    let (e, f) = (env.clone(), folder.clone());
    sections.push(vec![Item::Destructive(
        if folder.is_downloading() {
            "Cancel and Remove".into()
        } else {
            "Remove Download".into()
        },
        Rc::new(move || confirm_removal(&e, &f, removed.clone())),
    )]);
    sections
}

fn library_destination(folder: &Folder) -> Option<Destination> {
    match folder.kind {
        Kind::Album => {
            folder.songs.first().or(folder.waiting.first())?.album_id.as_ref()?;
            Some(Destination::Album {
                id: folder.key.clone(),
                name: folder.name.clone(),
                artist: folder.artist.clone(),
                cover_art: folder.cover_art.clone(),
            })
        }
        Kind::Playlist => Some(if folder.key == "favourites" {
            Destination::Favorites
        } else if let Some(mix) = folder.key.strip_prefix("mix-") {
            Destination::DailyMix(mix.to_string())
        } else {
            Destination::Playlist {
                id: folder.key.clone(),
                name: folder.name.clone(),
                cover_art: folder.cover_art.clone(),
            }
        }),
    }
}

/// One downloaded album or playlist.
pub fn folder_page(env: &Env, id: &str) -> Page {
    let slot = adw::Bin::new();
    let title = env
        .app
        .folders()
        .folder(id)
        .map(|f| f.name.clone())
        .unwrap_or_else(|| "Download".into());
    let (e, i) = (env.clone(), id.to_string());
    let last = Rc::new(std::cell::Cell::new(u64::MAX));
    env.hub.watch(&slot, move |s, hub| {
        if last.replace(hub.downloads) == hub.downloads {
            return;
        }
        match e.app.folders().folder(&i) {
            Some(folder) => s.set_child(Some(&folder_content(&e, folder))),
            None => s.set_child(Some(&status(
                "folder-download-symbolic",
                "Not on This Computer",
                Some("This is no longer in your downloads."),
            ))),
        }
    });
    // A playlist's order from the server, kept for when there is none.
    if let Some(folder) = env.app.folders().folder(id).cloned() {
        if folder.kind == Kind::Playlist
            && folder.key != "favourites"
            && !folder.key.starts_with("mix-")
            && !env.app.is_server_unreachable()
        {
            let (client, key, app) = (env.client(), folder.key.clone(), env.app.clone());
            env.load(
                async move { client.playlist_detail(&key).await.ok().map(|d| (key, d)) },
                move |found| {
                    if let Some((key, detail)) = found {
                        app.cache.store(&detail, &CacheKey::playlist(&key));
                        app.download_folders.update_order(
                            &key,
                            detail.entry.unwrap_or_default().into_iter().map(|s| s.id).collect(),
                        );
                        app.emit(music_engine::app::Event::Downloads);
                    }
                },
            );
        }
    }
    let (e, i) = (env.clone(), id.to_string());
    let menu = menus::menu_button("view-more-symbolic", &["flat"], "", move || {
        let Some(folder) = e.app.folders().folder(&i).cloned() else {
            return Vec::new();
        };
        let e2 = e.clone();
        let mut sections = folder_menu(&e, &folder, Rc::new(move || e2.go_back()));
        if !e.app.is_server_unreachable() {
            if let Some(destination) = library_destination(&folder) {
                let e3 = e.clone();
                let at = sections.len() - 1;
                sections.insert(
                    at,
                    vec![action(
                        if folder.kind == Kind::Album {
                            "Go to Album"
                        } else {
                            "Go to Playlist"
                        },
                        move || e3.open(destination.clone()),
                    )],
                );
            }
        }
        sections
    });
    let page = page::make(
        &title,
        &slot,
        PageOptions {
            scrolls: true,
            clamp: Some(1600),
            heading: false,
            tag: None,
        },
    );
    page.header.pack_end(&menu);
    page
}

fn folder_content(env: &Env, folder: &Folder) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(200), Shape::Player);
    show_cover(env, &artwork, folder, Size::Full);
    let mut summary = vec![track_count_text(folder)];
    if folder.duration > 0 {
        summary.push(long_duration(folder.duration));
    }
    summary.push(crate::components::file_size(folder.byte_count));
    let (e, s, n) = (env.clone(), folder.songs.clone(), folder.name.clone());
    let play = pill(
        "Play",
        "media-playback-start-symbolic",
        &["suggested-action", "pill"],
        move || e.play(s.clone(), 0, &n, false),
    );
    let (e, s, n) = (env.clone(), folder.songs.clone(), folder.name.clone());
    let shuffle = pill(
        "Shuffle",
        "media-playlist-shuffle-symbolic",
        &["pill", "glass-pill"],
        move || e.play(s.clone(), 0, &n, true),
    );
    play.set_sensitive(!folder.songs.is_empty());
    shuffle.set_sensitive(!folder.songs.is_empty());
    let words = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let t = label(&folder.name, &["hero-title"]);
    t.set_wrap(true);
    words.append(&t);
    if let Some(a) = &folder.artist {
        words.append(&label(a, &["page-subtitle"]));
    }
    words.append(&label(&summary.join(" · "), &["caption", "dim"]));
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
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&crate::widths::sizer(move |width| {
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
    }));
    body.append(&header);
    match folder.kind {
        Kind::Album => {
            let mut discs: std::collections::BTreeMap<i64, Vec<usize>> = Default::default();
            for (i, s) in folder.songs.iter().enumerate() {
                discs.entry(s.disc_number.unwrap_or(1)).or_default().push(i);
            }
            let many = discs.len() > 1;
            let songs = Rc::new(folder.songs.clone());
            for (disc, indices) in discs {
                if many {
                    body.append(&label(&format!("Disc {disc}"), &["heading"]));
                }
                let list = gtk::ListBox::new();
                list.add_css_class("boxed-list");
                list.set_selection_mode(gtk::SelectionMode::None);
                for index in indices {
                    let song = &songs[index];
                    let row = SongRowView::new(env, RowStyle::Numbered);
                    row.bind(
                        song,
                        Some(song.track.map(|t| t as usize).unwrap_or(index + 1)),
                        None,
                        None,
                    );
                    let item = gtk::ListBoxRow::new();
                    item.set_child(Some(&row.root));
                    let (e, s, n) = (env.clone(), songs.clone(), folder.name.clone());
                    item.connect_activate(move |_| e.play(s.to_vec(), index, &n, false));
                    list.append(&item);
                }
                list.connect_row_activated(|_, row| row.emit_activate());
                body.append(&list);
            }
        }
        Kind::Playlist => body.append(&song_list(env, &folder.songs, &folder.name, RowStyle::Artwork, None)),
    }
    if !folder.waiting.is_empty() {
        body.append(&label(
            &format!("Still to Download · {}", folder.waiting.len()),
            &["heading"],
        ));
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        for song in &folder.waiting {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let i = gtk::Image::from_icon_name("folder-download-symbolic");
            i.set_opacity(0.4);
            line.append(&i);
            let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
            names.append(&ellipsized(&song.title, &["dim"]));
            if let Some(a) = &song.artist {
                names.append(&ellipsized(a, &["caption", "dimmer"]));
            }
            names.set_hexpand(true);
            line.append(&names);
            line.set_margin_start(12);
            line.set_margin_end(12);
            line.set_margin_top(6);
            line.set_margin_bottom(6);
            list.append(&line);
        }
        body.append(&list);
    }
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    body.upcast()
}
