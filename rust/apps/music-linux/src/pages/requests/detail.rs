use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::grab::{self, GrabCopy, GrabRequest, GrabState, GrabTarget};

use super::list::{request_row, write};
use super::{line, state_icon};
use crate::components;
use crate::env::Env;
use crate::page::{self, Page, PageOptions, status};

pub fn request_page(env: &Env, id: &str) -> Page {
    let id = id.to_string();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    {
        let m = &content;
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
    if target.state == GrabState::Downloading
        && let Some(progress) = &target.progress
    {
        let bar = gtk::ProgressBar::new();
        bar.set_fraction(progress.fraction());
        bar.set_size_request(180, 6);
        bar.set_halign(gtk::Align::Start);
        column.append(&bar);
    }
    row.append(&column);
    row.upcast()
}
