//! The icons the app draws with, the same on every desktop. (Swift: `BundledIcons`, `Icons`.)
//!
//! libadwaita is designed around the Adwaita symbolic set; under Plasma, Breeze answers
//! instead and lacks a dozen names the screens use, so Adwaita is preferred wherever it is
//! installed. The few glyphs Adwaita lacks are drawn here under the app's own names.

use std::path::PathBuf;

use gtk4 as gtk;
use gtk4::gdk;

const ICONS: &[(&str, &str)] = &[
    (
        "music-heart-symbolic",
        "M8 14.6 2.4 9.1C.9 7.6.9 5.1 2.4 3.6 3.9 2.1 6.4 2.1 8 3.8 9.6 2.1 12.1 2.1 13.6 3.6 15.1 5.1 15.1 7.6 13.6 9.1Z",
    ),
    (
        "music-equalizer-symbolic",
        "M2.5 1h1v7H5v4H3.5v3h-1v-3H1V8h1.5ZM7.5 1h1v2H10v4H8.5v8h-1V7H6V3h1.5ZM12.5 1h1v5H15v4h-1.5v5h-1v-5H11V6h1.5Z",
    ),
    (
        "music-chart-symbolic",
        "M1.5 9h3v5.5h-3ZM6.5 5h3v9.5h-3ZM11.5 1.5h3v13h-3Z",
    ),
    (
        "music-tag-symbolic",
        "M1 2a1 1 0 0 1 1-1h5.6a1 1 0 0 1 .7.3l6.4 6.4a1 1 0 0 1 0 1.4l-5.6 5.6a1 1 0 0 1-1.4 0L1.3 8.3A1 1 0 0 1 1 7.6ZM4.5 3.2a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 1 0 0-2.6Z",
    ),
    (
        "music-lyrics-symbolic",
        "M3.5 2H12.5A2.5 2.5 0 0 1 15 4.5V9.5A2.5 2.5 0 0 1 12.5 12H7.5L4 15V12H3.5A2.5 2.5 0 0 1 1 9.5V4.5A2.5 2.5 0 0 1 3.5 2ZM3.5 3.3A1.2 1.2 0 0 0 2.3 4.5V9.5A1.2 1.2 0 0 0 3.5 10.7H5.3V12.2L7 10.7H12.5A1.2 1.2 0 0 0 13.7 9.5V4.5A1.2 1.2 0 0 0 12.5 3.3ZM5.00 6.00A1.3 1.3 0 1 1 7.60 6.00C7.60 7.47 6.75 8.37 5.40 8.82L5.17 8.26C5.85 7.92 6.25 7.35 6.35 7.30A1.3 1.3 0 0 1 5.00 6.00ZM8.40 6.00A1.3 1.3 0 1 1 11.00 6.00C11.00 7.47 10.15 8.37 8.80 8.82L8.57 8.26C9.25 7.92 9.65 7.35 9.75 7.30A1.3 1.3 0 0 1 8.40 6.00Z",
    ),
    (
        "music-waveform-symbolic",
        "M1 6h2v4H1ZM4.5 3h2v10h-2ZM8 1h2v14H8ZM11.5 4h2v8h-2ZM14.5 6.5H16v3h-1.5Z",
    ),
];

pub fn install() {
    prefer_adwaita();
    let Some(dir) = write_icons() else { return };
    if let Some(display) = gdk::Display::default() {
        gtk::IconTheme::for_display(&display).add_search_path(dir);
    }
}

fn prefer_adwaita() {
    let mut dirs = vec![gtk::glib::user_data_dir()];
    dirs.extend(gtk::glib::system_data_dirs());
    if !dirs.iter().any(|d| d.join("icons/Adwaita/index.theme").exists()) {
        return;
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_icon_theme_name(Some("Adwaita"));
    }
}

fn write_icons() -> Option<PathBuf> {
    let dir = gtk::glib::user_cache_dir().join("com.milescoviello.Music/icons");
    std::fs::create_dir_all(&dir).ok()?;
    for (name, path) in ICONS {
        let file = dir.join(format!("{name}.svg"));
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\"><path fill=\"#222222\" fill-rule=\"evenodd\" d=\"{path}\"/></svg>"
        );
        if std::fs::read_to_string(&file).ok().as_deref() != Some(svg.as_str()) {
            std::fs::write(&file, svg).ok()?;
        }
    }
    Some(dir)
}

/// SF Symbols, as the core names them, to freedesktop icon names.
pub fn named(symbol: &str) -> &'static str {
    match symbol {
        "repeat" => "media-playlist-repeat-symbolic",
        "repeat.1" => "media-playlist-repeat-song-symbolic",
        "shuffle" | "die.face.5" => "media-playlist-shuffle-symbolic",
        "moon.zzz" | "moon" | "moon.fill" => "weather-clear-night-symbolic",
        "backward.end" => "media-skip-backward-symbolic",
        "forward.end" => "media-skip-forward-symbolic",
        "square.stack" | "square.stack.3d.up" => "media-optical-symbolic",
        "person.wave.2" => "avatar-default-symbolic",
        "person.2.wave.2" | "person.2" => "system-users-symbolic",
        "dot.radiowaves.left.and.right" => "network-wireless-symbolic",
        "calendar" => "x-office-calendar-symbolic",
        "library" => "folder-music-symbolic",
        "waveform.path.ecg" => "music-waveform-symbolic",
        "waveform.path" | "guitars" | "music.note" => "audio-x-generic-symbolic",
        "clock.arrow.circlepath" => "document-open-recent-symbolic",
        "point.topleft.down.to.point.bottomright.curvepath" => "mark-location-symbolic",
        "sparkles" => "starred-symbolic",
        "heart" | "heart.fill" => "music-heart-symbolic",
        "music.note.list" => "view-list-symbolic",
        "music.mic" => "audio-input-microphone-symbolic",
        "play.fill" => "media-playback-start-symbolic",
        "pause.fill" => "media-playback-pause-symbolic",
        "arrow.down.circle" | "arrow.down.circle.fill" => "folder-download-symbolic",
        "house" => "go-home-symbolic",
        "magnifyingglass" => "system-search-symbolic",
        "gearshape" => "emblem-system-symbolic",
        "chart.bar" => "view-continuous-symbolic",
        s if s.contains("radiowaves") => "network-wireless-symbolic",
        s if s.contains("person") => "avatar-default-symbolic",
        _ => "audio-x-generic-symbolic",
    }
}
