//! The bar under every page: what plays, the transport, the seek bar, and the way into lyrics,
//! the queue, other devices and the volume. (Swift: `PlayerBar`.)

use gtk4 as gtk;
use gtk4::prelude::*;

use crate::artwork::{ArtworkView, Shape, Size};
use crate::env::Env;

fn circular(icon: &str, classes: &[&str], tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    for c in classes {
        b.add_css_class(c);
    }
    if !tooltip.is_empty() {
        b.set_tooltip_text(Some(tooltip));
    }
    b.set_valign(gtk::Align::Center);
    b
}

/// Shuffle, lit while on. (Swift: `NowPlaying.shuffleButton`.)
pub fn shuffle_button(env: &Env) -> gtk::Button {
    let b = gtk::Button::from_icon_name("media-playlist-shuffle-symbolic");
    b.add_css_class("flat");
    b.add_css_class("np-small");
    let e = env.clone();
    b.connect_clicked(move |_| e.command(|p| p.toggle_shuffle()));
    env.playback.watch(&b, |b, s| {
        if s.is_shuffled {
            b.add_css_class("active");
        } else {
            b.remove_css_class("active");
        }
        b.set_tooltip_text(Some(if s.is_shuffled { "Shuffle On" } else { "Shuffle Off" }));
    });
    b
}

/// Repeat off, all or one. (Swift: `NowPlaying.repeatButton`.)
pub fn repeat_button(env: &Env) -> gtk::Button {
    let b = gtk::Button::from_icon_name("media-playlist-repeat-symbolic");
    b.add_css_class("flat");
    b.add_css_class("np-small");
    let e = env.clone();
    b.connect_clicked(move |_| e.command(|p| p.cycle_repeat()));
    env.playback.watch(&b, |b, s| {
        use music_engine::models::RepeatMode;
        b.set_icon_name(crate::icons::named(s.repeat.symbol()));
        if s.repeat != RepeatMode::Off {
            b.add_css_class("active");
        } else {
            b.remove_css_class("active");
        }
        b.set_tooltip_text(Some(crate::now_playing::repeat_tooltip(s.repeat)));
    });
    b
}

pub fn make(env: &Env, now_playing: &std::rc::Rc<crate::now_playing::NowPlaying>) -> gtk::Widget {
    let artwork = ArtworkView::new(Some(56), Shape::Thumb);
    let title = gtk::Label::new(None);
    title.add_css_class("bar-title");
    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(28);
    let artist = gtk::Label::new(None);
    artist.add_css_class("bar-artist");
    artist.set_xalign(0.0);
    artist.set_ellipsize(gtk::pango::EllipsizeMode::End);
    artist.set_max_width_chars(28);
    let heart = circular("music-heart-symbolic", &["flat", "circular", "bar-heart"], "Love");
    let e = env.clone();
    heart.connect_clicked(move |_| {
        if let Some(song) = e.playback.with(|s| s.current.clone()) {
            music_engine::user_state::UserStateStore::toggle_song(&e.app, &song);
        }
    });
    let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
    names.append(&title);
    names.append(&artist);
    names.set_valign(gtk::Align::Center);
    let song = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    song.append(&artwork.root);
    song.append(&names);
    song.append(&heart);
    song.set_halign(gtk::Align::Start);
    song.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    let e = env.clone();
    click.connect_released(move |_, _, _, _| e.shows_player.set(true));
    song.add_controller(click);

    let previous = circular("media-skip-backward-symbolic", &["flat", "circular"], "Previous");
    let play = circular("media-playback-start-symbolic", &["circular", "bar-play"], "Play");
    let next = circular("media-skip-forward-symbolic", &["flat", "circular"], "Next");
    let e = env.clone();
    previous.connect_clicked(move |_| e.command(|p| p.previous()));
    let e = env.clone();
    play.connect_clicked(move |_| e.command(|p| p.toggle_play_pause()));
    let e = env.clone();
    next.connect_clicked(move |_| e.command(|p| p.next()));
    let shuffle = shuffle_button(env);
    let repeat = repeat_button(env);
    let transport = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    for w in [&shuffle, &previous, &play, &next, &repeat] {
        transport.append(w);
    }
    transport.set_halign(gtk::Align::Center);
    // Outside the player, the seek bar shows no sections.
    let seek = crate::seek_bar::make(env, crate::seek_bar::Sections::default());
    seek.set_size_request(300, -1);
    let middle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    middle.append(&transport);
    middle.append(&seek);
    middle.set_valign(gtk::Align::Center);
    middle.set_margin_start(16);
    middle.set_margin_end(16);

    let lyrics = circular("music-lyrics-symbolic", &["flat", "circular"], "Lyrics");
    let queue = circular("view-list-symbolic", &["flat", "circular"], "Up Next");
    let np = now_playing.clone();
    lyrics.connect_clicked(move |_| np.open(crate::now_playing::Mode::Lyrics));
    let np = now_playing.clone();
    queue.connect_clicked(move |_| np.open_queue());
    let play_on = crate::play_on::button(env);
    let volume = volume_row(env);
    volume.set_size_request(110, -1);
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    tools.append(&lyrics);
    tools.append(&queue);
    tools.append(&play_on);
    tools.append(&volume);
    tools.set_halign(gtk::Align::End);
    tools.set_valign(gtk::Align::Center);

    let center = gtk::CenterBox::new();
    center.set_start_widget(Some(&song));
    center.set_center_widget(Some(&middle));
    center.set_end_widget(Some(&tools));
    let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bar.add_css_class("player-bar");

    // Pieces go as the bar narrows, at the Swift app's widths: the bar's own width, inside
    // its padding, as Swift's one-pixel sizer reports it.
    let pieces = (
        volume.clone(),
        [lyrics.clone(), queue.clone(), play_on.clone()],
        (shuffle.clone(), repeat.clone(), seek.clone()),
    );
    bar.append(&crate::widths::sizer(move |width| {
        pieces.0.set_visible(width >= 960);
        for b in &pieces.1 {
            b.set_visible(width >= 720);
        }
        pieces.2.0.set_visible(width >= 560);
        pieces.2.1.set_visible(width >= 560);
        pieces.2.2.set_visible(width >= 560);
    }));
    bar.append(&center);

    let e = env.clone();
    let shown = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    env.playback.watch(&bar, move |_, s| {
        play.set_icon_name(if s.is_playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
        play.set_tooltip_text(Some(if s.is_playing { "Pause" } else { "Play" }));
        let Some(song) = &s.current else { return };
        if *shown.borrow() == song.id {
            return;
        }
        *shown.borrow_mut() = song.id.clone();
        title.set_text(&song.title);
        artist.set_text(song.artist.as_deref().unwrap_or(""));
        artwork.show(
            &e,
            song.cover_art.as_deref(),
            Size::Thumb,
            song.album.as_deref().unwrap_or(&song.title),
        );
    });
    let refresh_heart = {
        let (e, heart) = (env.clone(), heart.clone());
        std::rc::Rc::new(move || {
            let starred = e
                .playback
                .with(|s| s.current.as_ref().map(|c| e.app.user_state.song_starred(c)))
                .unwrap_or(false);
            if starred {
                heart.add_css_class("filled");
            } else {
                heart.remove_css_class("filled");
            }
            heart.set_tooltip_text(Some(if starred { "Unlove" } else { "Love" }));
        })
    };
    let r = refresh_heart.clone();
    env.playback.watch(&bar, move |_, _| r());
    env.hub.watch(&bar, move |_, _| refresh_heart());

    // Sideways to skip, the gesture Plexamp and Apple Music both use.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::HORIZONTAL);
    let accumulated = std::cell::Cell::new(0.0);
    let e = env.clone();
    scroll.connect_scroll(move |_, dx, _| {
        accumulated.set(accumulated.get() + dx);
        if accumulated.get() > 3.0 {
            accumulated.set(0.0);
            e.command(|p| p.next());
        } else if accumulated.get() < -3.0 {
            accumulated.set(0.0);
            e.command(|p| p.previous());
        }
        gtk::glib::Propagation::Stop
    });
    song.add_controller(scroll);
    bar.upcast()
}

/// The stream's own volume, the same one the desktop's mixer shows for the app. (Swift:
/// `NowPlaying.volumeRow`.)
pub fn volume_row(env: &Env) -> gtk::Box {
    let icon = gtk::Image::from_icon_name("audio-volume-high-symbolic");
    icon.set_pixel_size(14);
    icon.set_opacity(0.7);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
    scale.set_value(env.volume.get());
    scale.set_hexpand(true);
    let adopting = std::rc::Rc::new(std::cell::Cell::new(false));
    let (e, a) = (env.clone(), adopting.clone());
    scale.connect_value_changed(move |s| {
        if a.get() {
            return;
        }
        let level = s.value().clamp(0.0, 1.0);
        // Playing on another computer: its volume, not this one's.
        match e.remote.as_ref().and_then(|r| r.session()) {
            Some(session) => session.set_volume(level),
            None => e.set_volume(level),
        }
    });
    {
        let adopting = adopting.clone();
        env.volume.watch(&scale, move |s, level| {
            if (s.value() - level).abs() > 0.005 {
                adopting.set(true);
                s.set_value(*level);
                adopting.set(false);
            }
        });
    }
    // The other computer's volume, as it says it, while it is played to.
    {
        let (e, weak) = (env.clone(), scale.downgrade());
        env.playback.observe(move |_| {
            let Some(s) = weak.upgrade() else {
                return false;
            };
            if let Some(session) = e.remote.as_ref().and_then(|r| r.session()) {
                let level = session.volume();
                if (s.value() - level).abs() > 0.005 && !s.has_css_class("dragging") {
                    adopting.set(true);
                    s.set_value(level);
                    adopting.set(false);
                }
            }
            true
        });
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&icon);
    row.append(&scale);
    row.set_halign(gtk::Align::Center);
    row
}
