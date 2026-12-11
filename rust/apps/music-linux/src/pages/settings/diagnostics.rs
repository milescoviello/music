//! Settings' Diagnostics page.

use super::*;

/// Diagnostics: what the app did and what went wrong, newest first. Request URLs are
/// stripped of their query (where the auth token lives) by the redaction the log already
/// applies.
/// What each kind of owed write is called, as the Swift's diagnostics list it.
pub(super) fn outbox_kind_label(kind: music_core::outbox::Kind) -> &'static str {
    use music_core::outbox::Kind;
    match kind {
        Kind::Scrobble => "Plays",
        Kind::Star => "Favourites added",
        Kind::Unstar => "Favourites removed",
        Kind::Rating => "Ratings",
        Kind::Bookmark => "Resume positions",
        Kind::PlaylistAdd => "Songs added to playlists",
        Kind::PlaylistRemove => "Songs taken off playlists",
    }
}

/// The version the build was stamped with, or that it is a local build. (Swift:
/// `SettingsPages.version`.)
pub(crate) fn version_string() -> String {
    let stamped = std::env::var("MUSIC_VERSION").unwrap_or_default();
    if stamped.is_empty() {
        "Local build".to_string()
    } else {
        stamped
    }
}

pub fn diagnostics(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // Send Logs: what the app knows now, to the sonic service on the server.
    let send_group = adw::PreferencesGroup::new();
    send_group.set_title("Send Logs");
    send_group.set_description(Some("Sends what's playing, what's waiting to sync and the log to the sonic service on your server, which keeps it for looking into a bug. The password and sign-in aren't in it."));
    let note_entry = adw::EntryRow::new();
    note_entry.set_title("What went wrong? (optional)");
    let send = adw::ButtonRow::new();
    send.set_title("Send Logs");
    send.set_start_icon_name(Some("mail-send-symbolic"));
    {
        let (app, env, note_entry) = (app.clone(), env.clone(), note_entry.clone());
        send.connect_activated(move |_| {
            let note = note_entry.text().trim().to_string();
            let report = app.log_report(&version_string(), &note);
            let text = report.text(music_core::log_report::default_zone());
            let (app, env_load) = (app.clone(), env.clone());
            let (note_entry, env_then) = (note_entry.clone(), env.clone());
            env_load.load(
                async move { app.send_or_keep_logs(&report).await },
                move |result| match result {
                    Ok(_) => {
                        note_entry.set_text("");
                        env_then.toast("Sent the logs");
                    }
                    Err(error) => {
                        if let Some(display) = gtk::gdk::Display::default() {
                            display.clipboard().set_text(&text);
                        }
                        env_then.toast(&format!(
                            "{} Kept it to send when the server can be reached, and copied it.",
                            music_core::log_report::LogReport::failure(&error)
                        ));
                    }
                },
            );
        });
    }
    send_group.add(&note_entry);
    send_group.add(&send);
    column.append(&send_group.upcast::<gtk::Widget>());

    // Pending: the owed writes, and a flush.
    let pending = adw::PreferencesGroup::new();
    pending.set_title("Pending");
    pending.set_description(Some("Plays, stars and ratings made while offline wait here and are sent when the server is reachable. They carry the time they actually happened, so a late one is still recorded correctly."));
    let unsent = music_core::log_report::UnsentLogs::new(&app.paths.root).count();
    if unsent > 0 {
        let row = action_row("Logs waiting to send", None);
        row.add_suffix(&components::label(&unsent.to_string(), &["dim"]));
        pending.add(&row);
    }
    let summary = app.outbox.summary();
    if summary.is_empty() {
        let row = action_row("Waiting to sync", None);
        row.add_suffix(&components::label("Nothing", &["dim"]));
        pending.add(&row);
    }
    for (kind, count) in &summary {
        let row = action_row(outbox_kind_label(*kind), None);
        row.add_suffix(&components::label(&count.to_string(), &["dim"]));
        pending.add(&row);
    }
    let flush = adw::ButtonRow::new();
    flush.set_title("Sync Now");
    flush.set_start_icon_name(Some("view-refresh-symbolic"));
    flush.set_sensitive(!summary.is_empty());
    {
        let app = app.clone();
        flush.connect_activated(move |_| app.flush_outbox());
    }
    pending.add(&flush);
    column.append(&pending.upcast::<gtk::Widget>());

    // Sync: the queue upload and the downloads.
    let sync = adw::PreferencesGroup::new();
    sync.set_title("Sync");
    let uploaded = match app.queue_sync.last_pushed_at() {
        Some(at) => chrono::DateTime::<chrono::Utc>::from(at).format("%H:%M").to_string(),
        None => "Not yet".to_string(),
    };
    let uploaded_row = action_row("Queue Uploaded", None);
    uploaded_row.add_suffix(&components::label(&uploaded, &["dim"]));
    sync.add(&uploaded_row);
    let downloads_row = action_row("Downloads", None);
    {
        let mut store = app.downloads.lock().unwrap();
        downloads_row.add_suffix(&components::label(&store.catalog().entries.len().to_string(), &["dim"]));
    }
    sync.add(&downloads_row);
    let active = app.downloads_center.active_count();
    if active > 0 {
        let row = action_row("Downloading", None);
        row.add_suffix(&components::label(&active.to_string(), &["dim"]));
        sync.add(&row);
    }
    let downloading = app.downloads_center.downloading();
    let stalled = {
        let mut store = app.downloads.lock().unwrap();
        store
            .catalog()
            .pending
            .keys()
            .filter(|id| !downloading.contains(id))
            .count()
    };
    if stalled > 0 {
        let row = action_row("Stalled Downloads", None);
        row.add_suffix(&components::label(&stalled.to_string(), &["dim"]));
        sync.add(&row);
    }
    column.append(&sync.upcast::<gtk::Widget>());

    // Mixes: how many are built, and a rebuild.
    let mixes = adw::PreferencesGroup::new();
    mixes.set_description(Some(
        "Mixes are built once a day. Rebuilding logs how many candidates each one found.",
    ));
    let built = action_row("Daily Mixes", None);
    built.add_suffix(&components::label(
        &format!("{} built", app.mixes.mixes().len()),
        &["dim"],
    ));
    mixes.add(&built);
    let rebuild = adw::ButtonRow::new();
    rebuild.set_title("Rebuild Daily Mixes");
    rebuild.set_start_icon_name(Some("view-refresh-symbolic"));
    {
        let app = app.clone();
        rebuild.connect_activated(move |_| {
            app.mixes.forget_today();
            let scope = app.scope.mix_scope();
            music_engine::daily_mixes::DailyMixes::load(&app, scope);
        });
    }
    mixes.add(&rebuild);
    column.append(&mixes.upcast::<gtk::Widget>());

    // The log, newest first, and a clear.
    let log = adw::PreferencesGroup::new();
    let lines = app.diagnostics.recent();
    let count = lines.len();
    log.set_title("Log");
    let shown = 200;
    let latest = if count > shown {
        format!(": the latest {shown} of {count}")
    } else {
        String::new()
    };
    log.set_description(Some(&format!("What the app did and what went wrong, newest first{latest}. Request URLs are stripped of their query, which is where the auth token lives.")));
    if count > 0 {
        // The whole log, for pasting into a message; the rows below show the newest.
        let copy = gtk::Button::with_label("Copy");
        copy.add_css_class("flat");
        let (app, env) = (app.clone(), env.clone());
        copy.connect_clicked(move |b| {
            b.clipboard().set_text(&app.diagnostics.export(700_000));
            env.toast("Copied the log");
        });
        log.set_header_suffix(Some(&copy));
    }
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let mut newest = lines.clone();
    newest.reverse();
    if newest.is_empty() {
        let row = action_row("Nothing logged yet.", None);
        list.append(&row);
    }
    for line in newest.iter().take(shown) {
        let time = line
            .time()
            .map(|t| t.format("%H:%M:%S").to_string())
            .unwrap_or_default();
        let subtitle = if line.area.is_empty() {
            time
        } else {
            format!("{} · {}", line.area, time)
        };
        let row = action_row(&line.message, Some(&subtitle));
        list.append(&row);
    }
    log.add(&list);
    column.append(&log.upcast::<gtk::Widget>());
    if !lines.is_empty() {
        let clear_group = adw::PreferencesGroup::new();
        let clear = adw::ButtonRow::new();
        clear.set_title("Clear Log");
        clear.set_start_icon_name(Some("user-trash-symbolic"));
        clear.add_css_class("destructive-action");
        {
            let app = app.clone();
            clear.connect_activated(move |_| app.diagnostics.clear());
        }
        clear_group.add(&clear);
        column.append(&clear_group.upcast::<gtk::Widget>());
    }

    page::make(
        "Diagnostics",
        &column,
        PageOptions {
            heading: false,
            ..Default::default()
        },
    )
}
