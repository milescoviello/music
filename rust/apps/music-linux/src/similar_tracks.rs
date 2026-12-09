//! Plexamp's Show Similar Tracks, in a dialog over the player: Sonically Similar, Related,
//! and Outside Your Comfort Zone. Only the lists that have anything show. (Swift:
//! `SimilarTracks`.)

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;

use music_core::models::Song;
use music_engine::similar_lists;

use crate::components::{RowStyle, song_list};
use crate::env::Env;
use crate::page::{Loader, status};

pub fn present(env: &Env, song: &Song) {
    let loader = Rc::new(Loader::new());
    crate::dialogs::sheet(&format!("Similar to {}", song.title), &loader.bin, 560, 680);
    let app = env.app.clone();
    let wanted = song.clone();
    let (env, song, l) = (env.clone(), song.clone(), loader.clone());
    env.clone().load(
        async move { similar_lists::lists(&app, &wanted, 50).await },
        move |lists| {
            if lists.is_empty() {
                l.show(&status(
                    "weather-snow-symbolic",
                    "This track is a snowflake",
                    Some("There isn't another like it."),
                ));
                return;
            }
            let stack = gtk::Stack::new();
            let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            switcher.add_css_class("linked");
            switcher.set_halign(gtk::Align::Center);
            let mut first: Option<gtk::ToggleButton> = None;
            let count = lists.len();
            for (kind, songs) in lists {
                let source = format!("{} · {}", kind.raw(), song.title);
                let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
                for m in 0..4 {
                    match m {
                        0 => page.set_margin_top(12),
                        1 => page.set_margin_bottom(12),
                        2 => page.set_margin_start(12),
                        _ => page.set_margin_end(12),
                    }
                }
                let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let play = gtk::Button::new();
                let content = adw::ButtonContent::new();
                content.set_label("Play All");
                content.set_icon_name("media-playback-start-symbolic");
                play.set_child(Some(&content));
                play.add_css_class("suggested-action");
                play.add_css_class("pill");
                let (e, s, src) = (env.clone(), songs.clone(), source.clone());
                play.connect_clicked(move |_| e.play(s.clone(), 0, &src, false));
                actions.append(&play);
                let (e, s) = (env.clone(), songs.clone());
                actions.append(&crate::menus::menu_button(
                    "view-more-symbolic",
                    &["flat", "circular"],
                    "",
                    move || vec![crate::actions::queue_items(&e, &s)],
                ));
                page.append(&actions);
                page.append(&song_list(&env, &songs, &source, RowStyle::Artwork, None));
                let footer = gtk::Label::new(Some(&kind.footer(&song)));
                footer.add_css_class("caption");
                footer.add_css_class("dim");
                footer.set_wrap(true);
                page.append(&footer);
                let clamp = adw::Clamp::new();
                clamp.set_maximum_size(600);
                clamp.set_child(Some(&page));
                let scroller = gtk::ScrolledWindow::new();
                scroller.set_child(Some(&clamp));
                scroller.set_vexpand(true);
                stack.add_named(&scroller, Some(kind.raw()));
                let toggle = gtk::ToggleButton::with_label(kind.short());
                match &first {
                    Some(f) => toggle.set_group(Some(f)),
                    None => {
                        toggle.set_active(true);
                        first = Some(toggle.clone());
                    }
                }
                let (st, name) = (stack.clone(), kind.raw());
                toggle.connect_toggled(move |t| {
                    if t.is_active() {
                        st.set_visible_child_name(name);
                    }
                });
                switcher.append(&toggle);
            }
            let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
            if count > 1 {
                switcher.set_margin_top(8);
                switcher.set_margin_bottom(8);
                b.append(&switcher);
            }
            b.append(&stack);
            l.show(&b);
        },
    );
}
