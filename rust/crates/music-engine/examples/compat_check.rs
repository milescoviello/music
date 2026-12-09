//! The app's stored state, read the Rust way: proof it opens what the Swift app left.
//! Prints counts and kinds only. Uses the settings and data in XDG_CONFIG_HOME/XDG_DATA_HOME.
use music_core::settings::Settings;
use music_engine::recent_plays::{PlayOrigin, RecentPlays};

fn main() {
    let settings = Settings::standard();
    let raw = settings.data("recentPlays").map(|d| d.len()).unwrap_or(0);
    let recent = RecentPlays::load(&settings);
    let kinds: Vec<&str> = recent
        .origins
        .iter()
        .map(|o| match o {
            PlayOrigin::Album { .. } => "album",
            PlayOrigin::Playlist { .. } => "playlist",
            PlayOrigin::Artist { .. } => "artist",
            PlayOrigin::Station { .. } => "station",
        })
        .collect();
    println!(
        "recentPlays: {raw} bytes stored, {} origins read: {:?}",
        recent.origins.len(),
        kinds
    );
    let paths = music_core::paths::Paths::new(None, None);
    let began = std::time::Instant::now();
    let history = music_engine::history::ListeningHistory::new(&paths.root);
    history.wait_loaded();
    let plays = history.plays();
    let raw_count = std::fs::read(paths.root.join("history.json"))
        .ok()
        .and_then(|d| serde_json::from_slice::<Vec<serde_json::Value>>(&d).ok())
        .map(|v| v.len())
        .unwrap_or(0);
    println!(
        "history: {} plays read of {} stored, in {:.2} s; first {}, last {}; streak {}",
        plays.len(),
        raw_count,
        began.elapsed().as_secs_f64(),
        plays
            .first()
            .map(|p| p.local().format("%Y-%m").to_string())
            .unwrap_or_default(),
        plays
            .last()
            .map(|p| p.local().format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        {
            drop(plays);
            history.streak()
        }
    );
    let back = serde_json::to_value(&*history.plays()).unwrap();
    let stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(paths.root.join("history.json")).unwrap_or_default()).unwrap_or_default();
    let differing = back
        .as_array()
        .zip(stored.as_array())
        .map(|(a, b)| a.iter().zip(b).filter(|(x, y)| x != y).count())
        .unwrap_or(usize::MAX);
    println!("history: {differing} plays differ when written back");
    let mut why: std::collections::BTreeMap<String, usize> = Default::default();
    if let (Some(a), Some(b)) = (back.as_array(), stored.as_array()) {
        for (x, y) in a.iter().zip(b) {
            if x == y {
                continue;
            }
            let (xo, yo) = (x.as_object().unwrap(), y.as_object().unwrap());
            for k in xo.keys().chain(yo.keys()) {
                let (xv, yv) = (xo.get(k), yo.get(k));
                if xv != yv {
                    let kind = match (xv, yv) {
                        (None, Some(v)) => format!("{k}: dropped ({})", if v.is_null() { "null" } else { "value" }),
                        (Some(_), None) => format!("{k}: added"),
                        (Some(a), Some(b)) if a.is_number() && b.is_number() => {
                            format!("{k}: number {:.3e}", (a.as_f64().unwrap() - b.as_f64().unwrap()).abs())
                        }
                        _ => format!("{k}: changed"),
                    };
                    *why.entry(kind).or_insert(0) += 1;
                }
            }
        }
    }
    for (k, n) in why.iter().take(12) {
        println!("history diff: {k} x{n}");
    }
    let mut store = music_engine::queue_store::PlaybackQueueStore::new(&paths.root, Some(paths.queue.clone()));
    match store.load_or_legacy() {
        Some(s) => println!(
            "queue: {} tracks, position {}, at {:.0} s, station {}",
            s.queue.tracks.len(),
            s.queue.position,
            s.position_seconds,
            s.queue.station.is_some()
        ),
        None => println!("queue: none read"),
    }
}

#[allow(dead_code)]
fn unused() {}
