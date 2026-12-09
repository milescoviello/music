//! Settings → Devices & Remote Control and Settings → Server API. (Swift:
//! `RemoteControlPage` and `ServerApiPage`.)

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_engine::dates::Date;
use music_engine::remote::server::Device;
use music_engine::server_link::{ApiKey, SCOPES, Status};

use crate::components;
use crate::env::Env;
use crate::page::Page;

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    components::label(text, classes)
}

fn action_row(title: &str, subtitle: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if let Some(subtitle) = subtitle.filter(|s| !s.is_empty()) {
        row.set_subtitle(&glib::markup_escape_text(subtitle));
    }
    row
}

fn boxed_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list
}

fn clear(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

/// Every second while `widget` is on screen, and once now.
fn every_second(widget: &impl IsA<gtk::Widget>, tick: impl Fn() + 'static) {
    tick();
    let weak = widget.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        let Some(widget) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if widget.is_mapped() {
            tick();
        }
        glib::ControlFlow::Continue
    });
}

/// "3 days ago", "in 0 seconds": Foundation's `RelativeDateTimeFormatter` with `.full`,
/// the largest whole unit.
pub fn relative(seconds_ago: f64) -> String {
    let ago = seconds_ago.round() as i64;
    if ago <= 0 {
        return "in 0 seconds".into();
    }
    let units: [(i64, &str); 7] = [
        (365 * 86_400, "year"),
        (30 * 86_400, "month"),
        (7 * 86_400, "week"),
        (86_400, "day"),
        (3_600, "hour"),
        (60, "minute"),
        (1, "second"),
    ];
    for (size, name) in units {
        if ago >= size {
            let count = ago / size;
            return format!("{count} {name}{} ago", if count == 1 { "" } else { "s" });
        }
    }
    "in 0 seconds".into()
}

fn device_subtitle(device: &Device) -> String {
    let now = Date::now();
    let paired = format!("Paired {}", relative(now.time_interval_since(device.paired_at)));
    match device.last_seen_at {
        Some(seen) => format!("{paired} · last used {}", relative(now.time_interval_since(seen))),
        None => paired,
    }
}

/// What the settings list says about it. (Swift: `RemoteControlPage.summary`.)
pub fn summary(env: &Env) -> String {
    if !env.app.remote_enabled() {
        return "Off".into();
    }
    let Some(remote) = env.remote.as_ref() else {
        return "On".into();
    };
    if remote.link.status() == Status::Linked {
        let others = remote.link.devices().iter().filter(|d| d.online).count();
        return if others == 1 {
            "Linked · 1 other device".into()
        } else {
            format!("Linked · {others} other devices")
        };
    }
    let listening = remote.listener_count();
    if listening > 0 {
        return if listening == 1 {
            "1 phone connected".into()
        } else {
            format!("{listening} phones connected")
        };
    }
    match remote.devices().len() {
        0 => "On".into(),
        1 => "1 phone paired".into(),
        count => format!("{count} phones paired"),
    }
}

/// Settings → Devices: whether phones may control this computer, what they see it
/// called, and which ones are paired.
pub fn remote_control(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    let group = adw::PreferencesGroup::new();
    group.set_title("Devices");
    group.set_description(Some(
        "Your iPhone and computers signed in to this account work as one: press play on any of them to carry on \
         from the one that was playing (it asks first if one still is), or choose Play On in the player to play on \
         another. Nothing to pair. They find each other on this network, over Tailscale, or through the home server \
         when it answers, and without it too.",
    ));
    let enabled = adw::SwitchRow::new();
    enabled.set_title("Allow Control from Other Devices");
    enabled.set_active(app.remote_enabled());
    let name = adw::EntryRow::new();
    name.set_title("Name");
    name.set_show_apply_button(true);
    name.set_text(
        &env.remote
            .as_ref()
            .map(|r| r.server.name())
            .unwrap_or_else(|| app.device_name()),
    );
    let address = action_row("Address", None);
    let address_value = label("", &["dim"]);
    address_value.set_selectable(true);
    address.add_suffix(&address_value);
    let connected = action_row("Connected Now", None);
    let connected_value = label("", &["dim"]);
    connected.add_suffix(&connected_value);
    group.add(&enabled);
    group.add(&name);
    group.add(&address);
    group.add(&connected);
    column.append(&group);
    column.append(&link_group(env));

    // The pairing link as a QR code, for the iPhone's camera: scanning it pairs the two
    // both ways, with nothing to type.
    let shown: Rc<RefCell<Option<(String, qrcode::QrCode)>>> = Rc::new(RefCell::new(None));
    let area = gtk::DrawingArea::new();
    area.set_content_width(232);
    area.set_content_height(232);
    area.set_halign(gtk::Align::Center);
    area.set_margin_top(12);
    area.set_margin_bottom(12);
    {
        let shown = shown.clone();
        area.set_draw_func(move |_, cairo, width, height| {
            let shown = shown.borrow();
            let Some((_, code)) = shown.as_ref() else {
                return;
            };
            let size = code.width();
            let colors = code.to_colors();
            // White behind, with the four-module margin the standard asks for.
            let modules = (size + 8) as f64;
            let scale = (width.min(height) as f64 / modules).floor();
            let side = scale * modules;
            let left = ((width as f64 - side) / 2.0).floor();
            let top = ((height as f64 - side) / 2.0).floor();
            cairo.set_source_rgb(1.0, 1.0, 1.0);
            cairo.rectangle(left, top, side, side);
            let _ = cairo.fill();
            cairo.set_source_rgb(0.0, 0.0, 0.0);
            for y in 0..size {
                for x in 0..size {
                    if colors[y * size + x] == qrcode::Color::Dark {
                        cairo.rectangle(
                            left + (x + 4) as f64 * scale,
                            top + (y + 4) as f64 * scale,
                            scale,
                            scale,
                        );
                    }
                }
            }
            let _ = cairo.fill();
        });
    }
    let caption = label("", &["dim", "caption"]);
    caption.set_xalign(0.5);
    caption.set_wrap(true);
    let qr = adw::PreferencesGroup::new();
    qr.set_title("Pair Someone Else's iPhone");
    qr.set_description(Some(
        "Only for an iPhone signed in to another account: point its camera at this code and tap the link it shows. \
         That pairs them both ways at once.",
    ));
    qr.add(&area);
    qr.add(&caption);
    column.append(&qr);

    let paired = adw::PreferencesGroup::new();
    paired.set_title("Paired Devices");
    paired.set_description(Some(
        "Devices paired with a code, from before, or signed in as someone else. A device forgotten here has to pair again.",
    ));
    let list = boxed_list();
    paired.add(&list);
    column.append(&paired);

    // What changes while the page is up, read again each second (Swift observes it).
    let listed: Rc<RefCell<Option<Vec<(String, String)>>>> = Rc::new(RefCell::new(None));
    let refresh: Rc<dyn Fn()> = {
        let (env, name, address_value, connected_value) = (
            env.clone(),
            name.clone(),
            address_value.clone(),
            connected_value.clone(),
        );
        let (area, caption, list, shown, listed) = (
            area.clone(),
            caption.clone(),
            list.clone(),
            shown.clone(),
            listed.clone(),
        );
        Rc::new(move || {
            let on = env.app.remote_enabled();
            name.set_sensitive(on);
            let remote = env.remote.as_ref();
            let port = remote.and_then(|r| r.port());
            address_value.set_text(&match port {
                None => (if on { "Not listening" } else { "Off" }).to_string(),
                Some(port) => {
                    let addresses = crate::remote::local_addresses();
                    if addresses.is_empty() {
                        format!("Port {port}")
                    } else {
                        addresses
                            .iter()
                            .map(|a| format!("{a}:{port}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                }
            });
            let count = remote.map(|r| r.listener_count()).unwrap_or(0);
            connected_value.set_text(&match count {
                0 => "None".to_string(),
                1 => "1 phone".to_string(),
                n => format!("{n} phones"),
            });
            // Again after each pairing, which uses the code up.
            let link = remote.and_then(|r| r.pairing_link());
            let url = link.map(|l| l.url());
            let same = shown.borrow().as_ref().map(|(kept, _)| Some(kept.clone())) == Some(url.clone());
            if !same || (url.is_none() && shown.borrow().is_some()) {
                *shown.borrow_mut() = url.as_ref().and_then(|url| {
                    qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::L)
                        .ok()
                        .map(|code| (url.clone(), code))
                });
                area.queue_draw();
            }
            caption.set_text(if url.is_none() {
                "Turn on Allow Control from Other Devices to pair."
            } else {
                "The code works for ten minutes. Come back to this page for a new one."
            });
            // The paired devices, redrawn only when they change.
            let devices = remote.map(|r| r.devices()).unwrap_or_default();
            let marks: Vec<(String, String)> = devices.iter().map(|d| (d.name.clone(), device_subtitle(d))).collect();
            if listed.borrow().as_ref() != Some(&marks) {
                *listed.borrow_mut() = Some(marks);
                clear(&list);
                if devices.is_empty() {
                    // A row rather than the list's placeholder.
                    list.append(&action_row("None", Some("Your own devices need no pairing.")));
                }
                for device in devices {
                    let row = action_row(&device.name, Some(&device_subtitle(&device)));
                    let forget = gtk::Button::with_label("Forget");
                    forget.add_css_class("flat");
                    forget.set_valign(gtk::Align::Center);
                    let env = env.clone();
                    forget.connect_clicked(move |_| {
                        if let Some(remote) = env.remote.as_ref() {
                            remote.forget(&device);
                        }
                    });
                    row.add_suffix(&forget);
                    list.append(&row);
                }
            }
        })
    };
    {
        let (env, refresh) = (env.clone(), refresh.clone());
        enabled.connect_active_notify(move |row| {
            if let Some(remote) = env.remote.as_ref() {
                remote.set_enabled(row.is_active());
            } else {
                env.app.settings.set("remote.enabled", row.is_active());
            }
            refresh();
        });
    }
    {
        let env = env.clone();
        name.connect_apply(move |row| {
            let trimmed: String = row.text().trim().chars().take(60).collect();
            if trimmed.is_empty() {
                return;
            }
            match env.remote.as_ref() {
                Some(remote) => remote.set_name(&trimmed),
                None => env.app.settings.set("remote.name", trimmed),
            }
        });
    }
    let tick = refresh.clone();
    every_second(&group, move || tick());

    super::settings::preferences_page("Devices", &column)
}

/// The home server: whether this computer is linked to it, and every device it knows.
fn link_group(env: &Env) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.set_title("Through the Home Server");
    group.set_description(Some(
        "Linked to the music server's companion service, this computer can be reached from any network that reaches \
         home, and integrations (Home Assistant, Shortcuts, Claude) can see and control what plays here.",
    ));
    let status = action_row("Home Server", None);
    let status_value = label("", &["dim"]);
    status.add_suffix(&status_value);
    let list = boxed_list();
    group.add(&status);
    group.add(&list);
    let listed: Rc<RefCell<Option<Vec<String>>>> = Rc::new(RefCell::new(None));
    let env = env.clone();
    every_second(&group, move || {
        let Some(remote) = env.remote.as_ref() else {
            return;
        };
        status_value.set_text(&match remote.link.status() {
            Status::Off => "Off".to_string(),
            Status::Linking => "Linking…".to_string(),
            Status::Linked => "Linked".to_string(),
            Status::Unavailable(why) => why,
        });
        let devices = remote.link.devices();
        let lines: Vec<String> = devices
            .iter()
            .map(|device| {
                let mut bits = vec![if device.online {
                    "linked now".to_string()
                } else {
                    "not linked".to_string()
                }];
                if device.playing == Some(true) {
                    bits.push("playing".into());
                }
                if let Some(kind) = &device.kind {
                    let kind = match kind.as_str() {
                        "ios" => "iPhone".to_string(),
                        "linux" => "computer".to_string(),
                        other => other.to_string(),
                    };
                    bits.insert(0, kind);
                }
                format!("{}\n{}", device.name, bits.join(" · "))
            })
            .collect();
        if listed.borrow().as_ref() == Some(&lines) {
            return;
        }
        *listed.borrow_mut() = Some(lines.clone());
        clear(&list);
        if lines.is_empty() {
            list.append(&action_row(
                "No other devices yet",
                Some("Each one appears once its app has linked."),
            ));
        }
        for line in lines {
            let (title, subtitle) = line.split_once('\n').unwrap_or((line.as_str(), ""));
            list.append(&action_row(title, Some(subtitle)));
        }
    });
    group
}

/// What the settings list says about the Server API. (Swift: `ServerApiPage.summary`.)
pub fn server_api_summary(env: &Env) -> String {
    let Some(remote) = env.remote.as_ref() else {
        return "Off".into();
    };
    match remote.link.status() {
        Status::Linked => {
            if remote.link.is_admin() {
                "Linked".into()
            } else {
                "Linked, can't make keys".into()
            }
        }
        Status::Linking => "Linking…".into(),
        Status::Off => "Off".into(),
        Status::Unavailable(_) => "Unavailable".into(),
    }
}

fn explain(scope: &str) -> &'static str {
    match scope {
        "read" => "See the library, devices, history and stats",
        "play" => "Control playback on your devices",
        "library" => "Likes, ratings and playlists",
        "get" => "Get music from Soulseek, find lyrics",
        _ => "Everything, deleting included",
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

struct KeysState {
    keys: Vec<ApiKey>,
    problem: Option<String>,
}

/// Settings → Server API: the home server's music API, under keys. This computer's own
/// key (from its sign-in) makes the others: one per integration, each with only the
/// powers it needs. Shown once when made; revoked here or on the server's /admin page.
pub fn server_api(env: &Env) -> Page {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let state = Rc::new(RefCell::new(KeysState {
        keys: Vec::new(),
        problem: None,
    }));
    let list = boxed_list();
    let problem = label("", &["caption", "error"]);
    problem.set_wrap(true);
    problem.set_xalign(0.0);
    problem.set_visible(false);

    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let reload: Rc<dyn Fn()> = {
        let (env, state, fill) = (env.clone(), state.clone(), fill.clone());
        Rc::new(move || {
            let Some(remote) = env.remote.as_ref() else {
                return;
            };
            let link = remote.link.clone();
            let (state, fill) = (state.clone(), fill.clone());
            env.load(async move { link.keys().await.map_err(|e| e.0) }, move |result| {
                match result {
                    Ok(keys) => {
                        state.borrow_mut().keys = keys;
                        state.borrow_mut().problem = None;
                    }
                    Err(why) => state.borrow_mut().problem = Some(why),
                }
                if let Some(fill) = fill.borrow().as_ref() {
                    fill();
                }
            });
        })
    };
    {
        let (env, state, list, problem, reload) = (
            env.clone(),
            state.clone(),
            list.clone(),
            problem.clone(),
            reload.clone(),
        );
        *fill.borrow_mut() = Some(Rc::new(move || {
            clear(&list);
            let state_now = state.borrow();
            problem.set_text(state_now.problem.as_deref().unwrap_or(""));
            problem.set_visible(state_now.problem.is_some());
            if state_now.keys.is_empty() && state_now.problem.is_none() {
                list.append(&action_row("No keys yet", None));
            }
            let me = env.remote.as_ref().map(|r| r.server.id.clone());
            let now = Date::now().unix();
            for key in &state_now.keys {
                let used = key
                    .last_used
                    .map(|at| format!("used {}", relative(now - at)))
                    .unwrap_or_else(|| "never used".into());
                let row = action_row(&key.name, Some(&format!("{} · {used}", key.scopes.join(", "))));
                if key.device.is_some() && key.device == me {
                    row.add_suffix(&label("This computer", &["dim"]));
                } else {
                    let revoke = gtk::Button::with_label("Revoke");
                    revoke.add_css_class("flat");
                    revoke.set_valign(gtk::Align::Center);
                    let (env, key, state, reload) = (env.clone(), key.clone(), state.clone(), reload.clone());
                    revoke.connect_clicked(move |_| {
                        let (env, key, state, reload) = (env.clone(), key.clone(), state.clone(), reload.clone());
                        crate::dialogs::alert(
                            &format!("Revoke \u{201c}{}\u{201d}?", key.name),
                            Some("Anything using it stops working."),
                            &[
                                ("cancel", "Cancel", adw::ResponseAppearance::Default),
                                ("revoke", "Revoke", adw::ResponseAppearance::Destructive),
                            ],
                            None,
                            None,
                            move |response| {
                                if response != "revoke" {
                                    return;
                                }
                                let Some(remote) = env.remote.as_ref() else {
                                    return;
                                };
                                let link = remote.link.clone();
                                let id = key.id.clone();
                                let (state, reload) = (state.clone(), reload.clone());
                                env.load(
                                    async move { link.revoke_key(&id).await.map_err(|e| e.0) },
                                    move |result| {
                                        if let Err(why) = result {
                                            state.borrow_mut().problem = Some(why);
                                        }
                                        reload();
                                    },
                                );
                            },
                        );
                    });
                    row.add_suffix(&revoke);
                }
                list.append(&row);
            }
        }));
    }

    let status = action_row("Server", None);
    let status_value = label("", &["dim"]);
    status_value.set_selectable(true);
    status.add_suffix(&status_value);
    {
        let env = env.clone();
        let status_value = status_value.clone();
        every_second(&status, move || {
            let Some(remote) = env.remote.as_ref() else {
                return;
            };
            status_value.set_text(&match remote.link.status() {
                Status::Linked => remote
                    .link
                    .base()
                    .map(|b| b.to_string())
                    .unwrap_or_else(|| "Linked".into()),
                Status::Linking => "Linking…".into(),
                Status::Off => "Not linked".into(),
                Status::Unavailable(why) => why,
            });
        });
    }
    let open = |title: &str, path: &'static str| {
        let row = action_row(title, None);
        row.set_activatable(true);
        row.add_suffix(&components::chevron());
        let env = env.clone();
        row.connect_activated(move |_| {
            let Some(base) = env.remote.as_ref().and_then(|r| r.link.base()) else {
                return;
            };
            let url = format!("{}/{path}", base.as_str().trim_end_matches('/'));
            let _ = gtk::gio::AppInfo::launch_default_for_uri(&url, None::<&gtk::gio::AppLaunchContext>);
        });
        row
    };
    let api = adw::PreferencesGroup::new();
    api.set_title("Music API");
    api.set_description(Some(
        "One address for everything that wants your music: Home Assistant, Shortcuts, scripts, bots, and Claude. \
         Home network and Tailscale only. The full reference is the server's /docs page; keys and webhooks are on \
         its /admin page too.",
    ));
    api.add(&status);
    api.add(&open("Open the Admin Page", "admin"));
    api.add(&open("Open the API Reference", "docs"));
    column.append(&api);

    let keys = adw::PreferencesGroup::new();
    keys.set_title("Keys");
    keys.add(&list);
    keys.add(&problem);
    column.append(&keys);

    // Making one.
    let name = adw::EntryRow::new();
    name.set_title("What It's For");
    let chosen: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec!["read".to_string()]));
    let make_group = adw::PreferencesGroup::new();
    make_group.set_title("Make a Key");
    make_group.set_description(Some("Only the powers it needs. Read comes with any of them."));
    make_group.add(&name);
    for scope in SCOPES {
        let row = adw::SwitchRow::new();
        row.set_title(&capitalized(scope));
        row.set_subtitle(explain(scope));
        row.set_active(scope == "read");
        let chosen = chosen.clone();
        row.connect_active_notify(move |row| {
            let mut chosen = chosen.borrow_mut();
            chosen.retain(|s| s != scope);
            if row.is_active() {
                chosen.push(scope.to_string());
            }
        });
        make_group.add(&row);
    }
    let make = gtk::Button::with_label("Make Key");
    make.add_css_class("suggested-action");
    make.add_css_class("pill");
    make.set_halign(gtk::Align::Start);
    make.set_margin_top(12);
    {
        let (env, name, chosen, state, fill, reload, list) = (
            env.clone(),
            name.clone(),
            chosen.clone(),
            state.clone(),
            fill.clone(),
            reload.clone(),
            list.clone(),
        );
        make.connect_clicked(move |_| {
            let title = name.text().trim().to_string();
            if title.is_empty() {
                state.borrow_mut().problem = Some("Name the key first: what it's for.".into());
                if let Some(fill) = fill.borrow().as_ref() {
                    fill();
                }
                return;
            }
            let Some(remote) = env.remote.as_ref() else {
                return;
            };
            let link = remote.link.clone();
            let scopes = chosen.borrow().clone();
            let (name, state, reload, list) = (name.clone(), state.clone(), reload.clone(), list.clone());
            env.load(
                async move { link.make_key(&title, &scopes).await.map_err(|e| e.0) },
                move |result| {
                    match result {
                        Ok((key, token)) => {
                            show_token(&token, &key.name, &list);
                            name.set_text("");
                        }
                        Err(why) => state.borrow_mut().problem = Some(why),
                    }
                    reload();
                },
            );
        });
    }
    make_group.add(&make);
    column.append(&make_group);

    let mcp = adw::PreferencesGroup::new();
    mcp.set_title("Claude and Hermes");
    mcp.set_description(Some(
        "The server is an MCP server at /mcp. Make a key named for it (Admin: it asks you before deleting anything), \
         then in Claude Code: claude mcp add --transport http music <server>/mcp --header \"Authorization: Bearer <key>\".",
    ));
    let copy = action_row("Copy the MCP Address", None);
    copy.set_activatable(true);
    copy.add_suffix(&components::chevron());
    {
        let env = env.clone();
        copy.connect_activated(move |row| {
            let Some(base) = env.remote.as_ref().and_then(|r| r.link.base()) else {
                return;
            };
            row.clipboard()
                .set_text(&format!("{}/mcp", base.as_str().trim_end_matches('/')));
        });
    }
    mcp.add(&copy);
    column.append(&mcp);

    reload();
    super::settings::preferences_page("Server API", &column)
}

fn show_token(token: &str, name: &str, over: &gtk::ListBox) {
    let field = label(token, &["monospace"]);
    field.set_selectable(true);
    field.set_wrap(true);
    field.set_wrap_mode(gtk::pango::WrapMode::Char);
    let (token, over) = (token.to_string(), over.clone());
    crate::dialogs::alert(
        &format!("Key for \u{201c}{name}\u{201d}"),
        Some("Copy it now: it isn't shown again."),
        &[
            ("cancel", "Done", adw::ResponseAppearance::Default),
            ("copy", "Copy", adw::ResponseAppearance::Suggested),
        ],
        Some("copy"),
        Some(field.upcast_ref()),
        move |response| {
            if response == "copy" {
                over.clipboard().set_text(&token);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::relative;

    #[test]
    fn relative_times_read_as_foundation_writes_them() {
        assert_eq!(relative(0.0), "in 0 seconds");
        assert_eq!(relative(1.0), "1 second ago");
        assert_eq!(relative(125.0), "2 minutes ago");
        assert_eq!(relative(3_600.0), "1 hour ago");
        assert_eq!(relative(3.0 * 86_400.0), "3 days ago");
        assert_eq!(relative(15.0 * 86_400.0), "2 weeks ago");
        assert_eq!(relative(400.0 * 86_400.0), "1 year ago");
    }
}
