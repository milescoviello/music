//! The window: the sidebar of sections and pinned playlists, the pages beside it, the player
//! bar under both. (Swift: `Shell`, `Navigation`.)

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_engine::app::Phase;

use crate::env::{Destination, Env};
use crate::page::Page;
use crate::pages;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Home,
    Library,
    Search,
    Downloads,
    Settings,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Home,
        Section::Library,
        Section::Search,
        Section::Downloads,
        Section::Settings,
    ];
    pub const LISTED: [Section; 4] = [Section::Home, Section::Search, Section::Library, Section::Downloads];

    pub fn title(self) -> &'static str {
        match self {
            Section::Home => "Home",
            Section::Library => "Library",
            Section::Search => "Search",
            Section::Downloads => "Downloads",
            Section::Settings => "Settings",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Section::Home => "go-home-symbolic",
            Section::Library => "folder-music-symbolic",
            Section::Search => "system-search-symbolic",
            Section::Downloads => "folder-download-symbolic",
            Section::Settings => "emblem-system-symbolic",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Section::Home => "home",
            Section::Library => "library",
            Section::Search => "search",
            Section::Downloads => "downloads",
            Section::Settings => "settings",
        }
    }
}

#[derive(Clone)]
struct Entry {
    page: adw::NavigationPage,
    name: String,
    section: Section,
}

/// Back and forward through what was opened, like a browser, thirty deep.
pub struct Navigation {
    pub view: gtk::Stack,
    entries: RefCell<Vec<Entry>>,
    index: Cell<isize>,
    roots: RefCell<HashMap<Section, Entry>>,
    opened: Cell<u64>,
    pub collapsed: Cell<bool>,
    history_buttons: RefCell<Vec<(gtk::Button, gtk::Button)>>,
    on_section: RefCell<Vec<Box<dyn Fn(Section)>>>,
    show_content: RefCell<Option<Box<dyn Fn(bool)>>>,
    scrollers: RefCell<HashMap<String, gtk::ScrolledWindow>>,
}

const HISTORY_LIMIT: usize = 30;

impl Navigation {
    fn new() -> Rc<Self> {
        let view = gtk::Stack::new();
        view.set_transition_type(gtk::StackTransitionType::None);
        view.set_hhomogeneous(false);
        view.set_vhomogeneous(false);
        Rc::new(Navigation {
            view,
            entries: RefCell::new(Vec::new()),
            index: Cell::new(-1),
            roots: RefCell::new(HashMap::new()),
            opened: Cell::new(0),
            collapsed: Cell::new(false),
            history_buttons: RefCell::new(Vec::new()),
            on_section: RefCell::new(Vec::new()),
            show_content: RefCell::new(None),
            scrollers: RefCell::new(HashMap::new()),
        })
    }

    fn current(&self) -> Option<Entry> {
        let i = self.index.get();
        (i >= 0)
            .then(|| self.entries.borrow().get(i as usize).cloned())
            .flatten()
    }

    pub fn section(&self) -> Section {
        self.current().map(|e| e.section).unwrap_or(Section::Home)
    }

    fn can_go_back(&self) -> bool {
        self.index.get() > 0
    }

    fn can_go_forward(&self) -> bool {
        self.index.get() < self.entries.borrow().len() as isize - 1
    }

    fn add_root(self: &Rc<Self>, section: Section, page: Page) {
        let entry = Entry {
            page: page.page.clone(),
            name: section.name().into(),
            section,
        };
        self.view.add_named(&page.page, Some(section.name()));
        if let Some(s) = page.scroller {
            self.scrollers.borrow_mut().insert(entry.name.clone(), s);
        }
        self.add_buttons(&page.header);
        self.roots.borrow_mut().insert(section, entry);
    }

    pub fn push(self: &Rc<Self>, page: Page) {
        self.opened.set(self.opened.get() + 1);
        let entry = Entry {
            page: page.page.clone(),
            name: format!("page-{}", self.opened.get()),
            section: self.section(),
        };
        self.view.add_named(&page.page, Some(&entry.name));
        self.add_buttons(&page.header);
        self.go(entry);
    }

    pub fn open(self: &Rc<Self>, section: Section) {
        let Some(root) = self.roots.borrow().get(&section).cloned() else {
            return;
        };
        if self.current().map(|c| c.name) == Some(root.name.clone()) {
            // Again on the section already shown: back to its top.
            if let Some(s) = self.scrollers.borrow().get(&root.name) {
                s.vadjustment().set_value(0.0);
            }
            return;
        }
        self.go(root);
    }

    fn go_back(self: &Rc<Self>) {
        if !self.can_go_back() {
            if self.collapsed.get() {
                if let Some(f) = self.show_content.borrow().as_ref() {
                    f(false);
                }
            }
            return;
        }
        self.index.set(self.index.get() - 1);
        self.show();
    }

    fn go_forward(self: &Rc<Self>) {
        if !self.can_go_forward() {
            return;
        }
        self.index.set(self.index.get() + 1);
        self.show();
    }

    fn go(self: &Rc<Self>, entry: Entry) {
        let mut entries = self.entries.borrow_mut();
        let cut = ((self.index.get() + 1).max(0) as usize).min(entries.len());
        let mut dropped: Vec<Entry> = entries.drain(cut..).collect();
        entries.push(entry);
        if entries.len() > HISTORY_LIMIT {
            let extra = entries.len() - HISTORY_LIMIT;
            dropped.extend(entries.drain(..extra));
        }
        self.index.set(entries.len() as isize - 1);
        let kept: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
        drop(entries);
        self.show();
        let roots: Vec<String> = self.roots.borrow().values().map(|e| e.name.clone()).collect();
        for old in dropped {
            if !roots.contains(&old.name) && !kept.contains(&old.name) {
                self.view.remove(&old.page);
            }
        }
    }

    fn show(&self) {
        let Some(entry) = self.current() else { return };
        self.view.set_visible_child_name(&entry.name);
        if let Some(f) = self.show_content.borrow().as_ref() {
            f(true);
        }
        self.refresh_buttons();
        for f in self.on_section.borrow().iter() {
            f(entry.section);
        }
    }

    fn refresh_buttons(&self) {
        let (back, forward) = (self.can_go_back() || self.collapsed.get(), self.can_go_forward());
        for (b, f) in self.history_buttons.borrow().iter() {
            b.set_sensitive(back);
            f.set_sensitive(forward);
        }
    }

    pub fn add_buttons(self: &Rc<Self>, header: &adw::HeaderBar) {
        let back = gtk::Button::from_icon_name("go-previous-symbolic");
        back.add_css_class("flat");
        back.set_tooltip_text(Some("Back"));
        let forward = gtk::Button::from_icon_name("go-next-symbolic");
        forward.add_css_class("flat");
        forward.set_tooltip_text(Some("Forward"));
        let me = Rc::downgrade(self);
        back.connect_clicked(move |_| {
            if let Some(n) = me.upgrade() {
                n.go_back();
            }
        });
        let me = Rc::downgrade(self);
        forward.connect_clicked(move |_| {
            if let Some(n) = me.upgrade() {
                n.go_forward();
            }
        });
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        buttons.add_css_class("history-buttons");
        buttons.append(&back);
        buttons.append(&forward);
        header.set_show_back_button(false);
        header.pack_start(&buttons);
        self.history_buttons.borrow_mut().push((back, forward));
        self.refresh_buttons();
    }
}

pub struct Shell {
    pub window: adw::ApplicationWindow,
    backdrop: Rc<crate::backdrop::Backdrop>,
    last_backdrop: RefCell<Option<(Option<String>, bool)>>,
    env: Env,
    root: adw::Bin,
    toasts: adw::ToastOverlay,
    navigation: RefCell<Option<Rc<Navigation>>>,
    split: RefCell<Option<adw::NavigationSplitView>>,
    built_for: Cell<Option<Phase>>,
}

impl Shell {
    pub fn new(application: &adw::Application, env: Env) -> Rc<Self> {
        let window = adw::ApplicationWindow::new(application);
        window.set_title(Some("Music"));
        let root = adw::Bin::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&root));
        let backdrop = crate::backdrop::Backdrop::new(&env);
        backdrop.root.add_overlay(&toasts);
        backdrop.root.set_measure_overlay(&toasts, true);
        window.set_content(Some(&backdrop.root));
        // Played covers drive the backdrop through `refresh_backdrop`, which also looks at the
        // page open: Swift's "the page's own cover where it has one, else the song's".
        let b = backdrop.clone();
        window.connect_is_active_notify(move |w| b.active.set(w.is_active()));
        let shell = Rc::new(Shell {
            window,
            backdrop,
            last_backdrop: RefCell::new(None),
            env: env.clone(),
            root,
            toasts,
            navigation: RefCell::new(None),
            split: RefCell::new(None),
            built_for: Cell::new(None),
        });
        shell.restore_size();
        let weak = Rc::downgrade(&shell);
        env.phase.watch(&shell.window, move |_, phase| {
            if let Some(s) = weak.upgrade() {
                s.show(*phase);
            }
        });
        let weak = Rc::downgrade(&shell);
        let weak = Rc::downgrade(&shell);
        env.playback.watch(&shell.window, move |_, _| {
            if let Some(s) = weak.upgrade() {
                s.refresh_backdrop();
            }
        });
        let weak = Rc::downgrade(&shell);
        env.shows_player.watch(&shell.window, move |_, _| {
            if let Some(s) = weak.upgrade() {
                s.refresh_backdrop();
            }
        });
        let weak = Rc::downgrade(&shell);
        crate::pages::album::on_cover_change(move || {
            if let Some(s) = weak.upgrade() {
                s.refresh_backdrop();
            }
        });
        let weak = Rc::downgrade(&shell);
        env.set_toaster(move |text| {
            if let Some(s) = weak.upgrade() {
                s.toasts.add_toast(adw::Toast::new(text));
            }
        });
        // What the stores have to say ("Added to …"), as Swift's toasts of `lastMessage`.
        let shown = Rc::new(std::cell::Cell::new(None::<u64>));
        let e = env.clone();
        env.hub.watch(&shell.window, move |_, hub| {
            if let Some((n, text)) = &hub.message {
                if shown.get() != Some(*n) {
                    shown.set(Some(*n));
                    e.toast(text);
                }
            }
            // Music asked for from Soulseek is in the library: said once, wherever he is.
            if let Some(landed) = e.app.grab.landed() {
                e.app.grab.dismiss_landed();
                e.toast(&format!(
                    "\u{201c}{}\u{201d} is in your library",
                    landed.title.as_deref().unwrap_or("")
                ));
            }
        });
        let weak = Rc::downgrade(&shell);
        shell.window.connect_close_request(move |_| {
            if let Some(s) = weak.upgrade() {
                s.save_size();
            }
            glib::Propagation::Proceed
        });
        // Kept alive by the window.
        let keep = shell.clone();
        shell.window.connect_destroy(move |_| {
            let _ = &keep;
        });
        shell
    }

    pub fn present(&self) {
        self.window.present();
    }

    fn restore_size(&self) {
        let s = &self.env.app.settings;
        let width = s.int("window.width").unwrap_or(1100) as i32;
        let height = s.int("window.height").unwrap_or(760) as i32;
        self.window.set_default_size(width.max(360), height.max(300));
        if s.bool_or("window.maximized", false) {
            self.window.maximize();
        }
    }

    pub fn save_size(&self) {
        let s = &self.env.app.settings;
        let maximized = self.window.is_maximized();
        s.set("window.maximized", maximized);
        if !maximized {
            let (w, h) = self.window.default_size();
            if w > 0 && h > 0 {
                s.set("window.width", w as i64);
                s.set("window.height", h as i64);
            }
        }
    }

    fn show(self: &Rc<Self>, phase: Phase) {
        if self.built_for.get() == Some(phase) {
            return;
        }
        self.built_for.set(Some(phase));
        match phase {
            Phase::Loading => {
                let spinner = adw::Spinner::new();
                spinner.set_size_request(48, 48);
                spinner.set_halign(gtk::Align::Center);
                spinner.set_valign(gtk::Align::Center);
                self.root.set_child(Some(&spinner));
            }
            Phase::NeedsSetup => {
                *self.navigation.borrow_mut() = None;
                self.root.set_child(Some(&pages::setup::make(&self.env)));
            }
            Phase::Ready => {
                let main = self.make_main();
                self.root.set_child(Some(&main));
            }
        }
    }

    /// The backdrop's colours: the page's own cover where it has one (an album, an artist),
    /// else the playing song's; the player always the playing song's. The accent follows only
    /// the playing song.
    fn refresh_backdrop(self: &Rc<Self>) {
        let playing = self
            .env
            .playback
            .with(|p| p.current.as_ref().and_then(|c| c.cover_art.clone()));
        let has_queue = self.env.playback.with(|p| p.count > 0);
        let open = self.env.shows_player.get() && has_queue;
        let page_cover = self
            .navigation
            .borrow()
            .as_ref()
            .and_then(|n| n.view.visible_child())
            .and_then(|w| w.downcast::<adw::NavigationPage>().ok())
            .and_then(|p| crate::pages::album::page_cover(&p));
        let cover = if open {
            playing.clone()
        } else {
            page_cover.or_else(|| playing.clone())
        };
        let wanted = (cover.clone(), cover == playing);
        if self.last_backdrop.borrow().as_ref() == Some(&wanted) {
            return;
        }
        *self.last_backdrop.borrow_mut() = Some(wanted);
        self.backdrop.show(&self.env, cover.as_deref(), cover == playing);
    }

    fn make_main(self: &Rc<Self>) -> gtk::Widget {
        let navigation = Navigation::new();
        *self.navigation.borrow_mut() = Some(navigation.clone());
        let weak = Rc::downgrade(self);
        navigation.view.connect_visible_child_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh_backdrop();
            }
        });
        let nav = Rc::downgrade(&navigation);
        self.env.set_go_back(move || {
            if let Some(n) = nav.upgrade() {
                n.go_back();
            }
        });
        let nav = Rc::downgrade(&navigation);
        self.env.set_nav_buttons(move |header| {
            if let Some(n) = nav.upgrade() {
                n.add_buttons(header);
            }
        });
        for section in Section::ALL {
            navigation.add_root(section, pages::root(section, &self.env));
        }
        let nav = Rc::downgrade(&navigation);
        let env = self.env.clone();
        self.env.set_navigator(move |destination: Destination| {
            if let Some(n) = nav.upgrade() {
                if destination == Destination::Settings {
                    n.open(Section::Settings);
                    return;
                }
                n.push(pages::make(&destination, &env));
            }
        });
        let sidebar = self.make_sidebar(&navigation);
        let content = adw::NavigationPage::new(&navigation.view, "Music");
        content.set_tag(Some("content"));
        let split = adw::NavigationSplitView::new();
        split.set_sidebar(Some(&sidebar));
        split.set_content(Some(&content));
        split.set_min_sidebar_width(200.0);
        split.set_max_sidebar_width(280.0);
        split.set_sidebar_width_fraction(0.22);
        *self.split.borrow_mut() = Some(split.clone());
        let split_for_nav = split.clone();
        *navigation.show_content.borrow_mut() = Some(Box::new(move |shows| split_for_nav.set_show_content(shows)));
        let breakpoint =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 600sp").expect("a condition"));
        breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
        self.window.add_breakpoint(breakpoint);
        let nav = Rc::downgrade(&navigation);
        split.connect_collapsed_notify(move |s| {
            if let Some(n) = nav.upgrade() {
                n.collapsed.set(s.is_collapsed());
                n.refresh_buttons();
            }
        });
        let main = adw::ToolbarView::new();
        main.add_top_bar(&offline_banner(&self.env, &navigation));
        main.set_content(Some(&split));
        let player = crate::now_playing::NowPlaying::new(&self.env);
        let bar = crate::player_bar::make(&self.env, &player);
        let layer = player_layer(&self.env, &main, &player.root, &bar);
        crate::reactive::keep(&layer, player);
        navigation.open(Section::Home);
        layer.upcast()
    }

    fn make_sidebar(self: &Rc<Self>, navigation: &Rc<Navigation>) -> adw::NavigationPage {
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("navigation-sidebar");
        for section in Section::LISTED {
            list.append(&sidebar_row(section, &self.env));
        }
        let nav = Rc::downgrade(navigation);
        list.connect_row_activated(move |_, row| {
            if let Some(n) = nav.upgrade() {
                let section = Section::LISTED[row.index().max(0) as usize];
                n.open(section);
            }
        });
        let settings = gtk::ListBox::new();
        settings.set_selection_mode(gtk::SelectionMode::Single);
        settings.add_css_class("navigation-sidebar");
        settings.append(&sidebar_row(Section::Settings, &self.env));
        let nav = Rc::downgrade(navigation);
        settings.connect_row_activated(move |_, _| {
            if let Some(n) = nav.upgrade() {
                n.open(Section::Settings);
            }
        });
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&list);
        body.append(&self.pinned_list());
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("Music", "")));
        let menu = gio::Menu::new();
        let section = gio::Menu::new();
        section.append(Some("Settings"), Some("win.open-settings"));
        menu.append_section(None, &section);
        let account = gio::Menu::new();
        account.append(Some("Sign Out"), Some("win.sign-out"));
        menu.append_section(None, &account);
        let quit = gio::Menu::new();
        quit.append(Some("Quit"), Some("app.quit"));
        menu.append_section(None, &quit);
        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("open-menu-symbolic");
        menu_button.add_css_class("flat");
        menu_button.set_menu_model(Some(&menu));
        header.pack_end(&menu_button);
        self.install_window_actions(navigation);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&body));
        scroller.set_vexpand(true);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&scroller);
        settings.set_margin_bottom(6);
        column.append(&settings);
        let page = adw::ToolbarView::new();
        page.add_top_bar(&header);
        page.set_content(Some(&column));
        page.add_css_class("sidebar-pane");
        let (l, s) = (list.clone(), settings.clone());
        navigation.on_section.borrow_mut().push(Box::new(move |section| {
            l.unselect_all();
            s.unselect_all();
            if let Some(i) = Section::LISTED.iter().position(|x| *x == section) {
                if let Some(row) = l.row_at_index(i as i32) {
                    l.select_row(Some(&row));
                }
            } else if section == Section::Settings {
                if let Some(row) = s.row_at_index(0) {
                    s.select_row(Some(&row));
                }
            }
        }));
        let sidebar = adw::NavigationPage::new(&page, "Music");
        sidebar.set_tag(Some("sidebar"));
        sidebar
    }

    fn install_window_actions(self: &Rc<Self>, navigation: &Rc<Navigation>) {
        let open_settings = gio::SimpleAction::new("open-settings", None);
        let nav = Rc::downgrade(navigation);
        open_settings.connect_activate(move |_, _| {
            if let Some(n) = nav.upgrade() {
                n.open(Section::Settings);
            }
        });
        self.window.add_action(&open_settings);
        let sign_out = gio::SimpleAction::new("sign-out", None);
        let app = self.env.app.clone();
        sign_out.connect_activate(move |_, _| app.sign_out());
        self.window.add_action(&sign_out);
    }

    fn pinned_list(&self) -> gtk::Widget {
        let heading = gtk::Label::new(Some("Pinned"));
        heading.add_css_class("sidebar-heading");
        heading.set_xalign(0.0);
        heading.set_margin_top(18);
        heading.set_margin_bottom(4);
        heading.set_margin_start(18);
        heading.set_margin_end(12);
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("navigation-sidebar");
        list.add_css_class("pinned-list");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&heading);
        column.append(&list);
        let shown: Rc<RefCell<Vec<music_core::models::Playlist>>> = Rc::new(RefCell::new(Vec::new()));
        let env = self.env.clone();
        let for_activate = shown.clone();
        list.connect_row_activated(move |_, row| {
            if let Some(p) = for_activate.borrow().get(row.index().max(0) as usize) {
                env.open(Destination::playlist(p));
            }
        });
        let env = self.env.clone();
        crate::reactive::watch2(
            &column,
            &self.env.pinned,
            &self.env.playlists,
            move |column, pinned, playlists| {
                while let Some(child) = list.first_child() {
                    list.remove(&child);
                }
                let found: Vec<_> = pinned
                    .iter()
                    .filter_map(|id| playlists.iter().find(|p| &p.id == id).cloned())
                    .collect();
                column.set_visible(!found.is_empty());
                for playlist in &found {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                    let artwork = crate::artwork::ArtworkView::new(Some(32), crate::artwork::Shape::Thumb);
                    artwork.show_playlist(
                        &env,
                        playlist.cover_art.as_deref(),
                        &playlist.id,
                        crate::artwork::Size::Thumb,
                        &playlist.name,
                    );
                    row.append(&artwork.root);
                    let name = gtk::Label::new(Some(&playlist.name));
                    name.set_hexpand(true);
                    name.set_xalign(0.0);
                    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    row.append(&name);
                    row.set_margin_start(6);
                    row.set_margin_end(6);
                    row.set_margin_top(2);
                    row.set_margin_bottom(2);
                    list.append(&row);
                }
                *shown.borrow_mut() = found;
            },
        );
        column.upcast()
    }
}

fn sidebar_row(section: Section, _env: &Env) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&gtk::Image::from_icon_name(section.icon()));
    let label = gtk::Label::new(Some(section.title()));
    label.set_hexpand(true);
    label.set_xalign(0.0);
    row.append(&label);
    row.set_margin_start(6);
    row.set_margin_end(6);
    row.set_margin_top(6);
    row.set_margin_bottom(6);
    if section == Section::Downloads {
        let badge = gtk::Label::new(None);
        badge.add_css_class("badge");
        badge.set_valign(gtk::Align::Center);
        badge.set_visible(false);
        row.append(&badge);
    }
    row.upcast()
}

use gtk4::gio;
use gtk4::glib;

/// The player over the window, Plexamp's way: the bar along the bottom while browsing, and
/// the full player sliding up to fill the whole window, its own top bar standing in for the
/// header bar. Pages of a stack that is not homogeneous, so only the one showing sets the
/// window's smallest size. (Swift: `PlayerLayer`.)
/// Says the app is offline, once, at the top, with the way to what still plays. (Swift:
/// `Shell.offlineBanner`.)
fn offline_banner(env: &Env, navigation: &Rc<Navigation>) -> adw::Banner {
    let banner = adw::Banner::new("");
    banner.set_button_label(Some("Downloads"));
    let nav = Rc::downgrade(navigation);
    banner.connect_button_clicked(move |_| {
        if let Some(n) = nav.upgrade() {
            n.open(Section::Downloads);
        }
    });
    let app = env.app.clone();
    let refresh = move |banner: &adw::Banner, hub: &crate::env::Hub| {
        let offline = !hub.online || hub.cached_data;
        let count = app.downloads.lock().unwrap().catalog().entries.len();
        // A network, and a server that did not answer, is not "offline".
        let state = if hub.online {
            "The server isn\u{2019}t answering \u{2014} showing saved copies".to_string()
        } else if count > 0 {
            format!(
                "Offline \u{2014} {count} downloaded {} available",
                if count == 1 { "track" } else { "tracks" }
            )
        } else {
            "Offline \u{2014} nothing is downloaded yet".to_string()
        };
        // So nothing done offline looks lost.
        let title = match music_core::outbox::waiting_text(&app.outbox.summary()) {
            Some(waiting) => format!("{state} \u{b7} {waiting}"),
            None => state,
        };
        banner.set_title(&title);
        banner.set_revealed(offline);
    };
    let refresh = Rc::new(refresh);
    {
        let refresh = refresh.clone();
        env.hub.watch(&banner, move |b, hub| refresh(b, hub));
    }
    // What is waiting to sync grows while offline; the outbox has no event of its own.
    let weak = banner.downgrade();
    let hub = env.hub.clone();
    gtk::glib::timeout_add_seconds_local(5, move || {
        let Some(banner) = weak.upgrade() else {
            return gtk::glib::ControlFlow::Break;
        };
        if banner.is_revealed() {
            hub.with(|h| refresh(&banner, h));
        }
        gtk::glib::ControlFlow::Continue
    });
    banner
}

fn player_layer(
    env: &Env,
    content: &impl IsA<gtk::Widget>,
    player: &impl IsA<gtk::Widget>,
    bar: &impl IsA<gtk::Widget>,
) -> gtk::Stack {
    let revealer = gtk::Revealer::new();
    revealer.set_child(Some(bar));
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideUp);
    let library = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_vexpand(true);
    library.append(content);
    library.append(&revealer);
    let root = gtk::Stack::new();
    root.set_hhomogeneous(false);
    root.set_vhomogeneous(false);
    root.set_transition_duration(250);
    root.add_named(&library, Some("library"));
    root.add_named(player, Some("player"));
    root.set_visible_child_name("library");
    let open = std::rc::Rc::new(std::cell::Cell::new(false));
    let apply = {
        let (root, revealer, open, env) = (root.clone(), revealer.clone(), open.clone(), env.clone());
        std::rc::Rc::new(move || {
            let has_queue = env.playback.with(|s| s.count > 0);
            revealer.set_reveal_child(has_queue);
            let wanted = env.shows_player.get() && has_queue;
            if wanted == open.get() {
                return;
            }
            open.set(wanted);
            root.set_transition_type(if wanted {
                gtk::StackTransitionType::OverUp
            } else {
                gtk::StackTransitionType::UnderDown
            });
            root.set_visible_child_name(if wanted { "player" } else { "library" });
        })
    };
    let a = apply.clone();
    env.playback.watch(&root, move |_, _| a());
    env.shows_player.watch(&root, move |_, _| apply());
    root
}
