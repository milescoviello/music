//! The models the engine works on.
//!
//! `Song` is `music-core`'s (rs-core owns its Codable shape); engine code refers to it
//! through here so the import stays one line. The repeat mode and the recording helpers
//! live with the queue logic that uses them.

pub use music_core::models::Song;
use serde::{Deserialize, Serialize};

/// A song with just an id and a title, for tests and fixtures. (Built through serde
/// because `music_core`'s Song does not derive Default yet -- asked rs-core for it.)
pub fn song(id: &str, title: &str) -> Song {
    serde_json::from_value(serde_json::json!({ "id": id, "title": title })).expect("valid song")
}

/// The recordings key: title, artist, album, lowercased and trimmed, joined (Swift
/// `PlaylistMembership.recording`). rs-core owns the real one once PlaylistMembership is
/// ported; until then this must match it exactly.
pub fn recording_key(s: &Song) -> String {
    let part = |v: Option<&String>| v.map(|v| v.trim().to_lowercase()).unwrap_or_default();
    format!(
        "{}\u{1f}{}\u{1f}{}",
        s.title.trim().to_lowercase(),
        part(s.artist.as_ref()),
        part(s.album.as_ref())
    )
}

/// This song, or the same recording in the other library: what a list shows as playing
/// (Swift `Song.isSameRecording`). Two tracks of one album with one name are not copies.
pub fn is_same_recording(a: &Song, b: &Song) -> bool {
    if a.id == b.id {
        return true;
    }
    if let (Some(x), Some(y)) = (&a.album_id, &b.album_id) {
        if x == y {
            return false;
        }
    }
    recording_key(a) == recording_key(b)
}

/// The repeat mode, as stored and sent (Swift `RepeatMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    /// `off` -> `all` -> `one` -> `off` (Swift `next`).
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    /// The SF Symbol the UI shows for it (Swift `symbol`).
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Off | Self::All => "repeat",
            Self::One => "repeat.1",
        }
    }

    pub const ALL: [RepeatMode; 3] = [Self::Off, Self::All, Self::One];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn song_json_matches_swift_shape() {
        let mut s = song("s1", "Track 1");
        s.artist = Some("Band".into());
        s.album_id = Some("a1".into());
        let text = serde_json::to_string(&s).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["id"], "s1");
        assert_eq!(value["title"], "Track 1");
        assert_eq!(value["artist"], "Band");
        assert_eq!(value["albumId"], "a1");
        assert!(value.get("album").is_none());
        assert!(value.get("duration").is_none());
    }

    #[test]
    fn recording_key_is_case_and_space_insensitive() {
        let a = song("x", " Song ");
        let mut a = a;
        a.artist = Some("Bo".into());
        let mut b = song("y", "song");
        b.artist = Some("bo".into());
        assert_eq!(recording_key(&a), recording_key(&b));
        assert!(is_same_recording(&a, &b));
        let mut c = song("z", "song");
        c.artist = Some("someone".into());
        assert!(!is_same_recording(&a, &c));
    }

    #[test]
    fn repeat_mode_cycles_and_names() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
        assert_eq!(RepeatMode::All.next(), RepeatMode::One);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
        assert_eq!(serde_json::to_string(&RepeatMode::Off).unwrap(), "\"off\"");
        assert_eq!(serde_json::to_string(&RepeatMode::All).unwrap(), "\"all\"");
        assert_eq!(serde_json::to_string(&RepeatMode::One).unwrap(), "\"one\"");
    }
}
