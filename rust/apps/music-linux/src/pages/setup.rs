use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::env::Env;

fn normalized_url(text: &str) -> Option<url::Url> {
    let mut text = text.trim().to_string();
    if !text.contains("://") {
        text = format!("http://{text}");
    }
    while text.ends_with('/') {
        text.pop();
    }
    url::Url::parse(&text).ok()
}

pub fn make(env: &Env) -> gtk::Widget {
    let settings = &env.app.settings;
    let address = adw::EntryRow::new();
    address.set_title("Server address");
    address.set_text(
        &settings
            .string(music_core::keychain::LAST_SERVER_KEY)
            .unwrap_or_default(),
    );
    let username = adw::EntryRow::new();
    username.set_title("Username");
    username.set_text(
        &settings
            .string(music_core::keychain::LAST_USERNAME_KEY)
            .unwrap_or_default(),
    );
    let password = adw::PasswordEntryRow::new();
    password.set_title("Password");

    let error = gtk::Label::new(None);
    error.add_css_class("error");
    error.set_wrap(true);
    error.set_visible(false);
    let spinner = crate::components::spinner(16);
    spinner.set_visible(false);
    let connect = gtk::Button::with_label("Connect");
    connect.add_css_class("suggested-action");
    connect.add_css_class("pill");
    connect.set_halign(gtk::Align::Center);
    connect.set_sensitive(false);

    let group = adw::PreferencesGroup::new();
    group.set_title("Music Server");
    group.set_description(Some("Host and port. http:// is assumed unless you type https://."));
    group.add(&address);
    group.add(&username);
    group.add(&password);

    let refresh = {
        let (connect, address, username) = (connect.clone(), address.clone(), username.clone());
        move || {
            let has_address = !address.text().trim().is_empty();
            let has_username = !username.text().is_empty();
            connect.set_sensitive(has_address && has_username);
        }
    };
    {
        let refresh = refresh.clone();
        address.connect_changed(move |_| refresh());
    }
    {
        let refresh = refresh.clone();
        username.connect_changed(move |_| refresh());
    }

    let submit = {
        let (env, address, username, password, error, spinner, connect, refresh) = (
            env.clone(),
            address.clone(),
            username.clone(),
            password.clone(),
            error.clone(),
            spinner.clone(),
            connect.clone(),
            refresh.clone(),
        );
        move || {
            if !connect.is_sensitive() {
                return;
            }
            let Some(url) = normalized_url(&address.text()) else {
                error.set_text("That address is not valid.");
                error.set_visible(true);
                return;
            };
            error.set_visible(false);
            connect.set_sensitive(false);
            spinner.set_visible(true);
            let (s, u, p) = (
                url.to_string(),
                username.text().to_string(),
                password.text().to_string(),
            );
            let app = env.app.clone();
            let (error, spinner, refresh, env_load) = (error.clone(), spinner.clone(), refresh.clone(), env.clone());
            let env_then = env.clone();
            env_load.load(async move { app.sign_in(&s, &u, &p).await }, move |result| {
                spinner.set_visible(false);
                match result {
                    Ok(()) => env_then.refresh_playlists(),
                    Err(why) => {
                        error.set_text(&why);
                        error.set_visible(true);
                        refresh();
                    }
                }
            });
        }
    };
    {
        let submit = submit.clone();
        connect.connect_clicked(move |_| submit());
    }
    {
        let submit = submit.clone();
        password.connect_entry_activated(move |_| submit());
    }
    {
        let (username, password) = (username.clone(), password.clone());
        username.connect_entry_activated(move |_| {
            password.grab_focus();
        });
    }
    {
        let (address, username) = (address.clone(), username.clone());
        address.connect_entry_activated(move |_| {
            username.grab_focus();
        });
    }

    let title = gtk::Label::new(Some("Sonic"));
    title.add_css_class("title-1");
    let description = crate::components::label("Sign in to your music server.", &["dim"]);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    column.append(&title);
    column.append(&description);
    column.append(&group);
    column.append(&error);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::Center);
    row.append(&spinner);
    row.append(&connect);
    column.append(&row);
    column.set_margin_top(48);
    column.set_margin_start(24);
    column.set_margin_end(24);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(480);
    clamp.set_child(Some(&column));

    {
        let (address_rx, address_cap, username, password) =
            (address.clone(), address.clone(), username.clone(), password.clone());
        address_rx.connect_map(move |_| {
            if address_cap.text().trim().is_empty() {
                address_cap.grab_focus();
            } else if username.text().is_empty() {
                username.grab_focus();
            } else {
                password.grab_focus();
            }
        });
    }

    if !address.text().trim().is_empty() {
        refresh();
    }

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("Set Up", "")));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&clamp));
    scroller.set_vexpand(true);
    toolbar.set_content(Some(&scroller));
    toolbar.upcast()
}
