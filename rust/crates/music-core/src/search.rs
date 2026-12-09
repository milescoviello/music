//! Search: Plexamp's Top Result, the arranged results, the edition split, the recording
//! match and the recent searches. Ports of `SearchRanking.swift`, `AlbumEdition.swift`,
//! `RecordingMatch.swift` and `RecentSearches.swift`.

use std::collections::HashSet;

use crate::models::{Album, Artist, Song};
use crate::server_route::SettingsStore;

/// Plexamp's Top Result: the one thing a search most probably meant, shown above the
/// lists. An exact name beats a prefix, and an artist beats an album beats a song at the
/// same strength — typing the band's name means the band before the album or the track.
// The variants differ in size, but one is made per search: boxing buys nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum TopResult {
    Artist(Artist),
    Album(Album),
    Song(Song),
}

pub struct SearchRanking;

impl SearchRanking {
    pub fn top_result(query: &str, results: &crate::models::SearchResult3) -> Option<TopResult> {
        let wanted = Self::comparable(query);
        if wanted.is_empty() {
            return None;
        }
        if let Some(artist) = results.artists().iter().find(|a| Self::comparable(&a.name) == wanted) {
            return Some(TopResult::Artist(artist.clone()));
        }
        if let Some(album) = results.albums().iter().find(|a| Self::comparable(&a.name) == wanted) {
            return Some(TopResult::Album(album.clone()));
        }
        if let Some(song) = results.songs().iter().find(|s| Self::comparable(&s.title) == wanted) {
            return Some(TopResult::Song(song.clone()));
        }
        if let Some(artist) = results
            .artists()
            .iter()
            .find(|a| Self::comparable(&a.name).starts_with(&wanted))
        {
            return Some(TopResult::Artist(artist.clone()));
        }
        if let Some(album) = results
            .albums()
            .iter()
            .find(|a| Self::comparable(&a.name).starts_with(&wanted))
        {
            return Some(TopResult::Album(album.clone()));
        }
        if let Some(song) = results
            .songs()
            .iter()
            .find(|s| Self::comparable(&s.title).starts_with(&wanted))
        {
            return Some(TopResult::Song(song.clone()));
        }
        None
    }

    /// The results with the top result left out of its own section below it: a search that
    /// found one song listed it twice, as the Top Result and again under Songs.
    pub fn rest(results: &crate::models::SearchResult3, top: Option<&TopResult>) -> crate::models::SearchResult3 {
        match top {
            Some(TopResult::Artist(artist)) => crate::models::SearchResult3 {
                artist: Some(
                    results
                        .artists()
                        .iter()
                        .filter(|a| a.id != artist.id)
                        .cloned()
                        .collect(),
                ),
                album: results.album.clone(),
                song: results.song.clone(),
            },
            Some(TopResult::Album(album)) => crate::models::SearchResult3 {
                artist: results.artist.clone(),
                album: Some(results.albums().iter().filter(|a| a.id != album.id).cloned().collect()),
                song: results.song.clone(),
            },
            Some(TopResult::Song(song)) => crate::models::SearchResult3 {
                artist: results.artist.clone(),
                album: results.album.clone(),
                song: Some(results.songs().iter().filter(|s| s.id != song.id).cloned().collect()),
            },
            None => results.clone(),
        }
    }

    /// The results as they are shown: one copy of each, and in each section the names
    /// that are the query first, then those that start with it, then the server's order.
    ///
    /// One copy because the library's two folders overlap by about 40%, so "All" found
    /// most songs twice, one under the other. And the order because `search3` ranks by
    /// its own idea of relevance: "q." listed titles that merely contain "Q." above the
    /// song actually called "Q.".
    pub fn arranged(results: &crate::models::SearchResult3, query: &str) -> crate::models::SearchResult3 {
        let wanted = Self::comparable(query);
        let artists = Self::unique(results.artists(), |a: &Artist| Self::comparable(&a.name));
        let albums = Self::unique(results.albums(), |a: &Album| {
            format!(
                "{}\u{1F}{}",
                Self::comparable(&a.name),
                Self::comparable(a.artist.as_deref().unwrap_or(""))
            )
        });
        let songs = Self::unique(results.songs(), |s: &Song| {
            format!(
                "{}\u{1F}{}",
                Self::comparable(&s.title),
                Self::comparable(s.artist.as_deref().unwrap_or(""))
            )
        });
        crate::models::SearchResult3 {
            artist: Some(Self::ranked(&artists, &wanted, |a: &Artist| a.name.clone())),
            album: Some(Self::ranked(&albums, &wanted, |a: &Album| a.name.clone())),
            song: Some(Self::ranked_songs(&songs, &wanted)),
        }
    }

    /// Songs: titles that are the query, then those that start with it; then, for a search
    /// that names an artist, that artist's songs most played first; then the server's
    /// order. A search naming an artist listed that artist's intro track second -- the
    /// server's alphabetical order, not what was played most (12-01).
    fn ranked_songs(songs: &[Song], wanted: &str) -> Vec<Song> {
        let mut entries: Vec<(usize, Song, i32, i64)> = songs
            .iter()
            .enumerate()
            .map(|(offset, song)| {
                let by_artist = Self::strength(song.artist.as_deref().unwrap_or(""), wanted) == 2;
                (
                    offset,
                    song.clone(),
                    Self::strength(&song.title, wanted),
                    if by_artist { song.play_count.unwrap_or(0) } else { -1 },
                )
            })
            .collect();
        entries.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)).then_with(|| a.0.cmp(&b.0)));
        entries.into_iter().map(|(_, song, _, _)| song).collect()
    }

    /// One of each album by name and artist, the first kept. The library's two folders
    /// hold many albums twice, so lists in "All" showed them twice: checked on the
    /// server, 24 of Most Played's first 100 albums, 11 of the A-Z list's, 8 of Recently
    /// Played's.
    pub fn one_of_each_albums(albums: &[Album]) -> Vec<Album> {
        Self::unique(albums, |album| {
            format!(
                "{}\u{1F}{}",
                Self::comparable(&album.name),
                Self::comparable(album.artist.as_deref().unwrap_or(""))
            )
        })
    }

    /// An artist's other albums, for "More by": one of each, and not this one in either
    /// library. Filtering out only this album's id left its copy from the other library,
    /// and every other album twice.
    pub fn more_by(albums: &[Album], current: &Album) -> Vec<Album> {
        let key = |album: &Album| {
            format!(
                "{}\u{1F}{}",
                Self::comparable(&album.name),
                Self::comparable(album.artist.as_deref().unwrap_or(""))
            )
        };
        let this = key(current);
        Self::one_of_each_albums(
            &albums
                .iter()
                .filter(|a| a.id != current.id && key(a) != this)
                .cloned()
                .collect::<Vec<_>>(),
        )
    }

    /// One of each recording by title and artist, the first kept -- what mixes and
    /// playlists already treat as the same song. The two folders' copies of a song have
    /// different ids, so de-duplicating by id kept both.
    pub fn one_of_each_songs(songs: &[Song]) -> Vec<Song> {
        Self::unique(songs, |song| {
            format!(
                "{}\u{1F}{}",
                Self::comparable(&song.title),
                Self::comparable(song.artist.as_deref().unwrap_or(""))
            )
        })
    }

    /// For matching only: `normalised`, with punctuation gone and runs of spaces made
    /// one, so "k" is "K." and "dont stop" is "Don't Stop". Not used for sorting, which
    /// keeps `normalised`.
    pub fn comparable(text: &str) -> String {
        let folded = Self::normalised(text);
        let kept: String = folded
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect();
        kept.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// 2 for the query itself, 1 for a name that starts with it, 0 otherwise.
    fn strength(name: &str, wanted: &str) -> i32 {
        if wanted.is_empty() {
            return 0;
        }
        let name = Self::comparable(name);
        if name == wanted {
            return 2;
        }
        if name.starts_with(wanted) { 1 } else { 0 }
    }

    /// Stable: within a strength, the server's order stands.
    fn ranked<T: Clone>(items: &[T], wanted: &str, name: impl Fn(&T) -> String) -> Vec<T> {
        let mut entries: Vec<(usize, T, i32)> = items
            .iter()
            .enumerate()
            .map(|(offset, item)| (offset, item.clone(), Self::strength(&name(item), wanted)))
            .collect();
        entries.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        entries.into_iter().map(|(_, item, _)| item).collect()
    }

    fn unique<T: Clone>(items: &[T], key: impl Fn(&T) -> String) -> Vec<T> {
        let mut seen = HashSet::new();
        items.iter().filter(|item| seen.insert(key(item))).cloned().collect()
    }

    /// Case, accents and a leading "The" do not decide what someone meant.
    pub fn normalised(text: &str) -> String {
        use unicode_normalization::UnicodeNormalization;
        let folded: String = text
            .nfkd()
            .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .collect();
        let folded = folded.trim();
        folded.strip_prefix("the ").unwrap_or(folded).to_string()
    }
}

/// These results, then whatever `other` found that these did not.
pub fn adding(
    results: &crate::models::SearchResult3,
    other: &crate::models::SearchResult3,
) -> crate::models::SearchResult3 {
    fn merged<T: Clone + PartialEq>(mine: &[T], theirs: &[T], id: impl Fn(&T) -> String + Copy) -> Vec<T> {
        let have: HashSet<String> = mine.iter().map(id).collect();
        mine.iter()
            .cloned()
            .chain(theirs.iter().filter(|t| !have.contains(&id(t))).cloned())
            .collect()
    }
    crate::models::SearchResult3 {
        artist: Some(merged(results.artists(), other.artists(), |a: &Artist| a.id.clone())),
        album: Some(merged(results.albums(), other.albums(), |a: &Album| a.id.clone())),
        song: Some(merged(results.songs(), other.songs(), |s: &Song| s.id.clone())),
    }
}

/// The edition on the end of an album's name -- "(Vinyl rip)", "[Remastered]",
/// "(Deluxe Edition)" -- set apart, so a card shows it as a tag rather than cutting it
/// off. Two editions of one record, one in each library, looked like the same album
/// twice: their names differed only past where the card's line ended.
///
/// Only a group that says what edition it is: "(for Strings)" is part of a name.
pub struct AlbumEdition;

impl AlbumEdition {
    pub fn split(name: &str) -> (String, Option<String>) {
        let mut title = name.trim().to_string();
        let mut editions: Vec<String> = Vec::new();
        while let Some(group) = Self::trailing_group(&title) {
            if !Self::is_edition(&group) {
                break;
            }
            // The group is the bracketed run at the end; cut it and try again.
            let rest = title[..title.len() - group.len() - 2].trim().to_string();
            if rest.is_empty() {
                break;
            }
            editions.insert(0, group);
            title = rest.strip_suffix('-').map(|r| r.trim().to_string()).unwrap_or(rest);
        }
        if editions.is_empty() {
            (title, None)
        } else {
            (title, Some(editions.join(" · ")))
        }
    }

    /// The bracketed group the name ends with: its inside, or None when the name does
    /// not end with a non-empty "(...)" or "[...]".
    fn trailing_group(name: &str) -> Option<String> {
        let last = name.chars().last()?;
        if last != ')' && last != ']' {
            return None;
        }
        let open = if last == ')' { '(' } else { '[' };
        let start = name.rfind(open)?;
        let inside = name[start + open.len_utf8()..name.len() - 1].trim();
        if inside.is_empty() {
            None
        } else {
            Some(inside.to_string())
        }
    }

    const WORDS: &'static [&'static str] = &[
        "deluxe",
        "edition",
        "version",
        "rip",
        "vinyl",
        "lp",
        "cd",
        "web",
        "mono",
        "stereo",
        "expanded",
        "anniversary",
        "bonus",
        "explicit",
        "clean",
        "reissue",
        "live",
        "demo",
        "demos",
        "acoustic",
        "instrumental",
        "instrumentals",
        "ep",
        "single",
        "special",
        "collector",
        "collectors",
        "limited",
        "super",
        "complete",
        "japan",
        "japanese",
        "import",
        "hires",
        "hi",
        "res",
        "bit",
        "flac",
        "soundtrack",
        "ost",
        "mix",
        "mixes",
        "remix",
        "remixes",
        "remixed",
        "sessions",
        "unplugged",
        "extended",
        "bootleg",
    ];

    pub fn is_edition(text: &str) -> bool {
        use unicode_normalization::UnicodeNormalization;
        let folded: String = text
            .nfkd()
            .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .collect();
        folded
            .split(|c: char| !c.is_alphabetic() && !c.is_numeric())
            .any(|token| Self::WORDS.contains(&token) || token.starts_with("remaster") || token.ends_with("bit"))
    }
}

/// Which song in a list is a given recording, when only its title, artist and album are
/// known: for plays of songs the server no longer has (`HistoryRepair`).
pub struct RecordingMatch;

impl RecordingMatch {
    /// By title, artist and album; failing that, by title and artist when every match is
    /// on one album, which is a song retagged onto its real album ("Singles" to the
    /// album's title). Punctuation does not count: "lo‐fi" with a Unicode hyphen is lo-fi.
    pub fn song(title: &str, artist: &str, album: &str, candidates: &[Song]) -> Option<Song> {
        let title = Self::key(title);
        let artist = Self::key(artist);
        let matches: Vec<&Song> = candidates
            .iter()
            .filter(|song| Self::key(&song.title) == title && Self::key(song.artist.as_deref().unwrap_or("")) == artist)
            .collect();
        if let Some(exact) = matches
            .iter()
            .find(|song| Self::key(song.album.as_deref().unwrap_or("")) == Self::key(album))
        {
            return Some((*exact).clone());
        }
        let albums: HashSet<String> = matches
            .iter()
            .map(|song| Self::key(song.album.as_deref().unwrap_or("")))
            .collect();
        if albums.len() == 1 {
            return matches.first().map(|s| (*s).clone());
        }
        None
    }

    pub fn key(text: &str) -> String {
        SearchRanking::normalised(text)
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect()
    }
}

/// The last few things searched for.
///
/// Recorded on submit and when a result is tapped — **never** per keystroke. A search
/// view searches from a debounced task, so recording there would store "l", "le",
/// "let" and bury the one search that mattered.
pub struct RecentSearches {
    store: std::sync::Arc<dyn SettingsStore>,
}

const RECENT_KEY: &str = "search.recent";
const RECENT_LIMIT: usize = 8;

impl RecentSearches {
    pub fn new(store: std::sync::Arc<dyn SettingsStore>) -> Self {
        Self { store }
    }

    pub fn terms(&self) -> Vec<String> {
        self.store.get_string_list(RECENT_KEY)
    }

    pub fn record(&self, term: &str) {
        let trimmed = term.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        // Case-insensitive de-dupe, most recent first: searching the same thing twice
        // should move it up, not appear twice.
        let mut terms: Vec<String> = self
            .terms()
            .into_iter()
            .filter(|existing| !existing.eq_ignore_ascii_case(&trimmed))
            .collect();
        terms.insert(0, trimmed);
        terms.truncate(RECENT_LIMIT);
        self.store.set_string_list(RECENT_KEY, &terms);
    }

    pub fn clear(&self) {
        self.store.set_string_list(RECENT_KEY, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, name: &str) -> Album {
        Album {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn an_exact_name_beats_a_prefix() {
        let results = crate::models::SearchResult3 {
            artist: Some(vec![Artist {
                id: "a1".into(),
                name: "The Glass Gulls".into(),
                album_count: None,
                cover_art: None,
                artist_image_url: None,
                starred: None,
            }]),
            album: Some(vec![album("al1", "Glass Gulls Live")]),
            song: None,
        };
        assert!(matches!(
            SearchRanking::top_result("the glass gulls", &results),
            Some(TopResult::Artist(_))
        ));
        // A prefix of the name still finds the artist; nothing matching finds nothing.
        assert!(matches!(
            SearchRanking::top_result("glass", &results),
            Some(TopResult::Artist(_))
        ));
        assert!(SearchRanking::top_result("qqq", &results).is_none());
    }

    #[test]
    fn one_of_each_and_more_by() {
        let here = album("a", "Paper Gulls");
        let twin = album("b", "Paper Gulls");
        let other = album("c", "Harbor Lights");
        assert_eq!(
            SearchRanking::one_of_each_albums(&[here.clone(), twin.clone(), other.clone()]).len(),
            2
        );
        let more = SearchRanking::more_by(&[here.clone(), twin, other], &here);
        assert_eq!(more.len(), 1);
        assert_eq!(more[0].id, "c");
    }

    #[test]
    fn songs_de_dupe_by_title_and_artist_not_id() {
        let song = |id: &str| Song {
            id: id.into(),
            title: "Static Hours".into(),
            artist: Some("The Glass Gulls".into()),
            ..Default::default()
        };
        let copies = vec![song("a"), song("b")];
        assert_eq!(SearchRanking::one_of_each_songs(&copies).len(), 1);
    }

    #[test]
    fn comparable_folds_case_accents_and_the() {
        assert_eq!(SearchRanking::comparable("The Paper Song"), "paper song");
        assert_eq!(SearchRanking::comparable("Élan Vitale"), "elan vitale");
        assert_eq!(SearchRanking::comparable("Don't Stop"), "dont stop");
        assert_eq!(SearchRanking::comparable("k."), "k");
    }

    #[test]
    fn an_edition_on_the_end_is_set_apart() {
        assert_eq!(
            AlbumEdition::split("Paper Gulls (Vinyl rip)"),
            ("Paper Gulls".into(), Some("Vinyl rip".into()))
        );
        assert_eq!(
            AlbumEdition::split("Tidewater [2019 Remaster]"),
            ("Tidewater".into(), Some("2019 Remaster".into()))
        );
        assert_eq!(
            AlbumEdition::split("Iron Meadow (Deluxe Edition) [24-bit]"),
            ("Iron Meadow".into(), Some("Deluxe Edition · 24-bit".into()))
        );
    }

    #[test]
    fn a_group_that_is_part_of_the_name_stays() {
        assert_eq!(
            AlbumEdition::split("Songs (for Strings)"),
            ("Songs (for Strings)".into(), None)
        );
        assert_eq!(
            AlbumEdition::split("(Nothing) Left Over"),
            ("(Nothing) Left Over".into(), None)
        );
        assert_eq!(AlbumEdition::split("Harborhead"), ("Harborhead".into(), None));
    }

    #[test]
    fn a_name_that_is_only_the_group_keeps_it() {
        assert_eq!(AlbumEdition::split("(Live)"), ("(Live)".into(), None));
    }

    #[test]
    fn the_same_album_wins() {
        let song = |id: &str, title: &str, artist: &str, album_name: &str| Song {
            id: id.into(),
            title: title.into(),
            artist: Some(artist.into()),
            album: Some(album_name.into()),
            ..Default::default()
        };
        let candidates = vec![
            song("live", "All the Quiet Hours", "pine‐204", "Live from the Pier"),
            song("studio", "All the Quiet Hours", "pine-204", "Map of the Harbor"),
        ];
        let found = RecordingMatch::song("All the Quiet Hours", "pine‐204", "Map of the Harbor", &candidates);
        assert_eq!(found.map(|s| s.id), Some("studio".into()));
    }

    #[test]
    fn a_song_retagged_onto_its_album_is_found() {
        let song = Song {
            id: "new".into(),
            title: "Velvet Static".into(),
            artist: Some("k9lo".into()),
            album: Some("Thorns and Rivers".into()),
            ..Default::default()
        };
        let found = RecordingMatch::song("Velvet Static", "k9lo", "Singles", &[song]);
        assert_eq!(found.map(|s| s.id), Some("new".into()));
    }

    #[test]
    fn recent_searches_de_dupe_and_cap() {
        let store = std::sync::Arc::new(crate::server_route::MemoryStore::default());
        let recent = RecentSearches::new(store);
        recent.record("  Saltmarsh  ");
        recent.record("saltmarsh");
        recent.record("Quiet Hours");
        assert_eq!(recent.terms(), ["Quiet Hours", "saltmarsh"]);
        for index in 0..10 {
            recent.record(&format!("term{index}"));
        }
        assert_eq!(recent.terms().len(), 8);
        recent.clear();
        assert!(recent.terms().is_empty());
    }
}
