//! Add to Playlist: every playlist that can take songs, checked to add to, the ones that
//! have them all already ticked and greyed, in an order of its own the user can drag.
//! (Swift: `PlaylistPicker`.)

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::models::{Playlist, Song};
use music_engine::playlists::Membership;

use crate::env::Env;

#[derive(Default)]
struct Choice {
    chosen: HashSet<String>,
    full: HashSet<String>,
    rows: HashMap<String, (adw::ActionRow, gtk::CheckButton)>,
    order: Vec<Playlist>,
}

fn song_count(p: &Playlist) -> String {
    let n = p.song_count.unwrap_or(0);
    format!("{n} {}", if n == 1 { "song" } else { "songs" })
}

pub fn show(env: &Env, songs: &[Song], suggested: &str) {
    let app = env.app.clone();
    let subject = if songs.len() == 1 {
        format!("“{}”", songs[0].title)
    } else {
        format!("{} songs", songs.len())
    };
    let dialog = adw::AlertDialog::new(Some("Add to Playlist"), Some(&format!("Add {subject} to")));
    for (id, label, look) in [
        ("cancel", "Cancel", adw::ResponseAppearance::Default),
        ("new", "New Playlist…", adw::ResponseAppearance::Default),
        ("add", "Add", adw::ResponseAppearance::Suggested),
    ] {
        dialog.add_response(id, label);
        dialog.set_response_appearance(id, look);
    }
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("add", false);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let note = crate::components::label("", &["dim-label", "caption"]);
    note.set_wrap(true);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&list));
    scroller.set_propagate_natural_height(true);
    scroller.set_max_content_height(380);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let extra = gtk::Box::new(gtk::Orientation::Vertical, 8);
    extra.append(&scroller);
    extra.append(&note);
    dialog.set_extra_child(Some(&extra));
    let choice = Rc::new(RefCell::new(Choice::default()));

    let update_add = {
        let (dialog, choice) = (dialog.clone(), choice.clone());
        Rc::new(move || {
            let count = choice.borrow().chosen.len();
            dialog.set_response_enabled("add", count > 0);
            dialog.set_response_label(
                "add",
                &if count > 1 {
                    format!("Add to {count}")
                } else {
                    "Add".into()
                },
            );
        })
    };
    let fill = {
        let (app, list, note, choice, update_add) = (
            app.clone(),
            list.clone(),
            note.clone(),
            choice.clone(),
            update_add.clone(),
        );
        Rc::new(move || {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let writable = app.playlist_store.writable();
            let order = app.for_picker(&writable);
            {
                let mut c = choice.borrow_mut();
                c.rows.clear();
                c.order = order.clone();
            }
            let mut notes = Vec::new();
            if order.len() > 1 {
                notes.push("Drag a playlist to move it.");
            }
            if app.playlist_store.playlists().len() > writable.len() {
                notes.push("Smart playlists fill themselves, so they are not listed.");
            }
            note.set_text(&notes.join(" "));
            note.set_visible(!notes.is_empty());
            if order.is_empty() {
                let row = adw::ActionRow::new();
                row.set_title(if app.playlist_store.is_loading() {
                    "Loading playlists…"
                } else {
                    "No playlists yet"
                });
                list.append(&row);
                return;
            }
            for playlist in &order {
                let check = gtk::CheckButton::new();
                let (c, id, u) = (choice.clone(), playlist.id.clone(), update_add.clone());
                check.connect_toggled(move |b| {
                    {
                        let mut c = c.borrow_mut();
                        if c.full.contains(&id) {
                            return;
                        }
                        if b.is_active() {
                            c.chosen.insert(id.clone());
                        } else {
                            c.chosen.remove(&id);
                        }
                    }
                    u();
                });
                let row = adw::ActionRow::new();
                row.set_title(&playlist.name);
                row.set_subtitle("Checking…");
                row.add_prefix(&check);
                row.set_activatable_widget(Some(&check));
                if order.len() > 1 {
                    let handle = gtk::Image::from_icon_name("list-drag-handle-symbolic");
                    handle.add_css_class("dim-label");
                    handle.set_cursor_from_name(Some("grab"));
                    row.add_suffix(&handle);
                }
                list.append(&row);
                choice.borrow_mut().rows.insert(playlist.id.clone(), (row, check));
            }
        })
    };
    let read_membership = {
        let (env, choice, update_add, songs) = (env.clone(), choice.clone(), update_add.clone(), songs.to_vec());
        Rc::new(move || {
            for playlist in env.app.playlist_store.writable() {
                let (app, id) = (env.app.clone(), playlist.id.clone());
                let (choice, update_add, songs, p) =
                    (choice.clone(), update_add.clone(), songs.clone(), playlist.clone());
                env.load(
                    async move { app.playlist(&id).await.0.and_then(|d| d.entry) },
                    move |entries| {
                        let Some((row, check)) = choice.borrow().rows.get(&p.id).cloned() else {
                            return;
                        };
                        let Some(entries) = entries else {
                            row.set_subtitle(&song_count(&p));
                            return;
                        };
                        let held = Membership::of(&songs, &entries);
                        row.set_subtitle(&held.summary().unwrap_or_else(|| song_count(&p)));
                        if held.has_all() {
                            {
                                let mut c = choice.borrow_mut();
                                c.full.insert(p.id.clone());
                                c.chosen.remove(&p.id);
                            }
                            check.set_active(true);
                            row.set_sensitive(false);
                            update_add();
                        }
                    },
                );
            }
        })
    };
    reorder_by_dragging(&list, choice.clone(), {
        let app = app.clone();
        move |from, to, before| app.move_picker(from, if to > from { to + 1 } else { to }, &before)
    });
    fill();
    {
        let (app, fill, read, choice) = (app.clone(), fill.clone(), read_membership.clone(), choice.clone());
        let a = app.clone();
        env.load(
            async move { a.playlist_store.refresh_if_stale(&a, 60).await },
            move |_| {
                if choice.borrow().rows.is_empty() {
                    fill();
                }
                read();
            },
        );
    }
    let (e, songs, suggested, c, a) = (
        env.clone(),
        songs.to_vec(),
        suggested.to_string(),
        choice.clone(),
        app.clone(),
    );
    dialog.connect_response(None, move |_, response| match response {
        "add" => {
            let targets: Vec<Playlist> = {
                let c = c.borrow();
                c.order.iter().filter(|p| c.chosen.contains(&p.id)).cloned().collect()
            };
            let (a2, s) = (a.clone(), songs.clone());
            a.runtime
                .spawn(async move { a2.playlist_store.add(&a2, &s, &targets).await });
        }
        "new" => crate::actions::new_playlist(&e, &songs, &suggested),
        _ => {}
    });
    dialog.present(crate::dialogs::window().as_ref());
}

/// Dragging a row moves it, the rows making way as it goes; `moved` gets where it began,
/// where it ended, and the order before.
fn reorder_by_dragging(
    list: &gtk::ListBox,
    choice: Rc<RefCell<Choice>>,
    moved: impl Fn(usize, usize, Vec<Playlist>) + 'static,
) {
    let drag = gtk::GestureDrag::new();
    let press_y = Rc::new(Cell::new(0.0));
    let start: Rc<RefCell<Option<(usize, Vec<Playlist>)>>> = Rc::new(RefCell::new(None));
    let current = Rc::new(Cell::new(0usize));
    let bottoms: Rc<RefCell<Vec<f64>>> = Rc::new(RefCell::new(Vec::new()));
    let (py, st) = (press_y.clone(), start.clone());
    drag.connect_drag_begin(move |_, _, y| {
        py.set(y);
        *st.borrow_mut() = None;
    });
    let (l, py, st, cur, bt, ch) = (
        list.clone(),
        press_y.clone(),
        start.clone(),
        current.clone(),
        bottoms.clone(),
        choice.clone(),
    );
    drag.connect_drag_update(move |g, dx, dy| {
        let count = ch.borrow().order.len();
        if count < 2 {
            return;
        }
        if st.borrow().is_none() {
            if (dx * dx + dy * dy).sqrt() < 4.0 {
                return;
            }
            let Some(pressed) = l.row_at_y(py.get() as i32) else {
                return;
            };
            let index = pressed.index().max(0) as usize;
            if index >= count {
                return;
            }
            *bt.borrow_mut() = (0..count)
                .map(|i| {
                    l.row_at_index(i as i32)
                        .and_then(|r| r.compute_bounds(&l))
                        .map(|b| (b.y() + b.height()) as f64)
                        .unwrap_or(f64::INFINITY)
                })
                .collect();
            g.set_state(gtk::EventSequenceState::Claimed);
            *st.borrow_mut() = Some((index, ch.borrow().order.clone()));
            cur.set(index);
            pressed.add_css_class("dragging");
            l.set_cursor_from_name(Some("grabbing"));
        }
        let y = py.get() + dy;
        let b = bt.borrow();
        let target = b.iter().position(|bottom| y < *bottom).unwrap_or(b.len() - 1);
        if target == cur.get() || target >= count {
            return;
        }
        if let Some(row) = l.row_at_index(cur.get() as i32) {
            l.remove(&row);
            l.insert(&row, target as i32);
        }
        let mut c = ch.borrow_mut();
        let item = c.order.remove(cur.get());
        c.order.insert(target, item);
        cur.set(target);
    });
    let (l, st, cur) = (list.clone(), start, current);
    drag.connect_drag_end(move |_, _, _| {
        let Some((begun, before)) = st.borrow_mut().take() else {
            return;
        };
        if let Some(row) = l.row_at_index(cur.get() as i32) {
            row.remove_css_class("dragging");
        }
        l.set_cursor(None);
        if cur.get() != begun {
            moved(begun, cur.get(), before);
        }
    });
    list.add_controller(drag);
}
