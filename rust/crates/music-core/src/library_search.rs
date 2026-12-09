//! Search over the whole library on this device: every song, album and artist from the
//! server's listing, matched word by word however it was typed -- the start of a word, a
//! letter or two wrong, words run together, a name in another script by its sound -- and
//! ranked by how well it matched and how much it was played.
//!
//! The server's `search3` matches each word against the start of a word in a name, exactly,
//! in its own order: a misspelt word finds nothing, a name in another script is never found
//! by its sound, and the song played most is no likelier to come first than any other.

mod text;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::download_catalog::SwiftDate;
use crate::models::{Album, Artist, SearchResult3, Song};
use crate::search::TopResult;
use text::{Typed, is_written_without_spaces, word_match};
pub use text::{fold, latin, skeleton};

/// The server's whole listing, as kept on disk between launches.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Listing {
    pub songs: Vec<Song>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub built_at: SwiftDate,
}

/// How often each was played, for the ranking.
pub trait Plays {
    fn song(&self, song: &Song) -> u32;
    fn album(&self, album: &Album) -> u32;
    fn artist(&self, name: &str) -> u32;
}

/// How many of each a search returns, as the server's `search3` was asked for.
pub const LIMITS: (usize, usize, usize) = (8, 12, 30);

/// Every word of every name, once: a word in a thousand names is compared with what was
/// typed once a search, not a thousand times.
#[derive(Default)]
struct Words {
    text: Vec<String>,
    lengths: Vec<usize>,
    ids: HashMap<String, u32>,
}

impl Words {
    fn id(&mut self, word: &str) -> u32 {
        if let Some(id) = self.ids.get(word) {
            return *id;
        }
        let id = self.text.len() as u32;
        self.text.push(word.to_string());
        self.lengths.push(word.chars().count());
        self.ids.insert(word.to_string(), id);
        id
    }
}

/// One name of an item, in the forms it is compared in.
struct Name {
    /// Its words folded (`fold`), in Latin letters (`latin`) and simplified (`skeleton`).
    words: Vec<u32>,
    /// The whole name folded, in Latin letters and simplified, for the name typed whole.
    whole: String,
    latin_whole: String,
    skeleton_whole: String,
    /// Folded with no spaces, for words run together and scripts written without them.
    joined: String,
}

impl Name {
    fn new(text: &str, words: &mut Words) -> Name {
        let whole = fold(text);
        let latin_whole = latin(&whole);
        let mut ids = Vec::new();
        let mut add = |w: &str, ids: &mut Vec<u32>| {
            let id = words.id(w);
            if !ids.contains(&id) {
                ids.push(id);
            }
        };
        for w in whole.split(' ').filter(|w| !w.is_empty()) {
            add(w, &mut ids);
        }
        let mut skeletons = Vec::new();
        for w in latin_whole.split(' ').filter(|w| !w.is_empty()) {
            add(w, &mut ids);
            let s = skeleton(w);
            add(&s, &mut ids);
            skeletons.push(s);
        }
        Name {
            words: ids,
            joined: whole.replace(' ', ""),
            skeleton_whole: skeletons.join(" "),
            whole,
            latin_whole,
        }
    }
}

/// A field of an item: its name, if it has one, and how much a word found there counts.
struct Field {
    names: Vec<u32>,
    weight: f32,
}

struct Entry {
    /// The item's own name: a song's title, an album's or an artist's name.
    primary: Field,
    others: Vec<Field>,
    /// Words in the item's own name, for preferring a name that is little but the query.
    length: usize,
    plays: u32,
    /// Copies of one recording or one album in two library folders are one result.
    key: String,
}

/// The index: built once from a listing, searched on every keystroke.
pub struct LibrarySearch {
    words: Words,
    names: Vec<Name>,
    songs: Vec<(Song, Entry)>,
    albums: Vec<(Album, Entry)>,
    artists: Vec<(Artist, Entry)>,
    pub built_at: SwiftDate,
}

/// What a search found: the lists, ranked, and the one thing it most probably meant.
pub struct Found {
    pub results: SearchResult3,
    pub top: Option<TopResult>,
}

/// Builds the names once each.
struct Builder {
    words: Words,
    names: Vec<Name>,
    ids: HashMap<String, u32>,
}

impl Builder {
    fn name(&mut self, text: &str) -> u32 {
        if let Some(id) = self.ids.get(text) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names.push(Name::new(text, &mut self.words));
        self.ids.insert(text.to_string(), id);
        id
    }

    fn field(&mut self, text: Option<&str>, weight: f32) -> Field {
        let names = text
            .filter(|t| !t.trim().is_empty())
            .map(|t| self.name(t))
            .into_iter()
            .collect();
        Field { names, weight }
    }
}

fn words_in(text: &str) -> usize {
    fold(text).split(' ').filter(|w| !w.is_empty()).count().max(1)
}

fn key(name: &str, artist: Option<&str>) -> String {
    format!("{}\u{1f}{}", fold(name), fold(artist.unwrap_or("")))
}

impl LibrarySearch {
    pub fn new(listing: Listing, plays: &dyn Plays) -> LibrarySearch {
        let mut b = Builder {
            words: Words::default(),
            names: Vec::new(),
            ids: HashMap::new(),
        };
        let songs = listing
            .songs
            .into_iter()
            .map(|song| {
                let entry = Entry {
                    primary: b.field(Some(&song.title), 1.0),
                    others: vec![
                        b.field(song.artist.as_deref(), 0.8),
                        b.field(song.album.as_deref(), 0.6),
                    ],
                    length: words_in(&song.title),
                    plays: plays.song(&song),
                    key: key(&song.title, song.artist.as_deref()),
                };
                (song, entry)
            })
            .collect();
        let albums = listing
            .albums
            .into_iter()
            .map(|album| {
                let entry = Entry {
                    primary: b.field(Some(&album.name), 1.0),
                    others: vec![b.field(album.artist.as_deref(), 0.8)],
                    length: words_in(&album.name),
                    plays: plays.album(&album),
                    key: key(&album.name, album.artist.as_deref()),
                };
                (album, entry)
            })
            .collect();
        let artists = listing
            .artists
            .into_iter()
            .map(|artist| {
                let entry = Entry {
                    primary: b.field(Some(&artist.name), 1.0),
                    others: Vec::new(),
                    length: words_in(&artist.name),
                    plays: plays.artist(&artist.name),
                    key: fold(&artist.name),
                };
                (artist, entry)
            })
            .collect();
        LibrarySearch {
            words: b.words,
            names: b.names,
            songs,
            albums,
            artists,
            built_at: listing.built_at,
        }
    }

    /// Reads every item's plays again, for a ranking that follows what was played since.
    pub fn rank_again(&mut self, plays: &dyn Plays) {
        for (song, entry) in &mut self.songs {
            entry.plays = plays.song(song);
        }
        for (album, entry) in &mut self.albums {
            entry.plays = plays.album(album);
        }
        for (artist, entry) in &mut self.artists {
            entry.plays = plays.artist(&artist.name);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty() && self.albums.is_empty() && self.artists.is_empty()
    }

    pub fn search(&self, text: &str) -> Found {
        let query = Query::new(text);
        let matches = Matches::new(self, &query);
        let (artist_limit, album_limit, song_limit) = LIMITS;
        let artists = best(&self.artists, &matches, artist_limit);
        let albums = best(&self.albums, &matches, album_limit);
        let songs = best(&self.songs, &matches, song_limit);
        // An artist beats an album beats a song at the same strength: typing a band's name
        // means the band before its album of that name or its song.
        let top = [
            artists.first().map(|(a, s)| (s + 0.15, TopResult::Artist(a.clone()))),
            albums.first().map(|(a, s)| (s + 0.05, TopResult::Album(a.clone()))),
            songs.first().map(|(a, s)| (*s, TopResult::Song(a.clone()))),
        ]
        .into_iter()
        .flatten()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, top)| top);
        Found {
            results: SearchResult3 {
                artist: Some(artists.into_iter().map(|(a, _)| a).collect()),
                album: Some(albums.into_iter().map(|(a, _)| a).collect()),
                song: Some(songs.into_iter().map(|(a, _)| a).collect()),
            },
            top,
        }
    }
}

/// A word of the query, in each form it is compared in.
struct QueryWord {
    folded: String,
    forms: Vec<Typed>,
}

struct Query {
    whole: String,
    latin_whole: String,
    skeleton_whole: String,
    words: Vec<QueryWord>,
}

impl Query {
    fn new(text: &str) -> Query {
        let whole = fold(text);
        let latin_whole = latin(&whole);
        let words = whole
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut forms = vec![w.to_string()];
                let spelt = latin(w);
                // A word in a script without spaces may be several in Latin letters: it is
                // looked for in the folded names instead (`is_written_without_spaces`).
                if !spelt.contains(' ') {
                    forms.push(skeleton(&spelt));
                    forms.push(spelt);
                }
                forms.sort();
                forms.dedup();
                QueryWord {
                    folded: w.to_string(),
                    forms: forms.into_iter().filter(|f| !f.is_empty()).map(Typed::new).collect(),
                }
            })
            .collect();
        let skeleton_whole = latin_whole.split(' ').map(skeleton).collect::<Vec<_>>().join(" ");
        Query {
            whole,
            latin_whole,
            skeleton_whole,
            words,
        }
    }
}

/// How each name matches each word of one query, and the whole query: worked out once per
/// name, before the items that share them are scored.
struct Matches {
    words: Vec<Vec<f32>>,
    whole: Vec<f32>,
}

impl Matches {
    fn new(index: &LibrarySearch, query: &Query) -> Matches {
        let words = query
            .words
            .iter()
            .map(|word| {
                let by_word: Vec<f32> = index
                    .words
                    .text
                    .iter()
                    .zip(&index.words.lengths)
                    .map(|(w, length)| word.forms.iter().map(|f| word_match(f, w, *length)).fold(0.0, f32::max))
                    .collect();
                let without_spaces = word.folded.chars().any(is_written_without_spaces);
                // Words run together, in any form typed: "nightowl" for "Night Owl", and kana
                // typed for a title filed in Latin letters, which spell out as one word.
                let run_together: Vec<&str> = word
                    .forms
                    .iter()
                    .map(|f| f.text.as_str())
                    .filter(|f| f.chars().count() >= 4)
                    .collect();
                index
                    .names
                    .iter()
                    .map(|n| {
                        let mut found = n.words.iter().map(|w| by_word[*w as usize]).fold(0.0, f32::max);
                        if found < 0.95 && without_spaces && n.whole.contains(&word.folded) {
                            found = 0.95;
                        }
                        if found < 0.6 && run_together.iter().any(|f| n.joined.contains(f)) {
                            found = 0.6;
                        }
                        found
                    })
                    .collect()
            })
            .collect();
        // The whole name typed, or its start: what was meant, ahead of names that only hold
        // the same words.
        let whole = index
            .names
            .iter()
            .map(|n| {
                let pairs = [
                    (&n.whole, &query.whole),
                    (&n.latin_whole, &query.latin_whole),
                    (&n.skeleton_whole, &query.skeleton_whole),
                ];
                if query.whole.is_empty() {
                    0.0
                } else if pairs.iter().any(|(name, typed)| name == typed) {
                    1.0
                } else if pairs.iter().any(|(name, typed)| name.starts_with(typed.as_str())) {
                    0.5
                } else {
                    0.0
                }
            })
            .collect();
        Matches { words, whole }
    }

    fn field(&self, word: usize, field: &Field) -> f32 {
        field
            .names
            .iter()
            .map(|n| self.words[word][*n as usize])
            .fold(0.0, f32::max)
            * field.weight
    }
}

/// The items that match every word, best first, one of each recording or album.
fn best<T: Clone>(items: &[(T, Entry)], matches: &Matches, limit: usize) -> Vec<(T, f32)> {
    if matches.words.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, f32)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, (_, entry))| score(entry, matches).map(|s| (i, s)))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut seen = HashSet::new();
    scored
        .into_iter()
        .filter(|(i, _)| seen.insert(items[*i].1.key.as_str()))
        .take(limit)
        .map(|(i, s)| (items[i].0.clone(), s))
        .collect()
}

/// How well an item matches, or None when a word of the query is found nowhere in it.
fn score(entry: &Entry, matches: &Matches) -> Option<f32> {
    let mut total = 0.0;
    let mut in_primary = 0;
    for word in 0..matches.words.len() {
        let primary = matches.field(word, &entry.primary);
        if primary > 0.0 {
            in_primary += 1;
        }
        let other = entry.others.iter().map(|f| matches.field(word, f)).fold(0.0, f32::max);
        let found = primary.max(other);
        if found == 0.0 {
            return None;
        }
        total += found;
    }
    let mut score = total / matches.words.len() as f32;
    score += entry
        .primary
        .names
        .iter()
        .map(|n| matches.whole[*n as usize])
        .fold(0.0, f32::max);
    // Of two names holding the words, the one that is little else: "Low Tide" before
    // "Low Tide (Night Version)".
    score += 0.3 * (in_primary as f32 / entry.length as f32).min(1.0);
    Some(score + 0.25 * (1.0 + entry.plays as f32).ln())
}

#[cfg(test)]
mod tests;
