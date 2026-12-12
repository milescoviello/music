//! Settings' Equalizer page.

use super::*;

/// The equalizer: ten faders, a preamp, presets, save/flat, and the curve in and out.
/// (Swift: `SettingsPages.equalizer`.)
pub fn equalizer(env: &Env) -> Page {
    use music_engine::audio_settings::AudioSettings;
    use music_player::dsp::equalizer::{BAND_COUNT, GAIN_MAX, GAIN_MIN, LABELS};
    let app = env.app.clone();
    let state = app.audio.state();

    // A gain as its box shows it, to the tenth: "0", "+3", "-2.5". (Swift: `gainText`.)
    fn gain_text(gain: f32) -> String {
        let tenths = (gain * 10.0).round() / 10.0;
        if tenths.abs() < 0.05 {
            return "0".into();
        }
        let sign = if tenths > 0.0 { "+" } else { "" };
        if tenths == tenths.round() {
            format!("{sign}{}", tenths as i64)
        } else {
            format!("{sign}{tenths:.1}")
        }
    }
    // A gain typed by hand ("7.8", "+7.8", "-3,9", "5 dB", a typographic minus), to a
    // tenth and kept in range. (Swift: `typedGain`.)
    fn typed_gain(text: &str, low: f32, high: f32) -> Option<f32> {
        let mut cleaned = text
            .to_lowercase()
            .replace("db", "")
            .replace(',', ".")
            .replace('\u{2212}', "-")
            .trim()
            .to_string();
        if cleaned.starts_with('+') {
            cleaned.remove(0);
        }
        let value: f32 = cleaned.parse().ok().filter(|v: &f32| v.is_finite())?;
        Some(((value * 10.0).round() / 10.0).clamp(low, high))
    }
    fn number_box(text: &str) -> gtk::Entry {
        let entry = gtk::Entry::new();
        entry.set_text(text);
        entry.set_width_chars(4);
        entry.set_max_width_chars(4);
        gtk::prelude::EditableExt::set_alignment(&entry, 0.5);
        entry.add_css_class("number-box");
        entry.add_css_class("numeric");
        entry
    }

    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(24);
    body.set_margin_bottom(24);

    let on_group = adw::PreferencesGroup::new();
    on_group.add(&toggle("Equalizer", state.equalizer, {
        let app = app.clone();
        move |on| AudioSettings::set_equalizer(&app, on)
    }));
    body.append(&on_group);

    let controls = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let faders = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    faders.set_homogeneous(true);
    let mut scales = Vec::new();
    let mut values = Vec::new();
    for index in 0..BAND_COUNT {
        let gain = state.bands.get(index).copied().unwrap_or(0.0);
        let scale = gtk::Scale::with_range(gtk::Orientation::Vertical, GAIN_MIN as f64, GAIN_MAX as f64, 0.5);
        scale.set_value(gain as f64);
        scale.set_inverted(true);
        scale.set_draw_value(false);
        scale.set_has_origin(false);
        scale.set_size_request(-1, 200);
        scale.set_halign(gtk::Align::Center);
        scale.add_mark(0.0, gtk::PositionType::Right, None::<&str>);
        {
            let app = app.clone();
            scale.connect_change_value(move |_, _, value| {
                AudioSettings::set_gain(&app, index, ((value * 2.0).round() / 2.0) as f32);
                glib::Propagation::Proceed
            });
        }
        let click = gtk::GestureClick::new();
        {
            let app = app.clone();
            click.connect_pressed(move |_, presses, _, _| {
                if presses == 2 {
                    AudioSettings::set_gain(&app, index, 0.0);
                }
            });
        }
        scale.add_controller(click);
        let value = number_box(&gain_text(gain));
        value.set_halign(gtk::Align::Center);
        {
            let app = app.clone();
            value.connect_activate(move |entry| {
                if let Some(gain) = typed_gain(&entry.text(), GAIN_MIN, GAIN_MAX) {
                    AudioSettings::set_gain(&app, index, gain);
                }
                entry.set_text(&gain_text(app.audio.state().bands.get(index).copied().unwrap_or(0.0)));
            });
        }
        let band_label = components::label(LABELS.get(index).copied().unwrap_or(""), &["caption", "dim"]);
        band_label.set_xalign(0.5);
        let band = gtk::Box::new(gtk::Orientation::Vertical, 6);
        band.append(&value);
        band.append(&scale);
        band.append(&band_label);
        faders.append(&band);
        scales.push(scale);
        values.push(value);
    }
    controls.append(&faders);

    let preamp_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let preamp = gtk::Scale::with_range(gtk::Orientation::Horizontal, -12.0, 6.0, 0.5);
    preamp.set_hexpand(true);
    preamp.set_draw_value(false);
    preamp.set_value(state.equalizer_preamp as f64);
    {
        let app = app.clone();
        preamp.connect_change_value(move |_, _, value| {
            AudioSettings::set_equalizer_preamp(&app, value as f32);
            glib::Propagation::Proceed
        });
    }
    let preamp_value = number_box(&gain_text(state.equalizer_preamp));
    {
        let app = app.clone();
        preamp_value.connect_activate(move |entry| {
            if let Some(gain) = typed_gain(&entry.text(), -12.0, 6.0) {
                AudioSettings::set_equalizer_preamp(&app, gain);
            }
            entry.set_text(&gain_text(app.audio.state().equalizer_preamp));
        });
    }
    preamp_row.append(&components::label("Preamp", &[]));
    preamp_row.append(&preamp);
    preamp_row.append(&preamp_value);
    preamp_row.append(&components::label("dB", &["dim"]));
    controls.append(&preamp_row);

    // The presets, Save… and Flat.
    let presets = crate::menus::menu_button("view-list-symbolic", &["pill"], "", {
        let app = app.clone();
        move || {
            let state = app.audio.state();
            let options: Vec<(String, String)> = state
                .all_presets()
                .iter()
                .map(|p| (p.name.clone(), p.name.clone()))
                .collect();
            let chooser = app.clone();
            let mut sections = vec![vec![crate::menus::choice(
                "Preset",
                options,
                &state.preset_name,
                move |name| {
                    if let Some(preset) = chooser.audio.state().all_presets().into_iter().find(|p| p.name == name) {
                        AudioSettings::apply(&chooser, &preset);
                    }
                },
            )]];
            if !state.custom_presets.is_empty() {
                let deletes: Vec<crate::menus::Item> = state
                    .custom_presets
                    .iter()
                    .map(|preset| {
                        let (app, name) = (app.clone(), preset.name.clone());
                        crate::menus::Item::Destructive(
                            preset.name.clone(),
                            Rc::new(move || AudioSettings::delete_custom(&app, &name)),
                        )
                    })
                    .collect();
                sections.push(vec![crate::menus::Item::Submenu(
                    "Delete Saved Preset".into(),
                    vec![deletes],
                )]);
            }
            sections
        }
    });
    let preset_content = adw::ButtonContent::new();
    preset_content.set_icon_name("view-list-symbolic");
    preset_content.set_label(&state.preset_name);
    presets.set_child(Some(&preset_content));
    let save = components::button("Save…", &["pill"], {
        let app = app.clone();
        move || {
            let app = app.clone();
            crate::dialogs::prompt("Save Preset", None, "Name", "", "Save", move |name| {
                AudioSettings::save_current(&app, &name)
            });
        }
    });
    let flat = components::button("Flat", &["pill"], {
        let app = app.clone();
        move || AudioSettings::apply(&app, &music_player::presets::flat())
    });
    let preset_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    preset_line.append(&presets);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    preset_line.append(&spacer);
    preset_line.append(&save);
    preset_line.append(&flat);
    controls.append(&preset_line);
    let hint = components::label(
        "Double-click a band to flatten it, or type an exact gain in the box above it (to a tenth of a decibel). A curve that boosts everywhere is better as a lower preamp.",
        &["caption", "dim"],
    );
    hint.set_wrap(true);
    hint.set_xalign(0.0);
    controls.append(&hint);
    body.append(&controls);

    // Import… and Export…, as files.
    let import = components::button("Import…", &["pill"], {
        let (app, env) = (app.clone(), env.clone());
        move || {
            let (app, env) = (app.clone(), env.clone());
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Import an EQ");
            dialog.open(crate::dialogs::window().as_ref(), gtk::gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else { return };
                let Ok((bytes, _)) = file.load_contents(gtk::gio::Cancellable::NONE) else { return };
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if AudioSettings::import_curve(&app, &text, "a file").is_none() {
                    env.toast("No EQ in that file: it takes AutoEQ's FixedBandEQ, ParametricEQ and GraphicEQ files, or ten numbers");
                    return;
                }
                let name = file.basename().map(|b| music_player::import::name_from_file(&b.to_string_lossy())).unwrap_or_default();
                let app = app.clone();
                crate::dialogs::prompt("Save Preset", None, "Name", &name, "Save", move |name| AudioSettings::save_current(&app, &name));
            });
        }
    });
    let export = components::button("Export…", &["pill"], {
        let app = app.clone();
        move || {
            let state = app.audio.state();
            let name = if state.preset_name == music_player::presets::CUSTOM {
                "Equalizer".to_string()
            } else {
                state.preset_name.clone()
            };
            let text = app.audio.curve_text();
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Export the EQ");
            dialog.set_initial_name(Some(&format!("{name} FixedBandEQ.txt")));
            dialog.save(
                crate::dialogs::window().as_ref(),
                gtk::gio::Cancellable::NONE,
                move |result| {
                    if let Ok(path) = result.map(|f| f.path())
                        && let Some(path) = path
                    {
                        let _ = std::fs::write(path, &text);
                    }
                },
            );
        }
    });
    let files = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    files.append(&import);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    files.append(&spacer);
    files.append(&export);
    body.append(&files);
    let about = components::label(
        "Import takes AutoEQ's files (FixedBandEQ, ParametricEQ or GraphicEQ), Equalizer APO's filter lines or ten numbers; Export writes AutoEQ's FixedBandEQ, which reads back in.",
        &["caption", "dim"],
    );
    about.set_wrap(true);
    about.set_xalign(0.0);
    body.append(&about);
    let output_line = components::label("", &["caption", "dim"]);
    output_line.set_wrap(true);
    output_line.set_xalign(0.0);
    body.append(&output_line);

    // Follows the equaliser however it changes: a preset, a drag, the terminal.
    let refresh = {
        let app = app.clone();
        let (controls, preamp, preamp_value, save, flat, export) = (
            controls.clone(),
            preamp.clone(),
            preamp_value.clone(),
            save.clone(),
            flat.clone(),
            export.clone(),
        );
        move || {
            let state = app.audio.state();
            for index in 0..BAND_COUNT {
                let gain = state.bands.get(index).copied().unwrap_or(0.0);
                if (scales[index].value() - gain as f64).abs() > 0.01 {
                    scales[index].set_value(gain as f64);
                }
                if !values[index].has_focus() {
                    values[index].set_text(&gain_text(gain));
                }
                if gain.abs() >= 0.05 {
                    values[index].add_css_class("accent");
                } else {
                    values[index].remove_css_class("accent");
                }
            }
            if (preamp.value() - state.equalizer_preamp as f64).abs() > 0.01 {
                preamp.set_value(state.equalizer_preamp as f64);
            }
            if !preamp_value.has_focus() {
                preamp_value.set_text(&gain_text(state.equalizer_preamp));
            }
            preset_content.set_label(&state.preset_name);
            controls.set_sensitive(state.equalizer);
            controls.set_opacity(if state.equalizer { 1.0 } else { 0.4 });
            save.set_sensitive(!state.is_flat());
            flat.set_sensitive(!state.is_flat());
            export.set_sensitive(state.equalizer);
            match &state.output {
                Some(output) => {
                    let others: Vec<String> = app
                        .audio
                        .profiles()
                        .iter()
                        .filter(|p| p.name != output.name)
                        .map(|p| {
                            format!(
                                "{}: {}",
                                p.name,
                                if p.curve.is_on {
                                    p.curve.preset_name.clone()
                                } else {
                                    "off".into()
                                }
                            )
                        })
                        .collect();
                    let mut text = format!(
                        "For {}: each output keeps its own EQ, switched to when the sound moves to it.",
                        output.name
                    );
                    if !others.is_empty() {
                        text += &format!(" Others: {}.", others.join(", "));
                    }
                    output_line.set_text(&text);
                }
                None => output_line.set_text(""),
            }
        }
    };
    refresh();
    let weak = body.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
        let Some(body) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if body.is_mapped() {
            refresh();
        }
        glib::ControlFlow::Continue
    });

    page::make(
        "Equalizer",
        &body,
        PageOptions {
            clamp: Some(720),
            ..Default::default()
        },
    )
}

/// The status rows: Analysed / Now / Model, or the not-connected row.
pub(super) fn status_rows(app: &std::sync::Arc<music_engine::app::App>) -> gtk::Widget {
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    match app.sonic.status() {
        None => {
            let row = action_row("Status", app.sonic.last_error().as_deref());
            let value = components::label("Not connected", &["dim"]);
            row.add_suffix(&value);
            rows.append(&row);
        }
        Some(current) => {
            let analysed = action_row("Analysed", None);
            analysed.add_suffix(&components::label(
                &format!("{} of {}", current.analysed, current.tracks),
                &["dim"],
            ));
            rows.append(&analysed);
            if current.analysed < current.tracks {
                let bar = gtk::ProgressBar::new();
                bar.set_fraction(current.analysed as f64 / (current.tracks.max(1)) as f64);
                bar.set_margin_top(12);
                bar.set_margin_bottom(12);
                rows.append(&bar);
            }
            let now = action_row("Now", None);
            now.add_suffix(&components::label(
                if current.analysing {
                    "Analysing new music"
                } else {
                    "Up to date"
                },
                &["dim"],
            ));
            rows.append(&now);
            let model = action_row("Model", None);
            model.add_suffix(&components::label(&current.model, &["dim"]));
            rows.append(&model);
        }
    }
    rows.upcast()
}
