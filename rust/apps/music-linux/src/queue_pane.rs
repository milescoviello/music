//! The play queue, Plexamp's way: tabs for the lyrics, BACK TO what already played, UP NEXT,
//! and RELATED tracks to the one playing. Autoplay's choices sit at the end of Up Next, with
//! the songs the selected one will play listed under them. (Swift: `QueuePane`.)

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use music_core::models::Song;
use music_engine::autoplay::AutoplayService;
use music_engine::guest_dj_service::GuestDJService;
use music_engine::runtime::QueueView;
use music_engine::similar_lists;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::Env;
use crate::menus::{self, Item};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    // Remembered by number, so Lyrics, which came later, comes last here.
    BackTo = 0,
    UpNext = 1,
    Related = 2,
    Lyrics = 3,
}

impl Tab {
    const SHOWN: [Tab; 4] = [Tab::Lyrics, Tab::BackTo, Tab::UpNext, Tab::Related];

    fn title(self) -> &'static str {
        match self {
            Tab::Lyrics => "LYRICS",
            Tab::BackTo => "BACK TO",
            Tab::UpNext => "UP NEXT",
            Tab::Related => "RELATED",
        }
    }

    fn from_raw(raw: i64) -> Option<Tab> {
        Tab::SHOWN.into_iter().find(|t| *t as i64 == raw)
    }

    fn name(self) -> String {
        (self as i64).to_string()
    }
}

const TAB_KEY: &str = "player.queueTab";
/// The next few hundred: a long queue as a list is a lag spike every time it is drawn.
const LIMIT: usize = 300;

pub struct QueuePane {
    pub root: gtk::Box,
    env: Env,
    pages: gtk::Stack,
    buttons: RefCell<Vec<(Tab, gtk::ToggleButton)>>,
    tab: Cell<Tab>,
    back_list: gtk::ListBox,
    up_next_list: gtk::ListBox,
    related_box: gtk::Box,
    empty: gtk::Label,
    back_empty: gtk::Label,
    autoplay: gtk::Box,
    related_for: RefCell<Option<String>>,
    related_generation: Cell<u64>,
    built_for: RefCell<Option<(u64, Option<String>, u64)>>,
    queue_generation: Cell<u64>,
    /// The player's, to light its Lyrics button while the tab shows.
    pub on_tab_changed: RefCell<Option<Box<dyn Fn()>>>,
    activations: RefCell<Vec<(gtk::ListBox, Vec<Rc<dyn Fn()>>)>>,
}

fn list() -> gtk::ListBox {
    let l = gtk::ListBox::new();
    l.set_selection_mode(gtk::SelectionMode::None);
    l
}

fn scroller(content: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    content.set_margin_start(6);
    content.set_margin_end(6);
    let s = gtk::ScrolledWindow::new();
    s.set_child(Some(content));
    s.set_hscrollbar_policy(gtk::PolicyType::Never);
    s.set_vexpand(true);
    s
}

fn clear_box(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

impl QueuePane {
    pub fn new(env: &Env) -> Rc<QueuePane> {
        let tab = env
            .app
            .settings
            .int(TAB_KEY)
            .and_then(Tab::from_raw)
            .unwrap_or(Tab::UpNext);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_homogeneous(true);
        bar.add_css_class("queue-tabs");
        let back_empty = gtk::Label::new(Some("Earlier tracks in the play queue\nwill show up here"));
        let empty = gtk::Label::new(None);
        for l in [&back_empty, &empty] {
            l.add_css_class("dim");
            l.set_xalign(0.5);
            l.set_justify(gtk::Justification::Center);
            l.set_wrap(true);
        }
        let pane = Rc::new(QueuePane {
            root: gtk::Box::new(gtk::Orientation::Vertical, 4),
            env: env.clone(),
            pages: gtk::Stack::new(),
            buttons: RefCell::new(Vec::new()),
            tab: Cell::new(tab),
            back_list: list(),
            up_next_list: list(),
            related_box: gtk::Box::new(gtk::Orientation::Vertical, 6),
            empty,
            back_empty,
            autoplay: gtk::Box::new(gtk::Orientation::Vertical, 8),
            related_for: RefCell::new(None),
            related_generation: Cell::new(0),
            built_for: RefCell::new(None),
            queue_generation: Cell::new(0),
            on_tab_changed: RefCell::new(None),
            activations: RefCell::new(Vec::new()),
        });
        let mut first: Option<gtk::ToggleButton> = None;
        for candidate in Tab::SHOWN {
            let button = gtk::ToggleButton::with_label(candidate.title());
            button.add_css_class("flat");
            button.add_css_class("queue-tab");
            if let Some(f) = &first {
                button.set_group(Some(f));
            } else {
                first = Some(button.clone());
            }
            bar.append(&button);
            pane.buttons.borrow_mut().push((candidate, button));
        }
        let back = gtk::Box::new(gtk::Orientation::Vertical, 8);
        back.append(&pane.back_list);
        back.append(&pane.back_empty);
        pane.pages.add_named(&scroller(&back), Some(&Tab::BackTo.name()));
        let up = gtk::Box::new(gtk::Orientation::Vertical, 12);
        up.append(&pane.up_next_list);
        up.append(&pane.empty);
        up.append(&pane.autoplay);
        pane.pages.add_named(&scroller(&up), Some(&Tab::UpNext.name()));
        pane.pages
            .add_named(&scroller(&pane.related_box), Some(&Tab::Related.name()));
        // The lyrics beside the cover, rather than in its place.
        let lyrics = crate::lyrics_pane::LyricsPane::new(env);
        pane.pages.add_named(&lyrics.root, Some(&Tab::Lyrics.name()));
        pane.pages.set_vexpand(true);
        pane.root.append(&bar);
        pane.root.append(&pane.pages);
        pane.root.add_css_class("queue-pane");
        crate::reactive::keep(&pane.root, pane.clone());

        for list in [&pane.back_list, &pane.up_next_list] {
            let weak = Rc::downgrade(&pane);
            list.connect_row_activated(move |list, row| {
                let Some(pane) = weak.upgrade() else { return };
                let action = pane
                    .activations
                    .borrow()
                    .iter()
                    .find(|(l, _)| l == list)
                    .and_then(|(_, a)| a.get(row.index().max(0) as usize).cloned());
                if let Some(action) = action {
                    action();
                }
            });
        }
        for (candidate, button) in pane.buttons.borrow().iter() {
            let weak = Rc::downgrade(&pane);
            let candidate = *candidate;
            button.connect_toggled(move |b| {
                if b.is_active()
                    && let Some(p) = weak.upgrade()
                {
                    p.show(candidate);
                }
            });
        }
        pane.select(tab);

        let weak = Rc::downgrade(&pane);
        env.playback.watch(&pane.root, move |_, s| {
            let Some(pane) = weak.upgrade() else { return };
            let dj = pane.env.hub.with(|h| h.guest_dj);
            let key = (s.queue_version, s.current.as_ref().map(|c| c.id.clone()), dj);
            if pane.built_for.borrow().as_ref() != Some(&key) {
                *pane.built_for.borrow_mut() = Some(key);
                pane.rebuild();
            }
            if pane.tab.get() == Tab::Related {
                pane.load_related();
            }
        });
        let weak = Rc::downgrade(&pane);
        let seen = Cell::new((u64::MAX, u64::MAX, u64::MAX, u64::MAX));
        env.hub.watch(&pane.root, move |_, hub| {
            let Some(pane) = weak.upgrade() else { return };
            let now = (hub.autoplay, hub.guest_dj, hub.opinions, hub.track_analysis);
            let was = seen.replace(now);
            if was.0 != now.0 {
                pane.rebuild_autoplay();
            }
            // Keys arriving for Up Next's warnings come as `track_analysis`.
            if was.1 != now.1 || was.2 != now.2 || was.3 != now.3 {
                *pane.built_for.borrow_mut() = None;
                pane.rebuild();
            }
        });
        pane
    }

    fn weak(self: &Rc<Self>) -> Weak<QueuePane> {
        Rc::downgrade(self)
    }

    /// Chooses a tab from outside: the player's Lyrics button, with the queue beside it.
    pub fn select(self: &Rc<Self>, target: Tab) {
        let button = self
            .buttons
            .borrow()
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, b)| b.clone());
        if let Some(b) = button {
            b.set_active(true);
        }
        self.show(target);
    }

    pub fn shows_lyrics(&self) -> bool {
        self.tab.get() == Tab::Lyrics
    }

    fn show(self: &Rc<Self>, target: Tab) {
        self.tab.set(target);
        self.env.app.settings.set(TAB_KEY, target as i64);
        self.pages.set_visible_child_name(&target.name());
        for (candidate, button) in self.buttons.borrow().iter() {
            if *candidate == target {
                button.add_css_class("selected");
            } else {
                button.remove_css_class("selected");
            }
        }
        if target == Tab::Related {
            self.load_related();
        }
        if let Some(f) = self.on_tab_changed.borrow().as_ref() {
            f();
        }
    }

    // MARK: Rows

    /// Plexamp's queue row: the cover, the title, the artist with the track's score, and a
    /// menu at the end.
    fn row(&self, song: &Song, actions: Vec<Item>, marked: bool, clash: bool) -> gtk::Box {
        let env = &self.env;
        let artwork = ArtworkView::new(Some(37), Shape::Thumb);
        artwork.show(
            env,
            song.cover_art.as_deref(),
            Size::Thumb,
            song.album.as_deref().unwrap_or(&song.title),
        );
        let stars = gtk::Label::new(None);
        stars.add_css_class("queue-stars");
        match env.app.opinions.score_of_song(&env.app, song) {
            Some(score) => stars.set_text(&crate::pages::opinions::glyph(&score)),
            None => stars.set_visible(false),
        }
        let artist = gtk::Label::new(Some(song.artist.as_deref().unwrap_or("")));
        artist.set_xalign(0.0);
        stars.set_xalign(0.0);
        artist.add_css_class("queue-artist");
        artist.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let subtitle = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        subtitle.append(&artist);
        subtitle.append(&stars);
        let title = gtk::Label::new(Some(&song.title));
        title.add_css_class("queue-title");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_xalign(0.0);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 1);
        names.append(&title);
        names.append(&subtitle);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.append(&artwork.root);
        line.append(&names);
        if marked {
            // Plexamp marks the Guest DJ's picks, so its taste can be told from yours.
            let icon = gtk::Image::from_icon_name("starred-symbolic");
            icon.set_pixel_size(12);
            icon.add_css_class("accent");
            icon.set_tooltip_text(Some(&format!(
                "Picked by {}",
                env.app.guest_dj.dj().map(|d| d.name()).unwrap_or("the DJ")
            )));
            icon.set_valign(gtk::Align::Center);
            line.append(&icon);
        }
        if clash {
            let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
            icon.set_pixel_size(12);
            icon.add_css_class("dim-label");
            icon.set_tooltip_text(Some("Its key doesn't mix with the song before it"));
            icon.set_valign(gtk::Align::Center);
            line.append(&icon);
        }
        let actions = Rc::new(RefCell::new(Some(actions)));
        let sections = {
            let (env, song, actions) = (env.clone(), song.clone(), actions.clone());
            Rc::new(move || {
                let mut sections = crate::actions::song(&env, &song, false, false, false);
                // The row's own actions are made once; the menu can open many times.
                let own = actions.borrow_mut().take();
                if let Some(own) = own
                    && !own.is_empty()
                {
                    sections.insert(0, own);
                }
                sections
            })
        };
        let s = sections.clone();
        let menu = menus::menu_button(
            "view-more-symbolic",
            &["flat", "circular", "queue-more"],
            "",
            move || s(),
        );
        menu.set_valign(gtk::Align::Center);
        line.append(&menu);
        line.add_css_class("queue-row");
        menus::context_menu(&line, move || Some(sections()));
        line
    }

    fn append(&self, list: &gtk::ListBox, row: &gtk::Box, activate: Rc<dyn Fn()>) {
        list.append(row);
        let mut activations = self.activations.borrow_mut();
        match activations.iter_mut().find(|(l, _)| l == list) {
            Some((_, a)) => a.push(activate),
            None => activations.push((list.clone(), vec![activate])),
        }
    }

    fn clear(&self, list: &gtk::ListBox) {
        list.remove_all();
        if let Some((_, a)) = self.activations.borrow_mut().iter_mut().find(|(l, _)| l == list) {
            a.clear();
        }
    }

    fn rebuild(self: &Rc<Self>) {
        let generation = self.queue_generation.get() + 1;
        self.queue_generation.set(generation);
        let weak = self.weak();
        let app = self.env.app.clone();
        self.env.load(
            async move { app.engine_ask(|e| QueueView::of(&e.playback, LIMIT)).await },
            move |view| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.queue_generation.get() == generation {
                    pane.show_queue(view.unwrap_or_default());
                }
            },
        );
    }

    fn command(
        &self,
        f: impl FnOnce(&mut music_engine::controller::PlaybackController) + Send + 'static,
    ) -> Rc<dyn Fn()> {
        let env = self.env.clone();
        let f = RefCell::new(Some(f));
        Rc::new(move || {
            if let Some(f) = f.borrow_mut().take() {
                env.command(f);
            }
        })
    }

    fn show_queue(self: &Rc<Self>, view: QueueView) {
        let position = view.position;
        // Back To: the most recent first, as Plexamp lists them.
        self.clear(&self.back_list);
        for (index, song) in &view.earlier {
            let index = *index;
            let actions = vec![
                Item::Action("Play Now".into(), self.command(move |p| p.jump(index))),
                // Moved, not copied: the song goes from here to straight after this one.
                Item::Action(
                    "Play Next".into(),
                    self.command(move |p| p.move_in_queue(index, position + 1)),
                ),
                Item::Destructive(
                    "Remove from Queue".into(),
                    self.command(move |p| p.remove_from_queue(index)),
                ),
            ];
            let row = self.row(song, actions, false, false);
            self.append(&self.back_list, &row, self.command(move |p| p.jump(index)));
        }
        self.back_empty.set_visible(view.earlier.is_empty());

        self.clear(&self.up_next_list);
        let generated = self.env.app.guest_dj.generated();
        // The song playing, then Up Next: each marked when its key clashes with the one before.
        let order: Vec<String> = self
            .env
            .playback
            .with(|s| s.current.as_ref().map(|c| c.id.clone()))
            .into_iter()
            .chain(view.up_next.iter().map(|(_, s)| s.id.clone()))
            .collect();
        let clashes = music_engine::queue_keys::QueueKeys::clashes(&self.env.app, &order);
        for (index, song) in &view.up_next {
            let index = *index;
            let mut actions = vec![Item::Action("Play Now".into(), self.command(move |p| p.jump(index)))];
            if index > position + 1 {
                actions.push(Item::Action(
                    "Move to Next".into(),
                    self.command(move |p| p.move_in_queue(index, position + 1)),
                ));
                actions.push(Item::Action(
                    "Move Up".into(),
                    self.command(move |p| p.move_in_queue(index, index - 1)),
                ));
            }
            if index + 1 < view.count {
                actions.push(Item::Action(
                    "Move Down".into(),
                    self.command(move |p| p.move_in_queue(index, index + 2)),
                ));
                actions.push(Item::Action(
                    "Move to End".into(),
                    self.command(move |p| p.move_to_end(index)),
                ));
            }
            actions.push(Item::Destructive(
                "Remove from Queue".into(),
                self.command(move |p| p.remove_from_queue(index)),
            ));
            let row = self.row(song, actions, generated.contains(&song.id), clashes.contains(&song.id));
            // Dragged onto another row, a song takes that row's place, as on the phone.
            let drag = gtk::DragSource::new();
            drag.set_actions(gtk::gdk::DragAction::MOVE);
            drag.connect_prepare(move |_, _, _| {
                Some(gtk::gdk::ContentProvider::for_value(&index.to_string().to_value()))
            });
            row.add_controller(drag);
            let drop = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
            let env = self.env.clone();
            drop.connect_drop(move |_, value, _, _| {
                let Some(from) = value.get::<String>().ok().and_then(|t| t.parse::<usize>().ok()) else {
                    return false;
                };
                if from == index || from <= position {
                    return false;
                }
                let to = if from < index { index + 1 } else { index };
                env.command(move |p| p.move_in_queue(from, to));
                true
            });
            row.add_controller(drop);
            self.append(&self.up_next_list, &row, self.command(move |p| p.jump(index)));
        }
        let autoplay = self.env.app.autoplay.view();
        let autoplay_showing = autoplay.is_active && !autoplay.options.is_empty();
        self.empty.set_text("Nothing queued");
        self.empty.set_visible(view.up_next.is_empty() && !autoplay_showing);
        self.autoplay.set_visible(autoplay_showing);
    }

    /// Plexamp's Related tab: the track's sonically similar, related and comfort-zone lists,
    /// fetched when the tab is first looked at for each track.
    fn load_related(self: &Rc<Self>) {
        let Some(song) = self.env.playback.with(|s| s.current.clone()) else {
            return;
        };
        if self.related_for.borrow().as_deref() == Some(song.id.as_str()) {
            return;
        }
        *self.related_for.borrow_mut() = Some(song.id.clone());
        let generation = self.related_generation.get() + 1;
        self.related_generation.set(generation);
        clear_box(&self.related_box);
        let spinner = crate::components::spinner(24);
        spinner.set_halign(gtk::Align::Center);
        spinner.set_margin_top(24);
        spinner.set_margin_bottom(24);
        self.related_box.append(&spinner);
        let app = self.env.app.clone();
        let weak = self.weak();
        let wanted = song.clone();
        self.env.load(
            async move { similar_lists::lists(&app, &wanted, 20).await },
            move |lists| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.related_generation.get() != generation {
                    return;
                }
                clear_box(&pane.related_box);
                if lists.is_empty() {
                    let l = gtk::Label::new(Some("There isn't another like it."));
                    l.add_css_class("dim");
                    l.set_xalign(0.5);
                    l.set_margin_top(24);
                    l.set_margin_bottom(24);
                    pane.related_box.append(&l);
                    return;
                }
                for (kind, songs) in lists {
                    let source = format!("{} · {}", kind.raw(), song.title);
                    let heading = gtk::Label::new(Some(&kind.heading().to_uppercase()));
                    heading.add_css_class("queue-heading");
                    heading.set_xalign(0.0);
                    heading.set_margin_start(6);
                    heading.set_margin_end(6);
                    heading.set_margin_top(6);
                    heading.set_margin_bottom(6);
                    pane.related_box.append(&heading);
                    let list = list();
                    let mut activations: Vec<Rc<dyn Fn()>> = Vec::new();
                    for (index, related) in songs.iter().enumerate() {
                        let play: Rc<dyn Fn()> = {
                            let (env, songs, source) = (pane.env.clone(), songs.clone(), source.clone());
                            Rc::new(move || env.play(songs.clone(), index, &source, false))
                        };
                        let next: Rc<dyn Fn()> = {
                            let (env, s) = (pane.env.clone(), related.clone());
                            Rc::new(move || {
                                let s = s.clone();
                                env.command(move |p| p.play_next(vec![s]));
                            })
                        };
                        let actions = vec![
                            Item::Action("Play Now".into(), play.clone()),
                            Item::Action("Play Next".into(), next),
                        ];
                        list.append(&pane.row(related, actions, false, false));
                        activations.push(play);
                    }
                    list.connect_row_activated(move |_, row| {
                        if let Some(a) = activations.get(row.index().max(0) as usize) {
                            a();
                        }
                    });
                    pane.related_box.append(&list);
                }
            },
        );
    }

    /// Plexamp's Autoplay carousel: what plays when the queue runs out.
    fn rebuild_autoplay(self: &Rc<Self>) {
        let view = self.env.app.autoplay.view();
        clear_box(&self.autoplay);
        if !view.is_active || view.options.is_empty() {
            self.autoplay.set_visible(false);
            let nothing_up = self.up_next_list.first_child().is_none();
            self.empty.set_visible(nothing_up);
            return;
        }
        let title = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let icon = gtk::Image::from_icon_name("media-playlist-repeat-symbolic");
        icon.set_pixel_size(14);
        title.append(&icon);
        let heading = gtk::Label::new(Some("Autoplay"));
        heading.add_css_class("heading");
        title.append(&heading);
        if view.is_adding {
            title.append(&crate::components::spinner(14));
        }
        title.set_margin_start(6);
        title.set_margin_end(6);
        self.autoplay.append(&title);

        let cards = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        for option in &view.options {
            let artwork = ArtworkView::new(Some(96), Shape::Card);
            artwork.show(&self.env, option.cover_art.as_deref(), Size::Thumb, &option.title);
            let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
            card.append(&artwork.root);
            let t = gtk::Label::new(Some(&option.title));
            t.add_css_class("caption-heading");
            let s = gtk::Label::new(Some(&option.subtitle));
            s.add_css_class("caption");
            s.add_css_class("dim");
            for l in [&t, &s] {
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
                l.set_max_width_chars(1);
                card.append(l);
            }
            card.set_size_request(96, -1);
            let button = gtk::Button::new();
            button.set_child(Some(&card));
            button.add_css_class("card-button");
            button.add_css_class("flat");
            if view.selected == Some(option.choice) {
                button.add_css_class("suggested-action");
            }
            let (app, choice) = (self.env.app.clone(), option.choice);
            button.connect_clicked(move |_| AutoplayService::select(&app, choice));
            cards.append(&button);
        }
        let strip = gtk::ScrolledWindow::new();
        strip.set_child(Some(&cards));
        strip.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        strip.set_propagate_natural_height(true);
        self.autoplay.append(&strip);

        // What the selected card will play when the queue runs out. Clicking one adds
        // them now and plays from it.
        if let Some(from) = view.upcoming_option.as_ref().filter(|_| !view.upcoming.is_empty()) {
            let then = gtk::Label::new(Some(&format!("Then, from {}:", from.title)));
            then.add_css_class("caption");
            then.add_css_class("dim");
            then.set_xalign(0.0);
            then.set_ellipsize(gtk::pango::EllipsizeMode::End);
            then.set_margin_start(6);
            then.set_margin_end(6);
            self.autoplay.append(&then);
            let list = list();
            let mut activations: Vec<Rc<dyn Fn()>> = Vec::new();
            for (index, song) in view.upcoming.iter().enumerate() {
                let app = self.env.app.clone();
                let play: Rc<dyn Fn()> = Rc::new(move || AutoplayService::play_from_upcoming(&app, index));
                list.append(&self.row(
                    song,
                    vec![Item::Action("Play from Here".into(), play.clone())],
                    false,
                    false,
                ));
                activations.push(play);
            }
            list.connect_row_activated(move |_, row| {
                if let Some(a) = activations.get(row.index().max(0) as usize) {
                    a();
                }
            });
            self.autoplay.append(&list);
        }
        self.autoplay.set_visible(true);
        self.empty.set_visible(false);
    }
}

/// The Guest DJ, for the player's menu: Off or one of the six.
pub fn dj_choice(env: &Env) -> Item {
    let dj = env.app.guest_dj.dj();
    let mut options = vec![("off".to_string(), "Off".to_string())];
    options.extend(
        music_engine::guest_dj::GuestDJ::ALL
            .iter()
            .map(|d| (d.raw().to_string(), d.name().to_string())),
    );
    let app = env.app.clone();
    menus::choice(
        &dj.map(|d| format!("Guest DJ — {}", d.name()))
            .unwrap_or_else(|| "Guest DJ".into()),
        options,
        dj.map(|d| d.raw()).unwrap_or("off"),
        move |id| {
            GuestDJService::set_dj(&app, music_engine::guest_dj::GuestDJ::from_raw(&id));
        },
    )
}
