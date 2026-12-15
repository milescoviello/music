//! What one library holds (App/Core/LibraryFilter.swift), for cutting what spans both
//! libraries (the play log, the server's all-time lists, recent plays, playlists) down to
//! the chosen one.
//!
//! Its albums by id, and by name and artist: so a copy of one of its albums in the other
//! library counts here too, its plays with this copy's, and so do plays recorded before a
//! play kept its album's id.

use std::collections::HashSet;

use music_core::models::{Album, Song};
use music_core::search::SearchRanking;

use crate::history::Play;
use crate::recent_plays::PlayOrigin;

#[derive(Debug, Default)]
pub struct LibraryFilter {
    album_ids: HashSet<String>,
    album_keys: HashSet<String>,
    artist_ids: HashSet<String>,
    artist_names: HashSet<String>,
}

fn key(name: &str, artist: &str) -> String {
    format!("{name}\u{1F}{artist}")
}

impl LibraryFilter {
    pub fn new(albums: &[Album]) -> Self {
        let mut filter = LibraryFilter::default();
        for album in albums {
            filter.album_ids.insert(album.id.clone());
            let name = SearchRanking::normalised(&album.name);
            if let Some(id) = &album.artist_id {
                filter.album_keys.insert(key(&name, id));
                filter.artist_ids.insert(id.clone());
            }
            if let Some(artist) = &album.artist {
                let artist = SearchRanking::normalised(artist);
                filter.album_keys.insert(key(&name, &artist));
                filter.artist_names.insert(artist);
            }
        }
        filter
    }

    /// An album, or a play of a song on it: by the album's id, else by its name with its
    /// artist's id or name.
    pub fn holds_album(&self, id: Option<&str>, name: &str, artist_id: Option<&str>, artist: Option<&str>) -> bool {
        if id.is_some_and(|id| self.album_ids.contains(id)) {
            return true;
        }
        let name = SearchRanking::normalised(name);
        artist_id.is_some_and(|id| self.album_keys.contains(&key(&name, id)))
            || artist.is_some_and(|artist| {
                self.album_keys
                    .contains(&key(&name, &SearchRanking::normalised(artist)))
            })
    }

    pub fn holds_play(&self, play: &Play) -> bool {
        self.holds_album(
            play.album_id.as_deref(),
            &play.album,
            play.artist_id.as_deref(),
            Some(&play.artist),
        )
    }

    pub fn holds_song(&self, song: &Song) -> bool {
        self.holds_album(
            song.album_id.as_deref(),
            song.album.as_deref().unwrap_or(""),
            song.artist_id.as_deref(),
            song.artist.as_deref(),
        )
    }

    /// A playlist with one of this library's songs on it, or with none at all: an empty one
    /// is every library's, so a playlist just made is there to add to.
    pub fn holds_playlist_of(&self, songs: &[Song]) -> bool {
        songs.is_empty() || songs.iter().any(|song| self.holds_song(song))
    }

    /// An artist with an album here, by id, else by name.
    pub fn holds_artist(&self, id: Option<&str>, name: &str) -> bool {
        id.is_some_and(|id| self.artist_ids.contains(id))
            || self.artist_names.contains(&SearchRanking::normalised(name))
    }

    /// A rated song, album or artist this library holds.
    pub fn holds_rated(&self, item: &crate::opinions::Item) -> bool {
        use crate::opinions::About;
        match item.about {
            About::Song => self.holds_album(
                item.album_id.as_deref(),
                item.album.as_deref().unwrap_or(""),
                item.artist_id.as_deref(),
                item.artist.as_deref(),
            ),
            About::Album => self.holds_album(
                Some(&item.id),
                &item.title,
                item.artist_id.as_deref(),
                item.artist.as_deref(),
            ),
            About::Artist => self.holds_artist(Some(&item.id), &item.title),
        }
    }

    /// A recent play of an album or an artist this library holds. A playlist or a station
    /// is not one library's, and stays.
    pub fn holds_origin(&self, origin: &PlayOrigin) -> bool {
        match origin {
            PlayOrigin::Album { id, name, artist, .. } => self.holds_album(Some(id), name, None, artist.as_deref()),
            PlayOrigin::Artist { id, name, .. } => self.holds_artist(Some(id), name),
            PlayOrigin::Playlist { .. } | PlayOrigin::Station { .. } => true,
        }
    }

    /// Each album once with the plays of every copy (`charts::merging_copies`), shown as this
    /// library's copy, and only the ones this library holds; every one, merged, with no filter.
    pub fn most_played(albums: &[Album], filter: Option<&LibraryFilter>) -> Vec<Album> {
        let Some(filter) = filter else {
            return crate::charts::merging_copies(albums);
        };
        // This library's own copy first, so it is the one that stands for the rest.
        let own = |album: &&Album| filter.album_ids.contains(&album.id);
        let ordered: Vec<Album> = albums
            .iter()
            .filter(own)
            .chain(albums.iter().filter(|album| !own(album)))
            .cloned()
            .collect();
        crate::charts::merging_copies(&ordered)
            .into_iter()
            .filter(|album| filter.album_ids.contains(&album.id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, name: &str, artist: &str, artist_id: Option<&str>, plays: i64) -> Album {
        Album {
            id: id.into(),
            name: name.into(),
            artist: Some(artist.into()),
            artist_id: artist_id.map(Into::into),
            play_count: Some(plays),
            ..Default::default()
        }
    }

    fn play(album: &str, album_id: Option<&str>, artist: &str, artist_id: Option<&str>) -> Play {
        Play {
            id: "p".into(),
            song_id: "s".into(),
            title: "Song A".into(),
            artist: artist.into(),
            album: album.into(),
            genre: None,
            duration: 200,
            at: music_core::download_catalog::SwiftDate(0.0),
            album_id: album_id.map(Into::into),
            artist_id: artist_id.map(Into::into),
            cover_art: None,
        }
    }

    /// The chosen library: two albums.
    fn filter() -> LibraryFilter {
        LibraryFilter::new(&[
            album("a1", "First Light", "Test Artist", Some("ar1"), 0),
            album("a2", "The Long Road", "Other Artist", None, 0),
        ])
    }

    #[test]
    fn a_play_of_one_of_its_albums_is_its_own() {
        assert!(filter().holds_play(&play("First Light", Some("a1"), "Test Artist", None)));
    }

    #[test]
    fn a_play_of_the_other_librarys_copy_counts_here_too() {
        let filter = filter();
        assert!(filter.holds_play(&play("First Light", Some("b7"), "Test Artist", Some("ar1"))));
        assert!(filter.holds_play(&play("first light", Some("b7"), "test artist", None)));
        assert!(filter.holds_play(&play("Long Road", Some("b8"), "Other Artist", None)));
    }

    #[test]
    fn a_play_recorded_before_album_ids_is_found_by_name() {
        assert!(filter().holds_play(&play("First Light", None, "Test Artist", None)));
    }

    #[test]
    fn an_album_only_the_other_library_holds_is_not_here() {
        let filter = filter();
        assert!(!filter.holds_play(&play("Elsewhere", Some("b9"), "Test Artist", Some("ar1"))));
        assert!(!filter.holds_album(Some("b9"), "Elsewhere", Some("ar1"), Some("Test Artist")));
    }

    #[test]
    fn the_same_title_by_another_artist_is_another_album() {
        assert!(!filter().holds_play(&play("First Light", Some("c1"), "Someone Else", Some("ar9"))));
    }

    #[test]
    fn recent_plays_and_playlists_keep_this_librarys() {
        let filter = filter();
        let origin = |id: &str, name: &str| PlayOrigin::Album {
            id: id.into(),
            name: name.into(),
            artist: Some("Test Artist".into()),
            cover_art: None,
        };
        assert!(filter.holds_origin(&origin("b7", "First Light")));
        assert!(!filter.holds_origin(&origin("b9", "Elsewhere")));
        assert!(filter.holds_artist(Some("ar1"), "Renamed"));
        assert!(!filter.holds_artist(Some("ar9"), "Someone Else"));

        let song = |album: &str, album_id: &str| Song {
            album: Some(album.into()),
            album_id: Some(album_id.into()),
            artist: Some("Test Artist".into()),
            ..Default::default()
        };
        assert!(filter.holds_playlist_of(&[song("Elsewhere", "b9"), song("First Light", "b7")]));
        assert!(!filter.holds_playlist_of(&[song("Elsewhere", "b9")]));
        assert!(filter.holds_playlist_of(&[]));
    }

    #[test]
    fn most_played_adds_up_copies_and_shows_this_librarys_own() {
        let server = [
            album("b1", "First Light", "Test Artist", Some("ar1"), 30),
            album("b9", "Elsewhere", "Test Artist", Some("ar1"), 25),
            album("a2", "The Long Road", "Other Artist", None, 20),
            album("a1", "First Light", "Test Artist", Some("ar1"), 15),
        ];
        let filter = filter();
        let here = LibraryFilter::most_played(&server, Some(&filter));
        assert_eq!(here.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["a1", "a2"]);
        assert_eq!(
            here.iter().map(|a| a.play_count).collect::<Vec<_>>(),
            [Some(45), Some(20)]
        );
        let all = LibraryFilter::most_played(&server, None);
        assert_eq!(
            all.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["b1", "b9", "a2"]
        );
    }

    #[test]
    fn a_rating_shows_only_when_its_library_holds_it() {
        use crate::opinions::{About, Item};
        let filter = LibraryFilter::new(&[album("al1", "Salt Year", "Glass Harbor", Some("ar1"), 3)]);
        let rated = |about: About, id: &str, title: &str, album_id: Option<&str>, artist: &str| Item {
            about,
            id: id.into(),
            title: title.into(),
            artist: Some(artist.into()),
            album: Some("Salt Year".into()),
            album_id: album_id.map(Into::into),
            artist_id: None,
            cover_art: None,
            duration: None,
        };
        assert!(filter.holds_rated(&rated(About::Song, "s1", "Song A", Some("al1"), "Glass Harbor")));
        assert!(filter.holds_rated(&rated(About::Album, "al1", "Salt Year", Some("al1"), "Glass Harbor")));
        assert!(filter.holds_rated(&rated(About::Artist, "ar9", "Glass Harbor", None, "Glass Harbor")));
        assert!(!filter.holds_rated(&rated(About::Song, "s2", "Song B", Some("al2"), "Test Artist")));
        assert!(!filter.holds_rated(&rated(About::Artist, "ar2", "Test Artist", None, "Test Artist")));
    }
}
