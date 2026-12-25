use std::collections::HashMap;

use axum::http::Method;
use serde_json::{Value, json};

use super::Asked as About;
use super::record::Record;
use super::song::Song;
use crate::library::Track;
use crate::reply::{Answer, Refused, found, ok};
use crate::service::Service;
use crate::v1::{Asked, object};

pub fn answer(service: &Service, asked: &Asked) -> Option<Answer> {
    let about = |id| About {
        id,
        refresh: asked.query.flag("refresh"),
        stored_only: asked.query.flag("stored"),
    };
    let answered = match (asked.method, asked.path) {
        (&Method::GET, ["tracks", id, "about"]) => song(service, &about(id)),
        (&Method::GET, ["albums", id, "about"]) => album(service, asked, &about(id)),
        (&Method::GET, ["artists", id, "about"]) => artist(service, asked, &about(id)),
        (&Method::GET, ["about", "flags"]) => ok(json!({"items": service.flags.open()})),
        (&Method::POST, ["about", "flag"]) => object(asked).and_then(|body| ok(service.flags.flag(&body)?)),
        _ => return None,
    };
    Some(answered)
}

fn flagged(service: &Service, kind: &str, id: &str, answer: Option<Value>) -> Answer {
    found(answer.map(|mut answer| {
        if let Some(flag) = service.flags.state(kind, id) {
            answer["flagged"] = flag;
        }
        answer
    }))
}

fn song(service: &Service, about: &About) -> Answer {
    let Some(song) = service.song(about.id)? else {
        return found(None::<Value>);
    };
    let language = service.translations.language_of(about.id);
    let song = Song {
        title: &song.title,
        artist: &song.artist,
        album: &song.album,
        language: language.as_deref(),
    };
    flagged(service, "song", about.id, service.song_about.answer(about, song)?)
}

fn most_common<'a>(names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for (at, name) in names.filter(|name| !name.is_empty()).enumerate() {
        counts.entry(name).or_insert((0, usize::MAX - at)).0 += 1;
    }
    counts.into_iter().max_by_key(|(_, count)| *count).map(|(name, _)| name)
}

/// The app's names only for an album newer than the last pass over the library.
fn album(service: &Service, asked: &Asked, about: &About) -> Answer {
    let songs = service.songs();
    let tracks: Vec<&Track> = songs.iter().filter(|track| track.album_id == about.id).collect();
    let artist = most_common(tracks.iter().map(|track| {
        if track.album_artist.is_empty() {
            track.artist.as_str()
        } else {
            track.album_artist.as_str()
        }
    }));
    let name = tracks.first().map_or(asked.query.text("name"), |track| &track.album);
    if name.trim().is_empty() {
        return found(None::<Value>);
    }
    let record = Record::Album {
        name,
        artist: artist.unwrap_or_else(|| asked.query.text("artist")),
    };
    flagged(service, "album", about.id, service.record_about.answer(about, record)?)
}

fn artist(service: &Service, asked: &Asked, about: &About) -> Answer {
    let songs = service.songs();
    let as_album_artist = songs.iter().filter(|track| track.album_artist_id == about.id);
    let on_tracks = songs.iter().filter(|track| track.track_artist_id == about.id);
    let name = most_common(as_album_artist.map(|track| track.album_artist.as_str()))
        .or_else(|| most_common(on_tracks.map(|track| track.artist.as_str())))
        .unwrap_or_else(|| asked.query.text("name"));
    if name.trim().is_empty() {
        return found(None::<Value>);
    }
    let is_theirs = |track: &&Track| {
        [&track.album_artist_id, &track.track_artist_id]
            .iter()
            .any(|id| *id == about.id)
    };
    let mut theirs: Vec<&Track> = songs.iter().filter(is_theirs).collect();
    theirs.sort_by_key(|track| std::cmp::Reverse(track.plays));
    let mut titles: Vec<String> = Vec::new();
    for track in theirs {
        if !track.title.is_empty() && !titles.contains(&track.title) {
            titles.push(track.title.clone());
        }
        if titles.len() == 3 {
            break;
        }
    }
    let about = About {
        id: about.id,
        refresh: about.refresh,
        stored_only: false,
    };
    let record = Record::Artist { name, songs: &titles };
    let answer = service.record_about.answer(&about, record)?;
    if answer.is_none() {
        return Err(Refused::new(404, "not analysed"));
    }
    flagged(service, "artist", about.id, answer)
}
