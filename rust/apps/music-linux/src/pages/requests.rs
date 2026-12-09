//! Music asked for from the app: the Requests page, one request with its copy picker, the
//! Soulseek monitor, the Add sheet, and the catalog search behind Search's Soulseek side.
//! (Swift: `RequestsView`, `RequestDetailView`, `SoulseekMonitorView`, `AddMusicSheet`,
//! `CatalogResultsView`, `MissingAlbumsSection`.)

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::grab::{
    self, AddMusicItem, CatalogRecord, CatalogResults, FolderState, GrabCopy, GrabRequest, GrabState, GrabTarget,
    ImportState, SlskdMonitor,
};
use music_engine::grab_service::GrabView;

use crate::artwork::{self, ArtworkView, Shape, Size};
use crate::components;
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions, status};

/// Unix seconds now, for the monitor's "two days ago" lines.
fn now() -> f64 {
    chrono::Utc::now().timestamp() as f64
}

fn icon(name: &str, classes: &[&str]) -> gtk::Image {
    let image = gtk::Image::from_icon_name(name);
    image.set_pixel_size(16);
    for c in classes {
        image.add_css_class(c);
    }
    image
}

/// A caption-sized line with a colour class.
fn line(text: &str, classes: &[&str]) -> gtk::Label {
    components::label(text, classes)
}

/// A request's state: a spinner while it moves, else a symbolic icon with its colour.
fn state_icon(state: GrabState) -> gtk::Widget {
    match state {
        GrabState::Searching | GrabState::Queued | GrabState::Importing => components::spinner(20),
        GrabState::Downloading => icon("folder-download-symbolic", &["accent"]).upcast(),
        GrabState::Choosing => icon("view-list-symbolic", &["accent"]).upcast(),
        GrabState::Done => icon("object-select-symbolic", &["success"]).upcast(),
        GrabState::Failed => icon("dialog-error-symbolic", &["error"]).upcast(),
        GrabState::Cancelled => icon("dialog-warning-symbolic", &["warning"]).upcast(),
    }
}

/// Green when signed in, orange when slskd is up but not signed in, red when it or the
/// server doesn't answer; a spinner before the first answer.
fn monitor_icon(monitor: Option<&SlskdMonitor>, failed: bool) -> gtk::Widget {
    match monitor {
        Some(monitor) => {
            if monitor.slskd.is_online() {
                icon("object-select-symbolic", &["success"]).upcast()
            } else if monitor.slskd.reachable {
                icon("dialog-warning-symbolic", &["warning"]).upcast()
            } else {
                icon("dialog-error-symbolic", &["error"]).upcast()
            }
        }
        None => {
            if failed {
                icon("dialog-error-symbolic", &["error"]).upcast()
            } else {
                components::spinner(20)
            }
        }
    }
}

fn folder_icon(state: FolderState) -> gtk::Widget {
    match state {
        FolderState::Downloading => icon("folder-download-symbolic", &["accent"]).upcast(),
        FolderState::Queued => icon("document-open-recent-symbolic", &["dim-label"]).upcast(),
        FolderState::Done => icon("object-select-symbolic", &["success"]).upcast(),
        FolderState::Partial => icon("dialog-warning-symbolic", &["warning"]).upcast(),
        FolderState::Failed => icon("dialog-error-symbolic", &["error"]).upcast(),
    }
}

fn import_icon(state: ImportState) -> gtk::Widget {
    match state {
        ImportState::Importing | ImportState::Indexing => components::spinner(20),
        ImportState::Done => icon("object-select-symbolic", &["success"]).upcast(),
        ImportState::Failed => icon("dialog-error-symbolic", &["error"]).upcast(),
        ImportState::Held => icon("media-playback-pause-symbolic", &["warning"]).upcast(),
    }
}

// MARK: - The Requests page

pub fn requests_page(env: &Env) -> Page {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for m in [&content] {
        m.set_margin_start(12);
        m.set_margin_end(12);
        m.set_margin_top(18);
        m.set_margin_bottom(18);
    }
    let fill: Rc<dyn Fn()> = {
        let (env, content) = (env.clone(), content.clone());
        Rc::new(move || {
            while let Some(c) = content.first_child() {
                content.remove(&c);
            }
            let view = env.app.grab.view();
            content.append(&summary(&env, &view));
            if view.requests.is_empty() {
                let description = if view.is_available {
                    "Songs and albums you get from Search, an artist's page or a song's menu show up here as they come in."
                } else {
                    "Getting music needs the server's request service, which isn't answering right now."
                };
                content.append(&status(
                    "folder-download-symbolic",
                    "Nothing Asked For",
                    Some(description),
                ));
                return;
            }
            content.append(&components::label("Asked For", &["shelf-title"]));
            let list = gtk::ListBox::new();
            list.add_css_class("boxed-list");
            list.set_selection_mode(gtk::SelectionMode::None);
            for request in &view.requests {
                let row = gtk::ListBoxRow::new();
                row.set_child(Some(&request_row(&env, request, true)));
                let (e, id) = (env.clone(), request.id.clone());
                row.connect_activate(move |_| e.open(Destination::GrabRequest(id.clone())));
                list.append(&row);
            }
            content.append(&list);
        })
    };
    fill();
    let last = Rc::new(Cell::new(u64::MAX));
    let f = fill.clone();
    env.hub.watch(&content, move |_, hub| {
        if last.replace(hub.requests) != hub.requests {
            f();
        }
    });
    // Watched closely while it is open, and the monitor with it; a forced look at once
    // when it comes back to the front.
    let app = env.app.clone();
    content.connect_map(move |_| {
        app.grab.begin_watching_closely(&app);
        app.grab.begin_monitoring(&app);
        let a = app.clone();
        let runtime = a.runtime.handle().clone();
        runtime.spawn(async move { a.grab.refresh_availability(&a, true).await });
    });
    let app = env.app.clone();
    content.connect_unmap(move |_| {
        app.grab.end_watching_closely();
        app.grab.end_monitoring();
    });
    page::make(
        "Requests",
        &content,
        PageOptions {
            tag: Some("requests".into()),
            ..Default::default()
        },
    )
}

/// slskd at a glance, always on top: whether it is signed in, what is moving. Opens the
/// monitor.
fn summary(env: &Env, view: &GrabView) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = monitor_icon(view.monitor.as_ref(), view.monitor_failed);
    icon.set_valign(gtk::Align::Start);
    icon.set_margin_top(4);
    row.append(&icon);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.append(&components::label("Soulseek", &["card-title"]));
    let trouble = match &view.monitor {
        Some(monitor) => !monitor.slskd.is_online(),
        None => view.monitor_failed,
    };
    let headline = match &view.monitor {
        Some(monitor) => monitor.slskd.headline(),
        None => {
            if view.monitor_failed {
                "The request service isn't answering".to_string()
            } else {
                "Checking\u{2026}".to_string()
            }
        }
    };
    let mut classes = vec!["caption"];
    if trouble {
        classes.push("error");
    } else {
        classes.push("dim");
    }
    column.append(&line(&headline, &classes));
    if !trouble {
        if let Some(monitor) = &view.monitor {
            column.append(&line(&monitor.activity_line(), &["caption", "dim"]));
        }
    }
    row.append(&column);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let item = gtk::ListBoxRow::new();
    item.set_child(Some(&row));
    let e = env.clone();
    item.connect_activate(move |_| e.open(Destination::Soulseek));
    list.append(&item);
    list.upcast()
}

/// A request in a list: what, where it stands, and how far its download has got. With
/// `actions`, the cancel and retry buttons of the list page.
fn request_row(env: &Env, request: &GrabRequest, actions: bool) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = state_icon(request.state);
    icon.set_valign(gtk::Align::Start);
    icon.set_margin_top(4);
    row.append(&icon);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title = components::label(request.title.as_deref().unwrap_or(""), &[]);
    title.set_wrap(true);
    column.append(&title);
    let mut parts: Vec<&str> = Vec::new();
    if let Some(artist) = request.artist.as_deref().filter(|artist| !artist.is_empty()) {
        parts.push(artist);
    }
    parts.push(if request.kind.as_deref() == Some("album") {
        "Album"
    } else {
        "Song"
    });
    parts.push(request.library.label());
    column.append(&line(&parts.join(" \u{00B7} "), &["caption", "dim"]));
    let detail = request.detail();
    if !detail.is_empty() {
        let mut classes = vec!["caption"];
        if request.state == GrabState::Failed {
            classes.push("error");
        } else {
            classes.push("dim");
        }
        column.append(&line(detail, &classes));
    }
    if request.state == GrabState::Downloading {
        if let Some(progress) = &request.progress {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(progress.fraction());
            bar.set_size_request(180, 6);
            bar.set_halign(gtk::Align::Start);
            column.append(&bar);
            column.append(&line(
                &format!("{} of {}", grab::bytes(progress.done), grab::bytes(progress.total)),
                &["caption", "numeric", "dim"],
            ));
        }
    }
    row.append(&column);
    if actions {
        row.append(&row_actions(env, request));
    }
    row.upcast()
}

/// Cancel while it is under way or waiting for a copy; Try Again once it has failed or
/// been cancelled.
fn row_actions(env: &Env, request: &GrabRequest) -> gtk::Widget {
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    actions.set_valign(gtk::Align::Center);
    if request.state.is_active() || request.state == GrabState::Choosing {
        let (e, r) = (env.clone(), request.clone());
        actions.append(&components::icon_button(
            "process-stop-symbolic",
            &["flat"],
            "Cancel Request",
            move || {
                let (e, r) = (e.clone(), r.clone());
                write(&e, &r, true);
            },
        ));
    }
    if request.state == GrabState::Failed || request.state == GrabState::Cancelled {
        let (e, r) = (env.clone(), request.clone());
        actions.append(&components::icon_button(
            "view-refresh-symbolic",
            &["flat"],
            "Try Again",
            move || {
                let (e, r) = (e.clone(), r.clone());
                write(&e, &r, false);
            },
        ));
    }
    actions.upcast()
}

/// One request write -- cancel or retry -- with the refusal said in an alert.
fn write(env: &Env, request: &GrabRequest, cancel: bool) {
    let app = env.app.clone();
    let request = request.clone();
    env.load(
        async move {
            if cancel {
                app.grab.cancel(&app, &request).await.map(|_| ())
            } else {
                app.grab.retry(&app, &request).await.map(|_| ())
            }
        },
        move |result| {
            if let Err(error) = result {
                let text = error.to_string();
                crate::dialogs::alert(
                    "Couldn't Do That",
                    Some(&text),
                    &[("ok", "OK", adw::ResponseAppearance::Default)],
                    Some("ok"),
                    None,
                    |_| {},
                );
            }
        },
    );
}

// MARK: - One request

pub fn request_page(env: &Env, id: &str) -> Page {
    let id = id.to_string();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for m in [&content] {
        m.set_margin_start(12);
        m.set_margin_end(12);
        m.set_margin_top(18);
        m.set_margin_bottom(18);
    }
    let page = page::make("Request", &content, PageOptions::default());
    let nav = page.page.clone();
    let error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let known = Rc::new(Cell::new(false));
    let fill: Rc<dyn Fn()> = {
        let (env, content, error, known, nav, id) = (
            env.clone(),
            content.clone(),
            error.clone(),
            known.clone(),
            nav.clone(),
            id.clone(),
        );
        Rc::new(move || {
            while let Some(c) = content.first_child() {
                content.remove(&c);
            }
            let view = env.app.grab.view();
            let request = view.requests.iter().find(|r| r.id == id);
            if let Some(request) = request {
                known.set(true);
                nav.set_title(request.title.as_deref().unwrap_or("Request"));
                content.append(&request_row(&env, request, false));
                for target in &request.targets {
                    if target.state == GrabState::Choosing && !target.copies.is_empty() {
                        let header = if request.targets.len() > 1 {
                            target.title.clone()
                        } else {
                            "Pick a Copy".into()
                        };
                        content.append(&components::label(&header, &["shelf-title"]));
                        for copy in &target.copies {
                            content.append(&copy_row(&env, request, target, copy));
                        }
                        content.append(&line(
                            "Lossless only, best first: whole, free to send now, and quick.",
                            &["caption", "dim"],
                        ));
                    } else if request.targets.len() > 1 {
                        let header = if target.kind == "album" { "Album" } else { "Song" };
                        content.append(&components::label(header, &["shelf-title"]));
                        content.append(&target_row(target));
                    }
                }
                // Try Again once it failed or was cancelled; Cancel Request while it is under way.
                let actions = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                actions.set_halign(gtk::Align::Center);
                actions.set_margin_top(6);
                if request.state == GrabState::Failed || request.state == GrabState::Cancelled {
                    let (e, r) = (env.clone(), request.clone());
                    let retry = gtk::Button::new();
                    retry.set_child(Some(
                        &adw::ButtonContent::builder()
                            .label("Try Again")
                            .icon_name("view-refresh-symbolic")
                            .build(),
                    ));
                    retry.add_css_class("pill");
                    retry.connect_clicked(move |_| write(&e, &r, false));
                    actions.append(&retry);
                }
                if request.state.is_active() || request.state == GrabState::Choosing {
                    let (e, r) = (env.clone(), request.clone());
                    let cancel = gtk::Button::new();
                    cancel.set_child(Some(
                        &adw::ButtonContent::builder()
                            .label("Cancel Request")
                            .icon_name("process-stop-symbolic")
                            .build(),
                    ));
                    cancel.add_css_class("pill");
                    cancel.add_css_class("destructive-action");
                    cancel.connect_clicked(move |_| write(&e, &r, true));
                    actions.append(&cancel);
                }
                content.append(&actions);
            } else if error.borrow().is_some() {
                content.append(&status(
                    "network-offline-symbolic",
                    "Can\u{2019}t Reach the Server",
                    Some("The request service isn't answering."),
                ));
            } else {
                let spinner = components::spinner(32);
                spinner.set_margin_top(48);
                spinner.set_margin_bottom(48);
                content.append(&spinner);
            }
        })
    };
    fill();
    // Looked at every few seconds while it is open, as Swift's `watch()` does.
    let poll: Rc<dyn Fn()> = {
        let (env, fill, error, known, id) = (env.clone(), fill.clone(), error.clone(), known.clone(), id.to_string());
        Rc::new(move || {
            let (env, fill, error, known) = (env.clone(), fill.clone(), error.clone(), known.clone());
            let app = env.app.clone();
            let id2 = id.clone();
            env.load(async move { app.grab.details(&app, &id2).await }, move |found| {
                if found.is_some() {
                    *error.borrow_mut() = None;
                } else if !known.get() && error.borrow().is_none() {
                    *error.borrow_mut() = Some("The server isn't answering.".into());
                }
                fill();
            });
        })
    };
    poll();
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let p = poll.clone();
    let id = glib::timeout_add_local(std::time::Duration::from_secs(3), move || {
        p();
        glib::ControlFlow::Continue
    });
    *timer.borrow_mut() = Some(id);
    let t = timer.clone();
    content.connect_destroy(move |_| {
        if let Some(id) = t.borrow_mut().take() {
            id.remove();
        }
    });
    page
}

/// One sharer's copy: its folder, how much, what format, and how soon it would come.
fn copy_row(env: &Env, request: &GrabRequest, target: &GrabTarget, copy: &GrabCopy) -> gtk::Widget {
    let row = adw::ActionRow::new();
    let mut title = copy.folder.clone();
    if copy.index == 0 {
        title.push_str("  \u{2022}  Best");
    }
    row.set_title(&glib::markup_escape_text(&title));
    let mut parts: Vec<String> = Vec::new();
    if !copy.formats.is_empty() {
        parts.push(
            copy.formats
                .iter()
                .map(|format| format.to_uppercase())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    parts.push(if copy.tracks == 1 {
        "1 file".into()
    } else {
        format!("{} files", copy.tracks)
    });
    parts.push(grab::bytes(copy.bytes));
    row.set_subtitle(&glib::markup_escape_text(&parts.join(" \u{00B7} ")));
    let speed = copy
        .speed
        .filter(|speed| *speed > 0.0)
        .map(|speed| format!(" \u{00B7} {}/s", grab::speed(speed)))
        .unwrap_or_default();
    let availability = if copy.free == Some(true) {
        format!("Free to send now{speed}")
    } else {
        let queue = copy.queue.unwrap_or(0);
        format!(
            "{}{speed}",
            if queue > 0 {
                format!("{queue} waiting before you")
            } else {
                "Busy".to_string()
            }
        )
    };
    let mut classes = vec!["caption"];
    if copy.free == Some(true) {
        classes.push("success");
    } else {
        classes.push("dim");
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&line(&availability, &classes));
    column.append(&line(&copy.peer, &["caption", "dimmer"]));
    row.add_suffix(&column);
    row.set_activatable(true);
    let (e, r, t, c) = (env.clone(), request.clone(), target.clone(), copy.index);
    row.connect_activated(move |_| {
        let (e, r) = (e.clone(), r.clone());
        choose(&e, &r, &t.key, c);
    });
    row.upcast()
}

/// Picks one copy for a request waiting on one; the list redraws with what came back.
fn choose(env: &Env, request: &GrabRequest, target: &str, copy: i64) {
    let app = env.app.clone();
    let request = request.clone();
    let target = target.to_string();
    env.load(
        async move { app.grab.choose(&app, &request, &target, copy).await },
        move |result| {
            if let Err(error) = result {
                let text = error.to_string();
                crate::dialogs::alert(
                    "Couldn't Do That",
                    Some(&text),
                    &[("ok", "OK", adw::ResponseAppearance::Default)],
                    Some("ok"),
                    None,
                    |_| {},
                );
            }
        },
    );
}

/// One of a request's targets (an album and its songs, say), with its own state.
fn target_row(target: &GrabTarget) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = state_icon(target.state);
    icon.set_valign(gtk::Align::Start);
    icon.set_margin_top(4);
    row.append(&icon);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title = components::label(&target.title, &[]);
    title.set_wrap(true);
    column.append(&title);
    if !target.detail.is_empty() {
        let mut classes = vec!["caption"];
        if target.state == GrabState::Failed {
            classes.push("error");
        } else {
            classes.push("dim");
        }
        column.append(&line(&target.detail, &classes));
    }
    if target.state == GrabState::Downloading {
        if let Some(progress) = &target.progress {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(progress.fraction());
            bar.set_size_request(180, 6);
            bar.set_halign(gtk::Align::Start);
            column.append(&bar);
        }
    }
    row.append(&column);
    row.upcast()
}

// MARK: - The Soulseek monitor

pub fn soulseek_page(env: &Env) -> Page {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for m in [&content] {
        m.set_margin_start(12);
        m.set_margin_end(12);
        m.set_margin_top(18);
        m.set_margin_bottom(18);
    }
    // Which folders are unfolded, and where the page was scrolled: kept across the rebuild
    // every few seconds brings.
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

/// slskd itself: whether it is signed in, what it shares and sends, and its version.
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

/// The downloads by folder -- under way first, then the last week's -- each one unfolded
/// into its files.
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

/// The imports that take a finished download into the library.
fn imports_section(env: &Env, monitor: &SlskdMonitor, content: &gtk::Box, now: f64) {
    let group = adw::PreferencesGroup::new();
    group.set_title("Imports");
    group.set_description(Some("A finished download is checked for fake or broken files, copied into the library, and listed once Navidrome has it."));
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

// MARK: - The Add sheet

pub fn show_add(env: &Env, item: AddMusicItem) {
    let library = Rc::new(Cell::new(env.app.grab.last_library(&env.app)));
    let album_too = Rc::new(Cell::new(false));
    let sending = Rc::new(Cell::new(false));
    let dialog_slot: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let title = item.title();
    let sheet_title = if item.is_album() {
        "Get the Album"
    } else {
        "Get the Song"
    };
    let primary_label = if item.is_lossless() { "Get It Lossless" } else { "Add" };
    let footer = if item.is_lossless() {
        "A lossless copy replaces the file where it is, keeping its plays, stars and tags."
    } else {
        "Only lossless copies, from Soulseek. Add takes the best one; Choose the Copy shows every one found."
    };
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for m in [&content] {
        m.set_margin_start(18);
        m.set_margin_end(18);
        m.set_margin_top(12);
        m.set_margin_bottom(12);
    }
    // The cover, the title, and what it is.
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.append(&sheet_cover(env, &item, 64));
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title_label = components::label(&title, &["card-title"]);
    title_label.set_wrap(true);
    column.append(&title_label);
    column.append(&line(&item.artist(), &["caption", "dim"]));
    column.append(&line(&kind_line(&item), &["caption", "dimmer"]));
    head.append(&column);
    content.append(&head);
    // Which library it goes to.
    if item.asks_for_library() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Add To");
        let music = gtk::ToggleButton::with_label("Music");
        let mine = gtk::ToggleButton::with_label("My Music");
        mine.set_group(Some(&music));
        music.set_active(library.get() == grab::Library::Music);
        mine.set_active(library.get() == grab::Library::MyMusic);
        let l = library.clone();
        music.connect_toggled(move |b| {
            if b.is_active() {
                l.set(grab::Library::Music);
            }
        });
        let l = library.clone();
        mine.connect_toggled(move |b| {
            if b.is_active() {
                l.set(grab::Library::MyMusic);
            }
        });
        let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        switcher.add_css_class("linked");
        switcher.append(&music);
        switcher.append(&mine);
        group.add(&switcher);
        content.append(&group);
    }
    // A song's album after it.
    if matches!(item, AddMusicItem::Song { .. }) {
        let row = adw::ActionRow::new();
        row.set_title("Also Get Its Album");
        let switch = gtk::Switch::new();
        let too = album_too.clone();
        switch.connect_active_notify(move |s| too.set(s.is_active()));
        row.add_suffix(&switch);
        content.append(&row);
        let note = line("The song comes first, so it plays within minutes.", &["caption", "dim"]);
        note.set_margin_start(12);
        note.set_margin_end(12);
        content.append(&note);
    }
    // Send it, or wait for the search and pick.
    let send: Rc<dyn Fn(bool)> = {
        let (env, library, album_too, sending, dialog_slot, title, item) = (
            env.clone(),
            library.clone(),
            album_too.clone(),
            sending.clone(),
            dialog_slot.clone(),
            title.clone(),
            item,
        );
        Rc::new(move |choose: bool| {
            if sending.get() {
                return;
            }
            sending.set(true);
            let ask = item.ask(library.get(), choose, album_too.get());
            let then_album = album_too.get();
            let (sending, dialog_slot, title, env_cb) =
                (sending.clone(), dialog_slot.clone(), title.clone(), env.clone());
            let app = env.app.clone();
            env.load(async move { app.grab.ask(&app, &ask).await }, move |result| {
                sending.set(false);
                match result {
                    Ok(request) => {
                        if choose {
                            env_cb.open(Destination::GrabRequest(request.id));
                        } else {
                            if then_album {
                                env_cb.toast(&format!("Getting \u{201C}{title}\u{201D}, then its album"));
                            } else {
                                env_cb.toast(&format!("Getting \u{201C}{title}\u{201D}"));
                            }
                        }
                        if let Some(dialog) = dialog_slot.borrow().as_ref() {
                            dialog.close();
                        }
                    }
                    Err(error) => {
                        let text = error.to_string();
                        crate::dialogs::alert(
                            "Couldn't Do That",
                            Some(&text),
                            &[("ok", "OK", adw::ResponseAppearance::Default)],
                            Some("ok"),
                            None,
                            |_| {},
                        );
                    }
                }
            });
        })
    };
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let add = components::button(primary_label, &["suggested-action"], {
        let send = send.clone();
        move || send(false)
    });
    let pick = components::button("Choose the Copy\u{2026}", &["flat"], {
        let send = send.clone();
        move || send(true)
    });
    buttons.append(&add);
    buttons.append(&pick);
    content.append(&buttons);
    let note = line(footer, &["caption", "dim"]);
    note.set_margin_start(12);
    note.set_margin_end(12);
    content.append(&note);
    let dialog = crate::dialogs::sheet(sheet_title, &content, 440, -1);
    *dialog_slot.borrow_mut() = Some(dialog);
}

fn kind_line(item: &AddMusicItem) -> String {
    match item {
        AddMusicItem::Song { .. } => "Song".into(),
        AddMusicItem::Album { year, .. } => {
            let mut parts = vec!["Album".to_string()];
            if let Some(year) = year.as_deref().filter(|year| !year.is_empty()) {
                parts.push(year.to_string());
            }
            parts.join(" \u{00B7} ")
        }
        AddMusicItem::FullAlbum(_) => "The album this song is on".into(),
        AddMusicItem::Lossless(song) => {
            format!(
                "In your library as {}",
                song.suffix
                    .as_deref()
                    .map(|suffix| suffix.to_uppercase())
                    .unwrap_or_else(|| "a lossy file".into())
            )
        }
    }
}

/// The sheet's cover: the catalog's own picture by URL, else the library's artwork.
fn sheet_cover(env: &Env, item: &AddMusicItem, side: i32) -> gtk::Widget {
    if let Some(url) = item.cover() {
        return url_cover(env, Some(url.as_str()), side);
    }
    let view = ArtworkView::new(Some(side), Shape::Thumb);
    view.show(env, item.cover_art(), Size::for_side(side), &item.title());
    view.root.clone().upcast()
}

/// A cover from a full URL (the catalog's own), a placeholder until it comes.
fn url_cover(env: &Env, url: Option<&str>, side: i32) -> gtk::Widget {
    let overlay = gtk::Overlay::new();
    let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    placeholder.add_css_class("artwork-placeholder");
    overlay.set_child(Some(&placeholder));
    let image = gtk::Image::new();
    image.set_pixel_size(side);
    overlay.add_overlay(&image);
    if let Some(url) = url {
        let (e, u) = (env.clone(), url.to_string());
        artwork::load_url(&e, &u, move |texture| {
            if let Some(texture) = &texture {
                image.set_paintable(Some(texture));
            }
        });
    }
    overlay.upcast()
}

// MARK: - The catalog behind Search's Soulseek side

pub fn catalog_view(env: &Env, query: &str, results: Option<&CatalogResults>) -> gtk::Widget {
    if !env.app.grab.is_available() {
        return status(
            "folder-download-symbolic",
            "Soulseek Needs the Server",
            Some("Getting music goes through the request service on the server. It isn't answering right now."),
        );
    }
    if query.is_empty() {
        return status(
            "folder-download-symbolic",
            "Get Music",
            Some("Songs and albums that aren't in your library yet. Add one, and it comes in lossless from Soulseek."),
        );
    }
    let Some(results) = results else {
        return status(
            "network-offline-symbolic",
            "Can\u{2019}t Search Right Now",
            Some("The search didn't go through. Try again in a moment."),
        );
    };
    if results.songs.is_empty() && results.albums.is_empty() {
        return status(
            "system-search-symbolic",
            "No Results",
            Some(&format!("Nothing for \u{201C}{query}\u{201D}.")),
        );
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    if !results.albums.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Albums");
        for album in &results.albums {
            let mut parts: Vec<&str> = Vec::new();
            if !album.artist.is_empty() {
                parts.push(&album.artist);
            }
            if !album.kind.is_empty() {
                parts.push(&album.kind);
            }
            if let Some(year) = album.year.as_deref().filter(|year| !year.is_empty()) {
                parts.push(year);
            }
            group.add(&catalog_row(
                env,
                &album.title,
                &parts.join(" \u{00B7} "),
                album.cover.as_ref().map(|cover| cover.as_str()),
                album.have,
                AddMusicItem::Album {
                    artist: album.artist.clone(),
                    title: album.title.clone(),
                    year: album.year.clone(),
                    album_id: Some(album.album_id.clone()),
                    cover: album.cover.clone(),
                },
            ));
        }
        body.append(&group);
    }
    if !results.songs.is_empty() {
        let group = adw::PreferencesGroup::new();
        group.set_title("Songs");
        for song in &results.songs {
            let mut parts: Vec<&str> = Vec::new();
            if !song.artist.is_empty() {
                parts.push(&song.artist);
            }
            if let Some(album) = song.album.as_deref().filter(|album| !album.is_empty()) {
                parts.push(album);
            }
            group.add(&catalog_row(
                env,
                &song.title,
                &parts.join(" \u{00B7} "),
                song.cover.as_ref().map(|cover| cover.as_str()),
                song.have,
                AddMusicItem::Song {
                    artist: song.artist.clone(),
                    title: song.title.clone(),
                    album: song.album.clone(),
                    album_id: song.album_id.clone(),
                    seconds: song.seconds,
                    video_id: song.video_id.clone(),
                    cover: song.cover.clone(),
                },
            ));
        }
        body.append(&group);
    }
    body.upcast()
}

/// One catalog result: what it is, whether the library has it, and the one tap that gets
/// it when it doesn't.
fn catalog_row(
    env: &Env,
    title: &str,
    subtitle: &str,
    cover: Option<&str>,
    have: bool,
    item: AddMusicItem,
) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if !subtitle.is_empty() {
        row.set_subtitle(&glib::markup_escape_text(subtitle));
    }
    row.add_prefix(&url_cover(env, cover, 48));
    if have {
        let mark = icon("object-select-symbolic", &["dim-label"]);
        mark.set_tooltip_text(Some("In Library"));
        row.add_suffix(&mark);
    } else {
        let (e, item) = (env.clone(), item);
        let plus = components::icon_button("list-add-symbolic", &["flat"], &format!("Get {title}"), move || {
            show_add(&e, item.clone())
        });
        row.add_suffix(&plus);
    }
    row
}

// MARK: - The artist's missing albums

/// An artist's own albums and EPs the library does not have, from MusicBrainz, each one
/// tap from being got. Shown only when there are some.
pub fn missing_albums(env: &Env, artist: &str, records: &[CatalogRecord]) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&components::label("Not in Your Library", &["shelf-title"]));
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let shown = 4usize;
    let extra: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    for (index, record) in records.iter().enumerate() {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&record.title));
        let mut parts: Vec<&str> = Vec::new();
        if !record.kind.is_empty() {
            parts.push(&record.kind);
        }
        if let Some(year) = record.year.as_deref().filter(|year| !year.is_empty()) {
            parts.push(year);
        }
        if !parts.is_empty() {
            row.set_subtitle(&glib::markup_escape_text(&parts.join(" \u{00B7} ")));
        }
        let (e, name, title, year) = (
            env.clone(),
            artist.to_string(),
            record.title.clone(),
            record.year.clone(),
        );
        let plus = components::icon_button(
            "list-add-symbolic",
            &["flat"],
            &format!("Get {}", record.title),
            move || {
                show_add(
                    &e,
                    AddMusicItem::Album {
                        artist: name.clone(),
                        title: title.clone(),
                        year: year.clone(),
                        album_id: None,
                        cover: None,
                    },
                );
            },
        );
        row.add_suffix(&plus);
        if index >= shown {
            row.set_visible(false);
            extra.borrow_mut().push(row.clone());
        }
        list.append(&row);
    }
    column.append(&list);
    if records.len() > shown {
        let total = records.len();
        let shows_all = Rc::new(Cell::new(false));
        let extra = extra.clone();
        let button = gtk::Button::with_label(&format!("Show All {total}"));
        button.add_css_class("flat");
        button.add_css_class("see-all");
        button.set_halign(gtk::Align::Start);
        button.connect_clicked(move |b| {
            let show = !shows_all.get();
            shows_all.set(show);
            for row in extra.borrow().iter() {
                row.set_visible(show);
            }
            let label = if show {
                "Show Less".to_string()
            } else {
                format!("Show All {total}")
            };
            b.set_label(&label);
        });
        column.append(&button);
    }
    column.upcast()
}
