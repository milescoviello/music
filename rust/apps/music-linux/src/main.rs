//! The Linux desktop app. (Swift: `MusicApplication` and `main.swift`.)
//!
//! A libadwaita application: one process, one engine, one window over it. A second launch
//! reaches the first (GApplication's single instance) and opens or raises its window, never a
//! second player on the same sound card. `--headless` starts the engine with no window; `mcli`
//! drives it, and a later `music` grows it a window.

mod actions;
mod analysis_pane;
mod artwork;
mod backdrop;
mod components;
mod crash_report;
mod dialogs;
mod download_button;
mod env;
mod follow;
mod handoff;
mod icons;
mod item_list;
mod lyrics_pane;
mod menus;
mod now_playing;
mod page;
mod pages;
mod pairing_prompt;
mod play_on;
mod player_bar;
mod playlist_artwork;
mod playlist_picker;
mod queue_pane;
mod reactive;
mod record_about;
mod remote;
mod remote_session;
mod row_actions;
mod screen_awake;
mod seek_bar;
mod selection;
mod shell;
mod sidebar;
mod similar_tracks;
mod song_about;
mod style;
mod video_window;
mod visualizer_pane;
mod widths;
mod word_timing_window;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use music_engine::quick_play::{QuickCommand, QuickPlay, SongAction};

/// The app's id on the bus, matching the .desktop file and icon names.
pub const APPLICATION_ID: &str = "com.milescoviello.Music";

thread_local! {
    static ENV: RefCell<Option<env::Env>> = const { RefCell::new(None) };
    static SHELL: RefCell<Option<Rc<shell::Shell>>> = const { RefCell::new(None) };
}

/// The UI thread's stack. A process's first thread gets the 8 MiB most systems allow; this is 32
/// times that, so a deep recursion in a layout or a callback still fits. One that never ends
/// still overflows, and leaves a crash report.
const UI_STACK: usize = 256 << 20;

/// GTK, the window and every callback run on a thread of their own with a big stack; the
/// process's first thread only waits for it.
fn main() -> glib::ExitCode {
    crash_report::install(&music_core::paths::Paths::new(None, None).root);
    let ui = std::thread::Builder::new()
        .name("ui".into())
        .stack_size(UI_STACK)
        .spawn(|| {
            crash_report::prepare_thread();
            run()
        });
    match ui {
        Ok(ui) => ui.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(error) => {
            eprintln!(
                "sonic: no thread with a {} MiB stack ({error}): GTK runs on the first thread",
                UI_STACK >> 20
            );
            crash_report::prepare_thread();
            run()
        }
    }
}

fn run() -> glib::ExitCode {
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
    glib::set_application_name("Sonic");
    glib::set_prgname(Some(APPLICATION_ID));
    gtk::Window::set_default_icon_name(APPLICATION_ID);

    let application = adw::Application::builder().application_id(APPLICATION_ID).build();
    install_quick_play(&application);
    application.connect_startup(|app| {
        style::install();
        icons::install();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
        install_quick_play_actions(app);
    });
    application.connect_activate(|app| {
        let started = ENV.with(|e| e.borrow().is_some());
        if !started {
            let state = music_engine::app::App::new();
            state.log(
                "app",
                &format!(
                    "launched {} on {}, network {}",
                    log_version(&state),
                    music_core::log_report::LogReport::current_system(),
                    state.network()
                ),
            );
            let this_run = format!(
                "{}, started {}",
                log_version(&state),
                chrono::Local::now().format("%-d %b %Y at %H:%M:%S")
            );
            for line in crash_report::previous_run(&state.paths.root, &this_run) {
                state.log("crash", &line);
            }
            let env = env::Env::start(state, HEADLESS.with(|h| h.get()));
            // What the desktop's media controls ask for: Raise opens or raises the window,
            // Quit ends the application -- both on the main loop, as the app does them.
            {
                let a = app.clone();
                env.set_desktop_raise(move || open_window(&a));
            }
            {
                let a = app.clone();
                env.set_desktop_quit(move || a.quit());
            }
            {
                // The local client's `quit`: the engine ends only while no window is open,
                // as Swift's `onLocalQuit` does.
                let a = app.clone();
                env.set_desktop_local_quit(move || {
                    let open = SHELL.with(|s| s.borrow().is_some());
                    if !open {
                        a.quit();
                    }
                });
            }
            ENV.with(|e| *e.borrow_mut() = Some(env));
            if HEADLESS.with(|h| h.get()) {
                // Held for itself, until quit or a signal ends it.
                std::mem::forget(app.hold());
            } else {
                open_window(app);
            }
            if let Some(command) = PENDING.with(|p| p.borrow_mut().take()) {
                run_command(command);
            }
            return;
        }
        open_window(app);
    });
    application.connect_shutdown(|_| {
        // The engine's card goes down with the engine, as Swift's does.
        music_engine::engine_file::remove();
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
                crash_report::closed(&env.app.paths.root);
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
    /// A quick start asked for on this launch's command line, run once the app is ready.
    static PENDING: RefCell<Option<QuickCommand>> = const { RefCell::new(None) };
}

/// `sonic --action=play-heavy-rotation` and the others in `QuickPlay` (with `--mix=N` for
/// Made for You), `--play-playlist=NAME`, `--play-artist=NAME`, `--play-album=NAME` (each
/// with `--shuffle`), and for the song playing `--love`, `--song-radio` and
/// `--add-to-playlist=NAME`: the launcher's right-click menu and the desktop's shortcuts. A
/// second launch hands the command to the running app and exits; a first one starts the app
/// and runs it once it is ready. (Swift: `MusicApplication.installQuickPlay`.)
fn install_quick_play(application: &adw::Application) {
    let names = QuickPlay::ALL.iter().map(|q| q.raw()).collect::<Vec<_>>().join(", ");
    let none = glib::Char::from(0);
    let flags = glib::OptionFlags::NONE;
    let options: [(&str, glib::OptionArg, String, Option<&str>); 10] = [
        (
            "action",
            glib::OptionArg::String,
            format!("Start playing: {names}"),
            Some("NAME"),
        ),
        (
            "mix",
            glib::OptionArg::Int,
            "With --action=play-made-for-you: which mix, from 1".into(),
            Some("N"),
        ),
        (
            "play-playlist",
            glib::OptionArg::String,
            "Play the playlist with this name".into(),
            Some("NAME"),
        ),
        (
            "play-artist",
            glib::OptionArg::String,
            "Play the artist with this name".into(),
            Some("NAME"),
        ),
        (
            "play-album",
            glib::OptionArg::String,
            "Play the album with this name".into(),
            Some("NAME"),
        ),
        (
            "shuffle",
            glib::OptionArg::None,
            "With --play-playlist, --play-artist or --play-album: shuffled".into(),
            None,
        ),
        ("love", glib::OptionArg::None, "Love the song playing".into(), None),
        (
            "song-radio",
            glib::OptionArg::None,
            "Start a radio from the song playing".into(),
            None,
        ),
        (
            "add-to-playlist",
            glib::OptionArg::String,
            "Add the song playing to the playlist with this name".into(),
            Some("NAME"),
        ),
        (
            "headless",
            glib::OptionArg::None,
            "Start the engine without a window; `mcli tui` drives it".into(),
            None,
        ),
    ];
    for (name, kind, help, value) in options {
        application.add_main_option(name, none, flags, kind, &help, value);
    }
    application.connect_handle_local_options(move |app, options| {
        use std::ops::ControlFlow;
        if options.contains("headless") {
            HEADLESS.with(|h| h.set(true));
        }
        let string = |key: &str| options.lookup::<String>(key).ok().flatten();
        let mix = options.lookup::<i32>("mix").ok().flatten().unwrap_or(1);
        let shuffled = options.contains("shuffle");
        let command = if let Some(name) = string("play-playlist") {
            QuickCommand::Playlist { name, shuffled }
        } else if let Some(name) = string("play-artist") {
            QuickCommand::Artist { name, shuffled }
        } else if let Some(name) = string("play-album") {
            QuickCommand::Album { name, shuffled }
        } else if options.contains("love") {
            QuickCommand::Song(SongAction::Love, None)
        } else if options.contains("song-radio") {
            QuickCommand::Song(SongAction::Radio, None)
        } else if let Some(name) = string("add-to-playlist") {
            QuickCommand::Song(SongAction::AddToPlaylist, Some(name))
        } else if let Some(name) = string("action") {
            let Some(action) = QuickPlay::from_raw(&name) else {
                eprintln!("Unknown action {name}. One of: {names}");
                return ControlFlow::Break(glib::ExitCode::from(2));
            };
            QuickCommand::Play(action, mix as i64)
        } else {
            return ControlFlow::Continue(());
        };
        if app.register(None::<&gio::Cancellable>).is_err() {
            return ControlFlow::Break(glib::ExitCode::FAILURE);
        }
        if app.is_remote() {
            app.activate_action("command", Some(&command.encoded().to_variant()));
            if let Some(bus) = app.dbus_connection() {
                let _ = bus.flush_sync(None::<&gio::Cancellable>);
            }
            return ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        PENDING.with(|p| *p.borrow_mut() = Some(command));
        ControlFlow::Continue(())
    });
}

/// The launcher's actions, one per `QuickPlay`, and `command`: everything a second launch
/// can say, as one string (`QuickCommand::encoded`).
fn install_quick_play_actions(app: &adw::Application) {
    for what in QuickPlay::ALL {
        let action = gio::SimpleAction::new(what.raw(), None);
        action.connect_activate(move |_, _| run_command(QuickCommand::Play(what, 1)));
        app.add_action(&action);
    }
    let command = gio::SimpleAction::new("command", Some(glib::VariantTy::STRING));
    command.connect_activate(|_, parameter| {
        let Some(text) = parameter.and_then(|p| p.str()) else {
            return;
        };
        if let Some(decoded) = QuickCommand::decode(text) {
            run_command(decoded);
        }
    });
    app.add_action(&command);
}

fn run_command(command: QuickCommand) {
    let Some(env) = ENV.with(|e| e.borrow().clone()) else {
        PENDING.with(|p| *p.borrow_mut() = Some(command));
        return;
    };
    let app = env.app.clone();
    app.log("command", &format!("from the launcher or a shortcut: {command:?}"));
    if let Some(shell) = SHELL.with(|s| s.borrow().clone()) {
        shell.present();
    }
    app.runtime.spawn({
        let app = app.clone();
        async move {
            for _ in 0..100 {
                if app.phase() == music_engine::app::Phase::Ready {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            let said = music_engine::quick_play::run(&app, &command).await;
            app.log("app", &format!("{}: {said}", command.title()));
        }
    });
}

/// Where every stretch of the log starts: the version, and for a build with no stamped
/// version when it was installed and from which commit, so a log can be matched to its
/// code. (Swift: `SettingsPages.logVersion`.)
fn log_version(app: &music_engine::app::App) -> String {
    let mut text = pages::settings::version_string();
    if std::env::var("MUSIC_VERSION").is_ok_and(|v| !v.is_empty()) {
        return text;
    }
    let installed = std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| {
            chrono::DateTime::<chrono::Local>::from(t)
                .format("%-d %b %Y at %-I:%M %p")
                .to_string()
        });
    if let Some(installed) = installed {
        text.push_str(&format!(", installed {installed}"));
    }
    if let Some(build) = app.updater.installed() {
        text.push_str(&format!(" ({})", build.commit.chars().take(7).collect::<String>()));
    }
    text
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
    let Some(env) = ENV.with(|e| e.borrow().clone()) else {
        return;
    };
    let shell = shell::Shell::new(app, env);
    shell.present();
    SHELL.with(|s| *s.borrow_mut() = Some(shell));
}
