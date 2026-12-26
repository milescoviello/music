use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use music_core::grab::{self, GrabRequest, GrabState};
use music_engine::grab_service::GrabView;

use super::{line, monitor_icon, state_icon};
use crate::components;
use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions, status};
use crate::row_actions::RowActions;

pub fn requests_page(env: &Env) -> Page {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    {
        let m = &content;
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
            let actions = RowActions::on(&list);
            for request in &view.requests {
                let row = gtk::ListBoxRow::new();
                row.set_child(Some(&request_row(&env, request, true)));
                let (e, id) = (env.clone(), request.id.clone());
                actions.add(&row, move || e.open(Destination::GrabRequest(id.clone())));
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
    if !trouble && let Some(monitor) = &view.monitor {
        column.append(&line(&monitor.activity_line(), &["caption", "dim"]));
    }
    row.append(&column);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let item = gtk::ListBoxRow::new();
    item.set_child(Some(&row));
    let e = env.clone();
    RowActions::on(&list).add(&item, move || e.open(Destination::Soulseek));
    list.append(&item);
    list.upcast()
}

pub(super) fn request_row(env: &Env, request: &GrabRequest, actions: bool) -> gtk::Widget {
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
    if request.state == GrabState::Downloading
        && let Some(progress) = &request.progress
    {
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
    row.append(&column);
    if actions {
        row.append(&row_actions(env, request));
    }
    row.upcast()
}

pub(super) fn row_actions(env: &Env, request: &GrabRequest) -> gtk::Widget {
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

pub(super) fn write(env: &Env, request: &GrabRequest, cancel: bool) {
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
