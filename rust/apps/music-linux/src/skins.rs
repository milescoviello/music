use std::cell::RefCell;
use std::thread::LocalKey;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use music_pictures::classic::Classic;
use music_pictures::face::Face;
use music_pictures::shelf::{CLASSIC_EXTENSION, EXTENSION, Entry, PLAIN, Shelf};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::Env;
use crate::face_view::FaceView;
use crate::reactive::Observable;

const KEY: &str = "player.skin";
const CLASSIC_KEY: &str = "classic.skin";
const CARD_WIDTH: i32 = 130;
const CARD_HEIGHT: i32 = 202;
const CLASSIC_WIDTH: i32 = 206;
const CLASSIC_HEIGHT: i32 = 87;

thread_local! {
    static CHOICE: RefCell<Option<Observable<Option<String>>>> = const { RefCell::new(None) };
    static CLASSIC: RefCell<Option<Observable<Option<String>>>> = const { RefCell::new(None) };
}

fn shelf(env: &Env) -> Shelf {
    Shelf::new(env.app.paths.root.join("Skins"))
}

type Choice = Observable<Option<String>>;
type Kept = LocalKey<RefCell<Option<Choice>>>;

fn kept(env: &Env, kept: &'static Kept, key: &str) -> Choice {
    kept.with(|choice| {
        let read = || env.app.settings.string(key).filter(|id| !id.is_empty());
        choice
            .borrow_mut()
            .get_or_insert_with(|| Observable::new(read()))
            .clone()
    })
}

pub fn choice(env: &Env) -> Choice {
    kept(env, &CHOICE, KEY)
}

fn classic_choice(env: &Env) -> Choice {
    kept(env, &CLASSIC, CLASSIC_KEY)
}

fn choose(env: &Env, id: Option<&str>) {
    env.app.settings.set(KEY, id.unwrap_or_default());
    choice(env).set(id.map(str::to_string));
}

fn choose_classic(env: &Env, id: &str) {
    env.app.settings.set(CLASSIC_KEY, id);
    classic_choice(env).set(Some(id.to_string()));
    crate::classic_window::wear(env);
}

pub fn classic(env: &Env) -> Classic {
    let id = classic_choice(env).get().unwrap_or_else(|| PLAIN.into());
    shelf(env).open_classic(&id).unwrap_or_else(|why| {
        env.toast(&format!("The skin could not be used: {why}"));
        Classic::plain()
    })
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

#[derive(Clone)]
struct Cards {
    skins: gtk::FlowBox,
    classics: gtk::FlowBox,
}

fn grid(most: u32, least: u32) -> gtk::FlowBox {
    let cards = gtk::FlowBox::new();
    cards.set_selection_mode(gtk::SelectionMode::None);
    cards.set_homogeneous(true);
    cards.set_max_children_per_line(most);
    cards.set_min_children_per_line(least);
    cards.set_valign(gtk::Align::Start);
    cards.set_row_spacing(12);
    cards.set_column_spacing(12);
    cards
}

fn heading(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("heading");
    label.set_xalign(0.0);
    label
}

pub fn present_picker(env: &Env) {
    let cards = Cards {
        skins: grid(4, 2),
        classics: grid(2, 1),
    };
    fill(env, &cards);

    let add = gtk::Button::with_label("Add a Skin\u{2026}");
    let (e, shown) = (env.clone(), cards.clone());
    add.connect_clicked(move |_| add_one(&e, &shown));
    let start = gtk::Button::with_label("Start Classic Mode");
    let e = env.clone();
    start.connect_clicked(move |button| {
        if let Some(dialog) = button.ancestor(adw::Dialog::static_type()) {
            dialog
                .downcast_ref::<adw::Dialog>()
                .map(adw::prelude::AdwDialogExt::close);
        }
        crate::classic_window::open(&e);
    });
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_halign(gtk::Align::Center);
    buttons.append(&add);
    buttons.append(&start);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.append(&heading("Player"));
    content.append(&cards.skins);
    content.append(&heading("Classic Mode"));
    content.append(&cards.classics);
    content.append(&buttons);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&content));
    scroller.set_vexpand(true);
    crate::dialogs::sheet("Skins", &scroller, 640, 680);
}

fn fill(env: &Env, cards: &Cards) {
    cards.skins.remove_all();
    cards.skins.append(&card(env, cards, None));
    for entry in shelf(env).entries() {
        cards.skins.append(&card(env, cards, Some(entry)));
    }
    cards.classics.remove_all();
    for entry in shelf(env).classics() {
        cards.classics.append(&classic_card(env, cards, entry));
    }
}

fn classic_card(env: &Env, cards: &Cards, entry: Entry) -> gtk::Widget {
    let view = FaceView::new(env, Size::Thumb);
    let face = shelf(env).open_classic(&entry.id).ok();
    view.show(face.map(|face| Box::new(face) as Box<dyn Face>));
    view.area.set_can_target(false);
    let picture = view.area.clone().upcast::<gtk::Widget>();
    picture.set_size_request(CLASSIC_WIDTH, CLASSIC_HEIGHT);
    let (button, check) = named_card(&picture, &entry.name);
    let (e, id) = (env.clone(), entry.id.clone());
    button.connect_clicked(move |_| choose_classic(&e, &id));
    let id = entry.id.clone();
    classic_choice(env).watch(&check, move |check, current| {
        check.set_visible(current.as_deref().unwrap_or(PLAIN) == id);
    });
    removable(env, cards, button, entry)
}

fn card(env: &Env, cards: &Cards, entry: Option<Entry>) -> gtk::Widget {
    let picture = match &entry {
        Some(entry) => {
            let view = FaceView::new(env, Size::Card);
            view.show(shelf(env).open(&entry.id).ok());
            view.area.set_can_target(false);
            view.area.set_overflow(gtk::Overflow::Hidden);
            view.area.add_css_class("skin-card");
            view.area.clone().upcast()
        }
        None => cover_picture(env),
    };
    picture.set_size_request(CARD_WIDTH, CARD_HEIGHT);
    let name = entry.as_ref().map_or("Cover", |entry| &entry.name);
    let (button, check) = named_card(&picture, name);
    let by = entry
        .as_ref()
        .map(|entry| entry.by.as_str())
        .filter(|by| !by.is_empty());
    button.set_tooltip_text(by.map(|by| format!("By {by}")).as_deref());
    let id = entry.as_ref().map(|entry| entry.id.clone());
    let (e, chosen) = (env.clone(), id.clone());
    button.connect_clicked(move |_| choose(&e, chosen.as_deref()));
    choice(env).watch(&check, move |check, current| check.set_visible(*current == id));
    match entry {
        Some(entry) => removable(env, cards, button, entry),
        None => button.upcast(),
    }
}

fn cover_picture(env: &Env) -> gtk::Widget {
    let cover = ArtworkView::new(Some(CARD_WIDTH), Shape::Card);
    let song = env.playback.with(|state| state.current.clone());
    let art = song.as_ref().and_then(|song| song.cover_art.clone());
    let album = song.and_then(|song| song.album).unwrap_or_default();
    cover.show(env, art.as_deref(), Size::Card, &album);
    cover.root.set_vexpand(true);
    let middle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    middle.append(&cover.root);
    middle.upcast()
}

fn named_card(picture: &gtk::Widget, name: &str) -> (gtk::Button, gtk::Image) {
    let title = gtk::Label::new(Some(name));
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let check = gtk::Image::from_icon_name("object-select-symbolic");
    check.add_css_class("accent");
    let caption = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    caption.set_halign(gtk::Align::Center);
    caption.append(&title);
    caption.append(&check);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(picture);
    content.append(&caption);
    let button = gtk::Button::new();
    button.set_child(Some(&content));
    button.add_css_class("flat");
    (button, check)
}

fn removable(env: &Env, cards: &Cards, button: gtk::Button, entry: Entry) -> gtk::Widget {
    if !entry.is_own {
        return button.upcast();
    }
    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
    remove.set_tooltip_text(Some("Remove"));
    remove.add_css_class("circular");
    remove.set_halign(gtk::Align::End);
    remove.set_valign(gtk::Align::Start);
    let (e, shown) = (env.clone(), cards.clone());
    remove.connect_clicked(move |_| ask_to_remove(&e, &shown, entry.clone()));
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&button));
    overlay.add_overlay(&remove);
    overlay.upcast()
}

fn ask_to_remove(env: &Env, cards: &Cards, entry: Entry) {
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
            if classic_choice(&env).get().as_deref() == Some(entry.id.as_str()) {
                choose_classic(&env, PLAIN);
            }
            fill(&env, &cards);
        },
    );
}

fn add_one(env: &Env, cards: &Cards) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Skins"));
    for extension in [EXTENSION, CLASSIC_EXTENSION, "zip"] {
        filter.add_suffix(extension);
    }
    let dialog = gtk::FileDialog::new();
    dialog.set_title("Add a Skin");
    dialog.set_default_filter(Some(&filter));
    let (env, cards) = (env.clone(), cards.clone());
    dialog.open(
        crate::dialogs::window().as_ref(),
        gtk::gio::Cancellable::NONE,
        move |chosen| {
            let Some(path) = chosen.ok().and_then(|file| file.path()) else {
                return;
            };
            match shelf(&env).add(&path) {
                Ok(added) => {
                    fill(&env, &cards);
                    if added.is_classic {
                        choose_classic(&env, &added.id);
                    } else {
                        choose(&env, Some(&added.id));
                    }
                }
                Err(why) => env.toast(&format!("The skin was not added: {why}")),
            }
        },
    );
}
