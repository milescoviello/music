use std::sync::Arc;

use serde_json::{Value, json};

use music_core::streaming::{PreferDownloads, StreamQuality, StreamingPolicy};
use music_player::dsp::EnhancementPart;

use crate::app::App;
use crate::audio_settings::AudioSettings;
use crate::player_settings::{Background, Change, SKIP_OPTIONS, SeekbarStyle, ShuffleStyle};
use crate::playlist_sync::PlaylistSync;

type Read = Box<dyn Fn(&Arc<App>) -> Value>;
type Write = Box<dyn Fn(&Arc<App>, &Value) -> bool>;

pub(super) struct Setting {
    pub(super) page: &'static str,
    pub(super) group: String,
    pub(super) title: String,
    pub(super) key: String,
    pub(super) kind: &'static str,
    pub(super) choices: Vec<(String, Value)>,
    pub(super) range: Option<(f64, f64, f64)>,
    pub(super) subtitle: Option<String>,
    pub(super) read: Read,
    pub(super) write: Write,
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

pub(super) fn settings(app: &Arc<App>) -> Vec<Setting> {
    [
        playback(),
        equalizer(app),
        streaming(),
        offline(app),
        experience(),
        remote(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn playback() -> Vec<Setting> {
    let mut all = vec![
        toggle(
            "playback",
            "Loudness Leveling",
            "Loudness Leveling",
            "audio.leveling",
            None,
            |a| a.audio.state().loudness_leveling,
            AudioSettings::set_leveling,
        ),
        pick(
            "playback",
            "Loudness Leveling",
            "Preamp",
            "audio.preamp",
            music_player::dsp::leveling::PREAMP_OPTIONS.to_vec(),
            |v| preamp_label(*v),
            |a| a.audio.state().preamp,
            AudioSettings::set_preamp,
        ),
        toggle(
            "playback",
            "Loudness Leveling",
            "Limiter",
            "audio.limiter",
            None,
            |a| a.audio.state().limiter,
            AudioSettings::set_limiter,
        ),
        toggle(
            "playback",
            "Crossfades",
            "Sweet Fades",
            "audio.sweetFades",
            None,
            |a| a.audio.state().sweet_fades,
            AudioSettings::set_sweet_fades,
        ),
        toggle(
            "playback",
            "Crossfades",
            "Beat-Matched Fades",
            "audio.beatFades",
            None,
            |a| a.audio.state().beat_matched_fades,
            AudioSettings::set_beat_matched_fades,
        ),
        toggle(
            "playback",
            "Sound Enhancement",
            "Sound Enhancement",
            "audio.enhance.enabled",
            None,
            |a| a.audio.state().enhancement.on,
            AudioSettings::set_enhancement,
        ),
    ];
    all.extend(EnhancementPart::ALL.map(|part| Setting {
        page: "playback",
        group: "Sound Enhancement".into(),
        title: part.title().into(),
        key: format!("audio.enhance.{}", part.name()),
        kind: "number",
        choices: Vec::new(),
        range: Some((0.0, 100.0, 5.0)),
        subtitle: Some(part.about().into()),
        read: Box::new(move |a| json!((a.audio.state().enhancement.level(part) * 100.0).round())),
        write: Box::new(move |a, value| {
            let Some(v) = number(value).filter(|v| (0.0..=100.0).contains(v)) else {
                return false;
            };
            AudioSettings::set_enhancement_level(a, part, v as f32 / 100.0);
            true
        }),
    }));
    all.push(toggle(
        "playback",
        "Autoplay",
        "Autoplay",
        "autoplay.enabled",
        Some("When the queue is about to run out, keep going with whatever is chosen at the bottom of Up Next."),
        |a| a.autoplay.is_enabled(),
        crate::autoplay::AutoplayService::set_enabled,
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
    all
}

fn equalizer(app: &Arc<App>) -> Vec<Setting> {
    let mut all = vec![toggle(
        "equalizer",
        "Equalizer",
        "Equalizer",
        "eq.enabled",
        None,
        |a| a.audio.state().equalizer,
        AudioSettings::set_equalizer,
    )];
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
            let Some(name) = value.as_str() else {
                return false;
            };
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
    all
}

fn streaming() -> Vec<Setting> {
    vec![
        pick(
            "streaming",
            "Quality",
            "Unmetered Streaming",
            "stream.unmetered",
            StreamQuality::wifi_options().to_vec(),
            |q| q.label(),
            |a| a.streaming_policy().wifi_quality,
            |a, q| a.change_streaming(move |p| p.wifi_quality = q),
        ),
        pick(
            "streaming",
            "Quality",
            "Metered Streaming",
            "stream.metered",
            StreamQuality::cellular_options().to_vec(),
            |q| q.label(),
            |a| a.streaming_policy().cellular_quality,
            |a, q| a.change_streaming(move |p| p.cellular_quality = q),
        ),
        pick(
            "streaming",
            "Music Videos",
            "Video Quality",
            "video.quality",
            music_core::video::VideoQuality::ALL.to_vec(),
            |q| q.label().to_string(),
            |a| a.video.quality(),
            |a, q| a.video.set_quality(a, q),
        ),
        pick(
            "streaming",
            "Caching",
            "Unmetered Caching",
            "cache.unmetered",
            StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
            ahead_label,
            |a| a.streaming_policy().wifi_cache_ahead,
            |a, n| a.change_streaming(move |p| p.wifi_cache_ahead = n),
        ),
        pick(
            "streaming",
            "Caching",
            "Metered Caching",
            "cache.metered",
            StreamingPolicy::CACHE_AHEAD_OPTIONS.to_vec(),
            ahead_label,
            |a| a.streaming_policy().cellular_cache_ahead,
            |a, n| a.change_streaming(move |p| p.cellular_cache_ahead = n),
        ),
        pick(
            "streaming",
            "Caching",
            "Cache Size",
            "cache.size",
            StreamingPolicy::CACHE_SIZE_OPTIONS.to_vec(),
            |mb| music_core::grab::bytes(*mb * 1_024 * 1_024),
            |a| a.streaming_policy().cache_megabytes,
            |a, mb| a.change_streaming(move |p| p.cache_megabytes = mb),
        ),
        pick(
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
        ),
        pick(
            "streaming",
            "Most Played",
            "Keep Downloaded",
            "mostPlayed.keep",
            MOST_PLAYED_CHOICES.to_vec(),
            |n| {
                if *n == 0 { "Off".into() } else { format!("Top {n}") }
            },
            |a| a.settings.int(MOST_PLAYED_KEY).unwrap_or(300),
            |a, n| a.settings.set(MOST_PLAYED_KEY, n),
        ),
    ]
}

fn offline(app: &Arc<App>) -> Vec<Setting> {
    let mut all = vec![
        toggle(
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
        ),
        toggle(
            "offline",
            "Automatic Downloads",
            "Unmetered Only",
            "sync.unmeteredOnly",
            None,
            |a| a.playlist_sync.is_wifi_only(),
            PlaylistSync::set_wifi_only,
        ),
        toggle(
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
        ),
    ];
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
    all
}

fn experience() -> Vec<Setting> {
    vec![
        toggle(
            "experience",
            "Player",
            "Keep Screen On",
            "screen.awake",
            None,
            |a| a.player_settings().keeps_screen_on,
            |a, on| a.change_player_setting(Change::KeepsScreenOn(on)),
        ),
        toggle(
            "experience",
            "Player",
            "Show Full Player",
            "player.opensFull",
            None,
            |a| a.player_settings().opens_player_on_play,
            |a, on| a.change_player_setting(Change::OpensPlayerOnPlay(on)),
        ),
        pick(
            "experience",
            "Player",
            "Seekbar Style",
            "player.seekbar",
            SeekbarStyle::ALL.to_vec(),
            |s| s.title().to_string(),
            |a| a.player_settings().seekbar,
            |a, s| a.change_player_setting(Change::Seekbar(s)),
        ),
        pick(
            "experience",
            "Player",
            "Background",
            "player.background",
            Background::ALL.to_vec(),
            |b| b.title().to_string(),
            |a| a.player_settings().background,
            |a, b| a.change_player_setting(Change::Background(b)),
        ),
        pick(
            "experience",
            "Player",
            "Shuffle",
            "player.shuffle",
            ShuffleStyle::ALL.to_vec(),
            |s| s.title().to_string(),
            |a| a.player_settings().shuffle,
            |a, s| a.change_player_setting(Change::Shuffle(s)),
        ),
        toggle(
            "experience",
            "Quick Skip",
            "Music Quick Skip",
            "skip.buttons",
            None,
            |a| a.player_settings().shows_skip_buttons,
            |a, on| a.change_player_setting(Change::ShowsSkipButtons(on)),
        ),
        pick(
            "experience",
            "Quick Skip",
            "Skip Backwards",
            "skip.back",
            SKIP_OPTIONS.to_vec(),
            |s| format!("{s} sec"),
            |a| a.player_settings().skip_back_seconds,
            |a, s| a.change_player_setting(Change::SkipBack(s)),
        ),
        pick(
            "experience",
            "Quick Skip",
            "Skip Forwards",
            "skip.forward",
            SKIP_OPTIONS.to_vec(),
            |s| format!("{s} sec"),
            |a| a.player_settings().skip_forward_seconds,
            |a, s| a.change_player_setting(Change::SkipForward(s)),
        ),
    ]
}

fn remote() -> Vec<Setting> {
    vec![
        toggle(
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
        ),
        Setting {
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
        },
    ]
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

pub(super) fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
}
