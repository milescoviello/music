use std::sync::Arc;

use serde_json::{Value, json};

use crate::app::App;
use crate::audio_settings::AudioSettings;
use crate::home::{HomeHub, HomeLayout};
use crate::local::{Route, action, action_asked, action_confirmed, done, failed};
use crate::playlist_sync::PlaylistSync;

mod table;

use table::{Setting, number, settings};

const PAGES: [(&str, &str); 10] = [
    ("playback", "Playback"),
    ("equalizer", "Equalizer"),
    ("streaming", "Streaming & Caching"),
    ("offline", "Offline & Library"),
    ("experience", "Experience"),
    ("home", "Home Screen"),
    ("sonic", "Sonic Analysis"),
    ("remote", "Devices & Remote Control"),
    ("api", "Server API"),
    ("diagnostics", "Diagnostics"),
];

fn rows(app: &Arc<App>, settings: &[Setting]) -> Vec<Value> {
    let mut sections: Vec<Value> = Vec::new();
    for setting in settings {
        let mut item = json!({ "type": setting.kind, "key": setting.key, "value": (setting.read)(app) });
        if setting.kind == "choice" {
            item["choices"] = json!(
                setting
                    .choices
                    .iter()
                    .map(|(label, value)| json!({ "label": label, "value": value }))
                    .collect::<Vec<_>>()
            );
        }
        if let Some((min, max, step)) = setting.range {
            item["min"] = json!(min);
            item["max"] = json!(max);
            item["step"] = json!(step);
        }
        let row = json!({ "title": setting.title, "subtitle": setting.subtitle, "setting": item });
        match sections.last_mut() {
            Some(last) if last["title"] == json!(setting.group) => last["rows"].as_array_mut().unwrap().push(row),
            _ => sections.push(json!({ "title": setting.group, "style": "form", "rows": [row] })),
        }
    }
    sections
}

fn page(route: &str, title: &str) -> Value {
    json!({ "route": route, "title": title, "actions": [], "sections": [] })
}

pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    let route = Route::new(route_text);
    match route.head() {
        "settings" => {}
        "signin" => return Some(sign_in_page(app)),
        _ => return None,
    }
    let which = route.part(1).unwrap_or("");
    Some(match which {
        "" => root(app),
        "home" => home_layout(app),
        "sonic" => sonic(app).await,
        "remote" => {
            let mut p = page("settings/remote", "Devices & Remote Control");
            let own: Vec<Setting> = settings(app).into_iter().filter(|s| s.page == "remote").collect();
            let mut sections = rows(app, &own);
            if let Some(devices) = crate::local_more::devices() {
                sections.extend(devices.remote_sections());
            }
            p["sections"] = json!(sections);
            p
        }
        "api" => match crate::local_more::devices() {
            Some(devices) => devices.api_page().await,
            None => page("settings/api", "Server API"),
        },
        "diagnostics" => diagnostics(app),
        _ => {
            let title = PAGES
                .iter()
                .find(|(k, _)| *k == which)
                .map(|(_, t)| *t)
                .unwrap_or("Settings");
            let mut p = page(&route.text(), title);
            let own: Vec<Setting> = settings(app).into_iter().filter(|s| s.page == which).collect();
            let mut sections = rows(app, &own);
            match which {
                "equalizer" => {
                    let state = app.audio.state();
                    let mut actions = vec![
                        action("Flat", "eqFlat", json!({})),
                        action_asked("Save Preset", "eqSave", json!({}), "text", "Name"),
                        action_asked(
                            "Import an EQ",
                            "eqImport",
                            json!({}),
                            "path",
                            "An EQ file (AutoEQ's FixedBandEQ)",
                        ),
                        action_asked(
                            "Export the EQ",
                            "eqExport",
                            json!({ "text": format!("~/{} FixedBandEQ.txt", state.preset_name) }),
                            "path",
                            "Save the curve to",
                        ),
                    ];
                    for preset in &state.custom_presets {
                        actions.push(action_confirmed(
                            &format!("Delete {}", preset.name),
                            "eqDelete",
                            json!({ "name": preset.name }),
                            &format!("Delete {}?", preset.name),
                            true,
                        ));
                    }
                    p["actions"] = json!(actions);
                }
                "streaming" => {
                    let in_use = music_core::grab::bytes(app.stream_cache.total_bytes());
                    sections.push(json!({ "style": "facts", "rows": [
                        { "title": "In Use", "detail": in_use },
                    ]}));
                    p["actions"] = json!([action_confirmed(
                        "Delete Caches",
                        "deleteCaches",
                        json!({}),
                        &format!("Delete {in_use} of cached tracks? Downloads are not affected."),
                        true
                    )]);
                }
                "offline" => {
                    p["actions"] = json!([
                        action("Sync Now", "syncPlaylists", json!({})),
                        action("Rescan Library", "rescanLibrary", json!({}))
                    ]);
                    if let Some(summary) = app.playlist_sync.last_summary() {
                        p["banner"] = json!(summary);
                    }
                }
                _ => {}
            }
            p["sections"] = json!(sections);
            p
        }
    })
}

fn update_text(state: &crate::updater::State) -> String {
    use crate::updater::State;
    match state {
        State::Idle => "Not checked".into(),
        State::Checking => "Checking…".into(),
        State::UpToDate => "Up to date".into(),
        State::Available => "An update is available".into(),
        State::Updating => "Downloading and installing…".into(),
        State::Updated => "Installed. Reopen Music to use it.".into(),
        State::Failed(why) => why.clone(),
    }
}

pub fn version() -> String {
    let stamped = std::env::var("MUSIC_VERSION").unwrap_or_default();
    if stamped.is_empty() {
        "Local build".into()
    } else {
        stamped
    }
}

fn root(app: &Arc<App>) -> Value {
    let mut p = page("settings", "Settings");
    let mut sections = Vec::new();
    if let (Some(base), Some(user)) = (app.base_url(), app.username()) {
        let mut facts = vec![
            json!({ "title": "Address", "detail": base }),
            json!({ "title": "User", "detail": user }),
            json!({ "title": "Status", "detail": if app.is_server_silent() { "Not answering" } else { "Connected" } }),
        ];
        if let Some(waiting) = music_core::outbox::waiting_text(&app.outbox.summary()) {
            facts.push(json!({ "title": "Waiting to sync", "detail": waiting }));
        }
        sections.push(json!({ "title": "Server", "style": "facts", "rows": facts }));
        let mut actions = vec![
            action("Test Connection", "testConnection", json!({})),
            action("Sync Now", "flushOutbox", json!({})),
        ];
        actions.extend(crate::local_pages::scope_actions(app));
        actions.push(action("Check for Updates", "checkUpdates", json!({})));
        actions.push(action_confirmed(
            "Sign Out",
            "signOut",
            json!({}),
            "Sign out? Downloads stay on this computer and play again when you sign back in.",
            true,
        ));
        p["actions"] = json!(actions);
    } else {
        p["actions"] = json!([action("Sign In", "open", json!({ "route": "signin" }))]);
    }
    sections.push(json!({ "rows": PAGES.iter().map(|(key, title)| json!({ "title": title, "open": format!("settings/{key}") })).collect::<Vec<_>>() }));
    sections.push(json!({ "title": "About", "style": "facts", "rows": [
        { "title": "Version", "detail": version() },
        { "title": "This Build", "detail": update_text(&app.updater.state()) },
    ]}));
    p["sections"] = json!(sections);
    p
}

fn home_layout(app: &Arc<App>) -> Value {
    let layout = HomeLayout::load(app);
    let mut p = page("settings/home", "Edit Home");
    p["sections"] = json!([{ "style": "form", "rows": layout.order.iter().map(|hub| json!({
        "title": hub.title(), "setting": { "type": "toggle", "key": format!("home.{}", hub.raw()), "value": layout.is_visible(*hub) },
    })).collect::<Vec<_>>(), "footer": "Shelves with nothing to show stay out of the way on their own." }]);
    let mut actions = Vec::new();
    for (index, hub) in layout.order.iter().enumerate() {
        if index > 0 {
            actions.push(action(
                &format!("Move {} Up", hub.title()),
                "homeMove",
                json!({ "hub": hub.raw(), "by": -1 }),
            ));
        }
        if index + 1 < layout.order.len() {
            actions.push(action(
                &format!("Move {} Down", hub.title()),
                "homeMove",
                json!({ "hub": hub.raw(), "by": 1 }),
            ));
        }
    }
    actions.push(action_confirmed(
        "Reset to Default",
        "homeReset",
        json!({}),
        "Back to the shelves Home starts with?",
        true,
    ));
    p["actions"] = json!(actions);
    p
}

async fn sonic(app: &Arc<App>) -> Value {
    app.sonic.refresh_status(app, false).await;
    let mut p = page("settings/sonic", "Sonic Analysis");
    let mut rows = Vec::new();
    match app.sonic.status() {
        Some(current) => {
            rows.push(
                json!({ "title": "Analysed", "detail": format!("{} of {}", current.analysed, current.tracks),
                              "value": current.analysed as f64 / (current.tracks.max(1)) as f64 }),
            );
            rows.push(json!({ "title": "Now", "detail": if current.analysing { "Analysing new music" } else { "Up to date" } }));
            rows.push(json!({ "title": "Model", "detail": current.model }));
        }
        None => rows.push(
            json!({ "title": "Status", "detail": app.sonic.last_error().unwrap_or_else(|| "Not connected".into()) }),
        ),
    }
    let configuration = app.sonic.configuration();
    p["sections"] = json!([
        { "title": "Status", "style": "facts", "rows": rows },
        { "title": "Service", "style": "form", "rows": [
            { "title": "Address", "setting": { "type": "text", "key": "sonic.address", "value": configuration.base_url.to_string() } },
            { "title": "Token (optional)", "setting": { "type": "secret", "key": "sonic.token", "value": if configuration.token.is_none() { "" } else { "••••" } } },
        ]},
    ]);
    p["actions"] = json!([action("Check Now", "sonicCheck", json!({}))]);
    p
}

fn diagnostics(app: &Arc<App>) -> Value {
    let mut p = page("settings/diagnostics", "Diagnostics");
    p["actions"] = json!([
        action_asked(
            "Send Logs",
            "sendLogs",
            json!({}),
            "text",
            "What went wrong? (optional)"
        ),
        action("Sync Now", "flushOutbox", json!({})),
        action("Rebuild Daily Mixes", "rebuildMixes", json!({})),
        action_confirmed("Clear Log", "clearLog", json!({}), "Clear the log?", true),
    ]);
    let pending = app.outbox.summary();
    let mut pending_rows: Vec<Value> = pending.iter().map(|(kind, count)| json!({ "title": capitalized(serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default().as_str()), "detail": count.to_string() })).collect();
    pending_rows.sort_by(|a, b| a["title"].as_str().cmp(&b["title"].as_str()));
    if pending_rows.is_empty() {
        pending_rows.push(json!({ "title": "Nothing waiting" }));
    }
    let lines = app.diagnostics.recent();
    let log: Vec<Value> = lines
        .iter()
        .take(300)
        .map(|line| json!({ "title": line.message, "subtitle": line.area,
                            "detail": line.time().map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()) }))
        .collect();
    let downloads = app.downloads.lock().unwrap().catalog().entries.len();
    p["sections"] = json!([
        { "title": "Pending", "style": "facts", "rows": pending_rows },
        { "title": "Sync", "style": "facts", "rows": [
            { "title": "Queue Uploaded", "detail": app.queue_sync.last_pushed_at().map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%H:%M").to_string()).unwrap_or_else(|| "Not yet".into()) },
            { "title": "Downloads", "detail": downloads.to_string() },
            { "title": "Daily Mixes", "detail": format!("{} built", app.mixes.mixes().len()) },
        ]},
        { "title": "Log", "rows": log, "footer": if lines.is_empty() { "Nothing logged yet." } else { "Newest first." } },
    ]);
    p
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn sign_in_page(app: &Arc<App>) -> Value {
    let mut p = page("signin", "Sign In");
    p["sections"] = json!([{ "style": "text", "text": "Sign in to your music server: its address (host and port; http:// is assumed unless you type https://), your user name and password." }]);
    p["actions"] = json!([action_asked(
        "Sign In",
        "signIn",
        json!({}),
        "text",
        "address user password"
    )]);
    if let (Some(base), Some(user)) = (app.base_url(), app.username()) {
        p["banner"] = json!(format!("Signed in to {base} as {user}"));
    }
    p
}

fn label_of(app: &Arc<App>, setting: &Setting) -> String {
    let value = (setting.read)(app);
    if setting.kind == "choice" {
        return setting
            .choices
            .iter()
            .find(|(_, v)| *v == value)
            .map(|(l, _)| l.clone())
            .unwrap_or_else(|| value.as_str().unwrap_or("").to_string());
    }
    if let Some(on) = value.as_bool() {
        return if on { "On".into() } else { "Off".into() };
    }
    value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())
}

fn expand(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME")
            .map(|h| format!("{h}/{rest}"))
            .unwrap_or(path.to_string()),
        None => path.to_string(),
    }
}

pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    Some(match name {
        "set" => {
            let Some(key) = ask["key"].as_str() else {
                return Some(failed("Which setting?"));
            };
            let value = if ask.get("value").is_some() {
                ask["value"].clone()
            } else {
                ask["text"].clone()
            };
            if let Some(raw) = key.strip_prefix("home.") {
                let (Some(hub), Some(on)) = (
                    HomeHub::from_raw(raw),
                    value
                        .as_bool()
                        .or_else(|| value.as_str().map(|s| s == "true" || s == "on")),
                ) else {
                    return Some(failed("No such shelf"));
                };
                let mut layout = HomeLayout::load(app);
                layout.set_visible(on, hub);
                layout.save(app);
                return Some(done(&format!(
                    "{}: {}",
                    hub.title(),
                    if on { "shown" } else { "hidden" }
                )));
            }
            if key == "sonic.address" || key == "sonic.token" {
                let mut configuration = app.sonic.configuration();
                if key == "sonic.address" {
                    let Some(text) = value.as_str() else {
                        return Some(failed("That address is not valid."));
                    };
                    let full = if text.contains("://") {
                        text.to_string()
                    } else {
                        format!("http://{text}")
                    };
                    let Ok(url) = url::Url::parse(&full) else {
                        return Some(failed("That address is not valid."));
                    };
                    configuration.base_url = url;
                } else {
                    configuration.token = value.as_str().filter(|t| !t.is_empty()).map(str::to_string);
                }
                app.sonic.set_configuration(app, configuration);
                app.sonic.refresh_status(app, true).await;
                return Some(done("Saved"));
            }
            let all = settings(app);
            let Some(setting) = all.iter().find(|s| s.key == key) else {
                return Some(failed(&format!("No setting called {key}")));
            };
            let mut given = value.clone();
            if setting.kind == "choice"
                && let Some(text) = value.as_str()
            {
                if let Some((_, found)) = setting
                    .choices
                    .iter()
                    .find(|(l, _)| l.to_lowercase() == text.to_lowercase())
                {
                    given = found.clone();
                } else if let Ok(index) = text.parse::<u64>() {
                    given = json!(index);
                }
            }
            if setting.kind == "toggle"
                && let Some(text) = value.as_str()
            {
                given = json!(matches!(text.to_lowercase().as_str(), "on" | "true" | "yes" | "1"));
            }
            if setting.kind == "number"
                && let Some(n) = number(&value)
            {
                given = json!(n);
            }
            if !(setting.write)(app, &given) {
                return Some(failed(&format!(
                    "{} can't be {}",
                    setting.title,
                    value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())
                )));
            }
            let fresh = settings(app);
            let label = fresh
                .iter()
                .find(|s| s.key == key)
                .map(|s| label_of(app, s))
                .unwrap_or_default();
            done(&format!("{}: {label}", setting.title))
        }
        "homeMove" => {
            let (Some(hub), Some(by)) = (ask["hub"].as_str().and_then(HomeHub::from_raw), ask["by"].as_i64()) else {
                return Some(failed("No such shelf"));
            };
            let mut layout = HomeLayout::load(app);
            let Some(index) = layout.order.iter().position(|h| *h == hub) else {
                return Some(failed("No such shelf"));
            };
            let target = index as i64 + by;
            if target < 0 || target as usize >= layout.order.len() {
                return Some(json!({ "ok": true }));
            }
            let item = layout.order.remove(index);
            layout.order.insert(target as usize, item);
            layout.save(app);
            json!({ "ok": true })
        }
        "homeReset" => {
            HomeLayout::default().save(app);
            done("Home is back to its default shelves")
        }
        "eqFlat" => {
            AudioSettings::apply(app, &music_player::presets::flat());
            done("Flat")
        }
        "eqSave" => {
            let text = ask["text"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                return Some(failed("A name, please"));
            }
            AudioSettings::save_current(app, &text);
            done(&format!("Saved {text}"))
        }
        "eqDelete" => {
            let Some(name) = ask["name"].as_str() else {
                return Some(failed("No such preset"));
            };
            if !app.audio.state().custom_presets.iter().any(|p| p.name == name) {
                return Some(failed("No such preset"));
            }
            AudioSettings::delete_custom(app, name);
            done(&format!("Deleted {name}"))
        }
        "eqImport" => {
            let path = expand(ask["text"].as_str().unwrap_or(""));
            let Ok(text) = std::fs::read_to_string(&path) else {
                return Some(failed("Couldn't read that file"));
            };
            if AudioSettings::import_curve(app, &text, "a file").is_none() {
                return Some(failed("That isn't an EQ curve"));
            }
            let file = std::path::Path::new(&path)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            AudioSettings::save_current(app, &music_player::import::name_from_file(&file));
            done("Imported")
        }
        "eqExport" => {
            let Some(path) = ask["text"].as_str() else {
                return Some(failed("Where to?"));
            };
            let path = expand(path);
            match std::fs::write(&path, app.audio.curve_text()) {
                Ok(()) => done(&format!("Saved to {path}")),
                Err(_) => failed(&format!("Couldn't write {path}")),
            }
        }
        "deleteCaches" => {
            app.stream_cache.remove_all();
            done("Deleted the caches")
        }
        "syncPlaylists" => {
            PlaylistSync::sync(app).await;
            done(&app.playlist_sync.last_summary().unwrap_or_else(|| "Synced".into()))
        }
        "rescanLibrary" => {
            let client = app.tasks_client();
            match client.start_scan().await {
                Ok(scan) => done(&format!("Scanning: {} tracks", scan.count.unwrap_or(0))),
                Err(_) => done("Asked the server to scan"),
            }
        }
        "sonicCheck" => {
            app.sonic.refresh_status(app, true).await;
            done(&match app.sonic.status() {
                Some(s) => format!("{} of {} analysed", s.analysed, s.tracks),
                None => app.sonic.last_error().unwrap_or_else(|| "Not connected".into()),
            })
        }
        "testConnection" => {
            let client = app.tasks_client();
            match client.ping().await {
                Ok(()) => done("Connected"),
                Err(_) => failed("Can't reach the server"),
            }
        }
        "flushOutbox" => {
            app.flush_outbox();
            done(&music_core::outbox::waiting_text(&app.outbox.summary()).unwrap_or_else(|| "Nothing waiting".into()))
        }
        "checkUpdates" => {
            if app.updater.state() == crate::updater::State::Available {
                app.updater.update(&app.diagnostics).await;
            } else {
                app.updater.check().await;
            }
            done(&update_text(&app.updater.state()))
        }
        "signOut" => {
            app.sign_out();
            json!({ "ok": true, "message": "Signed out", "open": "signin" })
        }
        "signIn" => {
            let text = ask["text"].as_str().unwrap_or("");
            let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
            let address = ask["server"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| words.first().map(|w| w.to_string()).unwrap_or_default());
            let user = ask["user"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| words.get(1).map(|w| w.to_string()).unwrap_or_default());
            let password = ask["password"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| words.get(2..).map(|w| w.join(" ")).unwrap_or_default());
            if address.is_empty() || user.is_empty() || password.is_empty() {
                return Some(failed("The address, your user name and password"));
            }
            let address = if address.contains("://") {
                address
            } else {
                format!("http://{address}")
            };
            match app.sign_in(&address, &user, &password).await {
                Ok(()) => json!({ "ok": true, "message": "Signed in", "open": "home" }),
                Err(why) => failed(&format!("Couldn't sign in: {why}")),
            }
        }
        "forgetPaired" | "makeKey" | "revokeKey" => {
            let Some(devices) = crate::local_more::devices() else {
                return Some(failed("Remote control isn't running"));
            };
            return devices.perform(name.to_string(), ask.clone()).await;
        }
        "sendLogs" => {
            let report = app.log_report(&version(), ask["text"].as_str().unwrap_or(""));
            match app.send_or_keep_logs(&report).await {
                Ok(_) => done("Sent the logs"),
                Err(error) => failed(&format!(
                    "{} Kept it to send when the server can be reached.",
                    music_core::log_report::LogReport::failure(&error)
                )),
            }
        }
        "rebuildMixes" => {
            app.mixes.forget_today();
            crate::daily_mixes::DailyMixes::load(app, app.scope.mix_scope());
            for _ in 0..240 {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if !app.mixes.is_building() {
                    break;
                }
            }
            done(&format!("{} mixes built", app.mixes.mixes().len()))
        }
        "clearLog" => {
            app.diagnostics.clear();
            done("Cleared the log")
        }
        _ => return None,
    })
}
