//! Search over the whole library on this device: every song, album and artist from the
//! server's listing, matched word by word however it was typed -- the start of a word, a
//! letter or two wrong, words run together, a name in another script by its sound or by what
//! it means in English -- and ranked by how well it matched and how much it was played.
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
pub use text::{fold, latin, skeleton, stem};

/// The server's whole listing, as kept on disk between launches.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Listing {
    pub songs: Vec<Song>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub built_at: SwiftDate,
}

/// What names in other languages mean in English, by the id of the song, album or artist
/// they name: the server's words from its dictionaries (`/v1/search/aliases`).
pub type Meanings = HashMap<String, Vec<String>>;

/// How much a word found in a name's meaning counts, against 1 for its own name: a title that
/// says the word comes before one that means it.
const MEANING: f32 = 0.75;
/// What a name that means every word of the query gains: above a title that only starts with
/// the letters typed ("Warning" for "war"), below one that says the words.
const MEANS_IT_ALL: f32 = 0.8;

/// English words a query may hold that a meaning leaves out: one missing is no miss.
const OPTIONAL: &[&str] = &[
    "a", "an", "the", "of", "in", "into", "to", "on", "at", "by", "for", "from", "with", "and", "or", "is", "are",
    "be", "am", "was", "were", "it", "its", "this", "that", "my", "your", "his", "her", "our", "their", "me", "you",
    "i", "im", "we", "they", "so", "but", "not", "no", "what", "when", "have", "has", "had", "will", "would", "can",
    "do", "does", "did", "s", "t", "m", "d", "ll", "re", "ve",
];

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
    /// A meaning (`Meanings`), whose words are matched as typed or by their start only: a word
    /// a letter off is another word, not a slip.
    meaning: bool,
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
    fn new(text: &str, meaning: bool, words: &mut Words) -> Name {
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
            meaning,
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
    /// What the item's name means (`Meanings`), not a name of it.
    meaning: bool,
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
    fn name(&mut self, text: &str, meaning: bool) -> u32 {
        let key = format!("{}{text}", if meaning { "\u{1}" } else { "" });
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names.push(Name::new(text, meaning, &mut self.words));
        self.ids.insert(key, id);
        id
    }

    fn field(&mut self, text: Option<&str>, weight: f32) -> Field {
        let names = text
            .filter(|t| !t.trim().is_empty())
            .map(|t| self.name(t, false))
            .into_iter()
            .collect();
        Field {
            names,
            weight,
            meaning: false,
        }
    }

    fn meaning(&mut self, item: &str, meanings: &Meanings) -> Field {
        let names = meanings
            .get(item)
            .into_iter()
            .flatten()
            .filter(|m| !m.trim().is_empty())
            .map(|m| self.name(m, true))
            .collect();
        Field {
            names,
            weight: MEANING,
            meaning: true,
        }
    }
}

fn words_in(text: &str) -> usize {
    fold(text).split(' ').filter(|w| !w.is_empty()).count().max(1)
}

fn key(name: &str, artist: Option<&str>) -> String {
    format!("{}\u{1f}{}", fold(name), fold(artist.unwrap_or("")))
}

impl LibrarySearch {
    pub fn new(listing: Listing, meanings: &Meanings, plays: &dyn Plays) -> LibrarySearch {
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
                        b.meaning(&song.id, meanings),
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
                    others: vec![b.field(album.artist.as_deref(), 0.8), b.meaning(&album.id, meanings)],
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
                    others: vec![b.meaning(&artist.id, meanings)],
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
    /// A small English word a name may well not hold (`OPTIONAL`).
    optional: bool,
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
                let mut forms = vec![w.to_string(), stem(w)];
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
                    optional: OPTIONAL.contains(&w),
                }
            })
            .collect();
        let skeleton_whole = latin_whole.split(' ').map(skeleton).collect::<Vec<_>>().join(" ");
        let mut words: Vec<QueryWord> = words;
        // A query of nothing but small words ("the who") means each of them.
        if words.iter().all(|w| w.optional) {
            for word in &mut words {
                word.optional = false;
            }
        }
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
    optional: Vec<bool>,
    /// Letters in each query word: a short one may be the start of a word still being typed.
    lengths: Vec<usize>,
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
                    .map(|(w, length)| best_form(word, w, *length, true))
                    .collect();
                let strict: Vec<f32> = index
                    .words
                    .text
                    .iter()
                    .zip(&index.words.lengths)
                    .map(|(w, length)| best_form(word, w, *length, false))
                    .collect();
                let without_spaces = word.folded.chars().any(is_written_without_spaces);
                let typed_out = word.folded.chars().count() >= 4;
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
                        // A meaning is matched by words typed out: the first letters of one still
                        // being typed are the name's to match, not every meaning that starts so.
                        if n.meaning {
                            let found = n.words.iter().map(|w| strict[*w as usize]).fold(0.0, f32::max);
                            return if found >= 0.99 || typed_out { found } else { 0.0 };
                        }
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
        Matches {
            words,
            optional: query.words.iter().map(|w| w.optional).collect(),
            lengths: query.words.iter().map(|w| w.folded.chars().count()).collect(),
            whole,
        }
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

/// The best any form of a query word does against a word of the library.
fn best_form(word: &QueryWord, against: &str, length: usize, slips: bool) -> f32 {
    word.forms
        .iter()
        .map(|f| word_match(f, against, length, slips))
        .fold(0.0, f32::max)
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

/// How well an item matches, or None when too few words of the query are found in it: every
/// word, but for the small ones (`OPTIONAL`), which count when found and are no miss when not,
/// and in a query of three other words or more one in three, as a translation typed from
/// memory says it its own way.
fn score(entry: &Entry, matches: &Matches) -> Option<f32> {
    let mut total = 0.0;
    let mut in_primary = 0;
    let mut wanted = 0;
    let mut content = 0;
    let mut missed = 0;
    let mut meant = 0;
    for word in 0..matches.words.len() {
        let primary = matches.field(word, &entry.primary);
        let (other, in_meaning) = entry
            .others
            .iter()
            .map(|f| (matches.field(word, f), f.meaning))
            .fold((0.0, false), |best, next| if next.0 > best.0 { next } else { best });
        let found = primary.max(other);
        if matches.optional[word] && found == 0.0 {
            continue;
        }
        if primary > 0.0 {
            in_primary += 1;
        }
        wanted += 1;
        if !matches.optional[word] {
            content += 1;
            if found == 0.0 {
                missed += 1;
            }
        }
        // Meant whole: the meaning holds the word as typed, or, typed out to five letters or
        // more, the word without its ending ("loving", "love"), not the start of a word.
        let strength = other / MEANING;
        if in_meaning && other > primary && (strength >= 0.99 || (strength >= 0.84 && matches.lengths[word] >= 5)) {
            meant += 1;
        }
        total += found;
    }
    let allowed = if content >= 3 { content / 3 } else { 0 };
    if wanted == 0 || missed > allowed {
        return None;
    }
    let found = (wanted - missed) as f32 / wanted as f32;
    let mut score = total / wanted as f32 * found;
    if meant == content && in_primary == 0 {
        score += MEANS_IT_ALL;
    }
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
