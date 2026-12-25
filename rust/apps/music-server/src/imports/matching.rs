use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;

use crate::names::{Aliases, fold, key, pattern, takes};
use crate::server_plays::genres;

const START: usize = 5;

static DECORATED: LazyLock<Regex> = LazyLock::new(|| pattern(r"[(\[]|\s-\s"));

#[derive(Debug, Clone)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    pub genre: Option<String>,
    pub duration: i64,
}

/// Every version under a title, not the first: one song can be in both music folders, on its album
/// and a compilation, and as a remix or a live take that `key` reads as the same title.
pub struct Library<'a> {
    aliases: &'a Aliases,
    titles: HashMap<String, Vec<Song>>,
}

fn starts_alike(one: &str, other: &str) -> bool {
    let start = |name: &str| name.chars().take(START).collect::<String>();
    one.starts_with(&start(other)) || other.starts_with(&start(one))
}

impl Library<'_> {
    pub fn read<'a>(library: &Connection, aliases: &'a Aliases) -> rusqlite::Result<Library<'a>> {
        let mut titles: HashMap<String, Vec<Song>> = HashMap::new();
        let mut statement = library.prepare(
            "select id, title, artist, album, album_id, album_artist_id, artist_id, duration, tags from media_file",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let text = |at: usize| {
                row.get::<_, Option<String>>(at)
                    .map(|text| text.filter(|text| !text.is_empty()))
            };
            let title = text(1)?.unwrap_or_default();
            let slot = key(&title);
            if slot.is_empty() {
                continue;
            }
            titles.entry(slot).or_default().push(Song {
                id: row.get(0)?,
                title,
                artist: text(2)?.unwrap_or_default(),
                album: text(3)?,
                album_id: text(4)?,
                artist_id: text(5)?.or(text(6)?),
                duration: row.get::<_, Option<f64>>(7)?.unwrap_or(0.0) as i64,
                genre: genres(text(8)?.as_deref()).into_iter().next(),
            });
        }
        Ok(Library { aliases, titles })
    }

    /// Nothing when the library lacks the recording that was played: the play keeps the name it
    /// came with, rather than count as a remix or a live take of it.
    pub fn find(&self, artist: &str, title: &str, album: Option<&str>) -> Option<&Song> {
        let take = takes(title);
        let same: Vec<&Song> = self
            .titles
            .get(&key(title))?
            .iter()
            .filter(|song| takes(&song.title) == take)
            .collect();
        let wanted = self.aliases.who(artist);
        let album = album.filter(|album| !album.is_empty()).map(key);
        let on_album = |song: &Song| album.is_some() && album == Some(key(song.album.as_deref().unwrap_or("")));
        let only =
            |test: &dyn Fn(&Song) -> bool| -> Vec<&Song> { same.iter().copied().filter(|song| test(song)).collect() };
        let mut found = only(&|song| self.aliases.who(&song.artist) == wanted);
        if found.is_empty() && album.as_ref().is_some_and(|album| !album.is_empty()) {
            found = only(&on_album);
        }
        if found.is_empty() && !wanted.is_empty() {
            let near = only(&|song| starts_alike(&self.aliases.who(&song.artist), &wanted));
            let artists: BTreeSet<String> = near.iter().map(|song| self.aliases.who(&song.artist)).collect();
            if artists.len() == 1 {
                found = near;
            }
        }
        let as_written = fold(title).trim().to_string();
        found.into_iter().min_by_key(|song| {
            std::cmp::Reverse((
                on_album(song),
                fold(&song.title).trim() == as_written,
                !DECORATED.is_match(&song.title),
            ))
        })
    }
}
