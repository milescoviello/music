use std::path::Path;

use axum::http::Method;
use serde_json::{Value, json};

use super::lrclib::{Found, Named, find, has_file, write_beside};
use super::saving::{Fixed, ask_for_a_scan, lrc, only_an_admin, sign_in, song_id, write};
use super::word_timing::{LineSource, checked};
use super::{Line, SongLyrics, checksum, lines_of};
use crate::library::{Located, locate};
use crate::reply::{Answer, Refused, found, ok};
use crate::service::Service;
use crate::translation;
use crate::v1::{Asked, object};

pub fn answer(service: &Service, asked: &Asked) -> Option<Answer> {
    let query = asked.query;
    let answered = match (asked.method, asked.path) {
        (&Method::GET, ["lyrics", "search"]) => {
            let hits = service.lyrics().search(query.text("q"), query.count("limit", 20, 100));
            ok(json!({"items": hits}))
        }
        (&Method::GET, ["lyrics", id, "words"]) => words(service, id),
        (&Method::GET, ["lyrics", id, "timing"]) => timing(service, id),
        (&Method::POST, ["lyrics", "save"]) => object(asked).and_then(|body| save(service, &body)),
        (&Method::POST, ["lyrics", "words", "save"]) => object(asked).and_then(|body| save_words(service, &body)),
        (&Method::POST, ["lyrics", "find"]) => object(asked).and_then(|body| look_for(service, &body)),
        (&Method::POST, ["lyrics", "readings"]) => object(asked).and_then(|body| readings(service, &body)),
        (&Method::POST, ["lyrics", "translate"]) => object(asked).and_then(|body| translate(service, &body)),
        _ => return None,
    };
    Some(answered)
}

fn translate(service: &Service, body: &Value) -> Answer {
    service.translations.answer(translation::Asked {
        language: body["language"].as_str().unwrap_or(""),
        lines: &lines(body)?,
        song: body["id"].as_str(),
        made_only: body["made_only"] == true,
    })
}

fn lines(body: &Value) -> Result<Vec<String>, Refused> {
    serde_json::from_value(body["lines"].clone()).map_err(|_| Refused::new(400, "lines must be a list of strings"))
}

fn readings(service: &Service, body: &Value) -> Answer {
    let readings = service.readings()?;
    let lines = lines(body)?
        .iter()
        .map(|line| readings.tokens(line))
        .collect::<std::io::Result<Vec<_>>>()?;
    ok(json!({"lines": lines}))
}

fn words(service: &Service, id: &str) -> Answer {
    let Some(song) = service.song(id)? else {
        return found(None::<Value>);
    };
    let lines = service
        .word_timings
        .answer(id, &song.title, &song.artist, song.duration)?;
    found(lines.map(|lines| WordsOf { id, lines }))
}

#[derive(serde::Serialize)]
struct WordsOf<'a> {
    id: &'a str,
    lines: Box<serde_json::value::RawValue>,
}

fn timing(service: &Service, id: &str) -> Answer {
    let sources = service.word_timings.sources(id)?;
    let mut answer = serde_json::to_value(sources).map_err(|e| Refused::new(500, e.to_string()))?;
    answer["id"] = json!(id);
    ok(answer)
}

fn located(service: &Service, id: &str) -> Result<Located, Refused> {
    locate(&service.config, id)?.ok_or_else(|| Refused::new(404, "The music server doesn't know this song."))
}

fn index(service: &Service, id: &str, song: &Located, lines: Vec<Line>) {
    let song = SongLyrics {
        id: id.into(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        lines,
    };
    let mut index = service.lyrics.write().unwrap_or_else(|p| p.into_inner());
    *index = std::sync::Arc::new(index.with_song(song));
}

fn save(service: &Service, body: &Value) -> Answer {
    let fixed = Fixed::read(body)?;
    let config = &service.config;
    only_an_admin(&config.library_url, &fixed.sign_in, &service.fetch)?;
    let song = located(service, &fixed.id)?;
    let changed = write(Path::new(&song.path), &fixed, &|path| {
        checksum::of_audio(path, &config.analyser)
    })?;
    eprintln!("music-server: lyrics saved into {}: {}", fixed.id, changed.join(", "));
    if !changed.iter().any(|place| place.ends_with("beside the song")) {
        ask_for_a_scan(&config.library_url, &fixed.sign_in, &service.fetch);
    }
    index(service, &fixed.id, &song, lines_of(&lrc(&fixed.lines)));
    let source = fixed.is_timed().then_some(LineSource::Manual);
    service.word_timings.set_line_source(&fixed.id, source)?;
    ok(json!({"ok": true, "changed": changed}))
}

fn save_words(service: &Service, body: &Value) -> Answer {
    let id = song_id(body)?;
    let sign_in = sign_in(body, "save word timing")?;
    let lines = checked(&body["lines"])?;
    only_an_admin(&service.config.library_url, &sign_in, &service.fetch)?;
    let count = lines.len();
    service.word_timings.save_manual(&id, lines)?;
    eprintln!("music-server: word timing by hand saved for {id}: {count} lines");
    ok(json!({"ok": true, "lines": count}))
}

fn look_for(service: &Service, body: &Value) -> Answer {
    let id = song_id(body)?;
    let sign_in = sign_in(body, "find lyrics")?;
    only_an_admin(&service.config.library_url, &sign_in, &service.fetch)?;
    let song = located(service, &id)?;
    let path = Path::new(&song.path);
    if has_file(path)? {
        return Err(Refused::new(409, "This song has lyrics already. Open them again."));
    }
    let named = Named {
        title: &song.title,
        artist: &song.artist,
        album: &song.album,
        seconds: song.duration,
    };
    let nothing = |instrumental: bool| ok(json!({"found": false, "instrumental": instrumental}));
    let (text, is_timed) = match find(&service.lrclib, named)? {
        None => return nothing(false),
        Some(Found::Instrumental) => return nothing(true),
        Some(Found::Lyrics { text, is_timed }) => (text, is_timed),
    };
    let lines = write_beside(path, &text, named)?;
    if lines.is_empty() {
        return nothing(false);
    }
    eprintln!("music-server: lyrics for {id}: {} lines from LRCLIB", lines.len());
    let source = is_timed.then_some(LineSource::Lrclib);
    service.word_timings.set_line_source(&id, source)?;
    let answer: Vec<Value> = lines
        .iter()
        .map(|line| match line.start {
            Some(start) => json!({"start": start, "value": line.words}),
            None => json!({"value": line.words}),
        })
        .collect();
    index(service, &id, &song, lines);
    ok(json!({"found": true, "synced": is_timed, "lines": answer}))
}
