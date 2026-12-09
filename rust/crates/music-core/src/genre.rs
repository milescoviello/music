//! `NameOrder` and `MainGenre`: how a name is filed A–Z, and which of a song's genres
//! says the most about it.

use std::collections::HashSet;

use crate::models::{Album, NamedItem, Song};

/// A–Z as a reader files a name: case, accents, leading punctuation and a leading "The",
/// "A" or "An" set aside. The server sorts albums by the name as typed, so a title in
/// quotes came before every letter, and one starting "The" sat under T.
pub struct NameOrder;

impl NameOrder {
    /// Case-, accent- and width-folded, leading punctuation dropped, leading article set
    /// aside: Swift's `folding([.caseInsensitive, .diacriticInsensitive, .widthInsensitive])`
    /// is NFKD + strip marks + lowercase.
    pub fn key(name: &str) -> String {
        use unicode_normalization::UnicodeNormalization;
        let folded: String = name
            .nfkd()
            .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .collect();
        let mut folded: Vec<char> = folded
            .chars()
            .skip_while(|c| !c.is_alphabetic() && !c.is_numeric())
            .collect();
        for article in ["the ", "a ", "an "] {
            let head: String = folded.iter().take(article.chars().count()).collect();
            if head == article {
                let rest: Vec<char> = folded[article.chars().count()..]
                    .iter()
                    .skip_while(|c| !c.is_alphabetic() && !c.is_numeric())
                    .copied()
                    .collect();
                if !rest.is_empty() {
                    folded = rest;
                }
                break;
            }
        }
        folded.into_iter().collect()
    }

    /// The letter it is filed under, or "#" for a digit or a script with no A–Z.
    pub fn letter(name: &str) -> String {
        match Self::key(name).chars().next() {
            Some(c) if c.is_ascii_lowercase() || c.is_ascii_uppercase() => c.to_uppercase().to_string(),
            _ => "#".into(),
        }
    }

    /// In that order, numbers by their value ("2" before "10"); the same name by artist.
    pub fn sorted(albums: &[Album]) -> Vec<Album> {
        let mut keyed: Vec<(Album, String, String)> = albums
            .iter()
            .map(|album| {
                let key = Self::key(&album.name);
                let artist = Self::key(album.artist.as_deref().unwrap_or(""));
                (album.clone(), key, artist)
            })
            .collect();
        keyed.sort_by(|a, b| {
            // "#" first, as the rail has it: a letter-less key sorts before the letters.
            let a_letter = Self::letter(&a.0.name) != "#";
            let b_letter = Self::letter(&b.0.name) != "#";
            if a_letter != b_letter {
                return if a_letter {
                    core::cmp::Ordering::Greater
                } else {
                    core::cmp::Ordering::Less
                };
            }
            let order = standard_compare(&a.1, &b.1);
            if order != core::cmp::Ordering::Equal {
                return order;
            }
            standard_compare(&a.2, &b.2)
        });
        keyed.into_iter().map(|(album, _, _)| album).collect()
    }
}

/// A comparison that reads numbers by their value, as `localizedStandardCompare` does:
/// "2 Rooms" before "10 Rooms".
pub fn standard_compare(a: &str, b: &str) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let left: Vec<char> = a.chars().collect();
    let right: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    while i < left.len() || j < right.len() {
        let l = left.get(i).copied();
        let r = right.get(j).copied();
        match (l, r) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(l), Some(r)) => {
                if l.is_ascii_digit() && r.is_ascii_digit() {
                    // Whole runs of digits, compared as numbers.
                    let (l_num, i2) = digit_run(&left, i);
                    let (r_num, j2) = digit_run(&right, j);
                    let l_val: i128 = l_num.parse().unwrap_or(0);
                    let r_val: i128 = r_num.parse().unwrap_or(0);
                    match l_val.cmp(&r_val) {
                        Ordering::Equal => {
                            i = i2;
                            j = j2;
                            continue;
                        }
                        other => return other,
                    }
                }
                match collation_key(l).cmp(&collation_key(r)) {
                    Ordering::Equal => {
                        i += 1;
                        j += 1;
                    }
                    other => return other,
                }
            }
        }
    }
    Ordering::Equal
}

/// Where a character files, as ICU's root collation (Foundation's `localizedStandardCompare`)
/// files it at its first level: spaces and punctuation, then symbols (emoji among them),
/// then digits, then letters -- a letter with its base letter, "É" with "e", case aside.
/// (Comparing raw codes put "❤️ Tracks" after "Zed" and "Élan" after "zebra".)
fn collation_key(c: char) -> (u8, u32) {
    use unicode_normalization::UnicodeNormalization;
    if c.is_whitespace() {
        return (0, c as u32);
    }
    if c.is_ascii_punctuation()
        || matches!(c, '\u{2018}'..='\u{201F}' | '\u{2010}'..='\u{2015}' | '\u{00A1}' | '\u{00BF}' | '\u{00AB}' | '\u{00BB}')
    {
        return (1, c as u32);
    }
    if c.is_numeric() {
        return (3, c.to_digit(10).unwrap_or(c as u32));
    }
    if c.is_alphabetic() {
        let base = c
            .to_lowercase()
            .collect::<String>()
            .nfd()
            .find(|d| !unicode_normalization::char::is_combining_mark(*d))
            .unwrap_or(c);
        return (4, base as u32);
    }
    if unicode_normalization::char::is_combining_mark(c) || c == '\u{FE0F}' || c == '\u{200D}' {
        return (0, 0);
    }
    (2, c as u32)
}

/// The run of digits at `start`, and the index past it.
fn digit_run(chars: &[char], start: usize) -> (String, usize) {
    let mut num = String::new();
    let mut index = start;
    while index < chars.len() && chars[index].is_ascii_digit() {
        num.push(chars[index]);
        index += 1;
    }
    (num, index)
}

/// Which of a song's genres says the most about it.
///
/// Tags list several genres, and the first is often an umbrella one: "Rock", or "Pop"
/// that the server split out of "Pop/Rock". The genre that describes it is the first one
/// no other listed genre narrows down: in "Rock, Hard Rock, Grunge", "Hard Rock" covers
/// "Rock", so "Hard Rock" wins.
pub struct MainGenre;

impl MainGenre {
    /// YouTube upload categories that downloaders write into the genre tag. They describe
    /// the video, not the music.
    pub const NOT_GENRES: [&'static str; 15] = [
        "music",
        "people & blogs",
        "film & animation",
        "entertainment",
        "gaming",
        "comedy",
        "education",
        "howto & style",
        "news & politics",
        "nonprofits & activism",
        "science & technology",
        "sports",
        "travel & events",
        "autos & vehicles",
        "pets & animals",
    ];

    /// The real genres in the order the tags gave them: blanks, bare ID3 genre numbers,
    /// video categories and case-only repeats dropped.
    pub fn usable(names: &[String]) -> Vec<String> {
        let mut seen = HashSet::new();
        names
            .iter()
            .filter_map(|raw| {
                let name = raw.replace('\u{00A0}', " ").trim().to_string();
                let key = name.to_lowercase();
                if name.is_empty()
                    || Self::NOT_GENRES.contains(&key.as_str())
                    || name.chars().all(|c| c.is_numeric())
                    || !seen.insert(key)
                {
                    return None;
                }
                Some(name)
            })
            .collect()
    }

    pub fn pick(names: &[String]) -> Option<String> {
        let genres = Self::usable(names);
        let words: Vec<HashSet<String>> = genres.iter().map(|g| Self::words(g)).collect();
        for (index, own) in words.iter().enumerate() {
            let narrowed = words
                .iter()
                .enumerate()
                .any(|(other, other_words)| other != index && is_strict_subset(own, other_words));
            if !narrowed {
                return Some(genres[index].clone());
            }
        }
        genres.first().cloned()
    }

    /// "Synth-Pop" and "synth pop" are the same words; "Pop" is one of them.
    pub fn words(name: &str) -> HashSet<String> {
        name.to_lowercase()
            .split([' ', '-', '/'])
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    }

    /// Whether `genre` is any of the item's genres, not only the first.
    pub fn contains(genres: Option<&[NamedItem]>, first: Option<&str>, genre: &str) -> bool {
        Self::usable(&Self::names(genres, first))
            .iter()
            .any(|g| g.eq_ignore_ascii_case(genre))
    }

    /// The OpenSubsonic list when the server sent one, else the single `genre`.
    pub fn names(genres: Option<&[NamedItem]>, first: Option<&str>) -> Vec<String> {
        match genres {
            Some(list) if !list.is_empty() => list.iter().map(|g| g.name.clone()).collect(),
            _ => first.map(String::from).into_iter().collect(),
        }
    }
}

fn is_strict_subset(own: &HashSet<String>, other: &HashSet<String>) -> bool {
    own.len() < other.len() && own.is_subset(other)
}

/// The genre that describes this song, for stats, history and mixes.
pub fn song_main_genre(song: &Song) -> Option<String> {
    MainGenre::pick(&MainGenre::names(song.genres.as_deref(), song.genre.as_deref()))
}

pub fn song_has_genre(song: &Song, name: &str) -> bool {
    MainGenre::contains(song.genres.as_deref(), song.genre.as_deref(), name)
}

/// The genre that describes this album.
pub fn album_main_genre(album: &Album) -> Option<String> {
    MainGenre::pick(&MainGenre::names(album.genres.as_deref(), album.genre.as_deref()))
}

pub fn album_has_genre(album: &Album, name: &str) -> bool {
    MainGenre::contains(album.genres.as_deref(), album.genre.as_deref(), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_and_articles_are_set_aside() {
        assert_eq!(NameOrder::key("\u{201C}The Quiet Hours\u{201D}"), "quiet hours\u{201D}");
        assert_eq!(NameOrder::letter("\u{201C}The Quiet Hours\u{201D}"), "Q");
        assert_eq!(NameOrder::letter("An Iron Meadow"), "I");
        assert_eq!(NameOrder::letter("Élan"), "E");
        assert_eq!(NameOrder::letter("1999"), "#");
        assert_eq!(NameOrder::letter("The"), "T");
        use core::cmp::Ordering::*;
        assert_eq!(
            standard_compare("\u{2764}\u{FE0F} Tracks", "All Music"),
            Less,
            "symbols before letters, as ICU"
        );
        assert_eq!(
            standard_compare("Élan", "Zebra"),
            Less,
            "accents file with their letter"
        );
        assert_eq!(standard_compare("Mid 2", "Mid 10"), Less);
        assert_eq!(standard_compare("abc", "ABD"), Less);
    }

    #[test]
    fn albums_sort_as_they_are_filed() {
        let names = [
            "Zephyr",
            "\u{201C}The Quiet Hours\u{201D}",
            "10 Rooms",
            "A Harbor",
            "2 Rooms",
            "Paper Gulls",
        ];
        let albums: Vec<Album> = names
            .iter()
            .enumerate()
            .map(|(index, name)| Album {
                id: index.to_string(),
                name: name.to_string(),
                ..Default::default()
            })
            .collect();
        let sorted = NameOrder::sorted(&albums);
        let sorted_names: Vec<&str> = sorted.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            sorted_names,
            [
                "2 Rooms",
                "10 Rooms",
                "A Harbor",
                "Paper Gulls",
                "\u{201C}The Quiet Hours\u{201D}",
                "Zephyr"
            ]
        );
    }

    #[test]
    fn an_umbrella_genre_gives_way_to_a_narrower_one() {
        assert_eq!(
            MainGenre::pick(
                &[
                    "Pop",
                    "Rock",
                    "Alternative Metal",
                    "Alternative Pop",
                    "Indie Rock",
                    "Grunge"
                ]
                .map(String::from)
            ),
            Some("Alternative Metal".into())
        );
        assert_eq!(
            MainGenre::pick(&["Rock", "Hard Rock", "Grunge"].map(String::from)),
            Some("Hard Rock".into())
        );
        assert_eq!(
            MainGenre::pick(&["Pop", "Synth-Pop"].map(String::from)),
            Some("Synth-Pop".into())
        );
    }

    #[test]
    fn a_first_genre_nothing_narrows_stays() {
        assert_eq!(
            MainGenre::pick(&["Grunge", "Alternative Rock", "Rock"].map(String::from)),
            Some("Grunge".into())
        );
        assert_eq!(
            MainGenre::pick(&["J-Pop", "Pop"].map(String::from)),
            Some("J-Pop".into())
        );
        assert_eq!(MainGenre::pick(&["Shoegaze".to_string()]), Some("Shoegaze".into()));
    }

    #[test]
    fn video_categories_and_numbers_are_not_genres() {
        assert_eq!(MainGenre::pick(&["Music".to_string()]), None);
        assert_eq!(
            MainGenre::pick(&["Music", "Dream Pop"].map(String::from)),
            Some("Dream Pop".into())
        );
        assert_eq!(
            MainGenre::usable(&["Beat", "0", "13", "Rock"].map(String::from)),
            ["Beat", "Rock"]
        );
        assert_eq!(
            MainGenre::usable(&["Hip\u{00A0}Hop", "hip hop", ""].map(String::from)),
            ["Hip Hop"]
        );
    }

    #[test]
    fn a_song_without_the_list_falls_back_to_its_genre() {
        let json = serde_json::json!({"id": "s1", "title": "Low Tide", "genre": "Dream Pop"});
        let song: Song = serde_json::from_value(json).unwrap();
        assert_eq!(song_main_genre(&song).as_deref(), Some("Dream Pop"));
        assert!(song_has_genre(&song, "dream pop"));
    }

    #[test]
    fn an_album_matches_any_of_its_genres() {
        let json = serde_json::json!({"id": "a1", "name": "Glass Harbor", "genre": "Rock", "genres": [{"name": "Rock"}, {"name": "Indie Rock"}]});
        let album: Album = serde_json::from_value(json).unwrap();
        assert!(album_has_genre(&album, "Indie Rock"));
        assert_eq!(album_main_genre(&album).as_deref(), Some("Indie Rock"));
        assert!(!album_has_genre(&album, "Pop"));
    }
}
