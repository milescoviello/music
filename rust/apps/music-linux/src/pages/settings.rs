//! Settings: the library switch, then a page for each area -- the phone's `SettingsView`
//! and its children, as libadwaita preference pages. (Swift: `SettingsPages`.)

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::components;
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions};

/// The most-played keys, as rs-extras finalised them. My pass renders and writes the raw
/// key; the engine's reconcile (the most_played module) notices on the next refresh, so
/// nothing here duplicates it.
const MOST_PLAYED_COUNT_KEY: &str = "downloads.mostPlayed.count";
/// The sizes offered; 0 is off. Matches rs-extras' `CHOICES`.
const MOST_PLAYED_CHOICES: [i64; 5] = [0, 100, 300, 500, 1_000];
/// The default the engine reads when the key is absent.
const MOST_PLAYED_DEFAULT: i64 = 300;

/// The value a most-played choice reads as, matching rs-extras' `label`.
/// A settings page as Swift's `SettingsPages.preferencesPage` makes it: an
/// `AdwPreferencesPage` (its own scrolling, margins and readable width) under a header
/// bar. The groups built into `column` move into it, in order; anything that is not a
/// group goes in a group of its own.
pub(crate) fn preferences_page(title: &str, column: &gtk::Box) -> Page {
    let preferences = adw::PreferencesPage::new();
    while let Some(child) = column.first_child() {
        column.remove(&child);
        match child.downcast::<adw::PreferencesGroup>() {
            Ok(group) => preferences.add(&group),
            Err(widget) => {
                let group = adw::PreferencesGroup::new();
                group.add(&widget);
                preferences.add(&group);
            }
        }
    }
    let bar = adw::HeaderBar::new();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&bar);
    toolbar.set_content(Some(&preferences));
    let page = adw::NavigationPage::new(&toolbar, title);
    Page {
        page,
        header: bar,
        scroller: None,
    }
}

fn most_played_label(count: i64) -> String {
    if count == 0 {
        "off".to_string()
    } else {
        format!("{count} songs")
    }
}

fn action_row(title: &str, subtitle: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        row.set_subtitle(&glib::markup_escape_text(s));
    }
    row
}

/// A navigation row: opens `destination`, with a summary label that reads live. The summary
/// closure captures the app it reads from, so it stays current as settings change.
fn link(env: &Env, title: &str, destination: Destination, summary: impl Fn() -> String + 'static) -> adw::ActionRow {
    let row = action_row(title, None);
    row.set_activatable(true);
    let value = gtk::Label::new(None);
    value.add_css_class("dim");
    row.add_suffix(&value);
    row.add_suffix(&components::chevron());
    value.set_text(&summary());
    // Read again each time the list comes back on screen, as Swift's `observe` keeps it.
    row.connect_map(move |_| value.set_text(&summary()));
    let env = env.clone();
    row.connect_activated(move |_| env.open(destination.clone()));
    row
}

/// The Server group: the address, the user, the status, what is waiting to sync, and a
/// test connection. Shown only while signed in. (Swift: `SettingsPages.root`'s server
/// group.)
fn server_group(env: &Env) -> Option<adw::PreferencesGroup> {
    let app = &env.app;
    let base_url = app.base_url()?;
    let username = app.username().unwrap_or_default();

    let group = adw::PreferencesGroup::new();
    group.set_title("Server");

    let address = action_row("Address", None);
    let address_value = gtk::Label::new(Some(&base_url));
    address_value.add_css_class("dim");
    address_value.set_selectable(true);
    address.add_suffix(&address_value);
    group.add(&address);

    let user = action_row("User", None);
    let user_value = gtk::Label::new(Some(&username));
    user_value.add_css_class("dim");
    user.add_suffix(&user_value);
    group.add(&user);

    let status = action_row("Status", None);
    let status_value = gtk::Label::new(None);
    status_value.add_css_class("dim");
    // When it went quiet, on the clock (Swift: "Not answering since 8:20 PM").
    let status_text = match app.server_silent_at().filter(|_| app.is_server_silent()) {
        Some(at) => format!(
            "Not answering since {}",
            at.with_timezone(&chrono::Local).format("%-I:%M %p")
        ),
        None if app.is_server_silent() => "Not answering".to_string(),
        None => "Connected".to_string(),
    };
    status_value.set_text(&status_text);
    status.add_suffix(&status_value);
    group.add(&status);

    // What is waiting to sync, when anything is.
    let summary = app.outbox.summary();
    if let Some(waiting) = music_core::outbox::waiting_text(&summary) {
        let sync = action_row("Sync", None);
        let waiting_value = gtk::Label::new(Some(&waiting));
        waiting_value.add_css_class("dim");
        sync.add_suffix(&waiting_value);
        group.add(&sync);
    }

    // Test Connection: one ping, the answer in words.
    let test = action_row("Test Connection", None);
    let result = gtk::Label::new(None);
    result.add_css_class("dim");
    test.add_suffix(&result);
    {
        let (app, result, env) = (app.clone(), result.clone(), env.clone());
        test.connect_activated(move |_| {
            result.set_text("");
            let client = app.client.read().unwrap().clone_for_tasks();
            let result = result.clone();
            env.load(
                async move {
                    match client.ping().await {
                        Ok(()) => ("OK".to_string(), false),
                        Err(why) => (why.to_string(), true),
                    }
                },
                move |(text, failed)| {
                    result.set_text(&text);
                    result.remove_css_class("error");
                    result.remove_css_class("success");
                    if failed {
                        result.add_css_class("error");
                    } else {
                        result.add_css_class("success");
                    }
                },
            );
        });
    }
    group.add(&test);

    Some(group)
}

/// The settings root: the library switch, the links to each area, diagnostics, about.
pub fn root(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // The server, while signed in.
    if let Some(group) = server_group(env) {
        column.append(&group.upcast::<gtk::Widget>());
    }

    // Library: the scope switch, shown only when the server has more than one library.
    let library = adw::PreferencesGroup::new();
    library.set_title("Library");
    library.set_description(Some(
        "Applies to Home, Albums, Artists, Genres and Search. Playlists always show every library.",
    ));
    let scope_row = adw::ComboRow::new();
    scope_row.set_title("Show");
    library.add(&scope_row);
    let refresh_scope: Arc<dyn Fn()> = {
        let (app, scope_row) = (app.clone(), scope_row.clone());
        Arc::new(move || {
            let options = app.scope.options();
            let labels: Vec<String> = options.iter().map(|o| o.short_name()).collect();
            let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
            let model = gtk::StringList::new(&refs);
            scope_row.set_model(Some(&model));
            let current = app.scope.scope();
            let index = options.iter().position(|o| *o == current).unwrap_or(0);
            scope_row.set_selected(index as u32);
            scope_row.set_visible(app.scope.is_switchable());
        })
    };
    refresh_scope();
    {
        let (app, refresh) = (app.clone(), refresh_scope.clone());
        scope_row.connect_selected_notify(move |row| {
            let options = app.scope.options();
            let index = row.selected() as usize;
            if let Some(scope) = options.get(index) {
                app.scope.set_scope(scope);
            }
            refresh();
        });
    }
    column.append(&library.upcast::<gtk::Widget>());

    // The links to each area.
    let links = adw::PreferencesGroup::new();
    {
        let app = app.clone();
        links.add(&link(env, "Playback", Destination::AudioSettings, move || {
            let state = app.audio.state();
            let mut parts: Vec<String> = Vec::new();
            if state.loudness_leveling {
                parts.push("Leveling".into());
            }
            if state.sweet_fades {
                parts.push("Sweet Fades".into());
            }
            if state.equalizer {
                parts.push(state.preset_name.clone());
            }
            if parts.is_empty() {
                "Off".into()
            } else {
                parts.join(" · ")
            }
        }));
    }
    links.add(&link(env, "Experience", Destination::ExperienceSettings, || {
        "Player, Home".into()
    }));
    {
        let app = app.clone();
        links.add(&link(
            env,
            "Streaming & Caching",
            Destination::StreamingSettings,
            move || {
                let policy = app.streaming_policy();
                if policy.wifi_quality == policy.cellular_quality {
                    policy.wifi_quality.label()
                } else {
                    format!("{} · {}", policy.wifi_quality.label(), policy.cellular_quality.label())
                }
            },
        ));
    }
    {
        let app = app.clone();
        links.add(&link(
            env,
            "Sonic Analysis",
            Destination::SonicSettings,
            move || match app.sonic.status() {
                None => "Not connected".into(),
                Some(status) if status.analysed < status.tracks => format!("{} of {}", status.analysed, status.tracks),
                Some(_) => "Ready".into(),
            },
        ));
    }
    {
        let app = app.clone();
        links.add(&link(env, "Downloads", Destination::Downloads, move || {
            let mut store = app.downloads.lock().unwrap();
            let count = store.catalog().entries.len();
            if count == 0 {
                "None".into()
            } else {
                format!("{count} · {}", components::file_size(store.catalog().total_bytes()))
            }
        }));
    }
    {
        let app = app.clone();
        links.add(&link(
            env,
            "Offline & Library",
            Destination::OfflineSettings,
            move || {
                if app.playlist_sync.is_enabled() {
                    "Playlists kept offline".into()
                } else {
                    "Manual".into()
                }
            },
        ));
    }
    {
        let e = env.clone();
        links.add(&link(
            env,
            "Devices & Remote Control",
            Destination::RemoteControl,
            move || super::devices::summary(&e),
        ));
    }
    {
        let e = env.clone();
        links.add(&link(env, "Server API", Destination::ServerApi, move || {
            super::devices::server_api_summary(&e)
        }));
    }
    column.append(&links.upcast::<gtk::Widget>());

    // Diagnostics.
    let diagnostics = adw::PreferencesGroup::new();
    let diagnostics_row = action_row("Diagnostics", None);
    diagnostics_row.set_activatable(true);
    diagnostics_row.add_suffix(&components::chevron());
    {
        let env = env.clone();
        diagnostics_row.connect_activated(move |_| env.open(Destination::Diagnostics));
    }
    diagnostics.add(&diagnostics_row);
    column.append(&diagnostics.upcast::<gtk::Widget>());

    // About: the version the build was stamped with, or that it is a local build.
    let about = adw::PreferencesGroup::new();
    about.set_title("About");
    let version = action_row("Version", None);
    let shown = version_string();
    let version_value = gtk::Label::new(Some(&shown));
    version_value.add_css_class("dim");
    version.add_suffix(&version_value);
    about.add(&version);
    column.append(&about.upcast::<gtk::Widget>());

    column.append(&updates_group(env).upcast::<gtk::Widget>());

    // Sign Out: the downloads stay, and play again when signed back in.
    let sign_out_group = adw::PreferencesGroup::new();
    let sign_out = adw::ButtonRow::new();
    sign_out.set_title("Sign Out");
    sign_out.add_css_class("destructive-action");
    {
        let app = app.clone();
        sign_out.connect_activated(move |_| {
            let app = app.clone();
            crate::dialogs::alert(
                "Sign Out?",
                Some("Downloads stay on this computer and play again when you sign back in."),
                &[
                    ("cancel", "Cancel", adw::ResponseAppearance::Default),
                    ("out", "Sign Out", adw::ResponseAppearance::Destructive),
                ],
                None,
                None,
                move |response| {
                    if response == "out" {
                        app.sign_out();
                    }
                },
            );
        });
    }
    sign_out_group.add(&sign_out);
    column.append(&sign_out_group.upcast::<gtk::Widget>());

    preferences_page("Settings", &column)
}

/// "22 Nov 2026" from the installer's ISO 8601 time.
fn day(iso: &str) -> String {
    // "7 Dec 2026", as Foundation's abbreviated date reads here.
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|d| d.with_timezone(&chrono::Local).format("%-d %b %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

/// Settings > Updates: this build and the newest, and one press to install it, then one
/// to reopen on it. (Swift: `updatesGroup` over `Updater`.)
fn updates_group(env: &Env) -> adw::PreferencesGroup {
    use music_engine::updater::State;
    let app = env.app.clone();
    let group = adw::PreferencesGroup::new();
    group.set_title("Updates");
    group.set_description(Some("Ready-made builds, so updating needs no building."));

    let row = action_row("This Build", None);
    let button = gtk::Button::with_label("Update");
    button.add_css_class("suggested-action");
    button.add_css_class("pill");
    button.set_valign(gtk::Align::Center);
    let spinner = components::spinner(16);
    spinner.set_visible(false);
    row.add_suffix(&spinner);
    row.add_suffix(&button);
    group.add(&row);

    let refresh: std::rc::Rc<dyn Fn()> = {
        let (app, row, button, spinner) = (app.clone(), row.clone(), button.clone(), spinner.clone());
        std::rc::Rc::new(move || {
            let state = app.updater.state();
            let here = match app.updater.installed() {
                Some(i) => format!("{}, {}", i.commit.chars().take(7).collect::<String>(), day(&i.built)),
                None => "Built here from source".to_string(),
            };
            spinner.set_visible(matches!(state, State::Checking | State::Updating));
            match &state {
                State::Idle | State::Checking => {
                    row.set_subtitle(&here);
                    button.set_label("Check");
                }
                State::UpToDate => {
                    row.set_subtitle(&format!("{here} · the newest"));
                    button.set_label("Check");
                }
                State::Available => {
                    let newest = app
                        .updater
                        .newest()
                        .map(|c| c.chars().take(7).collect::<String>())
                        .unwrap_or_else(|| "a newer one".to_string());
                    row.set_subtitle(&format!("{here} · {newest} is out"));
                    button.set_label("Update");
                }
                State::Updating => {
                    row.set_subtitle("Downloading and installing…");
                    button.set_label("Update");
                }
                State::Updated => {
                    row.set_subtitle("Installed. Reopen Music to use it.");
                    button.set_label("Reopen Now");
                }
                State::Failed(reason) => {
                    row.set_subtitle(&format!("{here} · {reason}"));
                    button.set_label("Try Again");
                }
            }
            button.set_sensitive(!matches!(state, State::Checking | State::Updating));
        })
    };
    refresh();
    {
        let (app, env, refresh) = (app.clone(), env.clone(), refresh.clone());
        button.connect_clicked(move |_| match app.updater.state() {
            State::Available | State::Failed(_) => {
                let (app, refresh) = (app.clone(), refresh.clone());
                env.load(async move { app.updater.update(&app.diagnostics).await }, move |_| {
                    refresh()
                });
            }
            State::Updated => match app.updater.reopen() {
                Ok(()) => {
                    app.diagnostics.record("app", "update: reopening on the new build");
                    env.engine.quit();
                }
                Err(why) => {
                    app.diagnostics
                        .record("app", &format!("update: couldn't reopen: {why}"));
                    refresh();
                }
            },
            _ => {
                let (app, refresh) = (app.clone(), refresh.clone());
                env.load(async move { app.updater.check().await }, move |_| refresh());
            }
        });
    }
    // Once each time Settings opens: one small request to GitHub.
    if app.updater.state() == State::Idle {
        let (app, env, refresh) = (env.app.clone(), env.clone(), refresh.clone());
        env.load(async move { app.updater.check().await }, move |_| refresh());
    }
    group
}

/// Streaming & Caching: the quality on each kind of network, music videos, caching ahead,
/// downloads, Most Played and the network now. (Swift: `SettingsPages.streaming`.)
pub fn streaming(env: &Env) -> Page {
    use music_core::streaming::{PreferDownloads, StreamQuality, StreamingPolicy};
    use music_engine::most_played::MostPlayed;
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let policy = app.streaming_policy();

    let quality = adw::PreferencesGroup::new();
    quality.set_title("Quality");
    quality.set_description(Some("Maximum plays the file as stored. A lower setting converts anything above it to MP3 on the server; files already under it play as they are. A metered connection counts as cellular."));
    quality.add(&enum_combo(
        "Unmetered Streaming",
        StreamQuality::wifi_options().to_vec(),
        policy.wifi_quality,
        |q| q.label(),
        {
            let app = app.clone();
            move |q| app.change_streaming(move |p| p.wifi_quality = q)
        },
    ));
    quality.add(&enum_combo(
        "Metered Streaming",
        StreamQuality::cellular_options().to_vec(),
        policy.cellular_quality,
        |q| q.label(),
        {
            let app = app.clone();
            move |q| app.change_streaming(move |p| p.cellular_quality = q)
        },
    ));
    column.append(&quality);

    let videos = adw::PreferencesGroup::new();
    videos.set_title("Music Videos");
    videos.set_description(Some(
        "Auto plays the best there is, up to 1080p. A height plays that one, or the nearest under it the video has.",
    ));
    videos.add(&enum_combo(
        "Video Quality",
        music_core::video::VideoQuality::ALL.to_vec(),
        app.video.quality(),
        |q| q.label().to_string(),
        {
            let app = app.clone();
            move |q| app.video.set_quality(&app, q)
        },
    ));
    column.append(&videos);

    let ahead_label = |count: i64| {
        if count == 0 {
            "Only Next Track".to_string()
        } else {
            format!("{count} Tracks")
        }
    };
    let caching = adw::PreferencesGroup::new();
    caching.set_title("Caching");
    caching.set_description(Some("Tracks coming up in the queue are fetched whole before they play, so a dropped connection does not stop the music, converted streams can be scrubbed, and Sweet Fades can measure each fade instead of guessing. Played tracks stay until the space is needed. Downloads are never counted or touched."));
    caching.add(&enum_combo(
        "Unmetered Caching",
        StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
        policy.wifi_cache_ahead,
        ahead_label,
        {
            let app = app.clone();
            move |n| app.change_streaming(move |p| p.wifi_cache_ahead = n)
        },
    ));
    caching.add(&enum_combo(
        "Metered Caching",
        StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
        policy.cellular_cache_ahead,
        ahead_label,
        {
            let app = app.clone();
            move |n| app.change_streaming(move |p| p.cellular_cache_ahead = n)
        },
    ));
    caching.add(&enum_combo(
        "Cache Size",
        StreamingPolicy::CACHE_SIZE_OPTIONS.to_vec(),
        policy.cache_megabytes,
        |mb| music_core::grab::bytes(mb * 1_024 * 1_024),
        {
            let app = app.clone();
            move |mb| app.change_streaming(move |p| p.cache_megabytes = mb)
        },
    ));
    let in_use = action_row("In Use", None);
    let in_use_value = components::label("", &["dim"]);
    let fetching = components::spinner(16);
    fetching.set_visible(false);
    in_use.add_suffix(&fetching);
    in_use.add_suffix(&in_use_value);
    caching.add(&in_use);
    let delete = adw::ButtonRow::new();
    delete.set_title("Delete Caches");
    delete.set_start_icon_name(Some("user-trash-symbolic"));
    delete.add_css_class("destructive-action");
    {
        let app = app.clone();
        delete.connect_activated(move |_| {
            let app = app.clone();
            let size = music_core::grab::bytes(app.stream_cache.total_bytes());
            crate::dialogs::alert(
                &format!("Delete {size} of cached tracks?"),
                Some("Downloads are not affected."),
                &[
                    ("cancel", "Cancel", adw::ResponseAppearance::Default),
                    ("delete", "Delete Caches", adw::ResponseAppearance::Destructive),
                ],
                None,
                None,
                move |response| {
                    if response == "delete" {
                        app.stream_cache.remove_all();
                    }
                },
            );
        });
    }
    caching.add(&delete);
    column.append(&caching);

    let prefer = adw::PreferencesGroup::new();
    prefer.set_description(Some("When to play a downloaded copy instead of streaming. With no network a download always plays, whatever this says."));
    prefer.add(&enum_combo(
        "Prefer Downloaded Media",
        vec![
            PreferDownloads::ALWAYS,
            PreferDownloads::ON_CELLULAR,
            PreferDownloads::NEVER,
        ],
        policy.prefer_downloads,
        |p| p.label().to_string(),
        {
            let app = app.clone();
            move |p| app.change_streaming(move |policy| policy.prefer_downloads = p)
        },
    ));
    column.append(&prefer);

    let most = adw::PreferencesGroup::new();
    most.set_title("Most Played");
    most.set_description(Some("Your most-played songs, kept downloaded in their original quality so they play from this computer. Fetched only while it is plugged in and nothing is streaming. A song that falls out of the top is removed, unless another download has it."));
    most.add(&enum_combo(
        "Keep Downloaded",
        MOST_PLAYED_CHOICES.to_vec(),
        MostPlayed::count(&app),
        |n| if n == 0 { "Off".into() } else { format!("Top {n}") },
        {
            let app = app.clone();
            move |n| MostPlayed::set_count(&app, n)
        },
    ));
    let on_device = action_row("On This Computer", None);
    let on_device_value = components::label("", &["dim"]);
    on_device.add_suffix(&on_device_value);
    most.add(&on_device);
    column.append(&most);

    let network_group = adw::PreferencesGroup::new();
    let network = action_row("Network", None);
    let network_value = components::label("", &["dim"]);
    network.add_suffix(&network_value);
    network_group.add(&network);
    column.append(&network_group);

    // What changes while the page is up.
    let refresh = {
        let app = app.clone();
        move || {
            in_use_value.set_text(&music_core::grab::bytes(app.stream_cache.total_bytes()));
            on_device.set_visible(MostPlayed::count(&app) > 0);
            on_device_value.set_text(&format!(
                "{} of {} · {}",
                MostPlayed::downloaded_count(&app),
                MostPlayed::wanted(&app).len(),
                music_core::grab::bytes(MostPlayed::downloaded_bytes(&app))
            ));
            fetching.set_visible(app.stream_cache.fetching_song_id().is_some());
            delete.set_sensitive(app.stream_cache.total_bytes() > 0);
            network_value.set_text(match app.network() {
                music_engine::context::Network::Cellular => "Metered",
                music_engine::context::Network::Offline => "Offline",
                _ => "Unmetered",
            });
        }
    };
    refresh();
    let weak = network_group.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        let Some(group) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if group.is_mapped() {
            refresh();
        }
        glib::ControlFlow::Continue
    });

    preferences_page("Streaming & Caching", &column)
}

/// A switch row bound to a setter: the title, then the toggle.
fn toggle(title: &str, on: bool, set: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(&glib::markup_escape_text(title));
    row.set_active(on);
    row.connect_active_notify(move |row| set(row.is_active()));
    row
}

/// The preamp's label, as the Swift builds it: "+6 dB", with "(Default)" on the default.
fn preamp_label(value: f64) -> String {
    let text = if value > 0.0 {
        format!("+{} dB", value as i64)
    } else {
        format!("{} dB", value as i64)
    };
    if value == music_player::dsp::leveling::DEFAULT_PREAMP {
        format!("{text} (Default)")
    } else {
        text
    }
}

/// One output's own curve, in a line: off, or its preset and preamp.
fn curve_summary(entry: &music_player::profiles::Entry) -> String {
    if !entry.curve.is_on {
        return "off".to_string();
    }
    format!("{} · {:+.1} dB", entry.curve.preset_name, entry.curve.preamp)
}

/// Playback: loudness leveling, the fades, and the equalizer's door.
pub fn playback(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // Loudness Leveling: the toggle, the preamp, the limiter.
    let leveling_group = adw::PreferencesGroup::new();
    leveling_group.set_title("Loudness Leveling");
    leveling_group.set_description(Some("Plays every track at a consistent volume, using the ReplayGain your server reads from each file. The preamp is how far above the \u{2212}18 LUFS reference to aim; the limiter catches any peak that pushes past full scale. Tracks with no gain data play as they are."));
    let state = app.audio.state();
    let leveling = toggle("Loudness Leveling", state.loudness_leveling, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_leveling(&app, on)
    });
    let options = music_player::dsp::leveling::PREAMP_OPTIONS;
    let labels: Vec<String> = options.iter().map(|v| preamp_label(*v)).collect();
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let preamp = adw::ComboRow::new();
    preamp.set_title("Preamp");
    preamp.set_model(Some(&gtk::StringList::new(&refs)));
    let preamp_index = options.iter().position(|v| *v == state.preamp).unwrap_or(0);
    preamp.set_selected(preamp_index as u32);
    {
        let app = app.clone();
        preamp.connect_selected_notify(move |row| {
            if let Some(value) = options.get(row.selected() as usize) {
                music_engine::audio_settings::AudioSettings::set_preamp(&app, *value);
            }
        });
    }
    let limiter = toggle("Limiter", state.limiter, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_limiter(&app, on)
    });
    leveling_group.add(&leveling);
    leveling_group.add(&preamp);
    leveling_group.add(&limiter);
    column.append(&leveling_group.upcast::<gtk::Widget>());

    // The fades.
    let fades = adw::PreferencesGroup::new();
    fades.set_description(Some("Crossfades between tracks, for as long as each pair's intro and outro allow — a long fade-out gets a long overlap, an abrupt ending almost none. An album played in order is always gapless. Beat-Matched Fades lines up the beats of two tracks with close tempos, the way a DJ mixes, playing the incoming track at the outgoing one's tempo through the fade. It needs the sonic service's analysis of both tracks; every other fade is a Sweet Fade."));
    let sweet = toggle("Sweet Fades", state.sweet_fades, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_sweet_fades(&app, on)
    });
    let beats = toggle("Beat-Matched Fades", state.beat_matched_fades, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_beat_matched_fades(&app, on)
    });
    fades.add(&sweet);
    fades.add(&beats);
    column.append(&fades.upcast::<gtk::Widget>());

    // The equalizer's door.
    let eq_group = adw::PreferencesGroup::new();
    eq_group.set_description(Some("Ten bands, with presets and your own saved curves."));
    let equalizer = action_row("Equalizer", None);
    equalizer.set_activatable(true);
    let eq_value = components::label("", &["dim"]);
    equalizer.add_suffix(&eq_value);
    equalizer.add_suffix(&components::chevron());
    {
        let env = env.clone();
        equalizer.connect_activated(move |_| env.open(Destination::Equalizer));
    }
    eq_group.add(&equalizer);
    column.append(&eq_group.clone().upcast::<gtk::Widget>());

    // Autoplay: the switch and which way an album goes on.
    let autoplay = adw::PreferencesGroup::new();
    autoplay.set_title("Autoplay");
    autoplay.set_description(Some("When the queue is about to run out, keep going with whatever is chosen at the bottom of Up Next \u{2014} the next album, a radio, the same decade. Never with repeat on, and never for a station or a mix, which keep themselves going."));
    let autoplay_switch = toggle("Autoplay", app.autoplay.is_enabled(), {
        let app = app.clone();
        move |on| music_engine::autoplay::AutoplayService::set_enabled(&app, on)
    });
    let previous = app.autoplay.album_direction() == music_engine::autoplay::AutoplayChoice::PreviousAlbum;
    let direction = enum_combo(
        "Album Direction",
        vec![false, true],
        previous,
        |p| {
            if p {
                "Previous Album".into()
            } else {
                "Next Album".into()
            }
        },
        {
            let app = app.clone();
            move |p| {
                music_engine::autoplay::AutoplayService::set_album_direction(
                    &app,
                    if p {
                        music_engine::autoplay::AutoplayChoice::PreviousAlbum
                    } else {
                        music_engine::autoplay::AutoplayChoice::NextAlbum
                    },
                )
            }
        },
    );
    autoplay.add(&autoplay_switch);
    autoplay.add(&direction);
    column.append(&autoplay.upcast::<gtk::Widget>());

    // Skips: whether they shape what plays.
    let skips = adw::PreferencesGroup::new();
    skips.set_title("Skips");
    skips.set_description(Some("Skips are always counted. With this on, a song skipped in its first 30 seconds also plays less in mixes, radio, Autoplay and shuffle, and two recent skips leave it out until it is played through or a few weeks pass."));
    let shapes = app.skips.lock().unwrap().shapes_what_plays();
    skips.add(&toggle("Skips Shape What Plays", shapes, {
        let app = app.clone();
        move |on| {
            app.settings.set("skips.shapeWhatPlays", on);
            app.skips.lock().unwrap().set_shapes_what_plays(on);
        }
    }));
    column.append(&skips.upcast::<gtk::Widget>());

    // What follows what: the preamp and limiter with leveling, beat matching with fades,
    // the direction with Autoplay, and the equalizer's preset beside its row.
    let refresh = {
        let app = app.clone();
        let (preamp, limiter, beats, direction) = (preamp.clone(), limiter.clone(), beats.clone(), direction.clone());
        move || {
            let state = app.audio.state();
            preamp.set_sensitive(state.loudness_leveling);
            limiter.set_sensitive(state.loudness_leveling);
            beats.set_sensitive(state.sweet_fades);
            direction.set_sensitive(app.autoplay.is_enabled());
            eq_value.set_text(if state.equalizer { &state.preset_name } else { "Off" });
        }
    };
    refresh();
    {
        let refresh = refresh.clone();
        let weak = eq_group.downgrade();
        glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
            let Some(group) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if group.is_mapped() {
                refresh();
            }
            glib::ControlFlow::Continue
        });
    }

    preferences_page("Playback", &column)
}

/// Sonic Analysis: the service's status, a re-check, and the address and token.
pub fn sonic(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // The status, rebuilt each time the page is shown.
    let status = adw::PreferencesGroup::new();
    status.set_title("Status");
    status.set_description(Some("Sonically Similar tracks, albums and artists, Sonic Adventure, the sonic Guest DJs, track radio and mood stations come from this service, which analyses every track the way Plex does. Until a track has been analysed, those features use your server's similar songs instead."));
    let rows = adw::Bin::new();
    status.add(&rows);
    let check = adw::ButtonRow::new();
    check.set_title("Check Now");
    check.set_start_icon_name(Some("view-refresh-symbolic"));
    {
        let (app, rows, env) = (app.clone(), rows.clone(), env.clone());
        check.connect_activated(move |_| {
            let work = app.clone();
            let done_app = app.clone();
            let done_rows = rows.clone();
            env.load(async move { work.sonic.refresh_status(&work, true).await }, move |_| {
                done_rows.set_child(Some(&status_rows(&done_app)));
            });
        });
    }
    status.add(&check);
    rows.set_child(Some(&status_rows(&app)));
    column.append(&status.upcast::<gtk::Widget>());

    // The service's address and token.
    let service = adw::PreferencesGroup::new();
    service.set_title("Service");
    let configuration = app.sonic.configuration();
    let address = adw::EntryRow::new();
    address.set_title("Address");
    address.set_text(&configuration.base_url.as_str());
    let token = adw::PasswordEntryRow::new();
    token.set_title("Token (optional)");
    if let Some(saved) = &configuration.token {
        token.set_text(saved);
    }
    let save = adw::ButtonRow::new();
    save.set_title("Save");
    save.set_start_icon_name(Some("document-save-symbolic"));
    save.add_css_class("suggested-action");
    {
        let (app, address, token, env) = (app.clone(), address.clone(), token.clone(), env.clone());
        save.connect_activated(move |_| {
            let text = address.text().trim().to_string();
            let Ok(url) = text.parse::<url::Url>() else { return };
            let secret = token.text().to_string();
            let token = if secret.is_empty() { None } else { Some(secret) };
            let configuration = music_core::sonic::Configuration { base_url: url, token };
            app.sonic.set_configuration(&app, configuration);
            let app = app.clone();
            env.load(async move { app.sonic.refresh_status(&app, true).await }, |_| {});
        });
    }
    service.add(&address);
    service.add(&token);
    service.add(&save);
    column.append(&service.upcast::<gtk::Widget>());

    preferences_page("Sonic Analysis", &column)
}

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
                    let client = app.client.read().unwrap().clone_for_tasks();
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
                                    let client = app.client.read().unwrap().clone_for_tasks();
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
                let client = app.client.read().unwrap().clone_for_tasks();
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

/// A combo over an enum's `ALL` and `title`, writing `Change` through the app. The values
/// are owned so the selection closure can outlive the call.
fn enum_combo<T: Copy + PartialEq + Clone + 'static>(
    title: &str,
    all: Vec<T>,
    current: T,
    label: impl Fn(T) -> String,
    change: impl Fn(T) + 'static,
) -> adw::ComboRow {
    let labels: Vec<String> = all.iter().map(|v| label(*v)).collect();
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let row = adw::ComboRow::new();
    row.set_title(&glib::markup_escape_text(title));
    row.set_model(Some(&gtk::StringList::new(&refs)));
    let index = all.iter().position(|v| *v == current).unwrap_or(0);
    row.set_selected(index as u32);
    row.connect_selected_notify(move |row| {
        if let Some(value) = all.get(row.selected() as usize) {
            change(*value);
        }
    });
    row
}

/// Experience: the player's looks and the quick-skip buttons.
pub fn experience(env: &Env) -> Page {
    use music_engine::player_settings::{Background, Change, SKIP_OPTIONS, SeekbarStyle, ShuffleStyle};
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let settings = app.player_settings();

    // Player: the full-player switch, the seekbar, the background, the shuffle, the screen.
    let player = adw::PreferencesGroup::new();
    player.set_title("Player");
    player.set_description(Some("Show Full Player opens the player whenever something starts playing. The Smooth and Bars seekbars draw the track's loudness. Keep Screen On stops the screen blanking while the app is open. Random shuffle makes every order equally likely; Smart puts songs not heard lately earlier, ones skipped lately later, and no artist twice running; Smooth picks each next song to flow from the one before, by tempo, key, loudness and sound."));
    let opens = toggle("Show Full Player", settings.opens_player_on_play, {
        let app = app.clone();
        move |on| app.change_player_setting(Change::OpensPlayerOnPlay(on))
    });
    let seekbar = enum_combo(
        "Seekbar Style",
        SeekbarStyle::ALL.to_vec(),
        settings.seekbar,
        |s| s.title().to_string(),
        {
            let app = app.clone();
            move |s| app.change_player_setting(Change::Seekbar(s))
        },
    );
    let background = enum_combo(
        "Background",
        Background::ALL.to_vec(),
        settings.background,
        |b| b.title().to_string(),
        {
            let app = app.clone();
            move |b| app.change_player_setting(Change::Background(b))
        },
    );
    let shuffle = enum_combo(
        "Shuffle",
        ShuffleStyle::ALL.to_vec(),
        settings.shuffle,
        |s| s.title().to_string(),
        {
            let app = app.clone();
            move |s| app.change_player_setting(Change::Shuffle(s))
        },
    );
    let awake = toggle("Keep Screen On", settings.keeps_screen_on, {
        let app = app.clone();
        move |on| app.change_player_setting(Change::KeepsScreenOn(on))
    });
    player.add(&opens);
    player.add(&seekbar);
    player.add(&background);
    player.add(&shuffle);
    player.add(&awake);
    column.append(&player.upcast::<gtk::Widget>());

    // Quick Skip: the switch and the two second-counts.
    let quick = adw::PreferencesGroup::new();
    quick.set_title("Quick Skip");
    quick.set_description(Some("Buttons either side of the transport that jump within the track — for mixes, live sets and anything long. Playback speed is in the player's menu."));
    let shows = toggle("Music Quick Skip", settings.shows_skip_buttons, {
        let app = app.clone();
        move |on| app.change_player_setting(Change::ShowsSkipButtons(on))
    });
    let skip_label = |v: i64| format!("{v} sec");
    let back = enum_combo(
        "Skip Backwards",
        SKIP_OPTIONS.to_vec(),
        settings.skip_back_seconds,
        skip_label,
        {
            let app = app.clone();
            move |v| app.change_player_setting(Change::SkipBack(v))
        },
    );
    let forward = enum_combo(
        "Skip Forwards",
        SKIP_OPTIONS.to_vec(),
        settings.skip_forward_seconds,
        skip_label,
        {
            let app = app.clone();
            move |v| app.change_player_setting(Change::SkipForward(v))
        },
    );
    back.set_sensitive(settings.shows_skip_buttons);
    forward.set_sensitive(settings.shows_skip_buttons);
    {
        let (back, forward) = (back.clone(), forward.clone());
        shows.connect_active_notify(move |row| {
            back.set_sensitive(row.is_active());
            forward.set_sensitive(row.is_active());
        });
    }
    quick.add(&shows);
    quick.add(&back);
    quick.add(&forward);
    column.append(&quick.upcast::<gtk::Widget>());

    // Home Screen: what it shows is chosen from Home's own menu; here only the reset.
    let home = adw::PreferencesGroup::new();
    home.set_title("Home Screen");
    home.set_description(Some(
        "Choose which shelves Home shows, and in what order \u{2014} from Home's own menu.",
    ));
    let reset = adw::ButtonRow::new();
    reset.set_title("Reset Home Screen");
    reset.set_start_icon_name(Some("edit-undo-symbolic"));
    reset.add_css_class("destructive-action");
    {
        let app = app.clone();
        reset.connect_activated(move |_| app.settings.remove(music_engine::home::LAYOUT_KEY));
    }
    home.add(&reset);
    column.append(&home.upcast::<gtk::Widget>());

    preferences_page("Experience", &column)
}

/// Diagnostics: what the app did and what went wrong, newest first. Request URLs are
/// stripped of their query (where the auth token lives) by the redaction the log already
/// applies.
/// What each kind of owed write is called, as the Swift's diagnostics list it.
fn outbox_kind_label(kind: music_core::outbox::Kind) -> &'static str {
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

/// The equalizer: ten faders, a preamp, presets, save/flat, and the curve in and out.
/// (Swift: `SettingsPages.equalizer`.)
pub fn equalizer(env: &Env) -> Page {
    use music_engine::audio_settings::AudioSettings;
    use music_player::dsp::equalizer::{BAND_COUNT, GAIN_MAX, GAIN_MIN, LABELS};
    let app = env.app.clone();
    let state = app.audio.state();

    // A gain as its box shows it, to the tenth: "0", "+3", "-2.5". (Swift: `gainText`.)
    fn gain_text(gain: f32) -> String {
        let tenths = (gain * 10.0).round() / 10.0;
        if tenths.abs() < 0.05 {
            return "0".into();
        }
        let sign = if tenths > 0.0 { "+" } else { "" };
        if tenths == tenths.round() {
            format!("{sign}{}", tenths as i64)
        } else {
            format!("{sign}{tenths:.1}")
        }
    }
    // A gain typed by hand ("7.8", "+7.8", "-3,9", "5 dB", a typographic minus), to a
    // tenth and kept in range. (Swift: `typedGain`.)
    fn typed_gain(text: &str, low: f32, high: f32) -> Option<f32> {
        let mut cleaned = text
            .to_lowercase()
            .replace("db", "")
            .replace(',', ".")
            .replace('\u{2212}', "-")
            .trim()
            .to_string();
        if cleaned.starts_with('+') {
            cleaned.remove(0);
        }
        let value: f32 = cleaned.parse().ok().filter(|v: &f32| v.is_finite())?;
        Some(((value * 10.0).round() / 10.0).clamp(low, high))
    }
    fn number_box(text: &str) -> gtk::Entry {
        let entry = gtk::Entry::new();
        entry.set_text(text);
        entry.set_width_chars(4);
        entry.set_max_width_chars(4);
        gtk::prelude::EditableExt::set_alignment(&entry, 0.5);
        entry.add_css_class("number-box");
        entry.add_css_class("numeric");
        entry
    }

    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);

    let on_group = adw::PreferencesGroup::new();
    on_group.add(&toggle("Equalizer", state.equalizer, {
        let app = app.clone();
        move |on| AudioSettings::set_equalizer(&app, on)
    }));
    body.append(&on_group);

    let controls = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let faders = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    faders.set_homogeneous(true);
    let mut scales = Vec::new();
    let mut values = Vec::new();
    for index in 0..BAND_COUNT {
        let gain = state.bands.get(index).copied().unwrap_or(0.0);
        let scale = gtk::Scale::with_range(gtk::Orientation::Vertical, GAIN_MIN as f64, GAIN_MAX as f64, 0.5);
        scale.set_value(gain as f64);
        scale.set_inverted(true);
        scale.set_draw_value(false);
        scale.set_has_origin(false);
        scale.set_size_request(-1, 200);
        scale.set_halign(gtk::Align::Center);
        scale.add_mark(0.0, gtk::PositionType::Right, None::<&str>);
        {
            let app = app.clone();
            scale.connect_change_value(move |_, _, value| {
                AudioSettings::set_gain(&app, index, ((value * 2.0).round() / 2.0) as f32);
                glib::Propagation::Proceed
            });
        }
        let click = gtk::GestureClick::new();
        {
            let app = app.clone();
            click.connect_pressed(move |_, presses, _, _| {
                if presses == 2 {
                    AudioSettings::set_gain(&app, index, 0.0);
                }
            });
        }
        scale.add_controller(click);
        let value = number_box(&gain_text(gain));
        value.set_halign(gtk::Align::Center);
        {
            let app = app.clone();
            value.connect_activate(move |entry| {
                if let Some(gain) = typed_gain(&entry.text(), GAIN_MIN, GAIN_MAX) {
                    AudioSettings::set_gain(&app, index, gain);
                }
                entry.set_text(&gain_text(app.audio.state().bands.get(index).copied().unwrap_or(0.0)));
            });
        }
        let band_label = components::label(LABELS.get(index).copied().unwrap_or(""), &["caption", "dim"]);
        band_label.set_xalign(0.5);
        let band = gtk::Box::new(gtk::Orientation::Vertical, 6);
        band.append(&value);
        band.append(&scale);
        band.append(&band_label);
        faders.append(&band);
        scales.push(scale);
        values.push(value);
    }
    controls.append(&faders);

    let preamp_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let preamp = gtk::Scale::with_range(gtk::Orientation::Horizontal, -12.0, 6.0, 0.5);
    preamp.set_hexpand(true);
    preamp.set_draw_value(false);
    preamp.set_value(state.equalizer_preamp as f64);
    {
        let app = app.clone();
        preamp.connect_change_value(move |_, _, value| {
            AudioSettings::set_equalizer_preamp(&app, value as f32);
            glib::Propagation::Proceed
        });
    }
    let preamp_value = number_box(&gain_text(state.equalizer_preamp));
    {
        let app = app.clone();
        preamp_value.connect_activate(move |entry| {
            if let Some(gain) = typed_gain(&entry.text(), -12.0, 6.0) {
                AudioSettings::set_equalizer_preamp(&app, gain);
            }
            entry.set_text(&gain_text(app.audio.state().equalizer_preamp));
        });
    }
    preamp_row.append(&components::label("Preamp", &[]));
    preamp_row.append(&preamp);
    preamp_row.append(&preamp_value);
    preamp_row.append(&components::label("dB", &["dim"]));
    controls.append(&preamp_row);

    // The presets, Save… and Flat.
    let presets = crate::menus::menu_button("view-list-symbolic", &["pill"], "", {
        let app = app.clone();
        move || {
            let state = app.audio.state();
            let options: Vec<(String, String)> = state
                .all_presets()
                .iter()
                .map(|p| (p.name.clone(), p.name.clone()))
                .collect();
            let chooser = app.clone();
            let mut sections = vec![vec![crate::menus::choice(
                "Preset",
                options,
                &state.preset_name,
                move |name| {
                    if let Some(preset) = chooser.audio.state().all_presets().into_iter().find(|p| p.name == name) {
                        AudioSettings::apply(&chooser, &preset);
                    }
                },
            )]];
            if !state.custom_presets.is_empty() {
                let deletes: Vec<crate::menus::Item> = state
                    .custom_presets
                    .iter()
                    .map(|preset| {
                        let (app, name) = (app.clone(), preset.name.clone());
                        crate::menus::Item::Destructive(
                            preset.name.clone(),
                            Rc::new(move || AudioSettings::delete_custom(&app, &name)),
                        )
                    })
                    .collect();
                sections.push(vec![crate::menus::Item::Submenu(
                    "Delete Saved Preset".into(),
                    vec![deletes],
                )]);
            }
            sections
        }
    });
    let preset_content = adw::ButtonContent::new();
    preset_content.set_icon_name("view-list-symbolic");
    preset_content.set_label(&state.preset_name);
    presets.set_child(Some(&preset_content));
    let save = components::button("Save…", &["pill"], {
        let app = app.clone();
        move || {
            let app = app.clone();
            crate::dialogs::prompt("Save Preset", None, "Name", "", "Save", move |name| {
                AudioSettings::save_current(&app, &name)
            });
        }
    });
    let flat = components::button("Flat", &["pill"], {
        let app = app.clone();
        move || AudioSettings::apply(&app, &music_player::presets::flat())
    });
    let preset_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    preset_line.append(&presets);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    preset_line.append(&spacer);
    preset_line.append(&save);
    preset_line.append(&flat);
    controls.append(&preset_line);
    let hint = components::label(
        "Double-click a band to flatten it, or type an exact gain in the box above it (to a tenth of a decibel). A curve that boosts everywhere is better as a lower preamp.",
        &["caption", "dim"],
    );
    hint.set_wrap(true);
    hint.set_xalign(0.0);
    controls.append(&hint);
    body.append(&controls);

    // Import… and Export…, as files.
    let import = components::button("Import…", &["pill"], {
        let (app, env) = (app.clone(), env.clone());
        move || {
            let (app, env) = (app.clone(), env.clone());
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Import an EQ");
            dialog.open(crate::dialogs::window().as_ref(), gtk::gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else { return };
                let Ok((bytes, _)) = file.load_contents(gtk::gio::Cancellable::NONE) else { return };
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if AudioSettings::import_curve(&app, &text, "a file").is_none() {
                    env.toast("No EQ in that file: it takes AutoEQ's FixedBandEQ, ParametricEQ and GraphicEQ files, or ten numbers");
                    return;
                }
                let name = file.basename().map(|b| music_player::import::name_from_file(&b.to_string_lossy())).unwrap_or_default();
                let app = app.clone();
                crate::dialogs::prompt("Save Preset", None, "Name", &name, "Save", move |name| AudioSettings::save_current(&app, &name));
            });
        }
    });
    let export = components::button("Export…", &["pill"], {
        let app = app.clone();
        move || {
            let state = app.audio.state();
            let name = if state.preset_name == music_player::presets::CUSTOM {
                "Equalizer".to_string()
            } else {
                state.preset_name.clone()
            };
            let text = app.audio.curve_text();
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Export the EQ");
            dialog.set_initial_name(Some(&format!("{name} FixedBandEQ.txt")));
            dialog.save(
                crate::dialogs::window().as_ref(),
                gtk::gio::Cancellable::NONE,
                move |result| {
                    if let Ok(path) = result.map(|f| f.path()) {
                        if let Some(path) = path {
                            let _ = std::fs::write(path, &text);
                        }
                    }
                },
            );
        }
    });
    let files = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    files.append(&import);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    files.append(&spacer);
    files.append(&export);
    body.append(&files);
    let about = components::label(
        "Import takes AutoEQ's files (FixedBandEQ, ParametricEQ or GraphicEQ), Equalizer APO's filter lines or ten numbers; Export writes AutoEQ's FixedBandEQ, which reads back in.",
        &["caption", "dim"],
    );
    about.set_wrap(true);
    about.set_xalign(0.0);
    body.append(&about);
    let output_line = components::label("", &["caption", "dim"]);
    output_line.set_wrap(true);
    output_line.set_xalign(0.0);
    body.append(&output_line);

    // Follows the equaliser however it changes: a preset, a drag, the terminal.
    let refresh = {
        let app = app.clone();
        let (controls, preamp, preamp_value, save, flat, export) = (
            controls.clone(),
            preamp.clone(),
            preamp_value.clone(),
            save.clone(),
            flat.clone(),
            export.clone(),
        );
        move || {
            let state = app.audio.state();
            for index in 0..BAND_COUNT {
                let gain = state.bands.get(index).copied().unwrap_or(0.0);
                if (scales[index].value() - gain as f64).abs() > 0.01 {
                    scales[index].set_value(gain as f64);
                }
                if !values[index].has_focus() {
                    values[index].set_text(&gain_text(gain));
                }
                if gain.abs() >= 0.05 {
                    values[index].add_css_class("accent");
                } else {
                    values[index].remove_css_class("accent");
                }
            }
            if (preamp.value() - state.equalizer_preamp as f64).abs() > 0.01 {
                preamp.set_value(state.equalizer_preamp as f64);
            }
            if !preamp_value.has_focus() {
                preamp_value.set_text(&gain_text(state.equalizer_preamp));
            }
            preset_content.set_label(&state.preset_name);
            controls.set_sensitive(state.equalizer);
            controls.set_opacity(if state.equalizer { 1.0 } else { 0.4 });
            save.set_sensitive(!state.is_flat());
            flat.set_sensitive(!state.is_flat());
            export.set_sensitive(state.equalizer);
            match &state.output {
                Some(output) => {
                    let others: Vec<String> = app
                        .audio
                        .profiles()
                        .iter()
                        .filter(|p| p.name != output.name)
                        .map(|p| {
                            format!(
                                "{}: {}",
                                p.name,
                                if p.curve.is_on {
                                    p.curve.preset_name.clone()
                                } else {
                                    "off".into()
                                }
                            )
                        })
                        .collect();
                    let mut text = format!(
                        "For {}: each output keeps its own EQ, switched to when the sound moves to it.",
                        output.name
                    );
                    if !others.is_empty() {
                        text += &format!(" Others: {}.", others.join(", "));
                    }
                    output_line.set_text(&text);
                }
                None => output_line.set_text(""),
            }
        }
    };
    refresh();
    let weak = body.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
        let Some(body) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if body.is_mapped() {
            refresh();
        }
        glib::ControlFlow::Continue
    });

    page::make(
        "Equalizer",
        &body,
        PageOptions {
            clamp: Some(720),
            ..Default::default()
        },
    )
}

/// The status rows: Analysed / Now / Model, or the not-connected row.
fn status_rows(app: &std::sync::Arc<music_engine::app::App>) -> gtk::Widget {
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    match app.sonic.status() {
        None => {
            let row = action_row("Status", app.sonic.last_error().as_deref());
            let value = components::label("Not connected", &["dim"]);
            row.add_suffix(&value);
            rows.append(&row);
        }
        Some(current) => {
            let analysed = action_row("Analysed", None);
            analysed.add_suffix(&components::label(
                &format!("{} of {}", current.analysed, current.tracks),
                &["dim"],
            ));
            rows.append(&analysed);
            if current.analysed < current.tracks {
                let bar = gtk::ProgressBar::new();
                bar.set_fraction(current.analysed as f64 / (current.tracks.max(1)) as f64);
                bar.set_margin_top(12);
                bar.set_margin_bottom(12);
                rows.append(&bar);
            }
            let now = action_row("Now", None);
            now.add_suffix(&components::label(
                if current.analysing {
                    "Analysing new music"
                } else {
                    "Up to date"
                },
                &["dim"],
            ));
            rows.append(&now);
            let model = action_row("Model", None);
            model.add_suffix(&components::label(&current.model, &["dim"]));
            rows.append(&model);
        }
    }
    rows.upcast()
}
