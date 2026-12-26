use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::grab::{FolderState, SlskdMonitor};

use super::{folder_icon, import_icon, line, monitor_icon, now};
use crate::components;
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions, status};

pub fn soulseek_page(env: &Env) -> Page {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    {
        let m = &content;
        m.set_margin_start(12);
        m.set_margin_end(12);
        m.set_margin_top(18);
        m.set_margin_bottom(18);
    }
    // Both kept across the rebuild every few seconds brings.
    let expanded: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));
    let scroll = Rc::new(Cell::new(0.0));
    let fill: Rc<dyn Fn()> = {
        let (env, content, expanded) = (env.clone(), content.clone(), expanded.clone());
        Rc::new(move || {
            while let Some(c) = content.first_child() {
                content.remove(&c);
            }
            let view = env.app.grab.view();
            match view.monitor {
                Some(monitor) => {
                    let now = now();
                    status_section(&monitor, view.monitor_failed, &content);
                    downloads_section(&env, &monitor, &content, &expanded, now);
                    imports_section(&env, &monitor, &content, now);
                }
                None => {
                    if view.monitor_failed {
                        content.append(&status("network-offline-symbolic", "Can\u{2019}t Reach the Server", Some("The request service on the server isn't answering, so there's nothing to show about Soulseek.")));
                    } else {
                        let spinner = components::spinner(32);
                        spinner.set_margin_top(48);
                        spinner.set_margin_bottom(48);
                        content.append(&spinner);
                    }
                }
            }
        })
    };
    fill();
    let page = page::make(
        "Soulseek",
        &content,
        PageOptions {
            tag: Some("soulseek".into()),
            ..Default::default()
        },
    );
    if let Some(scroller) = &page.scroller {
        let adjustment = scroller.vadjustment();
        let scroll2 = scroll.clone();
        adjustment.connect_value_changed(move |a| scroll2.set(a.value()));
        let (f, last, scroll) = (fill.clone(), Rc::new(Cell::new(u64::MAX)), scroll.clone());
        let adjustment = adjustment.clone();
        env.hub.watch(&content, move |_, hub| {
            if last.replace(hub.requests) != hub.requests {
                f();
                let at = scroll.get();
                if at > 0.0 {
                    let adjustment = adjustment.clone();
                    glib::idle_add_local_once(move || adjustment.set_value(at));
                }
            }
        });
    }
    let app = env.app.clone();
    content.connect_map(move |_| app.grab.begin_monitoring(&app));
    let app = env.app.clone();
    content.connect_unmap(move |_| app.grab.end_monitoring());
    page
}

fn status_section(monitor: &SlskdMonitor, failed: bool, content: &gtk::Box) {
    let group = adw::PreferencesGroup::new();
    group.set_title("Soulseek");
    let status = &monitor.slskd;
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = monitor_icon(Some(monitor), failed);
    icon.set_valign(gtk::Align::Start);
    icon.set_margin_top(4);
    row.append(&icon);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.append(&components::label(&status.headline(), &["card-title"]));
    if let Some(text) = status.connection_line().filter(|text| !text.is_empty()) {
        let mut classes = vec!["caption"];
        if status.reachable {
            classes.push("dim");
        } else {
            classes.push("error");
        }
        column.append(&line(&text, &classes));
    }
    if failed {
        column.append(&line(
            "The last look didn't get an answer; this is from before.",
            &["caption", "warning"],
        ));
    }
    row.append(&column);
    group.add(&row);
    if let Some(sharing) = status.sharing_line() {
        group.add(&labeled("Sharing", &sharing));
    }
    if let Some(uploads) = status.uploads_line() {
        group.add(&labeled("Uploads", &uploads));
    }
    let jobs = if monitor.running == 0 {
        "No job running".to_string()
    } else if monitor.running == 1 {
        "1 job following its downloads".to_string()
    } else {
        format!("{} jobs following their downloads", monitor.running)
    };
    group.add(&labeled("Getting Music", &jobs));
    if let Some(version) = &status.version {
        let value = if status.update_available == Some(true) {
            format!("{version} \u{00B7} update available")
        } else {
            version.clone()
        };
        group.add(&labeled("slskd", &value));
    }
    content.append(&group);
}

fn labeled(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.set_subtitle(value);
    row
}

fn downloads_section(
    env: &Env,
    monitor: &SlskdMonitor,
    content: &gtk::Box,
    expanded: &Rc<RefCell<HashSet<String>>>,
    now: f64,
) {
    let group = adw::PreferencesGroup::new();
    group.set_title("Downloads");
    group.set_description(Some(
        "Under way first, then the last week's, newest first. Tap one for its files.",
    ));
    if monitor.downloads.folders.is_empty() {
        let empty = line("Nothing downloaded this week.", &["caption", "dim"]);
        empty.set_margin_top(6);
        empty.set_margin_bottom(6);
        empty.set_margin_start(12);
        empty.set_margin_end(12);
        group.add(&empty);
        content.append(&group);
        return;
    }
    for folder in &monitor.downloads.folders {
        let row = adw::ExpanderRow::new();
        row.set_title(&glib::markup_escape_text(&folder.folder));
        let mut subtitle = folder.detail_line(now);
        let source = folder.source_line();
        if !source.is_empty() {
            subtitle.push('\n');
            subtitle.push_str(&source);
        }
        row.set_subtitle(&glib::markup_escape_text(&subtitle));
        row.set_subtitle_lines(2);
        row.add_prefix(&folder_icon(folder.state));
        row.set_expanded(expanded.borrow().contains(&folder.id));
        let (expanded, id) = (expanded.clone(), folder.id.clone());
        row.connect_notify_local(Some("expanded"), move |row, _| {
            if row.is_expanded() {
                expanded.borrow_mut().insert(id.clone());
            } else {
                expanded.borrow_mut().remove(&id);
            }
        });
        if folder.state == FolderState::Downloading {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(folder.fraction());
            bar.set_size_request(120, 6);
            bar.set_valign(gtk::Align::Center);
            row.add_suffix(&bar);
        }
        for file in &folder.items {
            let file_row = adw::ActionRow::new();
            file_row.set_title(&glib::markup_escape_text(&file.name));
            file_row.set_subtitle(&glib::markup_escape_text(&file.state_line()));
            file_row.set_subtitle_lines(2);
            if file.did_fail() {
                file_row.add_css_class("error");
            }
            row.add_row(&file_row);
        }
        if let Some(id) = folder.job.as_deref().and_then(request_id) {
            let open = adw::ActionRow::new();
            open.set_title("Open the Request");
            open.set_activatable(true);
            let (e, rid) = (env.clone(), id);
            open.connect_activated(move |_| e.open(Destination::GrabRequest(rid.clone())));
            row.add_row(&open);
        }
        group.add(&row);
    }
    content.append(&group);
}

fn imports_section(env: &Env, monitor: &SlskdMonitor, content: &gtk::Box, now: f64) {
    let group = adw::PreferencesGroup::new();
    group.set_title("Imports");
    group.set_description(Some("A finished download is checked for fake or broken files, copied into the library, and listed once the server has it."));
    if monitor.imports.is_empty() {
        let empty = line("Nothing imported this week.", &["caption", "dim"]);
        empty.set_margin_top(6);
        empty.set_margin_bottom(6);
        empty.set_margin_start(12);
        empty.set_margin_end(12);
        group.add(&empty);
        content.append(&group);
        return;
    }
    for item in &monitor.imports {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(item.title.as_deref().unwrap_or("Untitled")));
        let mut parts = vec![item.subtitle()];
        parts.push(item.detail_line(now));
        if let Some(folder) = item.folder.as_deref().filter(|folder| !folder.is_empty()) {
            parts.push(folder.to_string());
        }
        row.set_subtitle(&glib::markup_escape_text(&parts.join("\n")));
        row.set_subtitle_lines(4);
        row.add_prefix(&import_icon(item.state));
        if let Some(id) = request_id(&item.job) {
            row.set_activatable(true);
            let (e, rid) = (env.clone(), id);
            row.connect_activated(move |_| e.open(Destination::GrabRequest(rid.clone())));
        }
        group.add(&row);
    }
    content.append(&group);
}

/// The app's own requests are music-grab jobs named `app-<id>`.
fn request_id(job: &str) -> Option<String> {
    job.strip_prefix("app-")
        .filter(|id| !id.is_empty())
        .map(|id| id.to_string())
}
