//! The open event streams: the phone's player screens, a device following this one for a
//! handoff, and the local client's own.

use super::*;

/// Who an event stream is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A phone's player screens (`/v1/events`).
    Phone,
    /// The engine's local client, the terminal (`/v1/events` with the local token).
    Local,
    /// A paired device following what plays here for a handoff (`/v1/now/events`).
    Watcher,
}

/// One open event stream.
struct Stream {
    kind: Kind,
    tx: mpsc::UnboundedSender<String>,
}

/// The open streams: `events` (the phone's player screens), `now` (a device following
/// this one for a handoff) and the local client's own.
#[derive(Default)]
pub struct Registry {
    streams: Mutex<Vec<(u64, Stream)>>,
    next: AtomicU64,
    /// Bumped by each new follower and watcher: everyone is told the whole picture again.
    joined: AtomicU64,
    watched: AtomicU64,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a stream and hands back its end. The connection ends when the receiver
    /// drops.
    pub fn open(&self, kind: Kind) -> (u64, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.streams.lock().unwrap().push((id, Stream { kind, tx }));
        match kind {
            Kind::Watcher => self.watched.fetch_add(1, Ordering::SeqCst),
            _ => self.joined.fetch_add(1, Ordering::SeqCst),
        };
        (id, rx)
    }

    /// How many followers and watchers have joined so far: a change says someone new
    /// needs the whole picture.
    pub fn generations(&self) -> (u64, u64) {
        (self.joined.load(Ordering::SeqCst), self.watched.load(Ordering::SeqCst))
    }

    /// One frame to every device following what plays here for a handoff.
    pub fn send_watchers(&self, frame: String) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            if stream.kind == Kind::Watcher {
                let _ = stream.tx.send(frame.clone());
            }
        }
    }

    /// The keep-alive, to every stream.
    pub fn ping(&self) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            let _ = stream.tx.send(crate::remote::events::PING.to_string());
        }
    }

    pub fn watcher_count(&self) -> usize {
        self.streams
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.kind == Kind::Watcher)
            .count()
    }

    pub fn close(&self, id: u64) {
        self.streams.lock().unwrap().retain(|(kept, _)| *kept != id);
    }

    /// One frame to every phone and local client following along.
    pub fn send(&self, frame: String) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            if stream.kind != Kind::Watcher {
                let _ = stream.tx.send(frame.clone());
            }
        }
    }

    /// An event for the local clients alone (the terminal): what changed, so a page on
    /// screen is asked for again (AGENTS.md: mcli).
    pub fn send_local(&self, frame: String) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            if stream.kind == Kind::Local {
                let _ = stream.tx.send(frame.clone());
            }
        }
    }

    /// How many follow along right now: phones and local clients, as Swift's
    /// `listenerCount` counts them (watchers aside).
    pub fn count(&self) -> usize {
        self.streams
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.kind != Kind::Watcher)
            .count()
    }

    /// One frame to one stream: a newcomer's greeting.
    pub fn send_to(&self, id: u64, frame: String) -> bool {
        self.streams
            .lock()
            .unwrap()
            .iter()
            .find(|(kept, _)| *kept == id)
            .is_some_and(|(_, s)| s.tx.send(frame).is_ok())
    }

    /// Every stream ended: listening stopped.
    pub fn close_all(&self) {
        self.streams.lock().unwrap().clear();
    }

    pub fn has_streams(&self) -> bool {
        !self.streams.lock().unwrap().is_empty()
    }
}
