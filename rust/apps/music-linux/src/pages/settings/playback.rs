//! Settings' Playback and Sonic pages.

use super::*;

/// A switch row bound to a setter: the title, then the toggle.
pub(super) fn toggle(title: &str, on: bool, set: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(&glib::markup_escape_text(title));
    row.set_active(on);
    row.connect_active_notify(move |row| set(row.is_active()));
    row
}

/// The preamp's label, as the Swift builds it: "+6 dB", with "(Default)" on the default.
pub(super) fn preamp_label(value: f64) -> String {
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

/// Playback: loudness leveling, the fades, and the equalizer's door.
pub fn playback(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // Loudness Leveling: the toggle, the preamp, the limiter.
    let leveling_group = adw::PreferencesGroup::new();
    leveling_group.set_title("Loudness Leveling");
    leveling_group.set_description(Some("Plays every track at a consistent volume, using the ReplayGain your server reads from each file. The preamp is how far above the \u{2212}18 LUFS reference to aim; the limiter catches any peak that pushes past full scale. Tracks with no gain data play as they are."));
    let state = app.audio.state();
    let leveling = toggle("Loudness Leveling", state.loudness_leveling, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_leveling(&app, on)
    });
    let options = music_player::dsp::leveling::PREAMP_OPTIONS;
    let labels: Vec<String> = options.iter().map(|v| preamp_label(*v)).collect();
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let preamp = adw::ComboRow::new();
    preamp.set_title("Preamp");
    preamp.set_model(Some(&gtk::StringList::new(&refs)));
    let preamp_index = options.iter().position(|v| *v == state.preamp).unwrap_or(0);
    preamp.set_selected(preamp_index as u32);
    {
        let app = app.clone();
        preamp.connect_selected_notify(move |row| {
            if let Some(value) = options.get(row.selected() as usize) {
                music_engine::audio_settings::AudioSettings::set_preamp(&app, *value);
            }
        });
    }
    let limiter = toggle("Limiter", state.limiter, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_limiter(&app, on)
    });
    leveling_group.add(&leveling);
    leveling_group.add(&preamp);
    leveling_group.add(&limiter);
    column.append(&leveling_group.upcast::<gtk::Widget>());

    // The fades.
    let fades = adw::PreferencesGroup::new();
    fades.set_description(Some("Crossfades between tracks, for as long as each pair's intro and outro allow — a long fade-out gets a long overlap, an abrupt ending almost none. An album played in order is always gapless. Beat-Matched Fades lines up the beats of two tracks with close tempos, the way a DJ mixes, playing the incoming track at the outgoing one's tempo through the fade. It needs the sonic service's analysis of both tracks; every other fade is a Sweet Fade."));
    let sweet = toggle("Sweet Fades", state.sweet_fades, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_sweet_fades(&app, on)
    });
    let beats = toggle("Beat-Matched Fades", state.beat_matched_fades, {
        let app = app.clone();
        move |on| music_engine::audio_settings::AudioSettings::set_beat_matched_fades(&app, on)
    });
    fades.add(&sweet);
    fades.add(&beats);
    column.append(&fades.upcast::<gtk::Widget>());

    // The equalizer's door.
    let eq_group = adw::PreferencesGroup::new();
    eq_group.set_description(Some("Ten bands, with presets and your own saved curves."));
    let equalizer = action_row("Equalizer", None);
    equalizer.set_activatable(true);
    let eq_value = components::label("", &["dim"]);
    equalizer.add_suffix(&eq_value);
    equalizer.add_suffix(&components::chevron());
    {
        let env = env.clone();
        equalizer.connect_activated(move |_| env.open(Destination::Equalizer));
    }
    eq_group.add(&equalizer);
    column.append(&eq_group.clone().upcast::<gtk::Widget>());

    // Autoplay: the switch and which way an album goes on.
    let autoplay = adw::PreferencesGroup::new();
    autoplay.set_title("Autoplay");
    autoplay.set_description(Some("When the queue is about to run out, keep going with whatever is chosen at the bottom of Up Next \u{2014} the next album, a radio, the same decade. Never with repeat on, and never for a station or a mix, which keep themselves going."));
    let autoplay_switch = toggle("Autoplay", app.autoplay.is_enabled(), {
        let app = app.clone();
        move |on| music_engine::autoplay::AutoplayService::set_enabled(&app, on)
    });
    let previous = app.autoplay.album_direction() == music_engine::autoplay::AutoplayChoice::PreviousAlbum;
    let direction = enum_combo(
        "Album Direction",
        vec![false, true],
        previous,
        |p| {
            if p {
                "Previous Album".into()
            } else {
                "Next Album".into()
            }
        },
        {
            let app = app.clone();
            move |p| {
                music_engine::autoplay::AutoplayService::set_album_direction(
                    &app,
                    if p {
                        music_engine::autoplay::AutoplayChoice::PreviousAlbum
                    } else {
                        music_engine::autoplay::AutoplayChoice::NextAlbum
                    },
                )
            }
        },
    );
    autoplay.add(&autoplay_switch);
    autoplay.add(&direction);
    column.append(&autoplay.upcast::<gtk::Widget>());

    // Voices: the instrumental filter, by the server's analysis.
    let voices = adw::PreferencesGroup::new();
    voices.set_title("Voices");
    voices.set_description(Some("Keeps what plays by itself (Autoplay, stations, mixes) and the song lists of the library and search to instrumental tracks, or to tracks with vocals, as the server's analysis hears them. A song it has not analysed counts as sung."));
    voices.add(&enum_combo(
        "Play",
        music_core::voices::VoiceFilter::ALL.to_vec(),
        app.sonic.voices.filter(),
        |f| f.title().into(),
        {
            let app = app.clone();
            move |f| music_engine::voices::VoicesService::set_filter(&app, f)
        },
    ));
    column.append(&voices.upcast::<gtk::Widget>());

    // Skips: whether they shape what plays.
    let skips = adw::PreferencesGroup::new();
    skips.set_title("Skips");
    skips.set_description(Some("Skips are always counted. With this on, a song skipped in its first 30 seconds also plays less in mixes, radio, Autoplay and shuffle, and two recent skips leave it out until it is played through or a few weeks pass."));
    let shapes = app.skips.lock().unwrap().shapes_what_plays();
    skips.add(&toggle("Skips Shape What Plays", shapes, {
        let app = app.clone();
        move |on| {
            app.settings.set("skips.shapeWhatPlays", on);
            app.skips.lock().unwrap().set_shapes_what_plays(on);
        }
    }));
    column.append(&skips.upcast::<gtk::Widget>());

    // What follows what: the preamp and limiter with leveling, beat matching with fades,
    // the direction with Autoplay, and the equalizer's preset beside its row.
    let refresh = {
        let app = app.clone();
        let (preamp, limiter, beats, direction) = (preamp.clone(), limiter.clone(), beats.clone(), direction.clone());
        move || {
            let state = app.audio.state();
            preamp.set_sensitive(state.loudness_leveling);
            limiter.set_sensitive(state.loudness_leveling);
            beats.set_sensitive(state.sweet_fades);
            direction.set_sensitive(app.autoplay.is_enabled());
            eq_value.set_text(if state.equalizer { &state.preset_name } else { "Off" });
        }
    };
    refresh();
    {
        let refresh = refresh.clone();
        let weak = eq_group.downgrade();
        glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
            let Some(group) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if group.is_mapped() {
                refresh();
            }
            glib::ControlFlow::Continue
        });
    }

    preferences_page("Playback", &column)
}

/// Sonic Analysis: the service's status, a re-check, and the address and token.
pub fn sonic(env: &Env) -> Page {
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);

    // The status, rebuilt each time the page is shown.
    let status = adw::PreferencesGroup::new();
    status.set_title("Status");
    status.set_description(Some("Sonically Similar tracks, albums and artists, Sonic Adventure, the sonic Guest DJs, track radio and mood stations come from this service, which analyses every track the way Plex does. Until a track has been analysed, those features use your server's similar songs instead."));
    let rows = adw::Bin::new();
    status.add(&rows);
    let check = adw::ButtonRow::new();
    check.set_title("Check Now");
    check.set_start_icon_name(Some("view-refresh-symbolic"));
    {
        let (app, rows, env) = (app.clone(), rows.clone(), env.clone());
        check.connect_activated(move |_| {
            let work = app.clone();
            let done_app = app.clone();
            let done_rows = rows.clone();
            env.load(async move { work.sonic.refresh_status(&work, true).await }, move |_| {
                done_rows.set_child(Some(&status_rows(&done_app)));
            });
        });
    }
    status.add(&check);
    rows.set_child(Some(&status_rows(&app)));
    column.append(&status.upcast::<gtk::Widget>());

    // The service's address and token.
    let service = adw::PreferencesGroup::new();
    service.set_title("Service");
    let configuration = app.sonic.configuration();
    let address = adw::EntryRow::new();
    address.set_title("Address");
    address.set_text(configuration.base_url.as_str());
    let token = adw::PasswordEntryRow::new();
    token.set_title("Token (optional)");
    if let Some(saved) = &configuration.token {
        token.set_text(saved);
    }
    let save = adw::ButtonRow::new();
    save.set_title("Save");
    save.set_start_icon_name(Some("document-save-symbolic"));
    save.add_css_class("suggested-action");
    {
        let (app, address, token, env) = (app.clone(), address.clone(), token.clone(), env.clone());
        save.connect_activated(move |_| {
            let text = address.text().trim().to_string();
            let Ok(url) = text.parse::<url::Url>() else {
                return;
            };
            let secret = token.text().to_string();
            let token = if secret.is_empty() { None } else { Some(secret) };
            let configuration = music_core::sonic::Configuration { base_url: url, token };
            app.sonic.set_configuration(&app, configuration);
            let app = app.clone();
            env.load(async move { app.sonic.refresh_status(&app, true).await }, |_| {});
        });
    }
    service.add(&address);
    service.add(&token);
    service.add(&save);
    column.append(&service.upcast::<gtk::Widget>());

    preferences_page("Sonic Analysis", &column)
}
