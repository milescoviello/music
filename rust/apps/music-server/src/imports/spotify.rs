use serde_json::Value;

use super::{Counts, Heard, MIN_LISTEN_SECONDS, Play};
use crate::times::when;

fn text(entry: &Value, names: [&str; 2]) -> Option<String> {
    names
        .iter()
        .filter_map(|name| entry[*name].as_str())
        .find(|text| !text.is_empty())
        .map(String::from)
}

/// `ts` is when the stream ended. Podcasts and audiobooks have no track name.
pub fn plays(entries: &[Value], counts: &mut Counts) -> Vec<Play> {
    let mut plays = Vec::new();
    counts.entry("tooShort").or_default();
    *counts.entry("read").or_default() += entries.len();
    for entry in entries {
        let title = text(entry, ["master_metadata_track_name", "trackName"]);
        let artist = text(entry, ["master_metadata_album_artist_name", "artistName"]);
        let (Some(title), Some(artist)) = (title, artist) else {
            continue;
        };
        let played = entry.get("ms_played").unwrap_or(&entry["msPlayed"]);
        let listened = played.as_f64().unwrap_or(0.0) / 1000.0;
        if listened < MIN_LISTEN_SECONDS {
            *counts.entry("tooShort").or_default() += 1;
            continue;
        }
        let Some(ended) = when(&entry["ts"]).or_else(|| when(&entry["endTime"])) else {
            continue;
        };
        plays.push(Play {
            title,
            artist,
            album: entry["master_metadata_album_album_name"].as_str().map(String::from),
            at: ended - listened,
            seconds: Some(listened as i64),
            next_began_after: None,
            heard: Heard::Song,
        });
    }
    plays
}
