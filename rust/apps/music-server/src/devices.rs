use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::events::Bus;
use crate::kept;
use crate::keys::random_hex;
use crate::numbers::rounded;
use crate::sse::{self, Feed};
use crate::times::now;

mod playback;
#[cfg(test)]
mod tests;

pub const PATIENCE: Duration = Duration::from_secs(10);
const AHEAD: usize = 500;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Known {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub version: String,
    pub addresses: Vec<String>,
    pub port: Option<u16>,
    pub last_seen: Option<f64>,
    pub played_at: Option<f64>,
}

#[derive(Debug, Default, Clone)]
pub struct Device {
    pub known: Known,
    pub is_linked: bool,
    linked_at: Option<f64>,
    frames: HashMap<String, String>,
    state: Option<Value>,
    state_at: f64,
    now_at: f64,
    played_since: f64,
}

pub fn is_on(state: &Value, name: &str) -> bool {
    state[name].as_bool().unwrap_or(false)
}

fn number(state: &Value, name: &str, otherwise: f64) -> f64 {
    state[name].as_f64().filter(|n| *n != 0.0).unwrap_or(otherwise)
}

fn moved_on(state: &Value, seconds: f64) -> f64 {
    let is_moving = is_on(state, "isPlaying") && !is_on(state, "isBuffering");
    number(state, "elapsed", 0.0)
        + if is_moving {
            seconds * number(state, "speed", 1.0)
        } else {
            0.0
        }
}

fn song(state: &Value, fields: &[&str]) -> Value {
    match state["song"].as_object() {
        Some(song) if !song.is_empty() => fields
            .iter()
            .map(|field| (field.to_string(), song.get(*field).cloned().unwrap_or_default()))
            .collect::<Map<_, _>>()
            .into(),
        _ => Value::Null,
    }
}

impl Device {
    pub fn is_playing(&self) -> bool {
        self.state.as_ref().is_some_and(|state| is_on(state, "isPlaying"))
    }

    fn elapsed(&self) -> Option<f64> {
        let state = self.state.as_ref()?;
        let elapsed = moved_on(state, now() - self.state_at);
        let duration = number(state, "duration", f64::INFINITY);
        Some(rounded(elapsed.min(duration), 2))
    }

    pub fn json(&self) -> Value {
        let (known, state) = (&self.known, self.state.as_ref().unwrap_or(&Value::Null));
        json!({
            "id": known.id, "name": known.name, "kind": known.kind, "version": known.version,
            "addresses": known.addresses, "port": known.port, "online": self.is_linked, "linkedAt": self.linked_at,
            "lastSeen": known.last_seen, "playedAt": known.played_at, "playing": self.is_playing(),
            "song": song(state, &["id", "title", "artist", "album", "coverArt", "duration"]),
            "elapsed": self.elapsed(), "volume": state["volume"],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Followed {
    Events,
    Now,
}

struct Link {
    number: u64,
    outbox: mpsc::Sender<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Version {
    counter: i64,
    device: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SessionHead {
    version: Version,
    #[serde(rename = "listID")]
    list_id: Value,
    count: Value,
    source: Value,
}

struct Session {
    head: SessionHead,
    raw: Arc<RawValue>,
}

impl Session {
    fn read(text: &str) -> Option<Session> {
        let raw: Box<RawValue> = serde_json::from_str(text).ok()?;
        let head = serde_json::from_str(raw.get()).ok()?;
        Some(Session { head, raw: raw.into() })
    }
}

pub type Answered = (u16, Value);

#[derive(Default)]
struct State {
    devices: BTreeMap<String, Device>,
    links: HashMap<String, Link>,
    links_made: u64,
    pending: HashMap<String, oneshot::Sender<Answered>>,
    followers: Vec<(String, Followed, mpsc::Sender<String>)>,
    session_followers: Vec<mpsc::Sender<String>>,
    session: Option<Session>,
}

pub struct Hub {
    path: PathBuf,
    session_path: PathBuf,
    bus: Arc<Bus>,
    state: Mutex<State>,
}

#[derive(Debug, Deserialize)]
pub struct Frame {
    pub name: String,
    pub data: String,
}

fn by_time(at: Option<f64>) -> i64 {
    (at.unwrap_or(0.0) * 1000.0) as i64
}

impl State {
    fn listing(&self) -> Vec<Value> {
        let mut devices: Vec<&Device> = self.devices.values().collect();
        devices.sort_by_key(|device| (!device.is_linked, -by_time(device.known.last_seen)));
        devices.into_iter().map(Device::json).collect()
    }

    fn active(&self) -> Option<&Device> {
        let playing = self
            .devices
            .values()
            .filter(|device| device.is_linked && device.is_playing());
        let last_playing = playing.max_by(|a, b| a.state_at.total_cmp(&b.state_at));
        let has_links = self.devices.values().any(|device| device.is_linked);
        last_playing.or_else(|| {
            let candidates = self.devices.values().filter(|device| device.is_linked || !has_links);
            candidates.max_by_key(|device| (by_time(device.known.played_at), by_time(device.known.last_seen)))
        })
    }

    fn find(&self, name: &str) -> Option<&Device> {
        let wanted = name.trim().to_lowercase();
        let by_id = self
            .devices
            .values()
            .find(|device| device.known.id.to_lowercase() == wanted);
        by_id.or_else(|| {
            let named = self
                .devices
                .values()
                .filter(|device| device.known.name.to_lowercase().contains(&wanted) || device.known.kind == wanted);
            named.max_by_key(|device| (device.is_linked, by_time(device.known.played_at)))
        })
    }

    fn tell_devices(&self, except: &str) {
        let text = sse::news("devices", &json!({"devices": self.listing()}));
        for (_, link) in self.links.iter().filter(|(device, _)| *device != except) {
            let _ = link.outbox.try_send(text.clone());
        }
    }
}

struct Linked {
    hub: Arc<Hub>,
    device: String,
    number: u64,
    inbox: mpsc::Receiver<String>,
}

impl Feed for Linked {
    fn next(&mut self) -> impl Future<Output = Option<String>> + Send {
        self.inbox.recv()
    }
}

impl Drop for Linked {
    fn drop(&mut self) {
        self.hub.unlink(&self.device, self.number);
    }
}

impl Hub {
    pub fn open(data: &Path, bus: Arc<Bus>) -> Hub {
        let path = data.join("devices.json");
        let session_path = data.join("session.json");
        let known: Vec<Known> = std::fs::read(&path)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let devices = known
            .into_iter()
            .map(|known| {
                let id = known.id.clone();
                let device = Device {
                    known,
                    ..Device::default()
                };
                (id, device)
            })
            .collect();
        let session = std::fs::read_to_string(&session_path)
            .ok()
            .and_then(|text| Session::read(&text));
        Hub {
            path,
            session_path,
            bus,
            state: Mutex::new(State {
                devices,
                session,
                ..State::default()
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, state: &State) {
        let known: Vec<&Known> = state.devices.values().map(|device| &device.known).collect();
        let written = serde_json::to_vec_pretty(&known)
            .map_err(std::io::Error::other)
            .and_then(|text| kept::replace(&self.path, &text));
        if let Err(error) = written {
            eprintln!("music-server: could not keep the devices: {error}");
        }
    }

    pub fn listing(&self) -> Vec<Value> {
        self.state().listing()
    }

    pub fn active(&self) -> Option<Device> {
        self.state().active().cloned()
    }

    pub fn find(&self, name: Option<&str>) -> Option<Known> {
        let state = self.state();
        let found = match name.filter(|name| !name.is_empty()) {
            Some(name) => state.find(name),
            None => state.active(),
        };
        found.map(|device| device.known.clone())
    }

    pub fn known(&self, id: &str) -> Option<Known> {
        self.state().devices.get(id).map(|device| device.known.clone())
    }

    pub fn session(&self) -> Option<Arc<RawValue>> {
        self.state().session.as_ref().map(|session| session.raw.clone())
    }

    pub fn link(self: &Arc<Self>, told: Known) -> axum::response::Response {
        let (outbox, inbox) = mpsc::channel(AHEAD);
        let mut state = self.state();
        state.links_made += 1;
        let number = state.links_made;
        let device = state.devices.entry(told.id.clone()).or_default();
        let known = &mut device.known;
        known.id = told.id.clone();
        known.version = told.version;
        known.port = told.port.or(known.port);
        for (kept, told) in [(&mut known.name, told.name), (&mut known.kind, told.kind)] {
            if !told.is_empty() {
                *kept = told;
            }
        }
        if !told.addresses.is_empty() {
            known.addresses = told.addresses;
        }
        known.last_seen = Some(now());
        device.linked_at = known.last_seen;
        device.is_linked = true;
        let online = json!({"device": told.id, "name": known.name, "kind": known.kind});
        state.links.insert(told.id.clone(), Link { number, outbox });
        self.save(&state);
        state.tell_devices(&told.id);
        let first = sse::news(
            "linked",
            &Greeting {
                devices: state.listing(),
                session: state.session.as_ref().map(|session| &*session.raw),
            },
        );
        drop(state);
        self.bus.emit("device.online", online);
        let linked = Linked {
            hub: self.clone(),
            device: told.id,
            number,
            inbox,
        };
        sse::response(vec![first], linked)
    }

    fn unlink(&self, id: &str, number: u64) {
        let mut state = self.state();
        if state.links.get(id).is_none_or(|link| link.number != number) {
            return;
        }
        state.links.remove(id);
        let mut name = String::new();
        if let Some(device) = state.devices.get_mut(id) {
            device.is_linked = false;
            device.known.last_seen = Some(now());
            name = device.known.name.clone();
        }
        state.followers.retain(|(device, _, _)| device != id);
        self.save(&state);
        state.tell_devices("");
        drop(state);
        self.bus.emit("device.offline", json!({"device": id, "name": name}));
    }

    pub fn follow(&self, id: &str, followed: Followed) -> Option<axum::response::Response> {
        let mut state = self.state();
        let device = state.devices.get(id)?;
        let kinds: &[&str] = match followed {
            Followed::Events => &["hello", "queue", "state"],
            Followed::Now => &["now"],
        };
        let first = kinds
            .iter()
            .filter_map(|kind| Some(sse::frame(kind, device.frames.get(*kind)?)))
            .collect();
        let (outbox, inbox) = mpsc::channel(AHEAD);
        state.followers.push((id.into(), followed, outbox));
        Some(sse::response(first, inbox))
    }

    pub fn follow_session(&self) -> axum::response::Response {
        let (outbox, inbox) = mpsc::channel(AHEAD);
        let mut state = self.state();
        state.session_followers.push(outbox);
        let session = state.session.iter();
        let first = session
            .map(|session| sse::frame("session", session.raw.get()))
            .collect();
        sse::response(first, inbox)
    }

    pub fn take(&self, id: &str, frames: Vec<Frame>) -> bool {
        let mut state = self.state();
        let Some(device) = state.devices.get_mut(id) else {
            return false;
        };
        device.known.last_seen = Some(now());
        let mut told = Vec::new();
        for frame in frames {
            if frame.name == "session" {
                told.extend(self.take_session(&mut state, id, &frame.data));
                continue;
            }
            if frame.name == "state" {
                told.extend(state.take_state(id, &frame.data));
            }
            let followed = match frame.name.as_str() {
                "now" => Followed::Now,
                _ => Followed::Events,
            };
            let text = sse::frame(&frame.name, &frame.data);
            state.followers.retain(|(device, wanted, inbox)| {
                if device == id && *wanted == followed {
                    let _ = inbox.try_send(text.clone());
                }
                !inbox.is_closed()
            });
            if let Some(device) = state.devices.get_mut(id) {
                if followed == Followed::Now {
                    device.now_at = now();
                }
                device.frames.insert(frame.name, frame.data);
            }
        }
        drop(state);
        for (kind, data) in told {
            self.bus.emit(kind, data);
        }
        true
    }

    fn take_session(&self, state: &mut State, id: &str, data: &str) -> Option<(&'static str, Value)> {
        let session = Session::read(data)?;
        let version = |session: &Session| (session.head.version.counter, session.head.version.device.clone());
        let before = state.session.as_ref();
        if before.is_some_and(|before| version(&session) <= version(before)) {
            return None;
        }
        let is_edited = before.is_none_or(|before| {
            (&before.head.list_id, &before.head.count) != (&session.head.list_id, &session.head.count)
        });
        if let Err(error) = kept::replace(&self.session_path, data.as_bytes()) {
            eprintln!("music-server: could not keep the session: {error}");
        }
        let text = sse::frame("session", session.raw.get());
        for (_, link) in state.links.iter().filter(|(device, _)| *device != id) {
            let _ = link.outbox.try_send(text.clone());
        }
        state.session_followers.retain(|inbox| {
            let _ = inbox.try_send(text.clone());
            !inbox.is_closed()
        });
        let name = state.devices.get(id).map(|device| device.known.name.clone());
        let changed =
            json!({"device": id, "deviceName": name, "count": session.head.count, "source": session.head.source});
        state.session = Some(session);
        is_edited.then_some(("queue.changed", changed))
    }

    pub async fn ask(&self, id: &str, op: &str, patience: Duration, body: Value) -> Result<Answered, String> {
        let mut message = body;
        let rid = random_hex::<8>();
        message["rid"] = json!(rid);
        message["op"] = json!(op);
        let (send, answer) = oneshot::channel();
        {
            let mut state = self.state();
            let name = state.devices.get(id).map_or(id, |device| &device.known.name);
            let unlinked = format!("{name} is not linked to the server now");
            let link = state.links.get(id).ok_or_else(|| unlinked.clone())?;
            link.outbox.try_send(sse::news("rpc", &message)).map_err(|_| unlinked)?;
            state.pending.retain(|_, waiting| !waiting.is_closed());
            state.pending.insert(rid, send);
        }
        match timeout(patience, answer).await {
            Ok(Ok(answered)) => Ok(answered),
            _ => Err("the device did not answer in time".into()),
        }
    }

    pub fn reply(&self, rid: &str, answered: Answered) -> bool {
        let waiting = self.state().pending.remove(rid);
        waiting.is_some_and(|waiting| waiting.send(answered).is_ok())
    }

    pub fn last_now(&self, id: &str) -> Option<Value> {
        let state = self.state();
        let device = state.devices.get(id)?;
        let mut frame: Value = serde_json::from_str(device.frames.get("now")?).ok()?;
        if is_on(&frame["state"], "isPlaying") {
            frame["state"]["elapsed"] = json!(moved_on(&frame["state"], now() - device.now_at));
        }
        Some(frame)
    }
}

#[derive(Serialize)]
struct Greeting<'a> {
    devices: Vec<Value>,
    session: Option<&'a RawValue>,
}
