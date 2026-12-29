use std::cmp::Ordering;
use std::collections::HashMap;

use crate::genre::{NameOrder, standard_compare};
use crate::models::{PlaylistDetail, Song};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongSort {
    Own,
    Added,
    Title,
    Artist,
    Album,
    Year,
    Plays,
    Length,
}

impl SongSort {
    pub const ALL: [SongSort; 8] = [
        SongSort::Own,
        SongSort::Added,
        SongSort::Title,
        SongSort::Artist,
        SongSort::Album,
        SongSort::Year,
        SongSort::Plays,
        SongSort::Length,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            SongSort::Own => "own",
            SongSort::Added => "added",
            SongSort::Title => "title",
            SongSort::Artist => "artist",
            SongSort::Album => "album",
            SongSort::Year => "year",
            SongSort::Plays => "plays",
            SongSort::Length => "length",
        }
    }

    pub fn from_raw(raw: &str) -> Option<SongSort> {
        SongSort::ALL.into_iter().find(|sort| sort.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            SongSort::Own => "My Order",
            SongSort::Added => "Date Added",
            SongSort::Title => "Title",
            SongSort::Artist => "Artist",
            SongSort::Album => "Album",
            SongSort::Year => "Year",
            SongSort::Plays => "Most Played",
            SongSort::Length => "Length",
        }
    }

    pub fn directions(self) -> Option<[&'static str; 2]> {
        match self {
            SongSort::Own => None,
            SongSort::Added => Some(["Oldest First", "Newest First"]),
            SongSort::Title | SongSort::Artist | SongSort::Album => Some(["A to Z", "Z to A"]),
            SongSort::Year => Some(["Newest First", "Oldest First"]),
            SongSort::Plays => Some(["Most First", "Fewest First"]),
            SongSort::Length => Some(["Longest First", "Shortest First"]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SongOrder {
    pub by: SongSort,
    pub reversed: bool,
}

impl SongOrder {
    pub const OWN: SongOrder = SongOrder {
        by: SongSort::Own,
        reversed: false,
    };

    pub fn raw(self) -> String {
        format!("{}{}", if self.reversed { "-" } else { "" }, self.by.raw())
    }

    pub fn from_raw(raw: &str) -> Option<SongOrder> {
        let by = SongSort::from_raw(raw.strip_prefix('-').unwrap_or(raw))?;
        Some(SongOrder {
            by,
            reversed: raw.starts_with('-'),
        })
    }

    /// The playlist's own places in the order they are shown, as its songs are moved and removed by place.
    pub fn places(self, playlist: &PlaylistDetail) -> Vec<usize> {
        let songs = playlist.songs();
        let mut places: Vec<usize> = (0..songs.len()).collect();
        if self.by == SongSort::Own {
            return places;
        }
        let added = match (&playlist.added_order, self.by) {
            (Some(order), SongSort::Added) => ranks(songs, order),
            (None, SongSort::Added) => return places,
            _ => Vec::new(),
        };
        let keys: Vec<Key> = songs
            .iter()
            .enumerate()
            .map(|(place, song)| Key::of(song, added.get(place).copied().unwrap_or(place)))
            .collect();
        places.sort_by(|a, b| {
            let (a, b) = (&keys[*a], &keys[*b]);
            let first = match self.by {
                SongSort::Year => match (a.year, b.year) {
                    (Some(a), Some(b)) => b.cmp(&a),
                    // Songs of no known year stay at the end either way round.
                    (None, None) => Ordering::Equal,
                    (None, _) => return Ordering::Greater,
                    (_, None) => return Ordering::Less,
                },
                SongSort::Plays => b.plays.cmp(&a.plays),
                SongSort::Length => b.length.cmp(&a.length),
                SongSort::Added => a.added.cmp(&b.added),
                SongSort::Title => standard_compare(&a.title, &b.title),
                SongSort::Artist => standard_compare(&a.artist, &b.artist),
                SongSort::Album => standard_compare(&a.album, &b.album),
                SongSort::Own => Ordering::Equal,
            };
            let first = if self.reversed { first.reverse() } else { first };
            first.then_with(|| a.after_ties(b, self.by))
        });
        places
    }
}

struct Key {
    title: String,
    artist: String,
    album: String,
    on_album: (i64, i64),
    year: Option<i64>,
    plays: i64,
    length: i64,
    added: usize,
}

impl Key {
    fn of(song: &Song, added: usize) -> Key {
        let name = |text: &Option<String>| NameOrder::key(text.as_deref().unwrap_or(""));
        Key {
            title: NameOrder::key(&song.title),
            artist: name(&song.artist),
            album: name(&song.album),
            on_album: (song.disc_number.unwrap_or(1), song.track.unwrap_or(0)),
            year: song.year.filter(|year| *year > 0),
            plays: song.play_count.unwrap_or(0),
            length: song.duration.unwrap_or(0),
            added,
        }
    }

    fn after_ties(&self, other: &Key, by: SongSort) -> Ordering {
        let artist = || standard_compare(&self.artist, &other.artist);
        let album = || standard_compare(&self.album, &other.album).then_with(|| self.on_album.cmp(&other.on_album));
        match by {
            SongSort::Title | SongSort::Plays | SongSort::Length => artist().then_with(album),
            SongSort::Artist => album(),
            SongSort::Album => self.on_album.cmp(&other.on_album),
            SongSort::Year => artist().then_with(album),
            SongSort::Own | SongSort::Added => Ordering::Equal,
        }
    }
}

fn ranks(songs: &[Song], order: &[String]) -> Vec<usize> {
    let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
    for (rank, id) in order.iter().enumerate().rev() {
        places.entry(id).or_default().push(rank);
    }
    songs
        .iter()
        .enumerate()
        .map(|(place, song)| {
            let rank = places.get_mut(song.id.as_str()).and_then(Vec::pop);
            rank.unwrap_or(order.len() + place)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, title: &str, artist: &str, album: &str, track: i64) -> Song {
        Song {
            id: id.into(),
            title: title.into(),
            artist: Some(artist.into()),
            album: Some(album.into()),
            track: Some(track),
            ..Default::default()
        }
    }

    fn playlist() -> PlaylistDetail {
        let mut songs = vec![
            song("a", "The Lantern", "Glass Harbor", "Two", 2),
            song("b", "10 Rooms", "Mira Vale", "One", 1),
            song("c", "2 Rooms", "glass harbor", "One", 3),
            song("d", "Élan", "The Lanterns", "Alone", 1),
            song("e", "Tide", "Glass Harbor", "Two", 1),
        ];
        for (song, (year, plays, length)) in songs.iter_mut().zip([
            (Some(2001), 4, 200),
            (None, 9, 100),
            (Some(2020), 0, 300),
            (Some(0), 4, 250),
            (Some(1999), 1, 200),
        ]) {
            (song.year, song.play_count, song.duration) = (year, Some(plays), Some(length));
        }
        PlaylistDetail {
            entry: Some(songs),
            added_order: Some(["c", "gone", "a", "e", "b", "d"].map(String::from).to_vec()),
            ..Default::default()
        }
    }

    fn shown(raw: &str) -> String {
        let playlist = playlist();
        let order = SongOrder::from_raw(raw).unwrap();
        order
            .places(&playlist)
            .iter()
            .map(|place| playlist.songs()[*place].id.as_str())
            .collect()
    }

    #[test]
    fn each_sort_and_its_other_way_round() {
        for (raw, expected) in [
            ("own", "abcde"),
            ("added", "caebd"),
            ("-added", "dbeac"),
            ("title", "cbdae"),
            ("-title", "eadbc"),
            ("artist", "ceadb"),
            ("-artist", "bdcea"),
            ("album", "dbcea"),
            ("year", "caedb"),
            ("-year", "eacdb"),
            ("plays", "badec"),
            ("-plays", "ceadb"),
            ("length", "cdeab"),
            ("-length", "beadc"),
        ] {
            assert_eq!(shown(raw), expected, "{raw}");
        }
    }

    #[test]
    fn a_song_held_twice_keeps_both_its_places() {
        let twice = PlaylistDetail {
            entry: Some(["a", "b", "a"].map(|id| song(id, id, "", "", 0)).to_vec()),
            added_order: Some(["b", "a", "a"].map(String::from).to_vec()),
            ..Default::default()
        };
        let order = SongOrder::from_raw("added").unwrap();
        assert_eq!(order.places(&twice), [1, 0, 2]);
    }

    #[test]
    fn without_the_servers_dates_date_added_is_the_playlists_own_order() {
        let unknown = PlaylistDetail {
            added_order: None,
            ..playlist()
        };
        assert_eq!(SongOrder::from_raw("-added").unwrap().places(&unknown), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn an_order_reads_back_as_it_was_kept() {
        for by in SongSort::ALL {
            for reversed in [false, true] {
                let order = SongOrder { by, reversed };
                assert_eq!(SongOrder::from_raw(&order.raw()), Some(order));
            }
        }
        assert_eq!(SongOrder::from_raw("mood"), None);
    }
}
