use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use music_core::models::Song;
use music_core::settings::Settings;
use music_player::beatmatch::{self, Rhythm};
use music_player::dsp::equalizer::{BAND_COUNT, GAIN_MAX, GAIN_MIN};
use music_player::dsp::leveling;
use music_player::dsp::meter::{self, LoudnessRamp};
use music_player::dsp::params::DspStore;
use music_player::dsp::sweet_fades;
use music_player::presets::{self, Preset};
use music_player::profiles::{EqualizerCurve, OutputDevice, Profiles};

use crate::app::{App, Event};

mod keys {
    pub const LEVELING: &str = "audio.leveling";
    pub const PREAMP: &str = "audio.preamp";
    pub const LIMITER: &str = "audio.limiter";
    pub const SWEET_FADES: &str = "audio.sweetFades";
    pub const BEAT_MATCHED: &str = "audio.beatMatchedFades";
    pub const EQUALIZER: &str = "audio.eq.enabled";
    pub const BANDS: &str = "audio.eq.bands";
    pub const EQ_PREAMP: &str = "audio.eq.preamp";
    pub const PRESET: &str = "audio.eq.preset";
    pub const CUSTOM: &str = "audio.eq.custom";
    pub const PROFILES: &str = "audio.eq.profiles";
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioState {
    pub loudness_leveling: bool,
    pub preamp: f64,
    pub limiter: bool,
    pub sweet_fades: bool,
    pub beat_matched_fades: bool,
    pub equalizer: bool,
    pub bands: Vec<f32>,
    pub equalizer_preamp: f32,
    pub preset_name: String,
    pub custom_presets: Vec<Preset>,
    pub output: Option<OutputDevice>,
}

impl AudioState {
    pub fn is_flat(&self) -> bool {
        self.bands.iter().all(|b| b.abs() < 0.01)
    }

    pub fn all_presets(&self) -> Vec<Preset> {
        let mut all = presets::built_in();
        all.extend(self.custom_presets.iter().cloned());
        all
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackShape {
    pub intro: LoudnessRamp,
    pub outro: LoudnessRamp,
    pub measured_loudness: Option<f64>,
}

impl TrackShape {
    pub fn from_levels(levels: &[f32], hop: f64) -> Option<TrackShape> {
        if hop <= 0.0 || levels.len() < 2 {
            return None;
        }
        let span = ((sweet_fades::ANALYSED_SECONDS / hop).round() as usize).clamp(1, levels.len());
        Some(TrackShape {
            intro: LoudnessRamp {
                levels: levels[..span].to_vec(),
                hop,
            },
            outro: LoudnessRamp {
                levels: levels[levels.len() - span..].iter().rev().copied().collect(),
                hop,
            },
            measured_loudness: meter::integrated(levels),
        })
    }
}

pub fn overlap(
    from: &Song,
    to: &Song,
    sweet_fades_on: bool,
    outgoing: Option<&TrackShape>,
    incoming: Option<&TrackShape>,
) -> Option<f64> {
    if !sweet_fades_on || sweet_fades::is_album_continuation(from, to) {
        return None;
    }
    let (Some(outgoing), Some(incoming)) = (outgoing, incoming) else {
        return Some(sweet_fades::FALLBACK_OVERLAP);
    };
    sweet_fades::overlap(
        Some(&outgoing.outro),
        leveling::loudness(from.replay_gain.as_ref()).or(outgoing.measured_loudness),
        Some(&incoming.intro),
        leveling::loudness(to.replay_gain.as_ref()).or(incoming.measured_loudness),
    )
}

struct State {
    audio: AudioState,
    profiles: Profiles,
    switching_output: bool,
}

const FETCH_ATTEMPTS: u8 = 3;
const FETCH_RETRY: std::time::Duration = std::time::Duration::from_secs(20);

#[derive(Default)]
struct Transitions {
    shapes: HashMap<String, TrackShape>,
    fetching_shapes: HashSet<String>,
    shape_failures: HashMap<String, u8>,
    rhythms: HashMap<String, Rhythm>,
    rhythm_order: Vec<String>,
    fetching_rhythms: HashSet<String>,
    rhythm_failures: HashMap<String, u8>,
}

enum Arrival {
    Kept,
    Nothing,
    Failed(u8, String),
}

fn worth_asking(failures: &HashMap<String, u8>, id: &str) -> bool {
    failures.get(id).copied().unwrap_or(0) < FETCH_ATTEMPTS
}

fn failed(failures: &mut HashMap<String, u8>, id: &str) -> u8 {
    let count = failures.entry(id.to_string()).or_default();
    *count = count.saturating_add(1);
    *count
}

async fn ask_again_after_failure(app: &Arc<App>, what: &str, id: &str, attempt: u8, error: String) {
    app.log(
        "fades",
        &format!("could not get the {what} of {id} (try {attempt} of {FETCH_ATTEMPTS}): {error}"),
    );
    if attempt < FETCH_ATTEMPTS {
        tokio::time::sleep(FETCH_RETRY).await;
        app.engine_send(|e| e.playback.prepare_transitions());
    }
}

pub struct AudioSettings {
    settings: Settings,
    pub dsp: Arc<DspStore>,
    state: Mutex<State>,
    transitions: Mutex<Transitions>,
}

fn describe(bands: &[f32]) -> String {
    format!(
        "[{}]",
        bands.iter().map(|b| format!("{b}")).collect::<Vec<_>>().join(" ")
    )
}

impl AudioSettings {
    pub fn new(settings: &Settings) -> AudioSettings {
        let s = settings;
        let bands = s
            .value(keys::BANDS)
            .and_then(|v| v.into_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_real().or_else(|| x.as_signed_integer().map(|i| i as f64)))
                    .map(|x| x as f32)
                    .collect::<Vec<f32>>()
            })
            .filter(|b| b.len() == BAND_COUNT);
        let audio = AudioState {
            loudness_leveling: s.bool_or(keys::LEVELING, true),
            preamp: s.double(keys::PREAMP).unwrap_or(leveling::DEFAULT_PREAMP),
            limiter: s.bool_or(keys::LIMITER, true),
            sweet_fades: s.bool_or(keys::SWEET_FADES, true),
            beat_matched_fades: s.bool_or(keys::BEAT_MATCHED, false),
            equalizer: s.bool_or(keys::EQUALIZER, false),
            bands: bands.unwrap_or_else(|| vec![0.0; BAND_COUNT]),
            equalizer_preamp: s.double(keys::EQ_PREAMP).unwrap_or(0.0) as f32,
            preset_name: s.string(keys::PRESET).unwrap_or_else(|| presets::flat().name),
            custom_presets: s
                .data(keys::CUSTOM)
                .and_then(|d| serde_json::from_slice(&d).ok())
                .unwrap_or_default(),
            output: None,
        };
        let profiles = s
            .data(keys::PROFILES)
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        let me = AudioSettings {
            settings: settings.clone(),
            dsp: Arc::new(DspStore::new()),
            state: Mutex::new(State {
                audio,
                profiles,
                switching_output: false,
            }),
            transitions: Mutex::new(Transitions::default()),
        };
        me.publish();
        me
    }

    pub fn state(&self) -> AudioState {
        self.state.lock().unwrap().audio.clone()
    }

    fn publish(&self) {
        let audio = self.state.lock().unwrap().audio.clone();
        self.dsp.update(|p| {
            p.loudness_leveling = audio.loudness_leveling;
            p.preamp = audio.preamp;
            p.limiter = audio.limiter;
            p.equalizer = audio.equalizer;
            let mut lanes = [0.0f32; 16];
            for (i, g) in audio.bands.iter().enumerate().take(16) {
                lanes[i] = *g;
            }
            p.bands = lanes;
            p.equalizer_preamp = audio.equalizer_preamp;
        });
    }

    fn save_bands(&self, bands: &[f32]) {
        self.settings.set(
            keys::BANDS,
            music_core::settings::Value::Array(
                bands
                    .iter()
                    .map(|b| music_core::settings::Value::Real(*b as f64))
                    .collect(),
            ),
        );
    }

    fn remember_for_output(&self, state: &mut State) {
        if state.switching_output {
            return;
        }
        let Some(output) = state.audio.output.clone() else {
            return;
        };
        let curve = EqualizerCurve {
            is_on: state.audio.equalizer,
            bands: state.audio.bands.clone(),
            preamp: state.audio.equalizer_preamp,
            preset_name: state.audio.preset_name.clone(),
        };
        state.profiles.remember(&curve, &output);
        self.settings.set_json(keys::PROFILES, &state.profiles);
    }

    fn changed(&self, app: &Arc<App>, transitions: bool) {
        self.publish();
        app.emit(Event::AudioSettings);
        if transitions {
            app.engine_send(|e| e.playback.transition_settings_changed());
        }
    }

    pub fn set_leveling(app: &Arc<App>, on: bool) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.loudness_leveling, on);
        me.settings.set(keys::LEVELING, on);
        music_core::settings_log::changed_bool("Loudness leveling", was, on);
        me.changed(app, false);
    }

    pub fn set_preamp(app: &Arc<App>, decibels: f64) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.preamp, decibels);
        me.settings.set(keys::PREAMP, decibels);
        music_core::settings_log::changed("Leveling preamp", &format!("{was}"), &format!("{decibels}"));
        me.changed(app, false);
    }

    pub fn set_limiter(app: &Arc<App>, on: bool) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.limiter, on);
        me.settings.set(keys::LIMITER, on);
        music_core::settings_log::changed_bool("Limiter", was, on);
        me.changed(app, false);
    }

    pub fn set_sweet_fades(app: &Arc<App>, on: bool) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.sweet_fades, on);
        me.settings.set(keys::SWEET_FADES, on);
        music_core::settings_log::changed_bool("Sweet Fades", was, on);
        me.changed(app, true);
    }

    pub fn set_beat_matched_fades(app: &Arc<App>, on: bool) {
        let me = &app.audio;
        let was = std::mem::replace(&mut me.state.lock().unwrap().audio.beat_matched_fades, on);
        me.settings.set(keys::BEAT_MATCHED, on);
        music_core::settings_log::changed_bool("Beat-matched fades", was, on);
        me.changed(app, true);
    }

    pub fn set_equalizer(app: &Arc<App>, on: bool) {
        let me = &app.audio;
        let was = {
            let mut state = me.state.lock().unwrap();
            let was = std::mem::replace(&mut state.audio.equalizer, on);
            me.remember_for_output(&mut state);
            was
        };
        me.settings.set(keys::EQUALIZER, on);
        music_core::settings_log::changed_bool("Equalizer", was, on);
        me.changed(app, false);
    }

    pub fn set_equalizer_preamp(app: &Arc<App>, decibels: f32) {
        let me = &app.audio;
        {
            let mut state = me.state.lock().unwrap();
            state.audio.equalizer_preamp = decibels;
            me.remember_for_output(&mut state);
        }
        me.settings.set(keys::EQ_PREAMP, decibels as f64);
        me.changed(app, false);
    }

    pub fn set_gain(app: &Arc<App>, band: usize, value: f32) {
        let me = &app.audio;
        let (bands, name) = {
            let mut state = me.state.lock().unwrap();
            if band >= state.audio.bands.len() {
                return;
            }
            state.audio.bands[band] = value.clamp(GAIN_MIN, GAIN_MAX);
            let all = state.audio.all_presets();
            state.audio.preset_name = presets::find(&state.audio.bands, &all)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| presets::CUSTOM.to_string());
            me.remember_for_output(&mut state);
            (state.audio.bands.clone(), state.audio.preset_name.clone())
        };
        me.save_bands(&bands);
        me.settings.set(keys::PRESET, name);
        me.changed(app, false);
    }

    pub fn apply(app: &Arc<App>, preset: &Preset) {
        let me = &app.audio;
        let preamp = {
            let mut state = me.state.lock().unwrap();
            state.audio.bands = preset.gains.clone();
            if let Some(p) = preset.preamp {
                state.audio.equalizer_preamp = p;
            }
            state.audio.preset_name = preset.name.clone();
            me.remember_for_output(&mut state);
            state.audio.equalizer_preamp
        };
        me.save_bands(&preset.gains);
        me.settings.set(keys::EQ_PREAMP, preamp as f64);
        me.settings.set(keys::PRESET, preset.name.clone());
        app.log(
            "eq",
            &format!("preset \"{}\": {}", preset.name, describe(&preset.gains)),
        );
        me.changed(app, false);
    }

    pub fn save_current(app: &Arc<App>, name: &str) {
        let me = &app.audio;
        let trimmed = name.trim();
        if trimmed.is_empty() || presets::built_in().iter().any(|p| p.name == trimmed) {
            return;
        }
        let (custom, bands, preamp) = {
            let mut state = me.state.lock().unwrap();
            state.audio.custom_presets.retain(|p| p.name != trimmed);
            let preset = Preset {
                name: trimmed.to_string(),
                gains: state.audio.bands.clone(),
                preamp: Some(state.audio.equalizer_preamp),
            };
            state.audio.custom_presets.push(preset);
            state.audio.preset_name = trimmed.to_string();
            (
                state.audio.custom_presets.clone(),
                state.audio.bands.clone(),
                state.audio.equalizer_preamp,
            )
        };
        me.settings.set_json(keys::CUSTOM, &custom);
        me.settings.set(keys::PRESET, trimmed.to_string());
        app.log(
            "eq",
            &format!(
                "saved preset \"{trimmed}\": {}, preamp {preamp:.1} dB",
                describe(&bands)
            ),
        );
        me.changed(app, false);
    }

    pub fn delete_custom(app: &Arc<App>, name: &str) {
        let me = &app.audio;
        let (custom, preset) = {
            let mut state = me.state.lock().unwrap();
            state.audio.custom_presets.retain(|p| p.name != name);
            if state.audio.preset_name == name {
                state.audio.preset_name = presets::CUSTOM.to_string();
            }
            (state.audio.custom_presets.clone(), state.audio.preset_name.clone())
        };
        me.settings.set_json(keys::CUSTOM, &custom);
        me.settings.set(keys::PRESET, preset);
        app.log("eq", &format!("deleted preset \"{name}\""));
        me.changed(app, false);
    }

    pub fn import_curve(app: &Arc<App>, text: &str, source: &str) -> Option<music_player::import::Curve> {
        let me = &app.audio;
        let Some(curve) = music_player::import::parse(text) else {
            app.log(
                "eq",
                &format!("import from {source}: no curve in {} characters", text.chars().count()),
            );
            return None;
        };
        let (bands, preamp, name) = {
            let mut state = me.state.lock().unwrap();
            state.audio.bands = curve.bands.clone();
            if let Some(p) = curve.preamp {
                state.audio.equalizer_preamp = p.clamp(-12.0, 6.0);
            }
            let all = state.audio.all_presets();
            state.audio.preset_name = presets::find(&state.audio.bands, &all)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| presets::CUSTOM.to_string());
            state.audio.equalizer = true;
            me.remember_for_output(&mut state);
            (
                state.audio.bands.clone(),
                state.audio.equalizer_preamp,
                state.audio.preset_name.clone(),
            )
        };
        me.save_bands(&bands);
        me.settings.set(keys::EQ_PREAMP, preamp as f64);
        me.settings.set(keys::PRESET, name);
        me.settings.set(keys::EQUALIZER, true);
        app.log(
            "eq",
            &format!("imported {} from {source}: {}", curve.format, describe(&bands)),
        );
        me.changed(app, false);
        Some(curve)
    }

    pub fn curve_text(&self) -> String {
        let state = self.state();
        music_player::import::text(&state.bands, state.equalizer_preamp)
    }

    pub fn output_changed(app: &Arc<App>, device: OutputDevice) {
        let me = &app.audio;
        let line = {
            let mut state = me.state.lock().unwrap();
            if state.audio.output.as_ref() == Some(&device) {
                return;
            }
            if state.audio.output.as_ref().map(|o| &o.id) == Some(&device.id) {
                state.audio.output = Some(device);
                me.remember_for_output(&mut state);
                return;
            }
            let previous = state.audio.output.clone();
            let current = EqualizerCurve {
                is_on: state.audio.equalizer,
                bands: state.audio.bands.clone(),
                preamp: state.audio.equalizer_preamp,
                preset_name: state.audio.preset_name.clone(),
            };
            let (curve, is_new) = state.profiles.switching(previous.as_ref(), &current, &device);
            state.audio.output = Some(device.clone());
            state.switching_output = true;
            state.audio.equalizer = curve.is_on;
            state.audio.bands = curve.bands.clone();
            state.audio.equalizer_preamp = curve.preamp;
            state.audio.preset_name = curve.preset_name.clone();
            state.switching_output = false;
            me.settings.set_json(keys::PROFILES, &state.profiles);
            let what = if curve.is_on {
                format!(
                    "\"{}\" {}, preamp {:.1} dB",
                    curve.preset_name,
                    describe(&curve.bands),
                    curve.preamp
                )
            } else {
                "off".into()
            };
            let whose = if !is_new {
                "its own"
            } else if previous.is_none() {
                "the one already set"
            } else {
                "new here"
            };
            format!(
                "output now {} (was {}): {whose}, {what}",
                device.name,
                previous.map(|p| p.name).unwrap_or_else(|| "not known yet".into())
            )
        };
        let state = me.state();
        me.settings.set(keys::EQUALIZER, state.equalizer);
        me.save_bands(&state.bands);
        me.settings.set(keys::EQ_PREAMP, state.equalizer_preamp as f64);
        me.settings.set(keys::PRESET, state.preset_name.clone());
        app.log("eq", &line);
        me.changed(app, false);
    }

    pub fn profiles(&self) -> Vec<music_player::profiles::Entry> {
        self.state.lock().unwrap().profiles.all()
    }

    pub fn shape(&self, song_id: &str) -> Option<TrackShape> {
        self.transitions.lock().unwrap().shapes.get(song_id).cloned()
    }

    pub fn rhythm(&self, song_id: &str) -> Option<Rhythm> {
        self.transitions.lock().unwrap().rhythms.get(song_id).cloned()
    }

    pub fn prepare(app: &Arc<App>, window: &[Song]) {
        let me = &app.audio;
        let state = me.state();
        if !state.sweet_fades || !app.sonic.is_available() {
            return;
        }
        let wanted: Vec<String> = window.iter().take(3).map(|s| s.id.clone()).collect();
        let (shapes, rhythms) = {
            let mut t = me.transitions.lock().unwrap();
            let shapes: Vec<String> = wanted
                .iter()
                .filter(|id| {
                    !t.shapes.contains_key(*id)
                        && !t.fetching_shapes.contains(*id)
                        && worth_asking(&t.shape_failures, id)
                })
                .cloned()
                .collect();
            for id in &shapes {
                t.fetching_shapes.insert(id.clone());
            }
            let rhythms: Vec<String> = if state.beat_matched_fades && app.network() != crate::context::Network::Offline
            {
                wanted
                    .iter()
                    .filter(|id| {
                        !t.rhythms.contains_key(*id)
                            && !t.fetching_rhythms.contains(*id)
                            && worth_asking(&t.rhythm_failures, id)
                    })
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            for id in &rhythms {
                t.fetching_rhythms.insert(id.clone());
            }
            (shapes, rhythms)
        };
        for id in shapes {
            let app = app.clone();
            app.runtime.spawn({
                let app = app.clone();
                async move {
                    let answer = app.sonic.client(&app).all_levels(&id).await;
                    match app.audio.took_shape(&id, answer) {
                        Arrival::Kept => app.engine_send(move |e| e.playback.measured(&id)),
                        Arrival::Failed(attempt, error) => {
                            ask_again_after_failure(&app, "levels", &id, attempt, error).await
                        }
                        Arrival::Nothing => {}
                    }
                }
            });
        }
        for id in rhythms {
            let app = app.clone();
            app.runtime.spawn({
                let app = app.clone();
                async move {
                    let answer = app.sonic.client(&app).rhythm(&id).await;
                    match app.audio.took_rhythm(&id, answer) {
                        Arrival::Kept => app.engine_send(move |e| e.playback.measured(&id)),
                        Arrival::Failed(attempt, error) => {
                            ask_again_after_failure(&app, "beats", &id, attempt, error).await
                        }
                        Arrival::Nothing => {}
                    }
                }
            });
        }
    }

    fn took_shape(
        &self,
        id: &str,
        answer: Result<Option<music_core::sonic::Levels>, music_core::sonic::SonicError>,
    ) -> Arrival {
        let mut t = self.transitions.lock().unwrap();
        t.fetching_shapes.remove(id);
        let levels = match answer {
            Ok(levels) => levels,
            Err(error) => return Arrival::Failed(failed(&mut t.shape_failures, id), error.to_string()),
        };
        t.shape_failures.remove(id);
        let Some(shape) = levels.and_then(|l| TrackShape::from_levels(&l.levels, l.hop)) else {
            return Arrival::Nothing;
        };
        t.shapes.insert(id.to_string(), shape);
        if t.shapes.len() > 200 {
            let first = t.shapes.keys().next().cloned();
            if let Some(first) = first.filter(|f| f != id) {
                t.shapes.remove(&first);
            }
        }
        Arrival::Kept
    }

    fn took_rhythm(
        &self,
        id: &str,
        answer: Result<Option<music_core::sonic::Rhythm>, music_core::sonic::SonicError>,
    ) -> Arrival {
        let mut t = self.transitions.lock().unwrap();
        t.fetching_rhythms.remove(id);
        let rhythm = match answer {
            Ok(rhythm) => rhythm,
            Err(error) => return Arrival::Failed(failed(&mut t.rhythm_failures, id), error.to_string()),
        };
        t.rhythm_failures.remove(id);
        let Some(r) = rhythm else {
            return Arrival::Nothing;
        };
        t.rhythms.insert(
            id.to_string(),
            Rhythm {
                id: r.id,
                bpm: r.bpm,
                confidence: r.confidence,
                beats: r.beats,
                key: r.key,
                scale: r.scale,
                key_strength: r.key_strength,
                duration: r.duration,
                loudness: r.loudness,
                section_starts: r.section_starts,
                start_beats: r.start_beats,
                end_beats: r.end_beats,
                start_downbeats: r.start_downbeats,
                end_downbeats: r.end_downbeats,
            },
        );
        t.rhythm_order.push(id.to_string());
        if t.rhythm_order.len() > music_player::stores::CAPACITY {
            let gone = t.rhythm_order.remove(0);
            t.rhythms.remove(&gone);
        }
        Arrival::Kept
    }

    pub fn forget_failed_fetches(&self) {
        let mut t = self.transitions.lock().unwrap();
        t.shape_failures.clear();
        t.rhythm_failures.clear();
    }

    pub fn transition_overlap(&self, from: &Song, to: &Song) -> Option<f64> {
        let sweet = self.state.lock().unwrap().audio.sweet_fades;
        let t = self.transitions.lock().unwrap();
        overlap(from, to, sweet, t.shapes.get(&from.id), t.shapes.get(&to.id))
    }

    pub fn beat_matched_fades(&self) -> bool {
        let state = &self.state.lock().unwrap().audio;
        state.sweet_fades && state.beat_matched_fades
    }

    pub fn beat_match(&self, from: &Song, to: &Song, overlap: f64) -> Result<beatmatch::Plan, String> {
        let t = self.transitions.lock().unwrap();
        let (Some(outgoing), Some(incoming)) = (t.rhythms.get(&from.id), t.rhythms.get(&to.id)) else {
            return Err("no beats from sonic for one of them yet".into());
        };
        beatmatch::decide(outgoing, incoming, overlap, from.duration.map(|d| d as f64)).map_err(|r| r.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, album: &str, track: i64) -> Song {
        Song {
            id: id.into(),
            title: id.into(),
            album_id: Some(album.into()),
            track: Some(track),
            ..Default::default()
        }
    }

    #[test]
    fn sweet_fades_follow_swift() {
        let (a, b, c) = (song("a", "x", 1), song("b", "x", 2), song("c", "y", 1));
        assert_eq!(overlap(&a, &b, true, None, None), None, "an album in order is gapless");
        assert_eq!(overlap(&a, &c, false, None, None), None, "the setting off is gapless");
        assert_eq!(
            overlap(&a, &c, true, None, None),
            Some(sweet_fades::FALLBACK_OVERLAP),
            "unknown shapes are a guess"
        );
        let quiet_end: Vec<f32> = (0..150).map(|i| if i < 140 { -10.0 } else { -40.0 }).collect();
        let shape = TrackShape::from_levels(&quiet_end, 0.1).unwrap();
        assert_eq!(shape.intro.levels.len(), 150);
        let expected = sweet_fades::overlap(
            Some(&shape.outro),
            shape.measured_loudness,
            Some(&shape.intro),
            shape.measured_loudness,
        );
        assert_eq!(
            overlap(&a, &c, true, Some(&shape), Some(&shape)),
            expected,
            "the shapes decide, gapless included"
        );
    }

    #[test]
    fn settings_read_swift_values() {
        let s = Settings::memory();
        s.set(
            "audio.eq.custom",
            music_core::settings::Value::Data(br#"[{"gains":[-4,0,4,1,-1,0,-1,-2,2,3],"name":"maybe"}]"#.to_vec()),
        );
        s.set("audio.eq.profiles", music_core::settings::Value::Data(br#"{"entries":{"x":{"name":"Phones","curve":{"isOn":false,"bands":[0,0,0,0,0,0,0,0,0,0],"preamp":0,"presetName":"Flat"}}}}"#.to_vec()));
        let audio = AudioSettings::new(&s);
        let state = audio.state();
        assert!(state.loudness_leveling && state.limiter && state.sweet_fades && !state.equalizer);
        assert_eq!(state.preamp, leveling::DEFAULT_PREAMP);
        assert_eq!(state.custom_presets[0].name, "maybe");
        assert_eq!(audio.profiles()[0].name, "Phones");
    }

    #[test]
    fn a_failed_fetch_is_asked_again_until_its_attempts_run_out() {
        let mut failures = HashMap::new();
        assert!(worth_asking(&failures, "s1"));
        for attempt in 1..FETCH_ATTEMPTS {
            assert_eq!(failed(&mut failures, "s1"), attempt);
            assert!(worth_asking(&failures, "s1"));
        }
        assert_eq!(failed(&mut failures, "s1"), FETCH_ATTEMPTS);
        assert!(!worth_asking(&failures, "s1"));
        assert!(worth_asking(&failures, "s2"));
    }

    #[test]
    fn the_service_coming_back_forgets_failed_fetches() {
        let audio = AudioSettings::new(&Settings::memory());
        {
            let mut t = audio.transitions.lock().unwrap();
            for _ in 0..FETCH_ATTEMPTS {
                failed(&mut t.rhythm_failures, "s1");
                failed(&mut t.shape_failures, "s1");
            }
        }
        audio.forget_failed_fetches();
        let t = audio.transitions.lock().unwrap();
        assert!(worth_asking(&t.rhythm_failures, "s1") && worth_asking(&t.shape_failures, "s1"));
    }
}
