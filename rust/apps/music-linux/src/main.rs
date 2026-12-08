//! The Linux desktop app. (Swift: `MusicApplication` and `main.swift`.)
//!
//! A libadwaita application: one process, one engine, one window over it. A second launch
//! reaches the first (GApplication's single instance) and opens or raises its window, never a
//! second player on the same sound card. `--headless` starts the engine with no window; `mcli`
//! drives it, and a later `music` grows it a window.

mod actions;
mod artwork;
mod backdrop;
mod components;
mod dialogs;
mod download_button;
mod env;
mod icons;
mod item_list;
mod lyrics_pane;
mod menus;
mod page;
mod pages;
mod playlist_artwork;
mod playlist_picker;
mod player_bar;
mod queue_pane;
mod now_playing;
mod play_on;
mod screen_awake;
mod similar_tracks;
mod song_about;
mod visualizer_pane;
mod reactive;
mod seek_bar;
mod selection;
mod shell;
mod style;
mod widths;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;

/// The app's id on the bus, matching the .desktop file and icon names.
pub const APPLICATION_ID: &str = "com.milescoviello.Music";

thread_local! {
    static ENV: RefCell<Option<env::Env>> = const { RefCell::new(None) };
    static SHELL: RefCell<Option<Rc<shell::Shell>>> = const { RefCell::new(None) };
}

fn main() -> glib::ExitCode {
    let headless = std::env::args().any(|a| a == "--headless");
    if headless {
        // Before the first init: GTK's drag and drop would call the portal anyway.
        gtk::disable_portals();
    }
    // Marks GTK initialized whether or not a display opened, so a headless engine starts with
    // no display at all, and a windowed one opens its display as before.
    if gtk::init().is_err() {
        // No display (a headless engine started outside a session): GTK is marked set up
        // anyway, so the application's own init is a no-op, and a later launch with a
        // display opens one for the window.
        unsafe { gtk::set_initialized() };
    }
    glib::set_application_name("Music");
    glib::set_prgname(Some(APPLICATION_ID));
    gtk::Window::set_default_icon_name(APPLICATION_ID);

    let application = adw::Application::builder().application_id(APPLICATION_ID).build();
    application.add_main_option("headless", glib::Char::from(0), glib::OptionFlags::NONE, glib::OptionArg::None, "Start the engine without a window; `mcli tui` drives it", None);
    application.connect_handle_local_options(|_, options| {
        if options.contains("headless") {
            HEADLESS.with(|h| h.set(true));
        }
        std::ops::ControlFlow::Continue(())
    });
    application.connect_startup(|app| {
        style::install();
        icons::install();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
    });
    application.connect_activate(|app| {
        let started = ENV.with(|e| e.borrow().is_some());
        if !started {
            let state = music_engine::app::App::new();
            state.log("app", &format!("launched the Rust build on {}", std::env::consts::OS));
            let env = env::Env::start(state);
            ENV.with(|e| *e.borrow_mut() = Some(env));
            if HEADLESS.with(|h| h.get()) {
                // Held for itself, until quit or a signal ends it.
                std::mem::forget(app.hold());
                return;
            }
        }
        open_window(app);
    });
    application.connect_shutdown(|_| {
        SHELL.with(|s| {
            if let Some(shell) = s.borrow().as_ref() {
                shell.save_size();
            }
        });
        ENV.with(|e| {
            if let Some(env) = e.borrow().as_ref() {
                env.engine.send(|engine| engine.playback.persist_now(false));
                env.engine.quit();
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
    });
    // Logging out or `kill` sends SIGTERM: ended through "shutdown", so the queue is saved.
    let (tx, rx) = async_channel::bounded::<()>(1);
    if let Ok(mut signals) = signal_hook::iterator::Signals::new([libc::SIGTERM, libc::SIGINT, libc::SIGHUP]) {
        std::thread::Builder::new()
            .name("signals".into())
            .spawn(move || {
                if signals.forever().next().is_some() {
                    let _ = tx.send_blocking(());
                }
            })
            .ok();
    }
    let a = application.clone();
    glib::spawn_future_local(async move {
        if rx.recv().await.is_ok() {
            a.quit();
        }
    });
    application.run()
}

thread_local! {
    static HEADLESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn open_window(app: &adw::Application) {
    if let Some(shell) = SHELL.with(|s| s.borrow().clone()) {
        shell.present();
        return;
    }
    if gtk::gdk::Display::default().is_none() && gtk::gdk::Display::open(None).is_none() {
        return;
    }
    style::install();
    icons::install();
    let Some(env) = ENV.with(|e| e.borrow().clone()) else { return };
    let shell = shell::Shell::new(app, env);
    shell.present();
    SHELL.with(|s| *s.borrow_mut() = Some(shell));
}
