//! Settings for the terminal: every switch and choice of the window's Settings pages, each
//! with a key (`mcli set KEY VALUE`), reading and writing the same stores; and the pages
//! that are actions more than settings: the server, Edit Home, Remote Control, the
//! server's music API keys, Diagnostics, Updates, signing in and out. (Swift:
//! `LocalSettingsPages`.)

use std::sync::Arc;

use serde_json::{Value, json};

use music_core::streaming::{PreferDownloads, StreamQuality, StreamingPolicy};

use crate::app::App;
use crate::audio_settings::AudioSettings;
use crate::home::{HomeHub, HomeLayout};
use crate::local::{Route, action, action_asked, action_confirmed, done, failed};
use crate::player_settings::{Background, Change, SKIP_OPTIONS, SeekbarStyle, ShuffleStyle};
use crate::playlist_sync::PlaylistSync;

type Read = Box<dyn Fn(&Arc<App>) -> Value>;
type Write = Box<dyn Fn(&Arc<App>, &Value) -> bool>;

/// One setting: where it is shown, what it is, how it is read and written.
struct Setting {
    page: &'static str,
    group: String,
    title: String,
    key: String,
    kind: &'static str,
    choices: Vec<(String, Value)>,
    range: Option<(f64, f64, f64)>,
    subtitle: Option<String>,
    read: Read,
    write: Write,
}

fn toggle(
    page: &'static str,
    group: &str,
    title: &str,
    key: &str,
    subtitle: Option<&str>,
    get: impl Fn(&Arc<App>) -> bool + 'static,
    set: impl Fn(&Arc<App>, bool) + 'static,
) -> Setting {
    Setting {
        page,
        group: group.into(),
        title: title.into(),
        key: key.into(),
        kind: "toggle",
        choices: Vec::new(),
        range: None,
        subtitle: subtitle.map(str::to_string),
        read: Box::new(move |app| json!(get(app))),
        write: Box::new(move |app, value| match value.as_bool() {
            Some(on) => {
                set(app, on);
                true
            }
            None => false,
        }),
    }
}

/// A choice among `options`, read and written by index, as Swift's `choice` is.
fn pick<T: PartialEq + Clone + 'static>(
    page: &'static str,
    group: &str,
    title: &str,
    key: &str,
    options: Vec<T>,
    label: impl Fn(&T) -> String,
    get: impl Fn(&Arc<App>) -> T + 'static,
    set: impl Fn(&Arc<App>, T) + 'static,
) -> Setting {
    let choices = options.iter().enumerate().map(|(i, o)| (label(o), json!(i))).collect();
    let read_options = options.clone();
    Setting {
        page,
        group: group.into(),
        title: title.into(),
        key: key.into(),
        kind: "choice",
        choices,
        range: None,
        subtitle: None,
        read: Box::new(move |app| {
            let value = get(app);
            json!(read_options.iter().position(|o| *o == value).unwrap_or(0))
        }),
        write: Box::new(move |app, value| {
            let Some(index) = value.as_u64().map(|i| i as usize).filter(|i| *i < options.len()) else {
                return false;
            };
            set(app, options[index].clone());
            true
        }),
    }
}

fn preamp_label(value: f64) -> String {
    let text = if value > 0.0 {
        format!("+{} dB", value as i64)
    } else {
        format!("{} dB", value as i64)
    };
    if value == music_player::dsp::leveling::DEFAULT_PREAMP {
        format!("{text} (Default)")
    } else {
        text
    }
}

fn ahead_label(count: &i64) -> String {
    match *count {
        0 => "Off".into(),
        1 => "Next Track".into(),
        n => format!("Next {n} Tracks"),
    }
}

const MOST_PLAYED_KEY: &str = "downloads.mostPlayed.count";
const MOST_PLAYED_CHOICES: [i64; 5] = [0, 100, 300, 500, 1_000];

fn settings(app: &Arc<App>) -> Vec<Setting> {
    let mut all = Vec::new();
    // Playback
    all.push(toggle(
        "playback",
        "Loudness Leveling",
        "Loudness Leveling",
        "audio.leveling",
        None,
        |a| a.audio.state().loudness_leveling,
        |a, on| AudioSettings::set_leveling(a, on),
    ));
    all.push(pick(
        "playback",
        "Loudness Leveling",
        "Preamp",
        "audio.preamp",
        music_player::dsp::leveling::PREAMP_OPTIONS.to_vec(),
        |v| preamp_label(*v),
        |a| a.audio.state().preamp,
        |a, v| AudioSettings::set_preamp(a, v),
    ));
    all.push(toggle(
        "playback",
        "Loudness Leveling",
        "Limiter",
        "audio.limiter",
        None,
        |a| a.audio.state().limiter,
        |a, on| AudioSettings::set_limiter(a, on),
    ));
    all.push(toggle(
        "playback",
        "Crossfades",
        "Sweet Fades",
        "audio.sweetFades",
        None,
        |a| a.audio.state().sweet_fades,
        |a, on| AudioSettings::set_sweet_fades(a, on),
    ));
    all.push(toggle(
        "playback",
        "Crossfades",
        "Beat-Matched Fades",
        "audio.beatFades",
        None,
        |a| a.audio.state().beat_matched_fades,
        |a, on| AudioSettings::set_beat_matched_fades(a, on),
    ));
    all.push(toggle(
        "playback",
        "Autoplay",
        "Autoplay",
        "autoplay.enabled",
        Some("When the queue is about to run out, keep going with whatever is chosen at the bottom of Up Next."),
        |a| a.autoplay.is_enabled(),
        |a, on| crate::autoplay::AutoplayService::set_enabled(a, on),
    ));
    all.push(pick(
        "playback",
        "Autoplay",
        "Album Direction",
        "autoplay.direction",
        vec![false, true],
        |previous| {
            if *previous {
                "Previous Album".into()
            } else {
                "Next Album".into()
            }
        },
        |a| a.autoplay.album_direction() == crate::autoplay::AutoplayChoice::PreviousAlbum,
        |a, previous| {
            crate::autoplay::AutoplayService::set_album_direction(
                a,
                if previous {
                    crate::autoplay::AutoplayChoice::PreviousAlbum
                } else {
                    crate::autoplay::AutoplayChoice::NextAlbum
                },
            )
        },
    ));
    all.push(toggle(
        "playback",
        "Skips",
        "Skips Shape What Plays",
        "skips.shape",
        Some("A song skipped early by hand plays less in the mixes, radio, Autoplay and shuffle."),
        |a| a.skips.lock().unwrap().shapes_what_plays(),
        |a, on| {
            a.settings.set("skips.shapeWhatPlays", on);
            a.skips.lock().unwrap().set_shapes_what_plays(on);
        },
    ));
    all.push(toggle(
        "playback",
        "Lyrics",
        "Romanize",
        "lyrics.romanize",
        None,
        |a| a.player_settings().romanizes_lyrics,
        |a, on| a.change_player_setting(Change::RomanizesLyrics(on)),
    ));
    all.push(toggle(
        "playback",
        "Lyrics",
        "Translate to English",
        "lyrics.translate",
        None,
        |a| a.player_settings().translates_lyrics,
        |a, on| a.change_player_setting(Change::TranslatesLyrics(on)),
    ));

    // Equalizer
    all.push(toggle(
        "equalizer",
        "Equalizer",
        "Equalizer",
        "eq.enabled",
        None,
        |a| a.audio.state().equalizer,
        |a, on| AudioSettings::set_equalizer(a, on),
    ));
    let presets: Vec<(String, Value)> = app
        .audio
        .state()
        .all_presets()
        .iter()
        .map(|p| (p.name.clone(), json!(p.name)))
        .collect();
    all.push(Setting {
        page: "equalizer",
        group: "Equalizer".into(),
        title: "Preset".into(),
        key: "eq.preset".into(),
        kind: "choice",
        choices: presets,
        range: None,
        subtitle: None,
        read: Box::new(|a| json!(a.audio.state().preset_name)),
        write: Box::new(|a, value| {
            let Some(name) = value.as_str() else { return false };
            let Some(preset) = a.audio.state().all_presets().into_iter().find(|p| p.name == name) else {
                return false;
            };
            AudioSettings::apply(a, &preset);
            true
        }),
    });
    all.push(Setting {
        page: "equalizer",
        group: "Equalizer".into(),
        title: "Preamp".into(),
        key: "eq.preamp".into(),
        kind: "number",
        choices: Vec::new(),
        range: Some((-12.0, 6.0, 0.5)),
        subtitle: None,
        read: Box::new(|a| json!(a.audio.state().equalizer_preamp as f64)),
        write: Box::new(|a, value| {
            let Some(v) = number(value).filter(|v| (-12.0..=6.0).contains(v)) else {
                return false;
            };
            AudioSettings::set_equalizer_preamp(a, v as f32);
            true
        }),
    });
    let (low, high) = (
        music_player::dsp::equalizer::GAIN_MIN as f64,
        music_player::dsp::equalizer::GAIN_MAX as f64,
    );
    for band in 0..music_player::dsp::equalizer::BAND_COUNT {
        all.push(Setting {
            page: "equalizer",
            group: "Bands".into(),
            title: band_label(band),
            key: format!("eq.band.{band}"),
            kind: "number",
            choices: Vec::new(),
            range: Some((low, high, 0.5)),
            subtitle: None,
            read: Box::new(move |a| json!(a.audio.state().bands.get(band).copied().unwrap_or(0.0) as f64)),
            write: Box::new(move |a, value| {
                let Some(v) = number(value).filter(|v| (low..=high).contains(v)) else {
                    return false;
                };
                AudioSettings::set_gain(a, band, ((v * 2.0).round() / 2.0) as f32);
                true
            }),
        });
    }

    // Streaming and caching
    all.push(pick(
        "streaming",
        "Quality",
        "Unmetered Streaming",
        "stream.unmetered",
        StreamQuality::wifi_options().to_vec(),
        |q| q.label(),
        |a| a.streaming_policy().wifi_quality,
        |a, q| a.change_streaming(move |p| p.wifi_quality = q),
    ));
    all.push(pick(
        "streaming",
        "Quality",
        "Metered Streaming",
        "stream.metered",
        StreamQuality::cellular_options().to_vec(),
        |q| q.label(),
        |a| a.streaming_policy().cellular_quality,
        |a, q| a.change_streaming(move |p| p.cellular_quality = q),
    ));
    all.push(pick(
        "streaming",
        "Music Videos",
        "Video Quality",
        "video.quality",
        music_core::video::VideoQuality::ALL.to_vec(),
        |q| q.label().to_string(),
        |a| a.video.quality(),
        |a, q| a.video.set_quality(a, q),
    ));
    all.push(pick(
        "streaming",
        "Caching",
        "Unmetered Caching",
        "cache.unmetered",
        StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
        ahead_label,
        |a| a.streaming_policy().wifi_cache_ahead,
        |a, n| a.change_streaming(move |p| p.wifi_cache_ahead = n),
    ));
    all.push(pick(
        "streaming",
        "Caching",
        "Metered Caching",
        "cache.metered",
        StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
        ahead_label,
        |a| a.streaming_policy().cellular_cache_ahead,
        |a, n| a.change_streaming(move |p| p.cellular_cache_ahead = n),
    ));
    all.push(pick(
        "streaming",
        "Caching",
        "Cache Size",
        "cache.size",
        StreamingPolicy::CACHE_SIZE_OPTIONS.to_vec(),
        |mb| music_core::grab::bytes(*mb * 1_024 * 1_024),
        |a| a.streaming_policy().cache_megabytes,
        |a, mb| a.change_streaming(move |p| p.cache_megabytes = mb),
    ));
    all.push(pick(
        "streaming",
        "Downloads",
        "Prefer Downloaded Media",
        "downloads.prefer",
        vec![
            PreferDownloads::ALWAYS,
            PreferDownloads::ON_CELLULAR,
            PreferDownloads::NEVER,
        ],
        |p| p.label().to_string(),
        |a| a.streaming_policy().prefer_downloads,
        |a, p| a.change_streaming(move |policy| policy.prefer_downloads = p),
    ));
    all.push(pick(
        "streaming",
        "Most Played",
        "Keep Downloaded",
        "mostPlayed.keep",
        MOST_PLAYED_CHOICES.to_vec(),
        |n| if *n == 0 { "Off".into() } else { format!("Top {n}") },
        |a| a.settings.int(MOST_PLAYED_KEY).unwrap_or(300),
        |a, n| a.settings.set(MOST_PLAYED_KEY, n),
    ));

    // Offline
    all.push(toggle(
        "offline",
        "Automatic Downloads",
        "Keep Playlists Offline",
        "sync.enabled",
        None,
        |a| a.playlist_sync.is_enabled(),
        |a, on| {
            PlaylistSync::set_enabled(a, on);
            if on {
                let a = a.clone();
                a.runtime.spawn({
                    let a = a.clone();
                    async move { PlaylistSync::sync(&a).await }
                });
            }
        },
    ));
    all.push(toggle(
        "offline",
        "Automatic Downloads",
        "Unmetered Only",
        "sync.unmeteredOnly",
        None,
        |a| a.playlist_sync.is_wifi_only(),
        |a, on| PlaylistSync::set_wifi_only(a, on),
    ));
    all.push(toggle(
        "offline",
        "Automatic Downloads",
        "Keep Favourites Offline",
        "sync.favourites",
        None,
        |a| a.playlist_sync.includes_favourites(),
        |a, on| {
            PlaylistSync::set_favourites(a, on);
            if on {
                let a = a.clone();
                a.runtime.spawn({
                    let a = a.clone();
                    async move { PlaylistSync::sync(&a).await }
                });
            } else {
                PlaylistSync::stop_unchosen(a);
            }
        },
    ));
    for playlist in app
        .playlist_store
        .playlists()
        .into_iter()
        .filter(|p| p.readonly != Some(true))
    {
        let (read, kept) = (playlist.clone(), playlist.clone());
        all.push(toggle(
            "offline",
            "Playlists",
            &playlist.name,
            &format!("sync.playlist.{}", playlist.id),
            playlist.song_count.map(|n| format!("{n} songs")).as_deref(),
            move |a| a.playlist_sync.is_included(&read),
            move |a, on| PlaylistSync::set_included(a, on, &kept),
        ));
    }

    // Experience
    all.push(toggle(
        "experience",
        "Player",
        "Keep Screen On",
        "screen.awake",
        None,
        |a| a.player_settings().keeps_screen_on,
        |a, on| a.change_player_setting(Change::KeepsScreenOn(on)),
    ));
    all.push(toggle(
        "experience",
        "Player",
        "Show Full Player",
        "player.opensFull",
        None,
        |a| a.player_settings().opens_player_on_play,
        |a, on| a.change_player_setting(Change::OpensPlayerOnPlay(on)),
    ));
    all.push(pick(
        "experience",
        "Player",
        "Seekbar Style",
        "player.seekbar",
        SeekbarStyle::ALL.to_vec(),
        |s| s.title().to_string(),
        |a| a.player_settings().seekbar,
        |a, s| a.change_player_setting(Change::Seekbar(s)),
    ));
    all.push(pick(
        "experience",
        "Player",
        "Background",
        "player.background",
        Background::ALL.to_vec(),
        |b| b.title().to_string(),
        |a| a.player_settings().background,
        |a, b| a.change_player_setting(Change::Background(b)),
    ));
    all.push(pick(
        "experience",
        "Player",
        "Shuffle",
        "player.shuffle",
        ShuffleStyle::ALL.to_vec(),
        |s| s.title().to_string(),
        |a| a.player_settings().shuffle,
        |a, s| a.change_player_setting(Change::Shuffle(s)),
    ));
    all.push(toggle(
        "experience",
        "Quick Skip",
        "Music Quick Skip",
        "skip.buttons",
        None,
        |a| a.player_settings().shows_skip_buttons,
        |a, on| a.change_player_setting(Change::ShowsSkipButtons(on)),
    ));
    all.push(pick(
        "experience",
        "Quick Skip",
        "Skip Backwards",
        "skip.back",
        SKIP_OPTIONS.to_vec(),
        |s| format!("{s} sec"),
        |a| a.player_settings().skip_back_seconds,
        |a, s| a.change_player_setting(Change::SkipBack(s)),
    ));
    all.push(pick(
        "experience",
        "Quick Skip",
        "Skip Forwards",
        "skip.forward",
        SKIP_OPTIONS.to_vec(),
        |s| format!("{s} sec"),
        |a| a.player_settings().skip_forward_seconds,
        |a, s| a.change_player_setting(Change::SkipForward(s)),
    ));

    // Remote control: the desktop app's own server says and sets these.
    all.push(toggle(
        "remote",
        "Remote Control",
        "Allow Control from Other Devices",
        "remote.enabled",
        None,
        |a| a.remote_enabled(),
        |_, on| {
            if let Some(devices) = crate::local_more::devices() {
                devices.set_remote("remote.enabled", &json!(on));
            }
        },
    ));
    all.push(Setting {
        page: "remote",
        group: "Remote Control".into(),
        title: "Name".into(),
        key: "remote.name".into(),
        kind: "text",
        choices: Vec::new(),
        range: None,
        subtitle: None,
        read: Box::new(|a| json!(a.device_name())),
        write: Box::new(|_, value| {
            let Some(text) = value.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                return false;
            };
            let name: String = text.chars().take(60).collect();
            match crate::local_more::devices() {
                Some(devices) => devices.set_remote("remote.name", &json!(name)),
                None => false,
            }
        }),
    });
    all
}

fn band_label(band: usize) -> String {
    let frequency = music_player::dsp::equalizer::FREQUENCIES[band];
    if frequency >= 1000.0 {
        let k = frequency / 1000.0;
        if k == k.round() {
            format!("{}k", k as i64)
        } else {
            format!("{k}k")
        }
    } else {
        format!("{}", frequency as i64)
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
}

const PAGES: [(&str, &str); 10] = [
    ("playback", "Playback"),
    ("equalizer", "Equalizer"),
    ("streaming", "Streaming & Caching"),
    ("offline", "Offline & Library"),
    ("experience", "Experience"),
    ("home", "Home Screen"),
    ("sonic", "Sonic Analysis"),
    ("remote", "Devices & Remote Control"),
    ("api", "Server API"),
    ("diagnostics", "Diagnostics"),
];

fn rows(app: &Arc<App>, settings: &[Setting]) -> Vec<Value> {
    let mut sections: Vec<Value> = Vec::new();
    for setting in settings {
        let mut item = json!({ "type": setting.kind, "key": setting.key, "value": (setting.read)(app) });
        if setting.kind == "choice" {
            item["choices"] = json!(
                setting
                    .choices
                    .iter()
                    .map(|(label, value)| json!({ "label": label, "value": value }))
                    .collect::<Vec<_>>()
            );
        }
        if let Some((min, max, step)) = setting.range {
            item["min"] = json!(min);
            item["max"] = json!(max);
            item["step"] = json!(step);
        }
        let row = json!({ "title": setting.title, "subtitle": setting.subtitle, "setting": item });
        match sections.last_mut() {
            Some(last) if last["title"] == json!(setting.group) => last["rows"].as_array_mut().unwrap().push(row),
            _ => sections.push(json!({ "title": setting.group, "style": "form", "rows": [row] })),
        }
    }
    sections
}

fn page(route: &str, title: &str) -> Value {
    json!({ "route": route, "title": title, "actions": [], "sections": [] })
}

pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    let route = Route::new(route_text);
    match route.head() {
        "settings" => {}
        "signin" => return Some(sign_in_page(app)),
        _ => return None,
    }
    let which = route.part(1).unwrap_or("");
    Some(match which {
        "" => root(app),
        "home" => home_layout(app),
        "sonic" => sonic(app).await,
        "remote" => {
            let mut p = page("settings/remote", "Devices & Remote Control");
            let own: Vec<Setting> = settings(app).into_iter().filter(|s| s.page == "remote").collect();
            let mut sections = rows(app, &own);
            if let Some(devices) = crate::local_more::devices() {
                sections.extend(devices.remote_sections());
            }
            p["sections"] = json!(sections);
            p
        }
        "api" => match crate::local_more::devices() {
            Some(devices) => devices.api_page().await,
            None => page("settings/api", "Server API"),
        },
        "diagnostics" => diagnostics(app),
        _ => {
            let title = PAGES
                .iter()
                .find(|(k, _)| *k == which)
                .map(|(_, t)| *t)
                .unwrap_or("Settings");
            let mut p = page(&route.text(), title);
            let own: Vec<Setting> = settings(app).into_iter().filter(|s| s.page == which).collect();
            let mut sections = rows(app, &own);
            match which {
                "equalizer" => {
                    let state = app.audio.state();
                    let mut actions = vec![
                        action("Flat", "eqFlat", json!({})),
                        action_asked("Save Preset", "eqSave", json!({}), "text", "Name"),
                        action_asked(
                            "Import an EQ",
                            "eqImport",
                            json!({}),
                            "path",
                            "An EQ file (AutoEQ's FixedBandEQ)",
                        ),
                        action_asked(
                            "Export the EQ",
                            "eqExport",
                            json!({ "text": format!("~/{} FixedBandEQ.txt", state.preset_name) }),
                            "path",
                            "Save the curve to",
                        ),
                    ];
                    for preset in &state.custom_presets {
                        actions.push(action_confirmed(
                            &format!("Delete {}", preset.name),
                            "eqDelete",
                            json!({ "name": preset.name }),
                            &format!("Delete {}?", preset.name),
                            true,
                        ));
                    }
                    p["actions"] = json!(actions);
                }
                "streaming" => {
                    let in_use = music_core::grab::bytes(app.stream_cache.total_bytes());
                    sections.push(json!({ "style": "facts", "rows": [
                        { "title": "In Use", "detail": in_use },
                    ]}));
                    p["actions"] = json!([action_confirmed(
                        "Delete Caches",
                        "deleteCaches",
                        json!({}),
                        &format!("Delete {in_use} of cached tracks? Downloads are not affected."),
                        true
                    )]);
                }
                "offline" => {
                    p["actions"] = json!([
                        action("Sync Now", "syncPlaylists", json!({})),
                        action("Rescan Library", "rescanLibrary", json!({}))
                    ]);
                    if let Some(summary) = app.playlist_sync.last_summary() {
                        p["banner"] = json!(summary);
                    }
                }
                _ => {}
            }
            p["sections"] = json!(sections);
            p
        }
    })
}

fn update_text(state: &crate::updater::State) -> String {
    use crate::updater::State;
    match state {
        State::Idle => "Not checked".into(),
        State::Checking => "Checking…".into(),
        State::UpToDate => "Up to date".into(),
        State::Available => "An update is available".into(),
        State::Updating => "Downloading and installing…".into(),
        State::Updated => "Installed. Reopen Music to use it.".into(),
        State::Failed(why) => why.clone(),
    }
}

/// The version the build was stamped with, or that it is a local build.
pub fn version() -> String {
    let stamped = std::env::var("MUSIC_VERSION").unwrap_or_default();
    if stamped.is_empty() {
        "Local build".into()
    } else {
        stamped
    }
}

fn root(app: &Arc<App>) -> Value {
    let mut p = page("settings", "Settings");
    let mut sections = Vec::new();
    if let (Some(base), Some(user)) = (app.base_url(), app.username()) {
        let mut facts = vec![
            json!({ "title": "Address", "detail": base }),
            json!({ "title": "User", "detail": user }),
            json!({ "title": "Status", "detail": if app.is_server_silent() { "Not answering" } else { "Connected" } }),
        ];
        if let Some(waiting) = music_core::outbox::waiting_text(&app.outbox.summary()) {
            facts.push(json!({ "title": "Waiting to sync", "detail": waiting }));
        }
        sections.push(json!({ "title": "Server", "style": "facts", "rows": facts }));
        let mut actions = vec![
            action("Test Connection", "testConnection", json!({})),
            action("Sync Now", "flushOutbox", json!({})),
        ];
        actions.extend(crate::local_pages::scope_actions(app));
        actions.push(action("Check for Updates", "checkUpdates", json!({})));
        actions.push(action_confirmed(
            "Sign Out",
            "signOut",
            json!({}),
            "Sign out? Downloads stay on this computer and play again when you sign back in.",
            true,
        ));
        p["actions"] = json!(actions);
    } else {
        p["actions"] = json!([action("Sign In", "open", json!({ "route": "signin" }))]);
    }
    sections.push(json!({ "rows": PAGES.iter().map(|(key, title)| json!({ "title": title, "open": format!("settings/{key}") })).collect::<Vec<_>>() }));
    sections.push(json!({ "title": "About", "style": "facts", "rows": [
        { "title": "Version", "detail": version() },
        { "title": "This Build", "detail": update_text(&app.updater.state()) },
    ]}));
    p["sections"] = json!(sections);
    p
}

fn home_layout(app: &Arc<App>) -> Value {
    let layout = HomeLayout::load(app);
    let mut p = page("settings/home", "Edit Home");
    p["sections"] = json!([{ "style": "form", "rows": layout.order.iter().map(|hub| json!({
        "title": hub.title(), "setting": { "type": "toggle", "key": format!("home.{}", hub.raw()), "value": layout.is_visible(*hub) },
    })).collect::<Vec<_>>(), "footer": "Shelves with nothing to show stay out of the way on their own." }]);
    let mut actions = Vec::new();
    for (index, hub) in layout.order.iter().enumerate() {
        if index > 0 {
            actions.push(action(
                &format!("Move {} Up", hub.title()),
                "homeMove",
                json!({ "hub": hub.raw(), "by": -1 }),
            ));
        }
        if index + 1 < layout.order.len() {
            actions.push(action(
                &format!("Move {} Down", hub.title()),
                "homeMove",
                json!({ "hub": hub.raw(), "by": 1 }),
            ));
        }
    }
    actions.push(action_confirmed(
        "Reset to Default",
        "homeReset",
        json!({}),
        "Back to the shelves Home starts with?",
        true,
    ));
    p["actions"] = json!(actions);
    p
}

async fn sonic(app: &Arc<App>) -> Value {
    app.sonic.refresh_status(app, false).await;
    let mut p = page("settings/sonic", "Sonic Analysis");
    let mut rows = Vec::new();
    match app.sonic.status() {
        Some(current) => {
            rows.push(
                json!({ "title": "Analysed", "detail": format!("{} of {}", current.analysed, current.tracks),
                              "value": current.analysed as f64 / (current.tracks.max(1)) as f64 }),
            );
            rows.push(json!({ "title": "Now", "detail": if current.analysing { "Analysing new music" } else { "Up to date" } }));
            rows.push(json!({ "title": "Model", "detail": current.model }));
        }
        None => rows.push(
            json!({ "title": "Status", "detail": app.sonic.last_error().unwrap_or_else(|| "Not connected".into()) }),
        ),
    }
    let configuration = app.sonic.configuration();
    p["sections"] = json!([
        { "title": "Status", "style": "facts", "rows": rows },
        { "title": "Service", "style": "form", "rows": [
            { "title": "Address", "setting": { "type": "text", "key": "sonic.address", "value": configuration.base_url.to_string() } },
            { "title": "Token (optional)", "setting": { "type": "secret", "key": "sonic.token", "value": if configuration.token.is_none() { "" } else { "••••" } } },
        ]},
    ]);
    p["actions"] = json!([action("Check Now", "sonicCheck", json!({}))]);
    p
}

fn diagnostics(app: &Arc<App>) -> Value {
    let mut p = page("settings/diagnostics", "Diagnostics");
    p["actions"] = json!([
        action_asked(
            "Send Logs",
            "sendLogs",
            json!({}),
            "text",
            "What went wrong? (optional)"
        ),
        action("Sync Now", "flushOutbox", json!({})),
        action("Rebuild Daily Mixes", "rebuildMixes", json!({})),
        action_confirmed("Clear Log", "clearLog", json!({}), "Clear the log?", true),
    ]);
    let pending = app.outbox.summary();
    let mut pending_rows: Vec<Value> = pending.iter().map(|(kind, count)| json!({ "title": capitalized(serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default().as_str()), "detail": count.to_string() })).collect();
    pending_rows.sort_by(|a, b| a["title"].as_str().cmp(&b["title"].as_str()));
    if pending_rows.is_empty() {
        pending_rows.push(json!({ "title": "Nothing waiting" }));
    }
    let lines = app.diagnostics.recent();
    let log: Vec<Value> = lines
        .iter()
        .take(300)
        .map(|line| json!({ "title": line.message, "subtitle": line.area,
                            "detail": line.time().map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()) }))
        .collect();
    let downloads = app.downloads.lock().unwrap().catalog().entries.len();
    p["sections"] = json!([
        { "title": "Pending", "style": "facts", "rows": pending_rows },
        { "title": "Sync", "style": "facts", "rows": [
            { "title": "Queue Uploaded", "detail": app.queue_sync.last_pushed_at().map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%H:%M").to_string()).unwrap_or_else(|| "Not yet".into()) },
            { "title": "Downloads", "detail": downloads.to_string() },
            { "title": "Daily Mixes", "detail": format!("{} built", app.mixes.mixes().len()) },
        ]},
        { "title": "Log", "rows": log, "footer": if lines.is_empty() { "Nothing logged yet." } else { "Newest first." } },
    ]);
    p
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn sign_in_page(app: &Arc<App>) -> Value {
    let mut p = page("signin", "Sign In");
    p["sections"] = json!([{ "style": "text", "text": "Sign in to your Navidrome server: its address (host and port; http:// is assumed unless you type https://), your user name and password." }]);
    p["actions"] = json!([action_asked(
        "Sign In",
        "signIn",
        json!({}),
        "text",
        "address user password"
    )]);
    if let (Some(base), Some(user)) = (app.base_url(), app.username()) {
        p["banner"] = json!(format!("Signed in to {base} as {user}"));
    }
    p
}

fn label_of(app: &Arc<App>, setting: &Setting) -> String {
    let value = (setting.read)(app);
    if setting.kind == "choice" {
        return setting
            .choices
            .iter()
            .find(|(_, v)| *v == value)
            .map(|(l, _)| l.clone())
            .unwrap_or_else(|| value.as_str().unwrap_or("").to_string());
    }
    if let Some(on) = value.as_bool() {
        return if on { "On".into() } else { "Off".into() };
    }
    value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())
}

fn expand(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME")
            .map(|h| format!("{h}/{rest}"))
            .unwrap_or(path.to_string()),
        None => path.to_string(),
    }
}

pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    Some(match name {
        "set" => {
            let Some(key) = ask["key"].as_str() else {
                return Some(failed("Which setting?"));
            };
            let value = if ask.get("value").is_some() {
                ask["value"].clone()
            } else {
                ask["text"].clone()
            };
            if let Some(raw) = key.strip_prefix("home.") {
                let (Some(hub), Some(on)) = (
                    HomeHub::from_raw(raw),
                    value
                        .as_bool()
                        .or_else(|| value.as_str().map(|s| s == "true" || s == "on")),
                ) else {
                    return Some(failed("No such shelf"));
                };
                let mut layout = HomeLayout::load(app);
                layout.set_visible(on, hub);
                layout.save(app);
                return Some(done(&format!(
                    "{}: {}",
                    hub.title(),
                    if on { "shown" } else { "hidden" }
                )));
            }
            if key == "sonic.address" || key == "sonic.token" {
                let mut configuration = app.sonic.configuration();
                if key == "sonic.address" {
                    let Some(text) = value.as_str() else {
                        return Some(failed("That address is not valid."));
                    };
                    let full = if text.contains("://") {
                        text.to_string()
                    } else {
                        format!("http://{text}")
                    };
                    let Ok(url) = url::Url::parse(&full) else {
                        return Some(failed("That address is not valid."));
                    };
                    configuration.base_url = url;
                } else {
                    configuration.token = value.as_str().filter(|t| !t.is_empty()).map(str::to_string);
                }
                app.sonic.set_configuration(app, configuration);
                app.sonic.refresh_status(app, true).await;
                return Some(done("Saved"));
            }
            let all = settings(app);
            let Some(setting) = all.iter().find(|s| s.key == key) else {
                return Some(failed(&format!("No setting called {key}")));
            };
            let mut given = value.clone();
            if setting.kind == "choice" {
                if let Some(text) = value.as_str() {
                    // A choice by its label, or its index.
                    if let Some((_, found)) = setting
                        .choices
                        .iter()
                        .find(|(l, _)| l.to_lowercase() == text.to_lowercase())
                    {
                        given = found.clone();
                    } else if let Ok(index) = text.parse::<u64>() {
                        given = json!(index);
                    }
                }
            }
            if setting.kind == "toggle" {
                if let Some(text) = value.as_str() {
                    given = json!(matches!(text.to_lowercase().as_str(), "on" | "true" | "yes" | "1"));
                }
            }
            if setting.kind == "number" {
                if let Some(n) = number(&value) {
                    given = json!(n);
                }
            }
            if !(setting.write)(app, &given) {
                return Some(failed(&format!(
                    "{} can't be {}",
                    setting.title,
                    value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())
                )));
            }
            // Read back from a fresh table: a choice's labels may follow what was set.
            let fresh = settings(app);
            let label = fresh
                .iter()
                .find(|s| s.key == key)
                .map(|s| label_of(app, s))
                .unwrap_or_default();
            done(&format!("{}: {label}", setting.title))
        }
        "homeMove" => {
            let (Some(hub), Some(by)) = (ask["hub"].as_str().and_then(HomeHub::from_raw), ask["by"].as_i64()) else {
                return Some(failed("No such shelf"));
            };
            let mut layout = HomeLayout::load(app);
            let Some(index) = layout.order.iter().position(|h| *h == hub) else {
                return Some(failed("No such shelf"));
            };
            let target = index as i64 + by;
            if target < 0 || target as usize >= layout.order.len() {
                return Some(json!({ "ok": true }));
            }
            let item = layout.order.remove(index);
            layout.order.insert(target as usize, item);
            layout.save(app);
            json!({ "ok": true })
        }
        "homeReset" => {
            HomeLayout::default().save(app);
            done("Home is back to its default shelves")
        }
        "eqFlat" => {
            AudioSettings::apply(app, &music_player::presets::flat());
            done("Flat")
        }
        "eqSave" => {
            let text = ask["text"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                return Some(failed("A name, please"));
            }
            AudioSettings::save_current(app, &text);
            done(&format!("Saved {text}"))
        }
        "eqDelete" => {
            let Some(name) = ask["name"].as_str() else {
                return Some(failed("No such preset"));
            };
            if !app.audio.state().custom_presets.iter().any(|p| p.name == name) {
                return Some(failed("No such preset"));
            }
            AudioSettings::delete_custom(app, name);
            done(&format!("Deleted {name}"))
        }
        "eqImport" => {
            let path = expand(ask["text"].as_str().unwrap_or(""));
            let Ok(text) = std::fs::read_to_string(&path) else {
                return Some(failed("Couldn't read that file"));
            };
            if AudioSettings::import_curve(app, &text, "a file").is_none() {
                return Some(failed("That isn't an EQ curve"));
            }
            let file = std::path::Path::new(&path)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            AudioSettings::save_current(app, &music_player::import::name_from_file(&file));
            done("Imported")
        }
        "eqExport" => {
            let Some(path) = ask["text"].as_str() else {
                return Some(failed("Where to?"));
            };
            let path = expand(path);
            match std::fs::write(&path, app.audio.curve_text()) {
                Ok(()) => done(&format!("Saved to {path}")),
                Err(_) => failed(&format!("Couldn't write {path}")),
            }
        }
        "deleteCaches" => {
            app.stream_cache.remove_all();
            done("Deleted the caches")
        }
        "syncPlaylists" => {
            PlaylistSync::sync(app).await;
            done(&app.playlist_sync.last_summary().unwrap_or_else(|| "Synced".into()))
        }
        "rescanLibrary" => {
            let client = app.client.read().unwrap().clone_for_tasks();
            match client.start_scan().await {
                Ok(scan) => done(&format!("Scanning: {} tracks", scan.count.unwrap_or(0))),
                Err(_) => done("Asked the server to scan"),
            }
        }
        "sonicCheck" => {
            app.sonic.refresh_status(app, true).await;
            done(&match app.sonic.status() {
                Some(s) => format!("{} of {} analysed", s.analysed, s.tracks),
                None => app.sonic.last_error().unwrap_or_else(|| "Not connected".into()),
            })
        }
        "testConnection" => {
            let client = app.client.read().unwrap().clone_for_tasks();
            match client.ping().await {
                Ok(()) => done("Connected"),
                Err(_) => failed("Can't reach the server"),
            }
        }
        "flushOutbox" => {
            app.flush_outbox();
            done(&music_core::outbox::waiting_text(&app.outbox.summary()).unwrap_or_else(|| "Nothing waiting".into()))
        }
        "checkUpdates" => {
            if app.updater.state() == crate::updater::State::Available {
                app.updater.update(&app.diagnostics).await;
            } else {
                app.updater.check().await;
            }
            done(&update_text(&app.updater.state()))
        }
        "signOut" => {
            app.sign_out();
            json!({ "ok": true, "message": "Signed out", "open": "signin" })
        }
        "signIn" => {
            let text = ask["text"].as_str().unwrap_or("");
            let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
            let address = ask["server"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| words.first().map(|w| w.to_string()).unwrap_or_default());
            let user = ask["user"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| words.get(1).map(|w| w.to_string()).unwrap_or_default());
            let password = ask["password"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| words.get(2..).map(|w| w.join(" ")).unwrap_or_default());
            if address.is_empty() || user.is_empty() || password.is_empty() {
                return Some(failed("The address, your user name and password"));
            }
            let address = if address.contains("://") {
                address
            } else {
                format!("http://{address}")
            };
            match app.sign_in(&address, &user, &password).await {
                Ok(()) => json!({ "ok": true, "message": "Signed in", "open": "home" }),
                Err(why) => failed(&format!("Couldn't sign in: {why}")),
            }
        }
        "forgetPaired" | "makeKey" | "revokeKey" => {
            let Some(devices) = crate::local_more::devices() else {
                return Some(failed("Remote control isn't running"));
            };
            return devices.perform(name.to_string(), ask.clone()).await;
        }
        "sendLogs" => {
            let report = app.log_report(&version(), ask["text"].as_str().unwrap_or(""));
            match app.send_or_keep_logs(&report).await {
                Ok(_) => done("Sent the logs"),
                Err(error) => failed(&format!(
                    "{} Kept it to send when the server can be reached.",
                    music_core::log_report::LogReport::failure(&error)
                )),
            }
        }
        "rebuildMixes" => {
            app.mixes.forget_today();
            crate::daily_mixes::DailyMixes::load(app, app.scope.mix_scope());
            for _ in 0..240 {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if !app.mixes.is_building() {
                    break;
                }
            }
            done(&format!("{} mixes built", app.mixes.mixes().len()))
        }
        "clearLog" => {
            app.diagnostics.clear();
            done("Cleared the log")
        }
        _ => return None,
    })
}
