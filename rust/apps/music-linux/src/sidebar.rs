//! The sidebar, the window's only way around: the library picker on top, then every section
//! in one column -- the four places, the library, playlists with the pinned ones under them,
//! browsing, and the listening charts.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::cache::LibraryScope;

use crate::env::{Destination, Env};
use crate::menus;
use crate::shell::Navigation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Search,
    Home,
    Downloads,
    Settings,
    Artists,
    Albums,
    Compilations,
    Soundtracks,
    Tracks,
    Favourites,
    Playlists,
    Genres,
    Moods,
    Labels,
    Live,
    Singles,
    Stations,
    Folders,
    TopTracks,
    TopAlbums,
    TopArtists,
    Stats,
    Ratings,
    Rank,
}

type Group = (Option<&'static str>, &'static [Section]);

impl Section {
    /// The sidebar's groups in order: a heading (none for the first) and their sections.
    pub const GROUPS: [Group; 5] = [
        (
            None,
            &[Section::Search, Section::Home, Section::Downloads, Section::Settings],
        ),
        (
            Some("Library"),
            &[
                Section::Artists,
                Section::Albums,
                Section::Compilations,
                Section::Soundtracks,
                Section::Tracks,
                Section::Favourites,
            ],
        ),
        (Some("Playlists"), &[Section::Playlists]),
        (
            Some("Browse"),
            &[
                Section::Genres,
                Section::Moods,
                Section::Labels,
                Section::Live,
                Section::Singles,
                Section::Stations,
                Section::Folders,
            ],
        ),
        (
            Some("Listening"),
            &[
                Section::TopTracks,
                Section::TopAlbums,
                Section::TopArtists,
                Section::Stats,
                Section::Ratings,
                Section::Rank,
            ],
        ),
    ];

    /// The sections whose pages are made with the window; the others are made when first opened.
    pub const FIRST: [Section; 4] = [Section::Search, Section::Home, Section::Downloads, Section::Settings];

    fn look(self) -> (&'static str, &'static str) {
        match self {
            Section::Search => ("Search", "system-search-symbolic"),
            Section::Home => ("Home", "go-home-symbolic"),
            Section::Downloads => ("Downloads", "folder-download-symbolic"),
            Section::Settings => ("Settings", "emblem-system-symbolic"),
            Section::Artists => ("Artists", "audio-input-microphone-symbolic"),
            Section::Albums => ("Albums", "media-optical-symbolic"),
            Section::Compilations => ("Compilations", "view-dual-symbolic"),
            Section::Soundtracks => ("Soundtracks", "camera-video-symbolic"),
            Section::Tracks => ("Tracks", "audio-x-generic-symbolic"),
            Section::Favourites => ("Favourites", "music-heart-symbolic"),
            Section::Playlists => ("Playlists", "view-list-symbolic"),
            Section::Genres => ("Genres", "view-app-grid-symbolic"),
            Section::Moods => ("Moods", "face-smile-symbolic"),
            Section::Labels => ("Record Labels", "music-tag-symbolic"),
            Section::Live => ("Live", "audio-speakers-symbolic"),
            Section::Singles => ("Singles & EPs", "media-optical-cd-audio-symbolic"),
            Section::Stations => ("Stations", "network-wireless-symbolic"),
            Section::Folders => ("Folders", "folder-symbolic"),
            Section::TopTracks => ("Top Tracks", "music-chart-symbolic"),
            Section::TopAlbums => ("Top Albums", "music-chart-symbolic"),
            Section::TopArtists => ("Top Artists", "music-chart-symbolic"),
            Section::Stats => ("Stats", "x-office-spreadsheet-symbolic"),
            Section::Ratings => ("Ratings & Notes", "starred-symbolic"),
            Section::Rank => ("Rank Songs", "view-sort-descending-symbolic"),
        }
    }

    fn title(self) -> &'static str {
        self.look().0
    }

    fn icon(self) -> &'static str {
        self.look().1
    }

    /// The name its page goes by in the window's stack of pages.
    pub fn name(self) -> String {
        format!("{self:?}").to_lowercase()
    }
}

pub fn make(env: &Env, window: &adw::ApplicationWindow, navigation: &Rc<Navigation>) -> adw::NavigationPage {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.add_css_class("sidebar-body");
    let mut lists: Vec<(gtk::ListBox, &'static [Section])> = Vec::new();
    for (heading, sections) in Section::GROUPS {
        if let Some(text) = heading {
            let label = gtk::Label::new(Some(text));
            label.add_css_class("sidebar-heading");
            label.set_xalign(0.0);
            body.append(&label);
        }
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("navigation-sidebar");
        for section in sections {
            list.append(&row(*section));
        }
        let nav = Rc::downgrade(navigation);
        list.connect_row_activated(move |_, row| {
            if let (Some(n), Some(section)) = (nav.upgrade(), sections.get(row.index().max(0) as usize)) {
                n.open(*section);
            }
        });
        body.append(&list);
        if sections.contains(&Section::Playlists) {
            body.append(&pinned(env));
        }
        lists.push((list, sections));
    }
    navigation.on_section(move |section| {
        for (list, sections) in &lists {
            let shown = sections.iter().position(|s| *s == section);
            match shown.and_then(|i| list.row_at_index(i as i32)) {
                Some(row) => list.select_row(Some(&row)),
                None => list.unselect_all(),
            }
        }
    });
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&body));
    scroller.set_vexpand(true);
    scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    header.pack_start(&library_picker(env, window));
    let page = adw::ToolbarView::new();
    page.add_top_bar(&header);
    page.set_content(Some(&scroller));
    page.add_css_class("sidebar-pane");
    let sidebar = adw::NavigationPage::new(&page, "Music");
    sidebar.set_tag(Some("sidebar"));
    sidebar
}

fn row(section: Section) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.append(&gtk::Image::from_icon_name(section.icon()));
    let label = gtk::Label::new(Some(section.title()));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.append(&label);
    row.upcast()
}

/// The library shown and the server it is on; its menu picks the library (when the server
/// has more than one folder), signs out or quits.
fn library_picker(env: &Env, window: &adw::ApplicationWindow) -> gtk::MenuButton {
    let (app, window) = (env.app.clone(), window.clone());
    let button = menus::menu_button(
        "pan-down-symbolic",
        &["flat", "library-picker"],
        "Library and Account",
        move || {
            let mut sections = Vec::new();
            if app.scope.is_switchable() {
                let options = app
                    .scope
                    .options()
                    .iter()
                    .map(|o| (o.cache_key(), o.short_name()))
                    .collect();
                let a = app.clone();
                sections.push(vec![menus::choice(
                    "Library",
                    options,
                    &app.library_scope().cache_key(),
                    move |key| {
                        if let Some(option) = a.scope.options().into_iter().find(|o| o.cache_key() == key) {
                            a.set_library_scope(&option);
                        }
                    },
                )]);
            }
            let a = app.clone();
            sections.push(vec![menus::action("Sign Out", move || a.sign_out())]);
            let w = window.clone();
            sections.push(vec![menus::action("Quit", move || {
                if let Some(application) = w.application() {
                    application.quit();
                }
            })]);
            sections
        },
    );
    let name = gtk::Label::new(None);
    name.add_css_class("library-name");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let server = gtk::Label::new(None);
    server.add_css_class("library-server");
    server.set_xalign(0.0);
    server.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let chevron = gtk::Image::from_icon_name("pan-down-symbolic");
    chevron.add_css_class("library-chevron");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    line.append(&server);
    line.append(&chevron);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&name);
    column.append(&line);
    button.set_child(Some(&column));
    let app = env.app.clone();
    env.hub.watch(&column, move |_, _| {
        let scope = app.library_scope();
        name.set_text(&match scope {
            LibraryScope::All => "Library".to_string(),
            _ => scope.short_name(),
        });
        let host = app.server_host();
        server.set_text(&host.as_deref().map(|h| format!("on {h}")).unwrap_or_default());
        server.set_visible(host.is_some());
    });
    button
}

/// The pinned playlists, under Playlists; hidden while none is pinned.
fn pinned(env: &Env) -> gtk::Widget {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("navigation-sidebar");
    list.add_css_class("pinned-list");
    let shown: Rc<RefCell<Vec<music_core::models::Playlist>>> = Rc::new(RefCell::new(Vec::new()));
    let (e, for_activate) = (env.clone(), shown.clone());
    list.connect_row_activated(move |_, row| {
        if let Some(p) = for_activate.borrow().get(row.index().max(0) as usize) {
            e.open(Destination::playlist(p));
        }
    });
    let e = env.clone();
    crate::reactive::watch2(&list, &env.pinned, &env.playlists, move |list, pinned, playlists| {
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        let found: Vec<_> = pinned
            .iter()
            .filter_map(|id| playlists.iter().find(|p| &p.id == id).cloned())
            .collect();
        list.set_visible(!found.is_empty());
        for playlist in &found {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let artwork = crate::artwork::ArtworkView::new(Some(22), crate::artwork::Shape::Thumb);
            artwork.show_playlist(
                &e,
                playlist.cover_art.as_deref(),
                &playlist.id,
                crate::artwork::Size::Thumb,
                &playlist.name,
            );
            row.append(&artwork.root);
            let name = gtk::Label::new(Some(&playlist.name));
            name.set_xalign(0.0);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.append(&name);
            list.append(&row);
        }
        *shown.borrow_mut() = found;
    });
    list.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_is_listed_once_under_its_own_name() {
        let listed: Vec<Section> = Section::GROUPS.iter().flat_map(|(_, s)| s.iter().copied()).collect();
        let mut names: Vec<String> = listed.iter().map(|s| s.name()).collect();
        names.sort();
        names.dedup();
        assert_eq!(
            names.len(),
            listed.len(),
            "a section listed twice, or two with one name"
        );
        assert_eq!(listed.len(), 24, "every section in the sidebar");
        assert!(Section::FIRST.iter().all(|s| listed.contains(s)));
    }
}
