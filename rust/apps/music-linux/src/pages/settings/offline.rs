//! Settings' Offline page.

use super::*;

/// Offline & Library: the playlist sync switches and a manual sync.
pub fn offline(env: &Env) -> Page {
    use music_engine::playlist_sync::PlaylistSync;
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // Automatic Downloads: the three switches.
    let automatic = adw::PreferencesGroup::new();
    automatic.set_title("Automatic Downloads");
    let keep = toggle("Keep Playlists Offline", app.playlist_sync.is_enabled(), {
        let (app, env) = (app.clone(), env.clone());
        move |on| {
            PlaylistSync::set_enabled(&app, on);
            if on {
                let app = app.clone();
                env.load(async move { PlaylistSync::sync(&app).await }, |_| {});
            }
        }
    });
    let wifi_only = toggle("Unmetered Only", app.playlist_sync.is_wifi_only(), {
        let app = app.clone();
        move |on| PlaylistSync::set_wifi_only(&app, on)
    });
    let favourites = toggle("Keep Favourites Offline", app.playlist_sync.includes_favourites(), {
        let (app, env) = (app.clone(), env.clone());
        move |on| {
            PlaylistSync::set_favourites(&app, on);
            if on {
                let app = app.clone();
                env.load(async move { PlaylistSync::sync(&app).await }, |_| {});
            } else {
                PlaylistSync::stop_unchosen(&app);
            }
        }
    });
    automatic.add(&keep);
    automatic.add(&wifi_only);
    automatic.add(&favourites);
    column.append(&automatic);

    // The playlists, each with its own switch, and how the last sync went.
    let list = adw::PreferencesGroup::new();
    list.set_title("Playlists");
    let summary = components::label("", &["caption", "dim"]);
    let syncing = components::spinner(16);
    syncing.set_visible(false);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.append(&syncing);
    header.append(&summary);
    list.set_header_suffix(Some(&header));
    let rows = gtk::ListBox::new();
    rows.set_selection_mode(gtk::SelectionMode::None);
    rows.add_css_class("boxed-list");
    list.add(&rows);
    column.append(&list);

    let actions = adw::PreferencesGroup::new();
    let sync_now = adw::ButtonRow::new();
    sync_now.set_title("Sync Now");
    sync_now.set_start_icon_name(Some("view-refresh-symbolic"));
    {
        let (app, env) = (app.clone(), env.clone());
        sync_now.connect_activated(move |_| {
            if app.playlist_sync.is_syncing() {
                return;
            }
            let app = app.clone();
            env.load(async move { PlaylistSync::sync(&app).await }, |_| {});
        });
    }
    actions.add(&sync_now);
    let on_disk = action_row("On This Computer", None);
    let on_disk_value = components::label("", &["dim"]);
    on_disk.add_suffix(&on_disk_value);
    actions.add(&on_disk);
    column.append(&actions);

    // The library: a rescan, the tracks it knows and when it last looked.
    let library = adw::PreferencesGroup::new();
    library.set_title("Library");
    library.set_description(Some("Navidrome only notices new files when it scans. Requested music can sit on the server unseen until then, so this is how you make it show up now."));
    let rescan = action_row("Rescan Library", None);
    rescan.set_activatable(true);
    let scanning = components::spinner(16);
    scanning.set_visible(false);
    rescan.add_suffix(&scanning);
    let tracks = action_row("Tracks", None);
    let tracks_value = components::label("—", &["dim"]);
    tracks.add_suffix(&tracks_value);
    let last_scan = action_row("Last Scan", None);
    let last_scan_value = components::label("—", &["dim"]);
    last_scan.add_suffix(&last_scan_value);
    library.add(&rescan);
    library.add(&tracks);
    library.add(&last_scan);
    column.append(&library);

    let show_scan: Rc<dyn Fn(Option<music_core::models::ScanStatus>)> = {
        let (rescan, scanning, tracks_value, last_scan_value) = (
            rescan.clone(),
            scanning.clone(),
            tracks_value.clone(),
            last_scan_value.clone(),
        );
        Rc::new(move |scan: Option<music_core::models::ScanStatus>| {
            tracks_value.set_text(
                &scan
                    .as_ref()
                    .and_then(|s| s.count)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "—".into()),
            );
            last_scan_value.set_text(
                &scan
                    .as_ref()
                    .and_then(|s| s.last_scan_at())
                    .map(|t| t.with_timezone(&chrono::Local).format("%-d %b %Y at %H:%M").to_string())
                    .unwrap_or_else(|| "—".into()),
            );
            let busy = scan.as_ref().is_some_and(|s| s.scanning);
            scanning.set_visible(busy);
            rescan.set_sensitive(!busy);
        })
    };
    {
        let (app, env, show) = (app.clone(), env.clone(), show_scan.clone());
        rescan.connect_activated(move |row| {
            row.set_sensitive(false);
            let (app, show) = (app.clone(), show.clone());
            let poll = env.clone();
            env.load(
                async move {
                    let client = app.tasks_client();
                    client.start_scan().await.ok()
                },
                move |scan| {
                    show(scan.clone());
                    // Asked again every three seconds while the server scans.
                    if scan.is_some_and(|s| s.scanning) {
                        let (poll2, show2) = (poll.clone(), show.clone());
                        glib::timeout_add_seconds_local(3, move || {
                            let app = poll2.app.clone();
                            let show3 = show2.clone();
                            let keep = std::rc::Rc::new(std::cell::Cell::new(true));
                            let k = keep.clone();
                            poll2.load(
                                async move {
                                    let client = app.tasks_client();
                                    client.scan_status().await.ok()
                                },
                                move |scan| {
                                    k.set(scan.as_ref().is_some_and(|s| s.scanning));
                                    show3(scan);
                                },
                            );
                            if keep.get() {
                                glib::ControlFlow::Continue
                            } else {
                                glib::ControlFlow::Break
                            }
                        });
                    }
                },
            );
        });
    }
    {
        let (app, show) = (app.clone(), show_scan.clone());
        env.load(
            async move {
                let client = app.tasks_client();
                client.scan_status().await.ok()
            },
            move |scan| show(scan),
        );
    }

    // What follows the sync: the switches shown with it on, the estimate, the playlists.
    let shown_ids: Rc<RefCell<Option<(Vec<String>, std::collections::BTreeSet<String>)>>> = Rc::new(RefCell::new(None));
    let refresh = {
        let app = app.clone();
        move || {
            let sync = &app.playlist_sync;
            let on = sync.is_enabled();
            wifi_only.set_visible(on);
            favourites.set_visible(on);
            let playlists = app.playlist_store.playlists();
            let rate = app.downloads.lock().unwrap().catalog().measured_bytes_per_second();
            automatic.set_description(Some(&if on {
                format!(
                    "The playlists switched on below are downloaded at full quality and kept up to date as you add to them. Estimated {} for those selected. Nothing is ever deleted automatically.",
                    music_core::grab::bytes(sync.estimated_size(&playlists, rate))
                )
            } else {
                "Downloads stay manual: use the arrow on an album or playlist.".to_string()
            }));
            list.set_visible(on && !playlists.is_empty());
            actions.set_visible(on && !playlists.is_empty());
            syncing.set_visible(sync.is_syncing());
            summary.set_text(&if sync.is_syncing() {
                String::new()
            } else {
                sync.last_summary().unwrap_or_default()
            });
            sync_now.set_sensitive(!sync.is_syncing());
            {
                let mut store = app.downloads.lock().unwrap();
                let count = store.catalog().entries.len();
                on_disk_value.set_text(&format!(
                    "{count} · {}",
                    music_core::grab::bytes(store.catalog().total_bytes())
                ));
            }
            let ids: Vec<String> = playlists.iter().map(|p| p.id.clone()).collect();
            let included: std::collections::BTreeSet<String> = sync.included_ids().into_iter().collect();
            if shown_ids.borrow().as_ref() == Some(&(ids.clone(), included.clone())) {
                return;
            }
            *shown_ids.borrow_mut() = Some((ids, included));
            while let Some(child) = rows.first_child() {
                rows.remove(&child);
            }
            for playlist in playlists {
                let row = adw::SwitchRow::new();
                row.set_title(&glib::markup_escape_text(&playlist.name));
                if let (Some(count), Some(duration)) = (playlist.song_count, playlist.duration) {
                    row.set_subtitle(&format!(
                        "{count} songs · about {}",
                        music_core::grab::bytes(duration * 1_000_000)
                    ));
                }
                row.set_active(sync.is_included(&playlist));
                let (app, kept) = (app.clone(), playlist.clone());
                row.connect_active_notify(move |r| PlaylistSync::set_included(&app, r.is_active(), &kept));
                rows.append(&row);
            }
        }
    };
    refresh();
    let weak = keep.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(700), move || {
        let Some(keep) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if keep.is_mapped() {
            refresh();
        }
        glib::ControlFlow::Continue
    });
    {
        let app = app.clone();
        env.load(async move { app.playlist_store.load(&app).await }, |_| {});
    }

    preferences_page("Offline & Library", &column)
}
