//! What one library holds (App/Core/LibraryFilter.swift), for cutting what spans both
//! libraries (the play log, the server's all-time lists) down to the chosen one.
//!
//! Its albums by id, and by name and artist: so a copy of one of its albums in the other
//! library counts here too, its plays with this copy's, and so do plays recorded before a
//! play kept its album's id.

use std::collections::HashSet;

use music_core::models::Album;
use music_core::search::SearchRanking;

use crate::history::Play;

#[derive(Debug, Default)]
pub struct LibraryFilter {
    album_ids: HashSet<String>,
    album_keys: HashSet<String>,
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
            }
            if let Some(artist) = &album.artist {
                filter.album_keys.insert(key(&name, &SearchRanking::normalised(artist)));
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
}
