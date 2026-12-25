use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, Row};
use serde::Serialize;

use crate::lyrics::normalised;

const LOSSLESS: [&str; 9] = ["flac", "alac", "wav", "aiff", "aif", "ape", "wv", "dsf", "dff"];

#[derive(Debug, Clone, Copy, Default, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
struct Quality {
    lossless: bool,
    bit_depth: i64,
    sample_rate: i64,
    bit_rate: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Copy {
    album_id: String,
    name: String,
    artist: String,
    library_id: i64,
    library: String,
    tracks: i64,
    size: i64,
    plays: i64,
    year: Option<i64>,
    folder: String,
    format: String,
    #[serde(flatten)]
    best: Quality,
    #[serde(skip)]
    formats: BTreeSet<String>,
}

#[derive(Debug, Serialize)]
pub struct Album {
    name: String,
    artist: String,
    alike: bool,
    copies: Vec<Copy>,
}

fn format(codec: &str, suffix: &str, quality: Quality) -> (String, bool) {
    let name = [codec, suffix, "?"]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    let name = name.to_lowercase();
    let name = if name == "mp4a" && suffix == "m4a" {
        "aac"
    } else {
        &name
    };
    let is_lossless = LOSSLESS.contains(&name)
        || ["flac", "wav", "aiff"].contains(&suffix)
        || (suffix == "m4a" && name.contains("alac"));
    let known = |number: i64, text: String| if number == 0 { "?".into() } else { text };
    let name = name.to_uppercase();
    let label = if is_lossless {
        let depth = known(quality.bit_depth, quality.bit_depth.to_string());
        let rate = known(quality.sample_rate, (quality.sample_rate as f64 / 1000.0).to_string());
        format!("{name} {depth}/{rate}")
    } else {
        format!("{name} {}", known(quality.bit_rate, quality.bit_rate.to_string()))
    };
    (label, is_lossless)
}

fn add_track(albums: &mut Vec<Copy>, places: &mut HashMap<String, usize>, row: &Row) -> rusqlite::Result<()> {
    let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
    let id = text(0)?;
    let place = *places.entry(id.clone()).or_insert(albums.len());
    if place == albums.len() {
        let path = text(12)?;
        albums.push(Copy {
            album_id: id,
            name: text(1)?,
            artist: text(2)?,
            library_id: row.get(3)?,
            library: text(4)?,
            tracks: 0,
            size: 0,
            plays: 0,
            year: Some(row.get(11)?).filter(|year| *year != 0),
            folder: path.rsplit_once('/').map_or("", |(folder, _)| folder).to_string(),
            format: String::new(),
            best: Quality::default(),
            formats: BTreeSet::new(),
        });
    }
    let mut quality = Quality {
        lossless: false,
        bit_depth: row.get(7)?,
        sample_rate: row.get(8)?,
        bit_rate: row.get(9)?,
    };
    let (label, is_lossless) = format(&text(6)?, &text(5)?.to_lowercase(), quality);
    quality.lossless = is_lossless;
    let album = &mut albums[place];
    album.tracks += 1;
    album.size += row.get::<_, i64>(10)?;
    album.plays += row.get::<_, i64>(13)?;
    album.formats.insert(label);
    if quality > album.best {
        album.best = quality;
    }
    Ok(())
}

fn albums(library: &Connection) -> rusqlite::Result<Vec<Copy>> {
    let (mut albums, mut places) = (Vec::new(), HashMap::new());
    let mut statement = library.prepare(
        "select mf.album_id, mf.album, coalesce(nullif(mf.album_artist, ''), mf.artist), mf.library_id, l.name,
                mf.suffix, coalesce(mf.codec, ''), coalesce(mf.bit_depth, 0), coalesce(mf.sample_rate, 0),
                coalesce(mf.bit_rate, 0), coalesce(mf.size, 0), coalesce(mf.year, 0), mf.path,
                coalesce((select sum(play_count) from annotation a
                          where a.item_id = mf.id and a.item_type = 'media_file'), 0)
         from media_file mf join library l on l.id = mf.library_id
         where mf.missing = 0",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        add_track(&mut albums, &mut places, row)?;
    }
    for album in &mut albums {
        album.format = album.formats.iter().cloned().collect::<Vec<_>>().join(" + ");
    }
    Ok(albums)
}

pub fn find(library: &Connection) -> rusqlite::Result<Vec<Album>> {
    let mut groups: HashMap<(String, String), Vec<Copy>> = HashMap::new();
    for album in albums(library)?.into_iter().filter(|album| !album.name.is_empty()) {
        let slot = (normalised(&album.artist), normalised(&album.name));
        groups.entry(slot).or_default().push(album);
    }
    let mut groups: Vec<_> = groups
        .into_iter()
        .filter(|(_, copies)| copies.iter().any(|copy| copy.library_id != copies[0].library_id))
        .collect();
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(groups.into_iter().map(|(_, copies)| weakest_first(copies)).collect())
}

fn weakest_first(mut copies: Vec<Copy>) -> Album {
    copies.sort_by_key(|copy| {
        let best = copy.best;
        (
            best.lossless,
            best.bit_depth,
            best.sample_rate,
            copy.tracks,
            best.bit_rate,
            copy.plays,
        )
    });
    let shown = |copy: &Copy| {
        (
            copy.best.lossless,
            copy.best.bit_depth,
            copy.best.sample_rate,
            copy.tracks,
        )
    };
    let alike = copies.iter().all(|copy| shown(copy) == shown(&copies[0]));
    let strongest = &copies[copies.len() - 1];
    Album {
        name: strongest.name.clone(),
        artist: strongest.artist.clone(),
        alike,
        copies,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_in_both_folders_is_shown_weakest_copy_first() {
        let library = Connection::open_in_memory().unwrap();
        library
            .execute_batch(
                "create table library (id integer, name text);
                create table annotation (item_id text, item_type text, play_count integer);
                create table media_file (id text, album_id text, album text, album_artist text, artist text,
                    library_id integer, suffix text, codec text, bit_depth integer, sample_rate integer, bit_rate integer,
                    size integer, year integer, path text, missing integer);
                insert into library values (1, 'One'), (2, 'Two');
                insert into annotation values ('a1', 'media_file', 3);
                insert into media_file values
                    ('a1', 'f', 'Low Tide', 'The Lanterns', 'x', 1, 'flac', '', 24, 44100, 900, 10, 2020, 'L/Low/1.flac', 0),
                    ('a2', 'f', 'Low Tide', 'The Lanterns', 'x', 1, 'flac', 'flac', 16, 44100, 800, 10, 2020, 'L/Low/2.flac', 0),
                    ('b1', 'm', 'low tide!', '', 'The Lanterns', 2, 'M4A', 'mp4a', 0, 44100, 256, 5, 0, '1.m4a', 0),
                    ('c1', 'o', 'Other', 'Band', 'Band', 1, 'mp3', 'mp3', 0, 44100, 320, 5, 0, 'o/1.mp3', 0),
                    ('c2', 'p', 'Other', 'Band', 'Band', 1, 'mp3', 'mp3', 0, 44100, 320, 5, 0, 'p/1.mp3', 0),
                    ('d1', 'q', 'Low Tide', 'The Lanterns', 'x', 2, 'flac', '', 24, 96000, 0, 5, 0, 'q/1.flac', 1);",
            )
            .unwrap();
        let albums = find(&library).unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!((albums[0].name.as_str(), albums[0].alike), ("Low Tide", false));
        let formats: Vec<&str> = albums[0].copies.iter().map(|copy| copy.format.as_str()).collect();
        assert_eq!(formats, ["AAC 256", "FLAC 16/44.1 + FLAC 24/44.1"]);
        assert_eq!(
            serde_json::to_value(&albums[0].copies[1]).unwrap(),
            serde_json::json!({"albumId": "f", "name": "Low Tide", "artist": "The Lanterns", "libraryId": 1,
                "library": "One", "tracks": 2, "size": 20, "plays": 3, "year": 2020, "folder": "L/Low",
                "format": "FLAC 16/44.1 + FLAC 24/44.1", "lossless": true, "bitDepth": 24, "sampleRate": 44100,
                "bitRate": 900})
        );
    }
}
