use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::numbers::rounded;
use crate::times::now;
use crate::webhooks::Webhooks;

const KEPT: usize = 5000;
const BEHIND: usize = 1000;

pub const TYPES: [(&str, &str); 27] = [
    (
        "playback.started",
        "a song began playing on a device (also after a skip)",
    ),
    ("playback.paused", "playback paused"),
    ("playback.resumed", "playback resumed"),
    ("playback.stopped", "the queue ended or was cleared"),
    ("playback.seeked", "a jump within the song"),
    ("playback.moved", "the music moved from one device to another"),
    (
        "queue.changed",
        "the shared queue was edited (added, removed, reordered, replaced)",
    ),
    ("device.online", "a device linked to the server"),
    ("device.offline", "a device's link dropped"),
    ("listen.recorded", "a play counted (half the song or four minutes)"),
    ("library.starred", "a song, album or artist was liked"),
    ("library.unstarred", "a like was taken back"),
    ("library.rated", "a rating changed"),
    ("playlist.created", "a playlist was made"),
    ("playlist.changed", "a playlist's songs or name changed"),
    ("playlist.deleted", "a playlist was deleted"),
    ("library.album_added", "an album arrived in the library"),
    ("library.scan_finished", "the music server finished a library scan"),
    (
        "request.done",
        "a Soulseek request finished and its music is in the library",
    ),
    ("request.failed", "a Soulseek request gave up"),
    (
        "request.changed",
        "a Soulseek request moved on (searching, downloading, checking)",
    ),
    ("recap.daily", "yesterday in music: time, plays, top artists and songs"),
    ("recap.weekly", "the last seven days in music"),
    (
        "milestone.reached",
        "a round number: an artist's 1,000th play, 500 hours in a year...",
    ),
    ("lyrics.saved", "lyrics were fixed or found for a song"),
    ("key.created", "an API key was made"),
    ("key.revoked", "an API key was revoked"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    #[serde(default)]
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub at: f64,
    pub data: Value,
}

impl Event {
    pub fn frame(&self) -> String {
        let data = serde_json::to_string(self).unwrap_or_default();
        format!("id: {}\nevent: {}\ndata: {data}\n\n", self.id, self.kind)
    }
}

pub fn matches(kind: &str, wanted: &[String]) -> bool {
    wanted.iter().any(|wanted| {
        let rest = kind.strip_prefix(wanted.as_str());
        wanted == "*" || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

struct Recent {
    events: VecDeque<Arc<Event>>,
    next: u64,
}

pub struct Bus {
    path: PathBuf,
    recent: Mutex<Recent>,
    listeners: broadcast::Sender<Arc<Event>>,
    pub hooks: Arc<Webhooks>,
}

fn line(event: &Event) -> String {
    serde_json::to_string(event).unwrap_or_default() + "\n"
}

impl Bus {
    pub fn open(data: &Path) -> Bus {
        let path = data.join("events.jsonl");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let events: VecDeque<Arc<Event>> = lines[lines.len().saturating_sub(KEPT)..]
            .iter()
            .filter_map(|line| serde_json::from_str(line).ok().map(Arc::new))
            .collect();
        if lines.len() >= KEPT {
            let kept: String = events.iter().map(|event| line(event)).collect();
            if let Err(error) = crate::kept::replace(&path, kept.as_bytes()) {
                eprintln!("music-server: could not shorten {}: {error}", path.display());
            }
        }
        Bus {
            path,
            recent: Mutex::new(Recent {
                next: events.iter().map(|event| event.id).max().unwrap_or(0) + 1,
                events,
            }),
            listeners: broadcast::channel(BEHIND).0,
            hooks: Arc::new(Webhooks::new(data.join("webhooks.json"))),
        }
    }

    fn recent(&self) -> MutexGuard<'_, Recent> {
        self.recent.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn keep(&self, event: &Event) -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        file.write_all(line(event).as_bytes())
    }

    pub fn emit(&self, kind: &str, data: Value) -> Arc<Event> {
        let mut recent = self.recent();
        let event = Arc::new(Event {
            id: recent.next,
            kind: kind.into(),
            at: rounded(now(), 3),
            data,
        });
        recent.next += 1;
        recent.events.push_back(event.clone());
        if recent.events.len() > KEPT {
            recent.events.pop_front();
        }
        if let Err(error) = self.keep(&event) {
            eprintln!("music-server: could not keep event {}: {error}", event.id);
        }
        let _ = self.listeners.send(event.clone());
        drop(recent);
        self.hooks.tell(&event);
        event
    }

    pub fn since(&self, after: u64, wanted: &[String], limit: usize) -> Vec<Arc<Event>> {
        let recent = self.recent();
        let mut events: Vec<Arc<Event>> = recent
            .events
            .iter()
            .filter(|event| event.id > after && (wanted.is_empty() || matches(&event.kind, wanted)))
            .cloned()
            .collect();
        if after == 0 {
            events.split_off(events.len().saturating_sub(limit))
        } else {
            events.truncate(limit);
            events
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Event>> {
        self.listeners.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn wanted(types: &[&str]) -> Vec<String> {
        types.iter().map(|kind| kind.to_string()).collect()
    }

    #[test]
    fn a_type_takes_everything_under_it() {
        assert!(matches("playback.started", &wanted(&["playback"])));
        assert!(matches("playback.started", &wanted(&["queue", "*"])));
        assert!(!matches("playback.started", &wanted(&["play"])));
        assert!(!matches("library.starred", &[]));
    }

    #[test]
    fn events_are_numbered_on_through_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let bus = Bus::open(folder.path());
        for number in 0..4 {
            bus.emit("library.rated", json!({"n": number}));
        }
        bus.emit("queue.changed", json!({}));
        drop(bus);
        let bus = Bus::open(folder.path());
        assert_eq!(bus.emit("library.rated", json!({"n": 4})).id, 6);
        let ids = |after, types: &[&str], limit| -> Vec<u64> {
            let events = bus.since(after, &wanted(types), limit);
            events.iter().map(|event| event.id).collect()
        };
        assert_eq!(ids(0, &["library"], 2), [4, 6]);
        assert_eq!(ids(1, &["library"], 2), [2, 3]);
        assert_eq!(ids(4, &[], 10), [5, 6]);
    }

    #[test]
    fn a_frame_carries_its_number_and_type() {
        let event = Event {
            id: 7,
            kind: "queue.changed".into(),
            at: 1.5,
            data: json!({"count": 2}),
        };
        assert_eq!(
            event.frame(),
            "id: 7\nevent: queue.changed\ndata: {\"id\":7,\"type\":\"queue.changed\",\"at\":1.5,\"data\":{\"count\":2}}\n\n"
        );
    }
}
