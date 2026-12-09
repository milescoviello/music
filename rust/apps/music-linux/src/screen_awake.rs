//! Keeps the screen from blanking while the app is open, as the phone's player menu offers:
//! an idle inhibitor, held while the setting is on and let go when it goes off or the app
//! quits. (Swift: `ScreenAwake`.)

use std::cell::Cell;

use gtk4 as gtk;
use gtk4::prelude::*;

use crate::env::Env;

thread_local! {
    static COOKIE: Cell<u32> = const { Cell::new(0) };
}

fn application() -> Option<gtk::Application> {
    gtk::gio::Application::default().and_then(|a| a.downcast::<gtk::Application>().ok())
}

pub fn set(env: &Env, on: bool) {
    env.app
        .change_player_setting(music_engine::player_settings::Change::KeepsScreenOn(on));
    apply(env);
}

/// Once the window exists, and whenever the setting changes.
pub fn apply(env: &Env) {
    let Some(app) = application() else { return };
    let wanted = env.app.player_settings().keeps_screen_on;
    COOKIE.with(|cookie| {
        if wanted && cookie.get() == 0 {
            cookie.set(app.inhibit(
                crate::dialogs::window().as_ref(),
                gtk::ApplicationInhibitFlags::IDLE,
                Some("Keeping the screen on"),
            ));
        } else if !wanted && cookie.get() != 0 {
            app.uninhibit(cookie.get());
            cookie.set(0);
        }
    });
}
