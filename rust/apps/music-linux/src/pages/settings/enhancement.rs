use music_engine::audio_settings::AudioSettings;
use music_player::dsp::EnhancementPart;

use super::playback::toggle;
use super::*;

pub(super) fn group(env: &Env) -> adw::PreferencesGroup {
    let app = env.app.clone();
    let group = adw::PreferencesGroup::new();
    group.set_title("Sound Enhancement");
    group.set_description(Some(
        "Five touches over everything that plays. The sound is no longer the file's own while this is on, and the signal path says so.",
    ));
    let state = app.audio.state().enhancement;
    let switch = toggle("Sound Enhancement", state.on, {
        let app = app.clone();
        move |on| AudioSettings::set_enhancement(&app, on)
    });
    group.add(&switch);
    for part in EnhancementPart::ALL {
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
        scale.set_value((state.level(part) * 100.0).round() as f64);
        scale.set_draw_value(false);
        scale.set_round_digits(0);
        scale.set_size_request(260, -1);
        scale.set_valign(gtk::Align::Center);
        scale.update_property(&[gtk::accessible::Property::Label(part.title())]);
        let percent = components::label(&format!("{:.0}%", scale.value()), &["dim"]);
        percent.set_width_chars(5);
        percent.set_xalign(1.0);
        {
            let (app, percent) = (app.clone(), percent.clone());
            scale.connect_value_changed(move |scale| {
                percent.set_text(&format!("{:.0}%", scale.value()));
                AudioSettings::set_enhancement_level(&app, part, scale.value() as f32 / 100.0);
            });
        }
        let row = adw::ActionRow::new();
        row.set_title(part.title());
        row.set_subtitle(part.about());
        row.add_suffix(&scale);
        row.add_suffix(&percent);
        switch.bind_property("active", &row, "sensitive").sync_create().build();
        group.add(&row);
    }
    group
}
