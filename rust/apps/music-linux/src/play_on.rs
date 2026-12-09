//! Play On, the phone's: this computer, and every other one on the network running Music
//! with Remote Control on, to play to. Choosing one pairs first if need be (that computer
//! shows a code), then the player here plays and shows what plays there. (Swift: `PlayOn`.)

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_engine::remote::players::Computer;

use crate::env::Env;
use crate::remote_session::Status;

thread_local! {
    /// Everything on screen that shows Play On's state, told when it changes.
    static LISTENERS: RefCell<Vec<(glib::WeakRef<gtk::Widget>, Rc<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

/// Starts telling the listeners: once, for the window's life.
pub fn install(env: &Env) {
    let Some(remote) = env.remote.as_ref() else { return };
    let rung = remote.play_on_changed.1.clone();
    glib::spawn_future_local(async move {
        while rung.recv().await.is_ok() {
            tell();
        }
    });
}

fn tell() {
    let alive: Vec<Rc<dyn Fn()>> = LISTENERS.with(|listeners| {
        let mut listeners = listeners.borrow_mut();
        listeners.retain(|(widget, _)| widget.upgrade().is_some());
        listeners.iter().map(|(_, f)| f.clone()).collect()
    });
    for f in alive {
        f();
    }
}

/// `f` now and whenever Play On changes, while `widget` lives.
fn observe(widget: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    f();
    let weak = glib::WeakRef::new();
    weak.set(Some(widget.upcast_ref::<gtk::Widget>()));
    LISTENERS.with(|listeners| listeners.borrow_mut().push((weak, Rc::new(f))));
}

/// The player's button, tinted while another computer is being played to.
pub fn button(env: &Env) -> gtk::Button {
    let button = gtk::Button::from_icon_name("video-display-symbolic");
    button.add_css_class("flat");
    button.add_css_class("np-small");
    button.set_tooltip_text(Some("Play On"));
    let e = env.clone();
    button.connect_clicked(move |_| present(&e));
    let (e, b) = (env.clone(), button.clone());
    observe(&button, move || {
        let session = e.remote.as_ref().and_then(|r| r.session());
        if session.is_some() {
            b.add_css_class("active");
        } else {
            b.remove_css_class("active");
        }
        let tip = session
            .map(|s| format!("Playing on {}", s.computer.name))
            .unwrap_or_else(|| "Play On".into());
        b.set_tooltip_text(Some(&tip));
    });
    button
}

/// "Playing on …" and the way back, over the player while another computer plays.
pub fn banner(env: &Env) -> gtk::Widget {
    let banner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    banner.add_css_class("play-on-banner");
    banner.set_margin_start(12);
    banner.set_margin_end(12);
    banner.set_margin_top(4);
    banner.set_margin_bottom(4);
    let icon = gtk::Image::from_icon_name("video-display-symbolic");
    icon.set_pixel_size(14);
    let label = gtk::Label::new(None);
    label.add_css_class("caption");
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    label.set_xalign(0.0);
    let back = gtk::Button::with_label("Play Here");
    back.add_css_class("flat");
    back.add_css_class("pill");
    {
        let e = env.clone();
        back.connect_clicked(move |_| choose_here(&e));
    }
    banner.append(&icon);
    banner.append(&label);
    banner.append(&back);
    let (e, b) = (env.clone(), banner.clone());
    observe(&banner, move || {
        let Some(remote) = e.remote.as_ref() else {
            return b.set_visible(false);
        };
        let Some(session) = remote.session() else {
            return b.set_visible(false);
        };
        b.set_visible(true);
        let name = &session.computer.name;
        label.set_text(&match session.status() {
            Status::Connecting => format!("Connecting to {name}…"),
            Status::Connected if remote.plays_from_another_server() => {
                format!("{name} is signed in to a different server")
            }
            Status::Connected => format!("Playing on {name}"),
            Status::Reconnecting => format!("Reconnecting to {name}…"),
            Status::Unreachable => format!("Can't reach {name}"),
        });
    });
    banner.upcast()
}

fn row(icon: &str, title: &str, detail: Option<&str>, is_current: bool) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size(20);
    line.append(&image);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_hexpand(true);
    let name = gtk::Label::new(Some(title));
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    words.append(&name);
    if let Some(detail) = detail {
        let small = gtk::Label::new(Some(detail));
        small.add_css_class("caption");
        small.add_css_class("dim");
        small.set_xalign(0.0);
        small.set_ellipsize(gtk::pango::EllipsizeMode::End);
        words.append(&small);
    }
    line.append(&words);
    let check = gtk::Image::from_icon_name("object-select-symbolic");
    check.set_pixel_size(16);
    check.add_css_class("accent");
    check.set_visible(is_current);
    line.append(&check);
    line.set_margin_start(12);
    line.set_margin_end(12);
    line.set_margin_top(10);
    line.set_margin_bottom(10);
    line
}

fn detail(env: &Env, computer: &Computer, nearby: bool, linked: bool, is_current: bool) -> Option<String> {
    let remote = env.remote.as_ref()?;
    if is_current {
        if let Some(session) = remote.session() {
            return Some(
                match session.status() {
                    Status::Connecting => "Connecting…",
                    Status::Connected => "Playing here now",
                    Status::Reconnecting => "Reconnecting…",
                    Status::Unreachable => "Can't be reached",
                }
                .into(),
            );
        }
    }
    if computer.via_account == Some(true) || linked {
        if nearby {
            return Some("Your device, on this network".into());
        }
        if linked {
            return Some("Your device, through the home server".into());
        }
        return Some("Your device, not seen lately".into());
    }
    if !computer.is_paired() {
        return Some(
            if nearby {
                "On this network: choose it to connect"
            } else {
                "Choose it to connect"
            }
            .into(),
        );
    }
    Some(
        if nearby || computer.host.is_some() {
            "Paired"
        } else {
            "Paired, not seen on this network"
        }
        .into(),
    )
}

pub fn present(env: &Env) {
    let Some(remote) = env.remote.clone() else { return };
    let rows = gtk::ListBox::new();
    rows.add_css_class("boxed-list");
    rows.set_selection_mode(gtk::SelectionMode::None);
    let problem = gtk::Label::new(None);
    problem.add_css_class("caption");
    problem.add_css_class("warning");
    problem.set_wrap(true);
    problem.set_visible(false);
    let add = gtk::Button::with_label("Add by Address…");
    add.add_css_class("flat");
    add.set_halign(gtk::Align::Start);
    {
        let remote = remote.clone();
        add.connect_clicked(move |_| {
            let remote = remote.clone();
            crate::dialogs::prompt(
                "Add a Computer",
                Some("Its address is in Settings → Remote Control on that computer."),
                "192.168.1.20",
                "",
                "Add",
                move |address| {
                    let (remote, runtime) = (remote.clone(), remote.app.runtime.handle().clone());
                    runtime.spawn(async move { remote.add_address(&address).await });
                },
            );
        });
    }
    let note = gtk::Label::new(Some(
        "Your devices signed in to this account appear here, on this network, over Tailscale or through the home \
         server, with nothing to pair. A computer signed in as someone else shows a code to type in.",
    ));
    note.add_css_class("caption");
    note.add_css_class("dim");
    note.set_wrap(true);
    note.set_xalign(0.0);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&rows);
    body.append(&note);
    body.append(&problem);
    body.append(&add);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&body));
    scroller.set_vexpand(true);
    let dialog = crate::dialogs::sheet("Play On", &scroller, 440, 520);

    remote.start_browsing();
    let asking = Rc::new(RefCell::new(false));
    // What each row does, in order: replaced with the rows.
    let actions: Rc<RefCell<Vec<Box<dyn Fn()>>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let actions = actions.clone();
        rows.connect_row_activated(move |_, row| {
            if let Some(action) = actions.borrow().get(row.index() as usize) {
                action();
            }
        });
    }
    let shown: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let fill = {
        let (env, remote, rows, problem, asking) = (
            env.clone(),
            remote.clone(),
            rows.clone(),
            problem.clone(),
            asking.clone(),
        );
        let (actions, shown) = (actions.clone(), shown.clone());
        move || {
            let (computers, nearby, linked) = remote.computers();
            let session = remote.session();
            // Drawn again only when something it shows has changed.
            let mut nearby_sorted: Vec<&String> = nearby.iter().collect();
            nearby_sorted.sort();
            let mut linked_sorted: Vec<&String> = linked.iter().collect();
            linked_sorted.sort();
            let mark = format!(
                "{computers:?}{nearby_sorted:?}{linked_sorted:?}{:?}{:?}{:?}",
                session.as_ref().map(|s| (s.computer.id.clone(), s.status())),
                remote.problem(),
                remote.pairing_with().map(|c| c.id)
            );
            if *shown.borrow() == mark {
                return;
            }
            *shown.borrow_mut() = mark;
            while let Some(child) = rows.first_child() {
                rows.remove(&child);
            }
            let here = gtk::ListBoxRow::new();
            here.set_child(Some(&row(
                "computer-symbolic",
                "This Computer",
                None,
                session.is_none(),
            )));
            rows.append(&here);
            let mut actions_now: Vec<Box<dyn Fn()>> = Vec::new();
            {
                let env = env.clone();
                actions_now.push(Box::new(move || choose_here(&env)));
            }
            for computer in computers.into_iter().filter(|c| c.id != remote.server.id) {
                let is_current = session.as_ref().is_some_and(|s| s.computer.id == computer.id);
                let detail = detail(
                    &env,
                    &computer,
                    nearby.contains(&computer.id),
                    linked.contains(&computer.id),
                    is_current,
                );
                let line = gtk::ListBoxRow::new();
                line.set_child(Some(&row(
                    "video-display-symbolic",
                    &computer.name,
                    detail.as_deref(),
                    is_current,
                )));
                if computer.is_paired() {
                    // Forget, from the row's own menu.
                    let click = gtk::GestureClick::new();
                    click.set_button(3);
                    let (remote, forgetting) = (remote.clone(), computer.clone());
                    let anchor = line.clone();
                    click.connect_pressed(move |_, _, x, y| {
                        let menu = gtk::gio::Menu::new();
                        menu.append(Some(&format!("Forget {}", forgetting.name)), Some("playon.forget"));
                        let popover = gtk::PopoverMenu::from_model(Some(&menu));
                        let group = gtk::gio::SimpleActionGroup::new();
                        let action = gtk::gio::SimpleAction::new("forget", None);
                        let (remote, forgetting) = (remote.clone(), forgetting.clone());
                        action.connect_activate(move |_, _| {
                            let (remote, forgetting) = (remote.clone(), forgetting.clone());
                            let runtime = remote.app.runtime.handle().clone();
                            runtime.spawn(async move { remote.forget_computer(forgetting).await });
                        });
                        group.add_action(&action);
                        anchor.insert_action_group("playon", Some(&group));
                        popover.set_parent(&anchor);
                        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                        popover.popup();
                    });
                    line.add_controller(click);
                }
                rows.append(&line);
                let (env, computer) = (env.clone(), computer.clone());
                actions_now.push(Box::new(move || {
                    if !is_current {
                        choose(&env, &computer);
                    }
                }));
            }
            *actions.borrow_mut() = actions_now;
            let said = remote.problem();
            problem.set_text(said.as_deref().unwrap_or(""));
            problem.set_visible(said.is_some());
            // The computer is showing a code: ask for it.
            if let Some(pairing) = remote.pairing_with() {
                if !*asking.borrow() {
                    *asking.borrow_mut() = true;
                    let (remote, asking) = (remote.clone(), asking.clone());
                    crate::dialogs::prompt(
                        "Enter the Code",
                        Some(&format!("Type the code {} is showing.", pairing.name)),
                        "123 456",
                        "",
                        "Pair",
                        move |code| {
                            *asking.borrow_mut() = false;
                            let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                            let (remote, runtime) = (remote.clone(), remote.app.runtime.handle().clone());
                            runtime.spawn(async move { remote.finish_pairing(&digits).await });
                        },
                    );
                }
            }
        }
    };
    observe(&rows, fill.clone());
    // What the browser finds shows up while the picker is open.
    let weak = rows.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        if weak.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        fill();
        glib::ControlFlow::Continue
    });
    let _ = dialog;
}

/// With music playing here, the question: move it there, or just control it.
fn choose(env: &Env, computer: &Computer) {
    let Some(remote) = env.remote.clone() else { return };
    let reachable = computer.is_paired() || remote.paired_computers().iter().any(|c| c.id == computer.id);
    let has_queue = env.playback.with(|s| s.count > 0);
    if !reachable || remote.session().is_some() || !has_queue {
        let computer = computer.clone();
        remote.app.runtime.spawn({
            let remote = remote.clone();
            async move { remote.select(computer, false).await }
        });
        return;
    }
    let computer = computer.clone();
    crate::dialogs::alert(
        &format!("Play on {}", computer.name),
        None,
        &[
            ("cancel", "Cancel", adw::ResponseAppearance::Default),
            ("control", "Just Control It", adw::ResponseAppearance::Default),
            ("move", "Move What's Playing", adw::ResponseAppearance::Suggested),
        ],
        Some("move"),
        None,
        move |response| {
            if response == "cancel" {
                return;
            }
            let moving = response == "move";
            let (remote, computer) = (remote.clone(), computer.clone());
            remote.app.runtime.spawn({
                let remote = remote.clone();
                async move { remote.select(computer, moving).await }
            });
        },
    );
}

/// Back to this computer: bring what plays there, or leave it playing.
pub fn choose_here(env: &Env) {
    let Some(remote) = env.remote.clone() else { return };
    let Some(session) = remote.session() else { return };
    if session.mirror.lock().unwrap().queue().order.is_empty() {
        remote.app.runtime.spawn({
            let remote = remote.clone();
            async move { remote.play_here(false).await }
        });
        return;
    }
    crate::dialogs::alert(
        "Play on This Computer",
        None,
        &[
            ("cancel", "Cancel", adw::ResponseAppearance::Default),
            ("leave", "Leave It Playing There", adw::ResponseAppearance::Default),
            ("move", "Move What's Playing Here", adw::ResponseAppearance::Suggested),
        ],
        Some("move"),
        None,
        move |response| {
            if response == "cancel" {
                return;
            }
            let moving = response == "move";
            let remote = remote.clone();
            remote.app.runtime.spawn({
                let remote = remote.clone();
                async move { remote.play_here(moving).await }
            });
        },
    );
}
