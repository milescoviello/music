use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use music_pictures::face::Face;
use music_pictures::shelf::{EXTENSION, Entry, Shelf};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::Env;
use crate::face_view::FaceView;
use crate::reactive::Observable;

const KEY: &str = "player.skin";
const CARD_WIDTH: i32 = 130;
const CARD_HEIGHT: i32 = 202;

thread_local! {
    static CHOICE: RefCell<Option<Observable<Option<String>>>> = const { RefCell::new(None) };
}

fn shelf(env: &Env) -> Shelf {
    Shelf::new(env.app.paths.root.join("Skins"))
}

pub fn choice(env: &Env) -> Observable<Option<String>> {
    CHOICE.with(|choice| {
        let kept = || env.app.settings.string(KEY).filter(|id| !id.is_empty());
        choice
            .borrow_mut()
            .get_or_insert_with(|| Observable::new(kept()))
            .clone()
    })
}

fn choose(env: &Env, id: Option<&str>) {
    env.app.settings.set(KEY, id.unwrap_or_default());
    choice(env).set(id.map(str::to_string));
}

pub fn open(env: &Env, id: &str) -> Option<Box<dyn Face>> {
    match shelf(env).open(id) {
        Ok(face) => Some(face),
        Err(why) => {
            env.toast(&format!("The skin could not be used: {why}"));
            None
        }
    }
}

pub fn present_picker(env: &Env) {
    let cards = gtk::FlowBox::new();
    cards.set_selection_mode(gtk::SelectionMode::None);
    cards.set_homogeneous(true);
    cards.set_max_children_per_line(4);
    cards.set_min_children_per_line(2);
    cards.set_valign(gtk::Align::Start);
    cards.set_row_spacing(12);
    cards.set_column_spacing(12);
    fill(env, &cards);

    let add = gtk::Button::with_label("Add a Skin\u{2026}");
    add.set_halign(gtk::Align::Center);
    let (e, shown) = (env.clone(), cards.clone());
    add.connect_clicked(move |_| add_one(&e, &shown));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.append(&cards);
    content.append(&add);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&content));
    scroller.set_vexpand(true);
    crate::dialogs::sheet("Skins", &scroller, 640, 620);
}

fn fill(env: &Env, cards: &gtk::FlowBox) {
    cards.remove_all();
    cards.append(&card(env, cards, None));
    for entry in shelf(env).entries() {
        cards.append(&card(env, cards, Some(entry)));
    }
}

fn card(env: &Env, cards: &gtk::FlowBox, entry: Option<Entry>) -> gtk::Widget {
    let face = entry.as_ref().and_then(|entry| shelf(env).open(&entry.id).ok());
    let picture: gtk::Widget = if entry.is_some() {
        let view = FaceView::new(env, Size::Card);
        view.show(face);
        view.area.set_can_target(false);
        view.area.clone().upcast()
    } else {
        let cover = ArtworkView::new(Some(CARD_WIDTH), Shape::Card);
        let song = env.playback.with(|state| state.current.clone());
        let art = song.as_ref().and_then(|song| song.cover_art.clone());
        let album = song.and_then(|song| song.album).unwrap_or_default();
        cover.show(env, art.as_deref(), Size::Card, &album);
        cover.root.set_vexpand(true);
        let middle = gtk::Box::new(gtk::Orientation::Vertical, 0);
        middle.append(&cover.root);
        middle.upcast()
    };
    picture.set_size_request(CARD_WIDTH, CARD_HEIGHT);

    let name = entry.as_ref().map_or("Cover", |entry| &entry.name);
    let title = gtk::Label::new(Some(name));
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let check = gtk::Image::from_icon_name("object-select-symbolic");
    check.add_css_class("accent");
    let caption = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    caption.set_halign(gtk::Align::Center);
    caption.append(&title);
    caption.append(&check);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&picture);
    content.append(&caption);
    let button = gtk::Button::new();
    button.set_child(Some(&content));
    button.add_css_class("flat");
    button.set_tooltip_text(
        entry
            .as_ref()
            .filter(|entry| !entry.by.is_empty())
            .map(|entry| format!("By {}", entry.by))
            .as_deref(),
    );
    let id = entry.as_ref().map(|entry| entry.id.clone());
    let (e, chosen) = (env.clone(), id.clone());
    button.connect_clicked(move |_| choose(&e, chosen.as_deref()));
    choice(env).watch(&check, move |check, current| check.set_visible(*current == id));

    let Some(own) = entry.filter(|entry| entry.is_own) else {
        return button.upcast();
    };
    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
    remove.set_tooltip_text(Some("Remove"));
    remove.add_css_class("circular");
    remove.set_halign(gtk::Align::End);
    remove.set_valign(gtk::Align::Start);
    let (e, shown) = (env.clone(), cards.clone());
    remove.connect_clicked(move |_| ask_to_remove(&e, &shown, own.clone()));
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&button));
    overlay.add_overlay(&remove);
    overlay.upcast()
}

fn ask_to_remove(env: &Env, cards: &gtk::FlowBox, entry: Entry) {
    let (env, cards) = (env.clone(), cards.clone());
    crate::dialogs::alert(
        &format!("Remove \u{201c}{}\u{201d}?", entry.name),
        Some("Its file is deleted from this computer."),
        &[
            ("cancel", "Cancel", adw::ResponseAppearance::Default),
            ("remove", "Remove", adw::ResponseAppearance::Destructive),
        ],
        None,
        None,
        move |answer| {
            if answer != "remove" {
                return;
            }
            if let Err(why) = shelf(&env).remove(&entry.id) {
                env.toast(&format!("The skin was not removed: {why}"));
            }
            if choice(&env).get().as_deref() == Some(entry.id.as_str()) {
                choose(&env, None);
            }
            fill(&env, &cards);
        },
    );
}

fn add_one(env: &Env, cards: &gtk::FlowBox) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Skins"));
    filter.add_suffix(EXTENSION);
    let dialog = gtk::FileDialog::new();
    dialog.set_title("Add a Skin");
    dialog.set_default_filter(Some(&filter));
    let (env, cards) = (env.clone(), Rc::new(cards.clone()));
    dialog.open(
        crate::dialogs::window().as_ref(),
        gtk::gio::Cancellable::NONE,
        move |chosen| {
            let Some(path) = chosen.ok().and_then(|file| file.path()) else {
                return;
            };
            match shelf(&env).add(&path) {
                Ok(id) => {
                    fill(&env, &cards);
                    choose(&env, Some(&id));
                }
                Err(why) => env.toast(&format!("The skin was not added: {why}")),
            }
        },
    );
}
