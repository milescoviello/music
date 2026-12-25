use serde_json::{Map, Value, json};

use super::{Device, State, is_on, moved_on, song};
use crate::numbers::rounded;
use crate::times::now;

const JUST_NOW: f64 = 30.0;
const A_JUMP: f64 = 5.0;

type Told = (&'static str, Value);

fn song_id(state: &Value) -> Option<&str> {
    state["song"]["id"].as_str().filter(|id| !id.is_empty())
}

fn with(summary: &Map<String, Value>, more: Value) -> Value {
    let mut summary = summary.clone();
    summary.extend(more.as_object().cloned().unwrap_or_default());
    summary.into()
}

impl State {
    fn others_with<'a, 'b>(
        &'a self,
        id: &'b str,
        wanted: Option<&'b str>,
    ) -> impl Iterator<Item = (&'a Device, &'a Value)> + use<'a, 'b> {
        let others = self.devices.values().filter(move |device| device.known.id != id);
        others
            .filter_map(|device| Some((device, device.state.as_ref()?)))
            .filter(move |(_, state)| song_id(state) == wanted)
    }

    fn just_stopped_on(&self, id: &str, wanted: Option<&str>) -> Option<&Device> {
        self.others_with(id, wanted)
            .find(|(device, state)| !is_on(state, "isPlaying") && now() - device.state_at < JUST_NOW)
            .map(|(device, _)| device)
    }

    fn just_started_on(&self, id: &str, wanted: Option<&str>) -> Option<&Device> {
        self.others_with(id, wanted)
            .find(|(device, state)| is_on(state, "isPlaying") && now() - device.played_since < JUST_NOW)
            .map(|(device, _)| device)
    }

    pub(super) fn take_state(&mut self, id: &str, data: &str) -> Vec<Told> {
        let Ok(state) = serde_json::from_str::<Value>(data) else {
            return Vec::new();
        };
        let at = now();
        let Some(device) = self.devices.get_mut(id) else {
            return Vec::new();
        };
        let before = device.state.replace(state.clone());
        let before_at = std::mem::replace(&mut device.state_at, at);
        let was_playing = before.as_ref().is_some_and(|before| is_on(before, "isPlaying"));
        let is_playing = is_on(&state, "isPlaying");
        if is_playing {
            device.known.played_at = Some(at);
            if !was_playing {
                device.played_since = at;
            }
        }
        let (name, played_since) = (device.known.name.clone(), device.played_since);
        let summary = json!({
            "device": id, "deviceName": name,
            "song": song(&state, &["id", "title", "artist", "album", "duration", "coverArt"]),
            "elapsed": state["elapsed"],
        });
        let summary = summary.as_object().cloned().unwrap_or_default();
        let (now_on, was_on) = (song_id(&state), before.as_ref().and_then(song_id));
        let moved_here = || {
            let from = &self.just_stopped_on(id, now_on)?.known;
            let from = json!({"from": from.id, "fromName": from.name});
            Some(("playback.moved", with(&summary, from)))
        };
        if is_playing && now_on.is_some() && now_on != was_on {
            let started = ("playback.started", summary.clone().into());
            return moved_here().into_iter().chain([started]).collect();
        }
        if is_playing && !was_playing {
            let resumed = ("playback.resumed", summary.clone().into());
            return moved_here().into_iter().chain([resumed]).collect();
        }
        if was_playing && !is_playing {
            let kind = if summary["song"].is_null() {
                "playback.stopped"
            } else {
                "playback.paused"
            };
            let taken = self.just_started_on(id, now_on).map(|taker| {
                let to =
                    json!({"device": taker.known.id, "deviceName": taker.known.name, "from": id, "fromName": name});
                ("playback.moved", with(&summary, to))
            });
            return [(kind, summary.clone().into())].into_iter().chain(taken).collect();
        }
        let Some(before) = before
            .as_ref()
            .filter(|before| now_on == was_on && !is_on(before, "isBuffering") && !is_on(&state, "isBuffering"))
        else {
            return Vec::new();
        };
        let expected = moved_on(before, at - before_at);
        let is_a_jump = (state["elapsed"].as_f64().unwrap_or(0.0) - expected).abs() > A_JUMP;
        if is_a_jump && at - played_since > A_JUMP {
            return vec![("playback.seeked", with(&summary, json!({"from": rounded(expected, 1)})))];
        }
        Vec::new()
    }
}
