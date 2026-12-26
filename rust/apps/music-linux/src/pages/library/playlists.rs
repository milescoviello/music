use super::*;
use crate::row_actions::RowActions;

fn playlist_row(env: &Env, playlist: &Playlist) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(56), Shape::Thumb);
    artwork.show_playlist(
        env,
        playlist.cover_art.as_deref(),
        &playlist.id,
        Size::Thumb,
        &playlist.name,
    );
    let mut parts = Vec::new();
    if let Some(count) = playlist.song_count {
        parts.push(format!("{count} songs"));
    }
    if let Some(d) = playlist.duration {
        parts.push(long_duration(d));
    }
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    names.append(&ellipsized(&playlist.name, &[]));
    names.append(&label(&parts.join(" · "), &["caption", "dim"]));
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&artwork.root);
    row.append(&names);
    margins(&row, 12, 6);
    let (e, p) = (env.clone(), playlist.clone());
    menus::context_menu(&row, move || Some(crate::actions::playlist(&e, &p)));
    row.upcast()
}

pub fn long_duration(seconds: i64) -> String {
    let (h, m) = (seconds / 3600, seconds % 3600 / 60);
    if h > 0 {
        format!("{h} hr {m} min")
    } else {
        format!("{m} min")
    }
}

fn draggable(row: &gtk::ListBoxRow, payload: String, on_drop: impl Fn(&str) -> bool + 'static) {
    let source = gtk::DragSource::new();
    source.set_actions(gtk::gdk::DragAction::MOVE);
    source.connect_prepare(move |_, _, _| Some(gtk::gdk::ContentProvider::for_value(&payload.to_value())));
    row.add_controller(source);
    let target = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
    target.connect_drop(move |_, value, _, _| value.get::<String>().map(|t| on_drop(&t)).unwrap_or(false));
    row.add_controller(target);
}

fn dropped(text: &str, prefix: &str) -> Option<usize> {
    text.strip_prefix(prefix)?.parse().ok()
}

pub fn playlist_list(env: &Env) -> Page {
    let app = env.app.clone();
    let pinned_heading = label("Pinned", &["heading"]);
    let pinned_list = boxed_list();
    let rest_heading = label("Playlists", &["heading"]);
    let list = boxed_list();
    let footer = label(
        "Playlists with a song from the chosen library, and empty ones. Drag one to move it.",
        &["caption", "dim"],
    );
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    for w in [
        pinned_heading.upcast_ref::<gtk::Widget>(),
        pinned_list.upcast_ref(),
        rest_heading.upcast_ref(),
        list.upcast_ref(),
        footer.upcast_ref(),
    ] {
        body.append(w);
    }
    margins(&body, 12, 24);
    let (pinned_actions, rest_actions) = (RowActions::on(&pinned_list), RowActions::on(&list));
    let open_row = |list: &gtk::ListBox, actions: &RowActions, env: &Env, playlist: &Playlist| -> gtk::ListBoxRow {
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&playlist_row(env, playlist)));
        row.set_activatable(true);
        let (e, p) = (env.clone(), playlist.clone());
        actions.add(&row, move || e.open(Destination::playlist(&p)));
        list.append(&row);
        row
    };
    let (e, pl, l, ph, rh, f) = (
        env.clone(),
        pinned_list.clone(),
        list.clone(),
        pinned_heading.clone(),
        rest_heading.clone(),
        footer.clone(),
    );
    env.hub.watch(&body, move |_, _| {
        let app = &e.app;
        let playlists = app.playlist_store.shown();
        let split = app.arranged(&playlists);
        while let Some(c) = pl.first_child() {
            pl.remove(&c);
        }
        pinned_actions.clear();
        for (index, playlist) in split.pinned.iter().enumerate() {
            let row = open_row(&pl, &pinned_actions, &e, playlist);
            let (a, shown) = (app.clone(), split.pinned.clone());
            draggable(&row, format!("pinned:{index}"), move |text| {
                let Some(from) = dropped(text, "pinned:").filter(|f| *f != index) else {
                    return false;
                };
                a.move_pinned(from, if from < index { index + 1 } else { index }, &shown);
                true
            });
        }
        while let Some(c) = l.first_child() {
            l.remove(&c);
        }
        rest_actions.clear();
        for (index, playlist) in split.rest.iter().enumerate() {
            let row = open_row(&l, &rest_actions, &e, playlist);
            let (a, shown) = (app.clone(), split.rest.clone());
            draggable(&row, format!("rest:{index}"), move |text| {
                let Some(from) = dropped(text, "rest:").filter(|f| *f != index) else {
                    return false;
                };
                a.move_rest(from, if from < index { index + 1 } else { index }, &shown);
                true
            });
        }
        ph.set_visible(!split.pinned.is_empty());
        pl.set_visible(!split.pinned.is_empty());
        rh.set_visible(!split.pinned.is_empty() && !split.rest.is_empty());
        if playlists.is_empty() {
            if app.playlist_store.is_loading() {
                let s = spinner(24);
                margins(&s, 24, 24);
                l.set_placeholder(Some(&s));
            } else {
                let page = adw::StatusPage::new();
                page.set_icon_name(Some("view-list-symbolic"));
                page.set_title("No Playlists");
                page.set_description(Some("Click + to make one, or add songs from any list."));
                page.add_css_class("compact");
                l.set_placeholder(Some(&page));
            }
        }
        f.set_visible(!playlists.is_empty());
    });
    let a = app.clone();
    env.load(async move { a.playlist_store.refresh_if_stale(&a, 60).await }, |_| {});
    let page = scrolling("Playlists", &body);
    let a = app.clone();
    let sort = menus::menu_button(
        "view-sort-descending-symbolic",
        &["flat"],
        "Sort Playlists",
        move || {
            let a = a.clone();
            vec![vec![menus::choice(
                "Sort",
                PlaylistSort::ALL
                    .iter()
                    .map(|s| (s.raw().to_string(), s.title().to_string()))
                    .collect(),
                a.playlist_sort().raw(),
                move |raw| {
                    if let Some(s) = PlaylistSort::from_raw(&raw) {
                        a.set_playlist_sort(s);
                    }
                },
            )]]
        },
    );
    let e = env.clone();
    let add = menus::menu_button("list-add-symbolic", &["flat"], "", move || {
        let e = e.clone();
        vec![vec![menus::action("New Playlist…", move || {
            crate::actions::new_playlist(&e, &[], "")
        })]]
    });
    let a = app.clone();
    let refresh = components::icon_button("view-refresh-symbolic", &["flat"], "Refresh", move || {
        let a2 = a.clone();
        a.runtime.spawn(async move { a2.playlist_store.load(&a2).await });
    });
    page.header.pack_end(&sort);
    page.header.pack_end(&add);
    page.header.pack_end(&refresh);
    page
}
