//! All-time plays from the listening history, by recording, album and artist (Swift:
//! `PlayCounts`): every device's plays, the server's own log and the imports, since the first
//! play. The server's `playCount` is none of that: one copy's plays, only those scrobbled to
//! it, only since it was set up; a song kept in both libraries showed half its plays.
//!
//! A recording goes by title and artist, so both libraries' copies are one; an album by its
//! name and artist, and for a compilation by its name; an artist by name. Made again from the
//! history when it loads or takes in plays from elsewhere, and kept up with each play here:
//! any count shown or weighed is a lookup.

use std::collections::HashMap;
use std::sync::RwLock;

use music_core::models::{Album, Song};
use music_core::search::SearchRanking;

use crate::history::Play;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayCounts {
    songs: HashMap<String, u32>,
    albums: HashMap<String, u32>,
    album_names: HashMap<String, u32>,
    artists: HashMap<String, u32>,
}

const UNKNOWN_ALBUM: &str = "Unknown Album";

impl PlayCounts {
    pub fn of_plays<'a>(plays: impl IntoIterator<Item = &'a Play>) -> Self {
        let mut counts = Self::default();
        for play in plays {
            counts.add(play);
        }
        counts
    }

    pub fn add(&mut self, play: &Play) {
        *self.songs.entry(song_key(&play.title, &play.artist)).or_insert(0) += 1;
        let artist = name(&play.artist);
        *self.artists.entry(artist.clone()).or_insert(0) += 1;
        if play.album.is_empty() || play.album == UNKNOWN_ALBUM {
            return;
        }
        let album = name(&play.album);
        *self.albums.entry(format!("{album}\u{1F}{artist}")).or_insert(0) += 1;
        *self.album_names.entry(album).or_insert(0) += 1;
    }

    pub fn song(&self, song: &Song) -> u32 {
        self.songs
            .get(&song_key(
                &song.title,
                song.artist.as_deref().unwrap_or("Unknown Artist"),
            ))
            .copied()
            .unwrap_or(0)
    }

    pub fn album(&self, album: &Album) -> u32 {
        self.album_by(&album.name, album.artist.as_deref())
    }

    pub fn album_by(&self, title: &str, artist: Option<&str>) -> u32 {
        let title = name(title);
        if let Some(artist) = artist
            && let Some(count) = self.albums.get(&format!("{title}\u{1F}{}", name(artist)))
        {
            return *count;
        }
        self.album_names.get(&title).copied().unwrap_or(0)
    }

    pub fn artist(&self, artist: &str) -> u32 {
        self.artists.get(&name(artist)).copied().unwrap_or(0)
    }
}

fn name(text: &str) -> String {
    SearchRanking::normalised(text)
}

/// A song's own key, by its title and artist: both libraries' copies tagged alike are one.
pub fn own_key(title: &str, artist: &str) -> String {
    format!("{}\u{1F}{}", name(title), name(artist))
}

/// The key a song's plays count under: its recording's when copies are tagged differently
/// (`same_recordings`).
fn song_key(title: &str, artist: &str) -> String {
    crate::same_recordings::counted_as(own_key(title, artist))
}

static SHARED: RwLock<Option<PlayCounts>> = RwLock::new(None);

/// The counts as the history last made them, for plain functions over songs.
pub fn set_shared(counts: PlayCounts) {
    *SHARED.write().unwrap() = Some(counts);
}

/// Adds one play to the shared counts.
pub fn add_shared(play: &Play) {
    if let Some(counts) = SHARED.write().unwrap().as_mut() {
        counts.add(play);
    }
}

/// A song's plays, all time: the whole history's, or the server's count for this copy where
/// that says more (Plex's imported counts, a player the history never heard).
pub fn song(song: &Song) -> u32 {
    song_named(&song.title, song.artist.as_deref(), song.play_count)
}

/// As [`song`], for a song known by its title, artist and the server's count.
pub fn song_named(title: &str, artist: Option<&str>, server: Option<i64>) -> u32 {
    let history = SHARED
        .read()
        .unwrap()
        .as_ref()
        .and_then(|c| {
            c.songs
                .get(&song_key(title, artist.unwrap_or("Unknown Artist")))
                .copied()
        })
        .unwrap_or(0);
    history.max(server.unwrap_or(0).max(0) as u32)
}

/// Every play of an artist's songs, all time.
pub fn artist(name: &str) -> u32 {
    SHARED.read().unwrap().as_ref().map_or(0, |c| c.artist(name))
}

/// As [`song`], for every song of an album.
pub fn album(album: &Album) -> u32 {
    album_named(&album.name, album.artist.as_deref(), album.play_count)
}

/// As [`album`], for an album known by its name, artist and the server's count.
pub fn album_named(title: &str, artist: Option<&str>, server: Option<i64>) -> u32 {
    let history = SHARED.read().unwrap().as_ref().map_or(0, |c| c.album_by(title, artist));
    history.max(server.unwrap_or(0).max(0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(title: &str, artist: &str, album: &str) -> Play {
        serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000000", "songID": "x", "title": title, "artist": artist,
            "album": album, "duration": 200, "at": 0.0
        }))
        .unwrap()
    }

    #[test]
    fn both_copies_of_a_recording_count_as_one_and_case_and_accents_do_not_matter() {
        let counts = PlayCounts::of_plays(&[
            play("Low Tide", "Glass Harbor", "Tidewater"),
            play("low tide", "glass harbor", "Tidewater"),
            play("Café", "A", "B"),
        ]);
        let low_tide = Song {
            id: "other-copy".into(),
            title: "LOW TIDE".into(),
            artist: Some("Glass Harbor".into()),
            ..Default::default()
        };
        assert_eq!(counts.song(&low_tide), 2);
        let cafe = Song {
            id: "c".into(),
            title: "Cafe".into(),
            artist: Some("a".into()),
            ..Default::default()
        };
        assert_eq!(counts.song(&cafe), 1);
        assert_eq!(counts.artist("GLASS HARBOR"), 2);
    }

    #[test]
    fn a_compilation_goes_by_its_name_when_its_artist_matches_no_play() {
        let counts = PlayCounts::of_plays(&[
            play("One", "X", "Hits"),
            play("Two", "Y", "Hits"),
            play("Three", "X", "Other"),
        ]);
        let compilation = Album {
            id: "h".into(),
            name: "Hits".into(),
            artist: Some("Various Artists".into()),
            ..Default::default()
        };
        assert_eq!(counts.album(&compilation), 2);
        let own = Album {
            id: "o".into(),
            name: "Other".into(),
            artist: Some("X".into()),
            ..Default::default()
        };
        assert_eq!(counts.album(&own), 1);
    }

    #[test]
    fn the_server_count_wins_only_where_it_says_more() {
        set_shared(PlayCounts::of_plays(&[play("Low Tide", "Glass Harbor", "Tidewater")]));
        let mut low_tide = Song {
            id: "n".into(),
            title: "Low Tide".into(),
            artist: Some("Glass Harbor".into()),
            ..Default::default()
        };
        assert_eq!(song(&low_tide), 1);
        low_tide.play_count = Some(40);
        assert_eq!(song(&low_tide), 40);
    }
}
