//! Lines for the app's Diagnostics, from wherever in the player they happen.
//!
//! The player does not know where Diagnostics lives (the engine's, on either platform), so
//! the app gives it a place once at start; until then, and in tests, lines go nowhere.

use std::sync::OnceLock;

type Sink = Box<dyn Fn(&str, &str) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Where the player's lines go: `(area, message)`. Set once; later calls are ignored.
pub fn set_sink(sink: impl Fn(&str, &str) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(sink));
}

/// One line, e.g. `record("playback", "Song: could not open: ...")`.
pub fn record(area: &str, message: &str) {
    if let Some(sink) = SINK.get() {
        sink(area, message);
    } else if std::env::var_os("MUSIC_PLAYER_LOG").is_some() {
        eprintln!("[{area}] {message}");
    }
}
