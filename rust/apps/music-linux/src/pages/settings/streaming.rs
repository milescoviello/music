//! Settings' Streaming page.

use super::*;

/// Streaming & Caching: the quality on each kind of network, music videos, caching ahead,
/// downloads, Most Played and the network now. (Swift: `SettingsPages.streaming`.)
pub fn streaming(env: &Env) -> Page {
    use music_core::streaming::{PreferDownloads, StreamQuality, StreamingPolicy};
    use music_engine::most_played::MostPlayed;
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let policy = app.streaming_policy();

    let quality = adw::PreferencesGroup::new();
    quality.set_title("Quality");
    quality.set_description(Some("Maximum plays the file as stored. A lower setting converts anything above it to MP3 on the server; files already under it play as they are. A metered connection counts as cellular."));
    quality.add(&enum_combo(
        "Unmetered Streaming",
        StreamQuality::wifi_options().to_vec(),
        policy.wifi_quality,
        |q| q.label(),
        {
            let app = app.clone();
            move |q| app.change_streaming(move |p| p.wifi_quality = q)
        },
    ));
    quality.add(&enum_combo(
        "Metered Streaming",
        StreamQuality::cellular_options().to_vec(),
        policy.cellular_quality,
        |q| q.label(),
        {
            let app = app.clone();
            move |q| app.change_streaming(move |p| p.cellular_quality = q)
        },
    ));
    column.append(&quality);

    let videos = adw::PreferencesGroup::new();
    videos.set_title("Music Videos");
    videos.set_description(Some(
        "Auto plays the best there is, up to 1080p. A height plays that one, or the nearest under it the video has.",
    ));
    videos.add(&enum_combo(
        "Video Quality",
        music_core::video::VideoQuality::ALL.to_vec(),
        app.video.quality(),
        |q| q.label().to_string(),
        {
            let app = app.clone();
            move |q| app.video.set_quality(&app, q)
        },
    ));
    column.append(&videos);

    let ahead_label = |count: i64| {
        if count == 0 {
            "Only Next Track".to_string()
        } else {
            format!("{count} Tracks")
        }
    };
    let caching = adw::PreferencesGroup::new();
    caching.set_title("Caching");
    caching.set_description(Some("Tracks coming up in the queue are fetched whole before they play, so a dropped connection does not stop the music, converted streams can be scrubbed, and Sweet Fades can measure each fade instead of guessing. Played tracks stay until the space is needed. Downloads are never counted or touched."));
    caching.add(&enum_combo(
        "Unmetered Caching",
        StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
        policy.wifi_cache_ahead,
        ahead_label,
        {
            let app = app.clone();
            move |n| app.change_streaming(move |p| p.wifi_cache_ahead = n)
        },
    ));
    caching.add(&enum_combo(
        "Metered Caching",
        StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
        policy.cellular_cache_ahead,
        ahead_label,
        {
            let app = app.clone();
            move |n| app.change_streaming(move |p| p.cellular_cache_ahead = n)
        },
    ));
    caching.add(&enum_combo(
        "Cache Size",
        StreamingPolicy::CACHE_SIZE_OPTIONS.to_vec(),
        policy.cache_megabytes,
        |mb| music_core::grab::bytes(mb * 1_024 * 1_024),
        {
            let app = app.clone();
            move |mb| app.change_streaming(move |p| p.cache_megabytes = mb)
        },
    ));
    let in_use = action_row("In Use", None);
    let in_use_value = components::label("", &["dim"]);
    let fetching = components::spinner(16);
    fetching.set_visible(false);
    in_use.add_suffix(&fetching);
    in_use.add_suffix(&in_use_value);
    caching.add(&in_use);
    let delete = adw::ButtonRow::new();
    delete.set_title("Delete Caches");
    delete.set_start_icon_name(Some("user-trash-symbolic"));
    delete.add_css_class("destructive-action");
    {
        let app = app.clone();
        delete.connect_activated(move |_| {
            let app = app.clone();
            let size = music_core::grab::bytes(app.stream_cache.total_bytes());
            crate::dialogs::alert(
                &format!("Delete {size} of cached tracks?"),
                Some("Downloads are not affected."),
                &[
                    ("cancel", "Cancel", adw::ResponseAppearance::Default),
                    ("delete", "Delete Caches", adw::ResponseAppearance::Destructive),
                ],
                None,
                None,
                move |response| {
                    if response == "delete" {
                        app.stream_cache.remove_all();
                    }
                },
            );
        });
    }
    caching.add(&delete);
    column.append(&caching);

    let prefer = adw::PreferencesGroup::new();
    prefer.set_description(Some("When to play a downloaded copy instead of streaming. With no network a download always plays, whatever this says."));
    prefer.add(&enum_combo(
        "Prefer Downloaded Media",
        vec![
            PreferDownloads::ALWAYS,
            PreferDownloads::ON_CELLULAR,
            PreferDownloads::NEVER,
        ],
        policy.prefer_downloads,
        |p| p.label().to_string(),
        {
            let app = app.clone();
            move |p| app.change_streaming(move |policy| policy.prefer_downloads = p)
        },
    ));
    column.append(&prefer);

    let most = adw::PreferencesGroup::new();
    most.set_title("Most Played");
    most.set_description(Some("Your most-played songs, kept downloaded in their original quality so they play from this computer. Fetched only while it is plugged in and nothing is streaming. A song that falls out of the top is removed, unless another download has it."));
    most.add(&enum_combo(
        "Keep Downloaded",
        MOST_PLAYED_CHOICES.to_vec(),
        MostPlayed::count(&app),
        |n| {
            if n == 0 { "Off".into() } else { format!("Top {n}") }
        },
        {
            let app = app.clone();
            move |n| MostPlayed::set_count(&app, n)
        },
    ));
    let on_device = action_row("On This Computer", None);
    let on_device_value = components::label("", &["dim"]);
    on_device.add_suffix(&on_device_value);
    most.add(&on_device);
    column.append(&most);

    let network_group = adw::PreferencesGroup::new();
    let network = action_row("Network", None);
    let network_value = components::label("", &["dim"]);
    network.add_suffix(&network_value);
    network_group.add(&network);
    column.append(&network_group);

    // What changes while the page is up.
    let refresh = {
        let app = app.clone();
        move || {
            in_use_value.set_text(&music_core::grab::bytes(app.stream_cache.total_bytes()));
            on_device.set_visible(MostPlayed::count(&app) > 0);
            on_device_value.set_text(&format!(
                "{} of {} · {}",
                MostPlayed::downloaded_count(&app),
                MostPlayed::wanted(&app).len(),
                music_core::grab::bytes(MostPlayed::downloaded_bytes(&app))
            ));
            fetching.set_visible(app.stream_cache.fetching_song_id().is_some());
            delete.set_sensitive(app.stream_cache.total_bytes() > 0);
            network_value.set_text(match app.network() {
                music_engine::context::Network::Cellular => "Metered",
                music_engine::context::Network::Offline => "Offline",
                _ => "Unmetered",
            });
        }
    };
    refresh();
    let weak = network_group.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        let Some(group) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if group.is_mapped() {
            refresh();
        }
        glib::ControlFlow::Continue
    });

    preferences_page("Streaming & Caching", &column)
}
