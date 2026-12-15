//! Settings: the library switch, then a page for each area -- the phone's `SettingsView`
//! and its children, as libadwaita preference pages. (Swift: `SettingsPages`.)

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::components;
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions};

mod diagnostics;
mod equalizer;
mod experience;
mod offline;
mod playback;
mod streaming;
pub use diagnostics::*;
pub use equalizer::*;
pub use experience::*;
pub use offline::*;
pub use playback::*;
pub use streaming::*;

/// The sizes offered; 0 is off. Matches rs-extras' `CHOICES`.
const MOST_PLAYED_CHOICES: [i64; 5] = [0, 100, 300, 500, 1_000];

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
            let client = app.tasks_client();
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
        "Applies to everything: Home, Made for You, the library, playlists, search, stats and Recap.",
    ));
    let scope_row = adw::ComboRow::new();
    scope_row.set_title("Show");
    library.add(&scope_row);
    let refresh_scope: Rc<dyn Fn()> = {
        let (app, scope_row) = (app.clone(), scope_row.clone());
        Rc::new(move || {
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
                Some(status) if status.analysed < status.tracks => {
                    format!("{} of {}", status.analysed, status.tracks)
                }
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
                // The whole application, not the engine alone: the new build starts only
                // once this process has gone.
                Ok(()) if env.quit_app() => {
                    app.diagnostics.record("app", "update: reopening on the new build");
                }
                Ok(()) => {
                    app.diagnostics
                        .record("app", "update: couldn't reopen: this window cannot end the app");
                    refresh();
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
