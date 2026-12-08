//! Signing in: the server's address, the username and the password. (Swift: `SetupPage`.)

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::env::Env;

pub fn make(env: &Env) -> gtk::Widget {
    let settings = &env.app.settings;
    let server = adw::EntryRow::new();
    server.set_title("Server");
    server.set_text(&settings.string(music_core::keychain::LAST_SERVER_KEY).unwrap_or_default());
    let username = adw::EntryRow::new();
    username.set_title("Username");
    username.set_text(&settings.string(music_core::keychain::LAST_USERNAME_KEY).unwrap_or_default());
    let password = adw::PasswordEntryRow::new();
    password.set_title("Password");
    let group = adw::PreferencesGroup::new();
    group.add(&server);
    group.add(&username);
    group.add(&password);
    let error = gtk::Label::new(None);
    error.add_css_class("error");
    error.set_wrap(true);
    error.set_visible(false);
    let button = gtk::Button::with_label("Sign In");
    button.add_css_class("suggested-action");
    button.add_css_class("pill");
    button.set_halign(gtk::Align::Center);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let title = gtk::Label::new(Some("Music"));
    title.add_css_class("title-1");
    column.append(&title);
    column.append(&group);
    column.append(&error);
    column.append(&button);
    column.set_margin_top(48);
    column.set_margin_start(24);
    column.set_margin_end(24);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(420);
    clamp.set_child(Some(&column));
    let e = env.clone();
    button.connect_clicked(move |b| {
        b.set_sensitive(false);
        error.set_visible(false);
        let (s, u, p) = (server.text().to_string(), username.text().to_string(), password.text().to_string());
        let app = e.app.clone();
        let (b, error) = (b.clone(), error.clone());
        let e2 = e.clone();
        e.load(async move { app.sign_in(&s, &u, &p).await }, move |result| {
            b.set_sensitive(true);
            match result {
                Ok(()) => e2.refresh_playlists(),
                Err(why) => {
                    error.set_text(&why);
                    error.set_visible(true);
                }
            }
        });
    });
    clamp.upcast()
}
