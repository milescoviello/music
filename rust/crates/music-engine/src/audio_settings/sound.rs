use super::*;

impl AudioSettings {
    pub fn set_enhancement(app: &Arc<App>, on: bool) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.enhancement.on, on);
        me.settings.set(keys::ENHANCEMENT, on);
        music_core::settings_log::changed_bool("Sound enhancement", was, on);
        me.changed(app, false);
    }

    pub fn set_enhancement_level(app: &Arc<App>, part: EnhancementPart, level: f32) {
        let me = &app.audio;
        me.state.lock().unwrap().audio.enhancement.set_level(part, level);
        me.settings.set(&keys::enhancement_level(part), level as f64);
        me.changed(app, false);
    }

    pub fn direct_level(&self) -> Option<f64> {
        self.settings.double(keys::DIRECT_LEVEL)
    }

    pub fn note_level_if_direct(&self, app: &App, level: f64) {
        let reading = app.sound_output.get().and_then(|output| output.direct_reading());
        if reading.is_some_and(|r| r.bits.is_some()) {
            self.settings.set(keys::DIRECT_LEVEL, level);
        }
    }

    pub fn set_direct_device(app: &Arc<App>, device: Option<String>) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.direct_device, device.clone());
        if was == device {
            return;
        }
        match &device {
            Some(device) => me.settings.set(keys::DIRECT_DEVICE, device.as_str()),
            None => me.settings.remove(keys::DIRECT_DEVICE),
        }
        // The next card starts at what the music is heard at when it is chosen: at the last one's
        // level it could be far louder.
        me.settings.remove(keys::DIRECT_LEVEL);
        let named = |device: &Option<String>| device.clone().unwrap_or_else(|| "off".into());
        music_core::settings_log::changed("Direct output", &named(&was), &named(&device));
        if let Some(output) = app.sound_output.get() {
            output.set_direct(device.as_deref(), None);
        }
        app.engine_send(|e| e.playback.output_switched());
        me.changed(app, false);
    }
}
