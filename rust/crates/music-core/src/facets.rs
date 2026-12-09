//! The ways Plexamp slices a library that Navidrome does not slice for you: a
//! discography by release type, the albums an artist only guests on, record labels,
//! moods, and the albums whose anniversary is today. All derived from albums and songs
//! already fetched. Port of `LibraryFacets.swift` and the `StreamCacheIndex` bookkeeping.

use std::collections::{HashMap, HashSet};

use crate::models::{Album, ReleaseKind, Song};
use crate::search::SearchRanking;
use crate::streaming::StreamVariant;

pub struct LibraryFacets;

/// A named group of albums.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub albums: Vec<Album>,
}

impl LibraryFacets {
    /// A discography split the way Plexamp's artist page splits it, in `ReleaseKind`
    /// order, newest first within each.
    pub fn by_release_kind(albums: &[Album]) -> Vec<(ReleaseKind, Vec<Album>)> {
        // One of each: an artist's page listed an album once per library folder holding it.
        let unique = SearchRanking::one_of_each_albums(albums);
        let mut grouped: HashMap<ReleaseKind, Vec<Album>> = HashMap::new();
        for album in &unique {
            grouped.entry(album.kind()).or_default().push(album.clone());
        }
        ReleaseKind::ALL
            .iter()
            .filter_map(|kind| {
                let members = grouped.get(kind)?;
                if members.is_empty() {
                    return None;
                }
                Some((*kind, Self::newest_first(members.clone())))
            })
            .collect()
    }

    /// An artist's songs as their page lists them, and as Siri plays them: the chart
    /// first, then the rest of the catalogue by play count, which is what Plexamp's
    /// popular list falls back to where Last.fm's chart runs out. Ties in the tail --
    /// every track of an artist never played -- keep the catalogue's release-then-track
    /// order, so the list does not reshuffle between visits.
    pub fn popular(chart: &[Song], catalogue: &[Song]) -> Vec<Song> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut result: Vec<Song> = Vec::new();
        for song in chart {
            if seen.insert(song.id.clone()) {
                result.push(song.clone());
            }
        }
        let mut rest: Vec<(usize, Song)> = catalogue
            .iter()
            .enumerate()
            .filter(|(_, song)| !seen.contains(&song.id))
            .map(|(offset, song)| (offset, song.clone()))
            .collect();
        rest.sort_by(|a, b| {
            let plays_a = a.1.play_count.unwrap_or(0);
            let plays_b = b.1.play_count.unwrap_or(0);
            if plays_a == plays_b {
                a.0.cmp(&b.0)
            } else {
                plays_b.cmp(&plays_a)
            }
        });
        // One of each recording: the two folders' copies have different ids, so the list
        // above, by id, played most songs twice.
        let mut all = result;
        all.extend(rest.into_iter().map(|(_, song)| song));
        SearchRanking::one_of_each_songs(&all)
    }

    /// The one of `items` called `name`, for a name said to Siri or typed on a command
    /// line: the same name, case and accents aside, else the first whose name holds it.
    pub fn named<T: Clone>(name: &str, items: &[T], item_name: impl Fn(&T) -> String) -> Option<T> {
        let wanted = name.trim();
        if wanted.is_empty() {
            return None;
        }
        let fold = |text: String| SearchRanking::comparable(&text);
        items
            .iter()
            .find(|item| fold(item_name(item)) == fold(wanted.to_string()))
            .cloned()
            .or_else(|| {
                let wanted = fold(wanted.to_string());
                items
                    .iter()
                    .find(|item| fold(item_name(item)).contains(&wanted))
                    .cloned()
            })
    }

    /// Plexamp's Appears On: albums where the artist is credited on a track but is not
    /// the album artist — the guest verse, the compilation track, the remix.
    pub fn appears_on(songs: &[Song], artist_id: &str, excluding: &HashSet<String>) -> Vec<Album> {
        let mut albums: HashMap<String, Album> = HashMap::new();
        for song in songs {
            let Some(album_id) = song.album_id.as_deref() else {
                continue;
            };
            if excluding.contains(album_id) || albums.contains_key(album_id) {
                continue;
            }
            let credited = song.artist_id.as_deref() == Some(artist_id)
                || song
                    .artists
                    .as_ref()
                    .is_some_and(|list| list.iter().any(|link| link.id == artist_id));
            let is_album_artist = song.primary_artist_id() == Some(artist_id);
            if !credited || is_album_artist {
                continue;
            }
            let mut album = Album {
                id: album_id.into(),
                name: song.album.clone().unwrap_or_else(|| "Unknown Album".into()),
                ..Default::default()
            };
            album.artist = song
                .album_artists
                .as_ref()
                .and_then(|list| list.first())
                .map(|link| link.name.clone())
                .or_else(|| song.display_artist.clone())
                .or_else(|| song.artist.clone());
            album.artist_id = song
                .album_artists
                .as_ref()
                .and_then(|list| list.first())
                .map(|link| link.id.clone());
            album.cover_art = song.cover_art.clone();
            album.year = song.year;
            albums.insert(album_id.into(), album);
        }
        Self::newest_first(albums.values().cloned().collect())
    }

    /// Record labels, the biggest first, each with its albums newest first.
    pub fn labels(albums: &[Album]) -> Vec<Group> {
        let mut by_label: HashMap<String, Vec<Album>> = HashMap::new();
        for album in albums {
            for label in album.record_labels.iter().flatten() {
                let name = label.name.trim().to_string();
                if name.is_empty() {
                    continue;
                }
                by_label.entry(name).or_default().push(album.clone());
            }
        }
        Self::groups(by_label)
    }

    /// Moods, as tagged on albums, the most common first.
    pub fn moods(albums: &[Album]) -> Vec<Group> {
        let mut by_mood: HashMap<String, Vec<Album>> = HashMap::new();
        for album in albums {
            for mood in album.moods.iter().flatten() {
                if !mood.is_empty() {
                    by_mood.entry(capitalize(mood)).or_default().push(album.clone());
                }
            }
        }
        Self::groups(by_mood)
    }

    pub fn of_kind(kind: ReleaseKind, albums: &[Album]) -> Vec<Album> {
        Self::newest_first(albums.iter().filter(|album| album.kind() == kind).cloned().collect())
    }

    /// Plexamp's On This Day: albums first released on today's month and day in an
    /// earlier year, the round anniversaries first.
    pub fn on_this_day(albums: &[Album], on: chrono::DateTime<chrono::Utc>) -> Vec<(Album, i64)> {
        let (year, month, day) = (
            on.format("%Y").to_string().parse::<i64>().unwrap_or(0),
            on.format("%-m").to_string().parse::<i64>().unwrap_or(0),
            on.format("%-d").to_string().parse::<i64>().unwrap_or(0),
        );
        let mut matches: Vec<(Album, i64)> = albums
            .iter()
            .filter_map(|album| {
                let released = album.original_release_date.as_ref().or(album.release_date.as_ref())?;
                if released.month != Some(month) || released.day != Some(day) {
                    return None;
                }
                let released_year = released.year?;
                if released_year <= 0 || released_year >= year {
                    return None;
                }
                Some((album.clone(), year - released_year))
            })
            .collect();
        matches.sort_by(|a, b| {
            let left = a.1 % 5 == 0;
            let right = b.1 % 5 == 0;
            if left == right {
                b.1.cmp(&a.1)
            } else if left {
                core::cmp::Ordering::Less
            } else {
                core::cmp::Ordering::Greater
            }
        });
        matches
    }

    /// Plexamp's Best Of: what was released in a year, by how much it has been played.
    pub fn best_of(year: i64, albums: &[Album], limit: usize) -> Vec<Album> {
        let mut played: Vec<Album> = albums
            .iter()
            .filter(|album| album.year == Some(year) && album.play_count.unwrap_or(0) > 0)
            .cloned()
            .collect();
        played.sort_by_key(|album| std::cmp::Reverse(album.play_count.unwrap_or(0)));
        played.truncate(limit);
        played
    }

    /// Albums played a lot once and not for a long time: Plexamp's "Haven't Played In".
    pub fn not_played_since(cutoff: chrono::DateTime<chrono::Utc>, albums: &[Album], limit: usize) -> Vec<Album> {
        let mut stale: Vec<Album> = albums
            .iter()
            .filter(|album| {
                if album.play_count.unwrap_or(0) < 3 {
                    return false;
                }
                match album.last_played_at() {
                    Some(last) => last < cutoff,
                    None => false,
                }
            })
            .cloned()
            .collect();
        stale.sort_by_key(|album| std::cmp::Reverse(album.play_count.unwrap_or(0)));
        stale.truncate(limit);
        stale
    }

    fn groups(map: HashMap<String, Vec<Album>>) -> Vec<Group> {
        let mut groups: Vec<Group> = map
            .into_iter()
            .map(|(name, albums)| Group {
                name,
                albums: Self::newest_first(albums),
            })
            .collect();
        groups.sort_by(|a, b| {
            if a.albums.len() == b.albums.len() {
                a.name.cmp(&b.name)
            } else {
                b.albums.len().cmp(&a.albums.len())
            }
        });
        groups
    }

    fn newest_first(mut albums: Vec<Album>) -> Vec<Album> {
        albums.sort_by(|a, b| {
            let left = a.year.unwrap_or(0);
            let right = b.year.unwrap_or(0);
            if left == right {
                a.name.to_lowercase().cmp(&b.name.to_lowercase())
            } else {
                right.cmp(&left)
            }
        });
        albums
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// What the stream cache holds: one file per song, used least-recently-first.
///
/// The bookkeeping half of Plexamp's "cache ahead": a request is answered by any
/// variant at least as good, and eviction takes the stalest files first and never one
/// that is about to play.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntry {
    #[serde(rename = "songID")]
    pub song_id: String,
    pub variant: StreamVariant,
    pub file_name: String,
    pub bytes: i64,
    /// Seconds since 2001, as Swift's Codable writes a Date.
    pub last_used: f64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct StreamCacheIndex {
    entries: HashMap<String, CacheEntry>,
}

impl StreamCacheIndex {
    pub fn entries(&self) -> &HashMap<String, CacheEntry> {
        &self.entries
    }

    pub fn get(&self, song_id: &str) -> Option<&CacheEntry> {
        self.entries.get(song_id)
    }

    pub fn total_bytes(&self) -> i64 {
        self.entries.values().map(|entry| entry.bytes).sum()
    }

    pub fn entry(&self, song_id: &str, wanted: &StreamVariant) -> Option<&CacheEntry> {
        let entry = self.entries.get(song_id)?;
        if entry.variant.satisfies(wanted) {
            Some(entry)
        } else {
            None
        }
    }

    pub fn touch(&mut self, song_id: &str, at: f64) {
        if let Some(entry) = self.entries.get_mut(song_id) {
            entry.last_used = at;
        }
    }

    /// Adds or replaces the file for a song. Returns the entry it replaced, whose file
    /// the caller must delete if its name differs.
    pub fn insert(&mut self, entry: CacheEntry) -> Option<CacheEntry> {
        self.entries.insert(entry.song_id.clone(), entry)
    }

    pub fn remove(&mut self, song_id: &str) -> Option<CacheEntry> {
        self.entries.remove(song_id)
    }

    pub fn remove_all(&mut self) {
        self.entries.clear();
    }

    /// The entries to delete to get under `max_bytes`, stalest first.
    ///
    /// `protected` — the current track and the ones cached ahead of it — is never
    /// offered, even if that leaves the cache over its limit: evicting a track a few
    /// minutes before it plays would only mean fetching it again.
    pub fn evictions(&self, max_bytes: i64, protected: &HashSet<String>) -> Vec<CacheEntry> {
        let mut total = self.total_bytes();
        if total <= max_bytes {
            return Vec::new();
        }
        let mut chosen: Vec<CacheEntry> = Vec::new();
        let mut entries: Vec<&CacheEntry> = self.entries.values().collect();
        entries.sort_by(|a, b| {
            a.last_used
                .partial_cmp(&b.last_used)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        for entry in entries {
            if protected.contains(&entry.song_id) {
                continue;
            }
            if total <= max_bytes {
                break;
            }
            chosen.push(entry.clone());
            total -= entry.bytes;
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ItemDate;

    fn album(
        id: &str,
        year: Option<i64>,
        types: Option<Vec<&str>>,
        labels: Vec<&str>,
        released: Option<ItemDate>,
        plays: Option<i64>,
        played: Option<&str>,
    ) -> Album {
        Album {
            id: id.into(),
            name: id.into(),
            year,
            release_types: types.map(|t| t.into_iter().map(String::from).collect()),
            record_labels: Some(
                labels
                    .into_iter()
                    .map(|name| crate::models::NamedItem { name: name.into() })
                    .collect(),
            ),
            original_release_date: released,
            play_count: plays,
            played: played.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn a_discography_splits_by_release_type_newest_first() {
        let groups = LibraryFacets::by_release_kind(&[
            album("old", Some(1990), None, vec![], None, None, None),
            album("new", Some(2001), None, vec![], None, None, None),
            album("ep", Some(1995), Some(vec!["ep"]), vec![], None, None, None),
            album(
                "live",
                Some(1999),
                Some(vec!["album", "live"]),
                vec![],
                None,
                None,
                None,
            ),
        ]);
        let kinds: Vec<ReleaseKind> = groups.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [ReleaseKind::Album, ReleaseKind::SingleOrEP, ReleaseKind::Live]);
        let ids: Vec<&str> = groups[0].1.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["new", "old"]);
    }

    #[test]
    fn appears_on_is_where_the_artist_guests() {
        let guest = Song {
            id: "1".into(),
            title: "Feature".into(),
            album_id: Some("theirs".into()),
            album: Some("Their Album".into()),
            artists: Some(vec![
                crate::models::ArtistLink {
                    id: "other".into(),
                    name: "Other".into(),
                },
                crate::models::ArtistLink {
                    id: "me".into(),
                    name: "Me".into(),
                },
            ]),
            album_artists: Some(vec![crate::models::ArtistLink {
                id: "other".into(),
                name: "Other".into(),
            }]),
            ..Default::default()
        };
        let own = Song {
            id: "2".into(),
            title: "Mine".into(),
            album_id: Some("mine".into()),
            artist_id: Some("me".into()),
            album_artists: Some(vec![crate::models::ArtistLink {
                id: "me".into(),
                name: "Me".into(),
            }]),
            ..Default::default()
        };
        let both = vec![guest.clone(), own.clone()];
        let albums = LibraryFacets::appears_on(&both, "me", &HashSet::new());
        let ids: Vec<&str> = albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["theirs"]);
        assert_eq!(albums[0].artist.as_deref(), Some("Other"));
        // An album already on the artist page is not repeated.
        let excluding: HashSet<String> = ["theirs".into()].into_iter().collect();
        assert!(LibraryFacets::appears_on(std::slice::from_ref(&guest), "me", &excluding).is_empty());
    }

    #[test]
    fn labels_are_grouped_biggest_first() {
        let labels = LibraryFacets::labels(&[
            album("a", None, None, vec!["Saltbox"], None, None, None),
            album("b", None, None, vec!["Saltbox", "Kiln"], None, None, None),
            album("c", None, None, vec![" "], None, None, None),
        ]);
        let names: Vec<&str> = labels.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Saltbox", "Kiln"]);
        assert_eq!(labels[0].albums.len(), 2);
    }

    #[test]
    fn on_this_day_finds_anniversaries_round_ones_first() {
        let today = chrono::DateTime::parse_from_rfc3339("2026-10-17T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let found = LibraryFacets::on_this_day(
            &[
                album(
                    "seven",
                    None,
                    None,
                    vec![],
                    Some(ItemDate {
                        year: Some(2019),
                        month: Some(10),
                        day: Some(17),
                    }),
                    None,
                    None,
                ),
                album(
                    "ten",
                    None,
                    None,
                    vec![],
                    Some(ItemDate {
                        year: Some(2016),
                        month: Some(10),
                        day: Some(17),
                    }),
                    None,
                    None,
                ),
                album(
                    "other day",
                    None,
                    None,
                    vec![],
                    Some(ItemDate {
                        year: Some(2016),
                        month: Some(10),
                        day: Some(18),
                    }),
                    None,
                    None,
                ),
                album(
                    "this year",
                    None,
                    None,
                    vec![],
                    Some(ItemDate {
                        year: Some(2026),
                        month: Some(10),
                        day: Some(17),
                    }),
                    None,
                    None,
                ),
                album(
                    "year only",
                    None,
                    None,
                    vec![],
                    Some(ItemDate {
                        year: Some(2001),
                        month: None,
                        day: None,
                    }),
                    None,
                    None,
                ),
            ],
            today,
        );
        let ids: Vec<&str> = found.iter().map(|(a, _)| a.id.as_str()).collect();
        assert_eq!(ids, ["ten", "seven"]);
        assert_eq!(found[0].1, 10);
    }

    #[test]
    fn best_of_is_that_year_by_plays() {
        let best = LibraryFacets::best_of(
            2020,
            &[
                album("a", Some(2020), None, vec![], None, Some(3), None),
                album("b", Some(2020), None, vec![], None, Some(9), None),
                album("c", Some(2019), None, vec![], None, Some(50), None),
            ],
            25,
        );
        let ids: Vec<&str> = best.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn the_cache_evicts_stalest_first_and_never_a_protected_one() {
        let entry = |id: &str, bytes: i64, last: f64| CacheEntry {
            song_id: id.into(),
            variant: StreamVariant::Original,
            file_name: format!("{id}.bin"),
            bytes,
            last_used: last,
        };
        let mut index = StreamCacheIndex::default();
        index.insert(entry("stale", 100, 1.0));
        index.insert(entry("older", 100, 0.5));
        index.insert(entry("soon", 100, 9.0));
        let protected: HashSet<String> = ["soon".into()].into_iter().collect();
        let evicted = index.evictions(150, &protected);
        let ids: Vec<&str> = evicted.iter().map(|e| e.song_id.as_str()).collect();
        assert_eq!(ids, ["older", "stale"]);
        // A protected entry is never offered even at the cost of the limit.
        let protected_all: HashSet<String> = ["stale".into(), "older".into(), "soon".into()].into_iter().collect();
        assert!(index.evictions(0, &protected_all).is_empty());
    }
}
