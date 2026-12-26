use music_engine::audio_settings::AudioSettings;
use music_player::backend::direct;

use super::*;

pub(super) fn group(env: &Env) -> adw::PreferencesGroup {
    let app = env.app.clone();
    let group = adw::PreferencesGroup::new();
    group.set_title("Direct Output");
    group.set_description(Some(
        "Plays to one device alone, at each track's own rate, so a DAC gets the file's own samples. Other apps' sound goes elsewhere while music plays, and has the device back a few seconds into a pause. When it is not there, or another app keeps it, the sound server plays as usual.",
    ));
    let chosen = app.audio.state().direct_device;
    let mut choices: Vec<(Option<String>, String)> = vec![(None, "Off".into())];
    choices.extend(direct::devices().into_iter().map(|d| (Some(d.id), d.name)));
    if chosen.is_some() && !choices.iter().any(|(id, _)| *id == chosen) {
        let id = chosen.clone().unwrap_or_default();
        choices.push((chosen.clone(), format!("{id} (not connected)")));
    }
    let names: Vec<&str> = choices.iter().map(|(_, name)| name.as_str()).collect();
    let row = adw::ComboRow::new();
    row.set_title("Device");
    row.set_model(Some(&gtk::StringList::new(&names)));
    let selected = choices.iter().position(|(id, _)| *id == chosen).unwrap_or(0);
    row.set_selected(selected as u32);
    {
        let app = app.clone();
        row.connect_selected_notify(move |row| {
            if let Some((id, _)) = choices.get(row.selected() as usize) {
                AudioSettings::set_direct_device(&app, id.clone());
            }
        });
    }
    env.playback.watch(&row, move |row, playback| {
        let reading = app.sound_output.get().and_then(|output| output.direct_reading());
        let rate = playback.playing_format.as_ref().map(|f| f.output_rate as f64 / 1000.0);
        row.set_subtitle(&match (reading, rate) {
            (Some(reading), Some(rate)) if reading.bits.is_some() => {
                format!("Playing at {rate} kHz, {}-bit", reading.bits.unwrap_or_default())
            }
            (Some(reading), _) => reading.refused.unwrap_or_default(),
            (None, _) => String::new(),
        });
    });
    group.add(&row);
    group
}
