//! Menus: built when opened, from sections of items. (Swift: `Menu`, `MenuButton`.)
//!
//! Each menu gets its own action group ("m"), so items are closures, not app-wide actions.

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;

pub enum Item {
    Action(String, Rc<dyn Fn()>),
    /// Shown, greyed: a count, or something not possible here.
    Disabled(String),
    /// An action that removes something (GTK menus draw it like any other).
    Destructive(String, Rc<dyn Fn()>),
    /// One of several, the chosen one marked.
    Choice {
        title: String,
        options: Vec<(String, String)>,
        selected: String,
        pick: Rc<dyn Fn(String)>,
    },
    Toggle {
        title: String,
        on: bool,
        set: Rc<dyn Fn(bool)>,
    },
    Submenu(String, Vec<Vec<Item>>),
}

pub fn action(title: &str, f: impl Fn() + 'static) -> Item {
    Item::Action(title.to_string(), Rc::new(f))
}

pub fn choice(title: &str, options: Vec<(String, String)>, selected: &str, pick: impl Fn(String) + 'static) -> Item {
    Item::Choice {
        title: title.to_string(),
        options,
        selected: selected.to_string(),
        pick: Rc::new(pick),
    }
}

pub fn toggle(title: &str, on: bool, set: impl Fn(bool) + 'static) -> Item {
    Item::Toggle {
        title: title.to_string(),
        on,
        set: Rc::new(set),
    }
}

/// The menu model for `sections`, its actions put in `group`.
pub fn build(sections: Vec<Vec<Item>>, group: &gio::SimpleActionGroup) -> gio::Menu {
    let menu = gio::Menu::new();
    let mut counter = 0usize;
    fill(&menu, sections, group, &mut counter);
    menu
}

fn fill(menu: &gio::Menu, sections: Vec<Vec<Item>>, group: &gio::SimpleActionGroup, counter: &mut usize) {
    for section in sections {
        let part = gio::Menu::new();
        for item in section {
            *counter += 1;
            let name = format!("i{counter}");
            match item {
                Item::Disabled(title) => {
                    let a = gio::SimpleAction::new(&name, None);
                    a.set_enabled(false);
                    group.add_action(&a);
                    part.append(Some(&title), Some(&format!("m.{name}")));
                }
                Item::Action(title, f) | Item::Destructive(title, f) => {
                    let a = gio::SimpleAction::new(&name, None);
                    a.connect_activate(move |_, _| f());
                    group.add_action(&a);
                    part.append(Some(&title), Some(&format!("m.{name}")));
                }
                Item::Choice {
                    title,
                    options,
                    selected,
                    pick,
                } => {
                    let a =
                        gio::SimpleAction::new_stateful(&name, Some(glib::VariantTy::STRING), &selected.to_variant());
                    a.connect_activate(move |a, value| {
                        if let Some(key) = value.and_then(|v| v.get::<String>()) {
                            a.set_state(&key.to_variant());
                            pick(key);
                        }
                    });
                    group.add_action(&a);
                    let choices = gio::Menu::new();
                    for (key, label) in options {
                        let item = gio::MenuItem::new(Some(&label), None);
                        item.set_action_and_target_value(Some(&format!("m.{name}")), Some(&key.to_variant()));
                        choices.append_item(&item);
                    }
                    if title.is_empty() {
                        part.append_section(None, &choices);
                    } else {
                        part.append_section(Some(&title), &choices);
                    }
                }
                Item::Toggle { title, on, set } => {
                    let a = gio::SimpleAction::new_stateful(&name, None, &on.to_variant());
                    a.connect_activate(move |a, _| {
                        let now = !a.state().and_then(|s| s.get::<bool>()).unwrap_or(false);
                        a.set_state(&now.to_variant());
                        set(now);
                    });
                    group.add_action(&a);
                    part.append(Some(&title), Some(&format!("m.{name}")));
                }
                Item::Submenu(title, inner) => {
                    let sub = gio::Menu::new();
                    fill(&sub, inner, group, counter);
                    part.append_submenu(Some(&title), &sub);
                }
            }
        }
        menu.append_section(None, &part);
    }
}

/// A button showing a menu built afresh each time it opens.
pub fn menu_button(
    icon: &str,
    classes: &[&str],
    tooltip: &str,
    sections: impl Fn() -> Vec<Vec<Item>> + 'static,
) -> gtk::MenuButton {
    let button = gtk::MenuButton::new();
    button.set_icon_name(icon);
    for c in classes {
        button.add_css_class(c);
    }
    if !tooltip.is_empty() {
        button.set_tooltip_text(Some(tooltip));
    }
    let popover = gtk::PopoverMenu::from_model(None::<&gio::MenuModel>);
    button.set_popover(Some(&popover));
    button.set_create_popup_func(move |b| {
        let group = gio::SimpleActionGroup::new();
        let model = build(sections(), &group);
        b.insert_action_group("m", Some(&group));
        if let Some(p) = b.popover().and_then(|p| p.downcast::<gtk::PopoverMenu>().ok()) {
            p.set_menu_model(Some(&model));
        }
    });
    button
}

/// A right-click (or long-press) menu on `widget`, built when it opens; `None` shows none.
pub fn context_menu(widget: &impl IsA<gtk::Widget>, sections: impl Fn() -> Option<Vec<Vec<Item>>> + 'static) {
    let widget = widget.as_ref().clone();
    let sections = Rc::new(sections);
    let open = {
        let widget = widget.clone();
        let sections = sections.clone();
        move |x: f64, y: f64| {
            let Some(sections) = sections() else { return };
            let group = gio::SimpleActionGroup::new();
            let model = build(sections, &group);
            widget.insert_action_group("m", Some(&group));
            let popover = gtk::PopoverMenu::from_model(Some(&model));
            popover.set_parent(&widget);
            popover.set_has_arrow(false);
            popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            popover.connect_closed(|p| {
                let p = p.clone();
                glib::idle_add_local_once(move || p.unparent());
            });
            popover.popup();
        }
    };
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    let o = open.clone();
    click.connect_pressed(move |g, _, x, y| {
        g.set_state(gtk::EventSequenceState::Claimed);
        o(x, y);
    });
    widget.add_controller(click);
    let press = gtk::GestureLongPress::new();
    press.connect_pressed(move |_, x, y| open(x, y));
    widget.add_controller(press);
}
