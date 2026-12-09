//! Stations: queues that never end, topped up as they play (App/Core/Stations.swift).
//!
//! Navidrome has no stations of its own, so each is assembled from what it does have.
//! The names are Plex's. The serde shape matches Swift's synthesized `Codable` for enums
//! with associated values: a bare case is its name, and a case with payloads is
//! `{"case": {"value0": ..., "value1": ...}}` -- which is what struct variants named
//! `value0`, `value1`, ... produce.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Station {
    Library,
    DeepCuts,
    TimeTravel,
    RandomAlbum,
    Decade { value0: i64 },
    Genre { value0: String },
    ArtistMix { value0: Vec<String>, value1: Vec<String> },
    AlbumMix { value0: Vec<String>, value1: Vec<String> },
    Radio { value0: Vec<String>, value1: String },
    Mood { value0: String },
    Adventure { value0: String, value1: String },
}

/// Station as Swift's synthesized `Codable` writes it (checked against the stored data,
/// 12-07): a case with nothing is `{"library":{}}`, an unlabelled payload is `{"_0": ...}`,
/// a labelled one is keyed by its label (`{"artistMix":{"ids":[...],"names":[...]}}`).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Wire {
    Library {},
    DeepCuts {},
    TimeTravel {},
    RandomAlbum {},
    Decade {
        #[serde(rename = "_0")]
        year: i64,
    },
    Genre {
        #[serde(rename = "_0")]
        name: String,
    },
    ArtistMix {
        ids: Vec<String>,
        names: Vec<String>,
    },
    AlbumMix {
        ids: Vec<String>,
        names: Vec<String>,
    },
    Radio {
        #[serde(rename = "seedIDs")]
        seed_ids: Vec<String>,
        title: String,
    },
    Mood {
        #[serde(rename = "_0")]
        tag: String,
    },
    Adventure {
        #[serde(rename = "fromID")]
        from_id: String,
        #[serde(rename = "toID")]
        to_id: String,
    },
}

impl Serialize for Station {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self.clone() {
            Station::Library => Wire::Library {},
            Station::DeepCuts => Wire::DeepCuts {},
            Station::TimeTravel => Wire::TimeTravel {},
            Station::RandomAlbum => Wire::RandomAlbum {},
            Station::Decade { value0 } => Wire::Decade { year: value0 },
            Station::Genre { value0 } => Wire::Genre { name: value0 },
            Station::ArtistMix { value0, value1 } => Wire::ArtistMix {
                ids: value0,
                names: value1,
            },
            Station::AlbumMix { value0, value1 } => Wire::AlbumMix {
                ids: value0,
                names: value1,
            },
            Station::Radio { value0, value1 } => Wire::Radio {
                seed_ids: value0,
                title: value1,
            },
            Station::Mood { value0 } => Wire::Mood { tag: value0 },
            Station::Adventure { value0, value1 } => Wire::Adventure {
                from_id: value0,
                to_id: value1,
            },
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Station {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Library {} => Station::Library,
            Wire::DeepCuts {} => Station::DeepCuts,
            Wire::TimeTravel {} => Station::TimeTravel,
            Wire::RandomAlbum {} => Station::RandomAlbum,
            Wire::Decade { year } => Station::Decade { value0: year },
            Wire::Genre { name } => Station::Genre { value0: name },
            Wire::ArtistMix { ids, names } => Station::ArtistMix {
                value0: ids,
                value1: names,
            },
            Wire::AlbumMix { ids, names } => Station::AlbumMix {
                value0: ids,
                value1: names,
            },
            Wire::Radio { seed_ids, title } => Station::Radio {
                value0: seed_ids,
                value1: title,
            },
            Wire::Mood { tag } => Station::Mood { value0: tag },
            Wire::Adventure { from_id, to_id } => Station::Adventure {
                value0: from_id,
                value1: to_id,
            },
        })
    }
}

impl Station {
    pub fn decade(year: i64) -> Self {
        Self::Decade { value0: year }
    }
    pub fn genre(name: &str) -> Self {
        Self::Genre { value0: name.into() }
    }
    pub fn artist_mix(ids: Vec<String>, names: Vec<String>) -> Self {
        Self::ArtistMix {
            value0: ids,
            value1: names,
        }
    }
    pub fn album_mix(ids: Vec<String>, names: Vec<String>) -> Self {
        Self::AlbumMix {
            value0: ids,
            value1: names,
        }
    }
    pub fn radio(seeds: Vec<String>, title: &str) -> Self {
        Self::Radio {
            value0: seeds,
            value1: title.into(),
        }
    }
    pub fn mood(tag: &str) -> Self {
        Self::Mood { value0: tag.into() }
    }
    pub fn adventure(from: &str, to: &str) -> Self {
        Self::Adventure {
            value0: from.into(),
            value1: to.into(),
        }
    }

    /// The stable identity (Swift `id`).
    pub fn id(&self) -> String {
        match self {
            Self::Library => "library".into(),
            Self::DeepCuts => "deepCuts".into(),
            Self::TimeTravel => "timeTravel".into(),
            Self::RandomAlbum => "randomAlbum".into(),
            Self::Decade { value0 } => format!("decade-{}", value0),
            Self::Genre { value0 } => format!("genre-{}", value0),
            Self::ArtistMix { value0, .. } => format!("artists-{}", value0.join(",")),
            Self::AlbumMix { value0, .. } => format!("albums-{}", value0.join(",")),
            Self::Adventure { value0, value1 } => format!("adventure-{}-{}", value0, value1),
            Self::Radio { value0, value1 } => format!("radio-{}-{}", value1, value0.join(",")),
            Self::Mood { value0 } => format!("mood-{}", value0),
        }
    }

    /// What the player calls it (Swift `title`).
    pub fn title(&self) -> String {
        match self {
            Self::Library => "Library Radio".into(),
            Self::DeepCuts => "Deep Cuts Radio".into(),
            Self::TimeTravel => "Time Travel Radio".into(),
            Self::RandomAlbum => "Random Album Radio".into(),
            Self::Decade { value0 } => format!("{}s Radio", value0),
            Self::Genre { value0 } => format!("{} Radio", value0),
            Self::ArtistMix { value1, .. } => Self::mix_title(value1, "Artist Mix"),
            Self::AlbumMix { value1, .. } => Self::mix_title(value1, "Album Mix"),
            Self::Adventure { .. } => "Sonic Adventure".into(),
            Self::Radio { value1, .. } => value1.clone(),
            Self::Mood { value0 } => format!("{} Radio", Self::mood_name(value0)),
        }
    }

    /// What it actually does, in a line (Swift `subtitle`).
    pub fn subtitle(&self) -> String {
        match self {
            Self::Library => "Anything from your library, forever".into(),
            Self::DeepCuts => "The tracks you skip past, by the artists you play most".into(),
            Self::TimeTravel => "Your library from its oldest to its newest".into(),
            Self::RandomAlbum => "One whole album after another".into(),
            Self::Decade { value0 } => format!("Anything from {} to {}", value0, value0 + 9),
            Self::Genre { value0 } => format!("Anything tagged {}", value0),
            Self::ArtistMix { .. } => "These artists, and the ones like them".into(),
            Self::AlbumMix { .. } => "These albums, shuffled together".into(),
            Self::Adventure { .. } => "From one track to another".into(),
            Self::Radio { .. } => "Related tracks, for as long as you listen".into(),
            Self::Mood { value0 } => format!("What sounds most {}", Self::mood_name(value0).to_lowercase()),
        }
    }

    /// The SF Symbol for it (Swift `symbol`).
    pub fn symbol(&self) -> &'static str {
        match self {
            Self::Library | Self::Radio { .. } => "dot.radiowaves.left.and.right",
            Self::DeepCuts => "waveform.path.ecg",
            Self::TimeTravel => "clock.arrow.circlepath",
            Self::RandomAlbum => "die.face.5",
            Self::Decade { .. } => "calendar",
            Self::Genre { .. } => "guitars",
            Self::ArtistMix { .. } => "person.2.wave.2",
            Self::AlbumMix { .. } => "square.stack.3d.up",
            Self::Adventure { .. } => "point.topleft.down.to.point.bottomright.curvepath",
            Self::Mood { .. } => "waveform.path",
        }
    }

    /// Whether it is topped up as it plays (Swift `isEndless`).
    pub fn is_endless(&self) -> bool {
        !matches!(self, Self::Adventure { .. })
    }

    /// The model's tags are Last.fm's, in its spelling ("Mellow", "chillout"); this reads
    /// them as names (Swift `moodName`).
    pub fn mood_name(tag: &str) -> String {
        tag.split(' ')
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// "The Lanterns, Mira Vale & 2 more Mix" (Swift `mixTitle`).
    fn mix_title(names: &[String], fallback: &str) -> String {
        match names.len() {
            0 => fallback.to_string(),
            1 => format!("{} Mix", names[0]),
            2 => format!("{} & {} Mix", names[0], names[1]),
            _ => format!("{}, {} & {} More", names[0], names[1], names.len() - 2),
        }
    }

    /// The tags that make good stations: moods and textures, not decades or genres.
    pub const MOOD_TAGS: [&'static str; 14] = [
        "chill",
        "Mellow",
        "happy",
        "sad",
        "party",
        "beautiful",
        "catchy",
        "sexy",
        "easy listening",
        "chillout",
        "acoustic",
        "instrumental",
        "ambient",
        "experimental",
    ];
}

/// The parts of the stations that are arithmetic rather than requests (Swift
/// `StationRules`).
pub mod rules {
    use crate::models::Song;
    use crate::queue::PlaybackQueue;

    /// A station is topped up when this few tracks are left after the current one.
    pub const REFILL_WHEN_REMAINING: usize = 5;
    /// How many tracks one top-up adds.
    pub const BATCH_SIZE: usize = 25;

    pub fn needs_refill(queue: &PlaybackQueue) -> bool {
        let Some(station) = &queue.station else {
            return false;
        };
        if !station.is_endless() {
            return false;
        }
        queue.remaining_after_current() <= REFILL_WHEN_REMAINING
    }

    /// Candidates that are not already in the queue, and not repeated among themselves.
    pub fn fresh<'a>(candidates: impl IntoIterator<Item = &'a Song>, excluding: &[Song]) -> Vec<&'a Song> {
        let mut seen: std::collections::HashSet<&str> = excluding.iter().map(|s| s.id.as_str()).collect();
        candidates
            .into_iter()
            .filter(|song| seen.insert(song.id.as_str()))
            .collect()
    }

    /// Deep Cuts: the least-played first, never-played above all. Ties keep their order.
    pub fn deep_cuts(songs: &[Song], limit: usize) -> Vec<&Song> {
        let mut ranked: Vec<(usize, &Song)> = songs.iter().enumerate().collect();
        // Each song's plays worked out once, not at every comparison.
        ranked.sort_by_cached_key(|(offset, song)| (crate::play_counts::song(song), *offset));
        ranked.into_iter().take(limit).map(|(_, song)| song).collect()
    }

    /// The next span of years Time Travel plays: five years on from where the queue got
    /// to, back to the start once it passes the present.
    pub fn next_time_travel_span(after: Option<i64>, earliest: i64, latest: i64) -> (i64, i64) {
        let mut start = after.map(|year| year + 1).unwrap_or(earliest - 1 + 1);
        if start > latest {
            start = earliest;
        }
        (start, (start + 4).min(latest))
    }

    /// Songs in the order of their year; those with no year cannot travel and are dropped.
    pub fn chronological(songs: Vec<Song>) -> Vec<Song> {
        let mut songs: Vec<Song> = songs.into_iter().filter(|song| song.year.unwrap_or(0) > 0).collect();
        songs.sort_by_key(|song| song.year.unwrap_or(0));
        songs
    }

    /// Interleaves several lists one from each in turn, so a mix of four artists is not
    /// four artists one after another.
    pub fn interleave(lists: Vec<Vec<Song>>) -> Vec<Song> {
        let mut result: Vec<Song> = Vec::new();
        let mut lists: Vec<std::collections::VecDeque<Song>> =
            lists.into_iter().map(std::collections::VecDeque::from).collect();
        loop {
            let mut exhausted = true;
            for list in &mut lists {
                if let Some(song) = list.pop_front() {
                    result.push(song);
                    exhausted = false;
                }
            }
            if exhausted {
                break;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::song;

    #[test]
    fn station_json_matches_swift() {
        // As Swift's synthesized Codable writes it (checked against stored data 12-07): a
        // case with nothing is an empty object, an unlabelled payload is `_0`, a labelled
        // one is keyed by its label.
        assert_eq!(serde_json::to_string(&Station::Library).unwrap(), "{\"library\":{}}");
        assert_eq!(serde_json::to_string(&Station::DeepCuts).unwrap(), "{\"deepCuts\":{}}");
        let decade = Station::decade(1990);
        assert_eq!(serde_json::to_string(&decade).unwrap(), "{\"decade\":{\"_0\":1990}}");
        let radio = Station::radio(vec!["s1".into()], "Night Drive");
        assert_eq!(
            serde_json::to_string(&radio).unwrap(),
            "{\"radio\":{\"seedIDs\":[\"s1\"],\"title\":\"Night Drive\"}}"
        );
        // And it reads back the same.
        let text = serde_json::to_string(&Station::artist_mix(vec!["a".into()], vec!["X".into()])).unwrap();
        let back: Station = serde_json::from_str(&text).unwrap();
        assert_eq!(back, Station::artist_mix(vec!["a".into()], vec!["X".into()]));
        assert_eq!(back.id(), "artists-a");
    }

    #[test]
    fn titles_and_subtitles() {
        assert_eq!(Station::decade(1970).title(), "1970s Radio");
        assert_eq!(Station::decade(1970).subtitle(), "Anything from 1970 to 1979");
        assert_eq!(Station::genre("jazz").title(), "jazz Radio");
        assert_eq!(
            Station::artist_mix(
                vec!["1".into(), "2".into(), "3".into()],
                vec!["The Lanterns".into(), "Mira Vale".into(), "Other".into()]
            )
            .title(),
            "The Lanterns, Mira Vale & 1 More"
        );
        assert_eq!(Station::mood_name("chillout"), "Chillout");
        assert!(!Station::adventure("a", "b").is_endless());
        assert!(Station::Library.is_endless());
    }

    #[test]
    fn interleaving_keeps_order() {
        let a = vec![song("a1", "A1"), song("a2", "A2")];
        let b = vec![song("b1", "B1")];
        let out = rules::interleave(vec![a, b]);
        let ids: Vec<&str> = out.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a1", "b1", "a2"]);
    }
}

#[cfg(test)]
mod swift_shape {
    use super::Station;

    #[test]
    fn stations_read_and_write_as_swift_does() {
        let mix: Station = serde_json::from_str(r#"{"artistMix":{"ids":["a1"],"names":["Test Artist"]}}"#).unwrap();
        assert_eq!(mix, Station::artist_mix(vec!["a1".into()], vec!["Test Artist".into()]));
        assert_eq!(serde_json::to_string(&Station::Library).unwrap(), r#"{"library":{}}"#);
        assert_eq!(
            serde_json::to_string(&Station::decade(1990)).unwrap(),
            r#"{"decade":{"_0":1990}}"#
        );
        let radio: Station = serde_json::from_str(r#"{"radio":{"seedIDs":["s"],"title":"T"}}"#).unwrap();
        assert_eq!(radio, Station::radio(vec!["s".into()], "T"));
        let back: Station =
            serde_json::from_str(&serde_json::to_string(&Station::adventure("x", "y")).unwrap()).unwrap();
        assert_eq!(back, Station::adventure("x", "y"));
    }
}
