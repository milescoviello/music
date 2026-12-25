use axum::http::{HeaderMap, Method};
use serde_json::{Value, json};

use crate::config::TAGS;
use crate::history;
use crate::index::Hit;
use crate::lyrics;
use crate::query::Query;
use crate::reply::{Answer, Refused, Reply, found, ok};
use crate::service::Service;
use crate::{about, app_logs, catalog, requests, videos};

const KILOBYTE: usize = 1024;
const MEGABYTE: usize = 1024 * KILOBYTE;
/// An Apple data export with its media lists is a few hundred megabytes.
pub const HISTORY_EXPORT: usize = 768 * MEGABYTE;

pub struct Asked<'a> {
    pub method: &'a Method,
    pub path: &'a [&'a str],
    pub query: &'a Query,
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
}

fn items(hits: Option<Vec<Hit>>) -> Answer {
    found(hits.map(|hits| json!({"items": hits})))
}

fn no_such_endpoint() -> Answer {
    Err(Refused::new(404, "no such endpoint"))
}

pub fn most_bytes(path: &[&str]) -> usize {
    match path {
        ["smooth" | "taste" | "opinions"] => 4 * MEGABYTE,
        ["lyrics", "readings" | "translate"] => 256 * KILOBYTE,
        ["lyrics", "save"] | ["lyrics", "words", "save"] => MEGABYTE,
        ["history", "import"] => HISTORY_EXPORT,
        ["logs", ..] => app_logs::MOST_BYTES,
        _ => 64 * KILOBYTE,
    }
}

pub fn object(asked: &Asked) -> Result<Value, Refused> {
    let most = most_bytes(asked.path);
    if asked.body.is_empty() || asked.body.len() > most {
        return Err(Refused::new(400, format!("between 1 byte and {most} bytes")));
    }
    let body: Value = serde_json::from_slice(asked.body).map_err(|e| Refused::new(400, e.to_string()))?;
    if body.is_object() {
        Ok(body)
    } else {
        Err(Refused::new(400, "a JSON object"))
    }
}

pub fn is_allowed(service: &Service, headers: &HeaderMap) -> bool {
    let token = &service.config.token;
    let given = headers.get("x-sonic-token").and_then(|given| given.to_str().ok());
    token.is_empty() || given == Some(token)
}

pub fn answer(service: &Service, asked: &Asked) -> Answer {
    if !is_allowed(service, asked.headers) {
        return Err(Refused::new(401, "token required"));
    }
    let elsewhere = history::answer(service, asked).or_else(|| lyrics::api::answer(service, asked));
    let elsewhere = elsewhere
        .or_else(|| about::api::answer(service, asked))
        .or_else(|| videos::api::answer(&service.videos, asked))
        .or_else(|| catalog::answer(service, asked))
        .or_else(|| requests::answer(service, asked))
        .or_else(|| app_logs::answer(service, asked));
    if let Some(answered) = elsewhere {
        return answered;
    }
    match *asked.method {
        Method::GET => get(service, asked),
        Method::POST => post(service, asked),
        _ => no_such_endpoint(),
    }
}

fn get(service: &Service, asked: &Asked) -> Answer {
    let query = asked.query;
    match asked.path {
        ["status"] => ok(service.status()?),
        ["tracks", "short"] => ok(service.cut_short()?),
        ["tracks", "voices"] => ok(service.voices()?),
        ["tracks", "duplicates"] => ok(service.same_recordings()?),
        ["tracks", id, "levels"] => found(service.levels(id, query.between("points", 128, 0, 100_000) as usize)?),
        ["tracks", id, "rhythm"] => found(service.rhythm(id)?),
        ["tracks", id, "analysis"] => found(service.served_analysis(id, query.flag("detail"))?),
        ["tracks", id, "bandwidth"] => found(service.bandwidth(id)?),
        ["tracks", id, "similar"] => items(service.index().similar(
            id,
            query.count("limit", 50, 500),
            query.flag("exclude_artist"),
            query.number("max_distance"),
        )),
        ["tracks", id, "alike"] => found(
            service
                .alike(id, query.count("limit", 12, 60))?
                .map(|near| json!({"items": near})),
        ),
        ["tracks", id, "distant"] => items(service.index().distant(id, query.count("limit", 50, 500))),
        ["tracks", id, "tags"] => found(
            service
                .index()
                .tags(id, query.count("limit", 8, TAGS.len()))
                .map(|tags| json!({"id": id, "tags": tags})),
        ),
        ["albums", id, "similar"] => items(service.index().similar_albums(
            id,
            query.count("limit", 20, 200),
            query.get("exclude_artist") != Some("0"),
        )),
        ["artists", id, "similar"] => items(service.index().similar_artists(id, query.count("limit", 20, 200))),
        ["path"] => items(
            service
                .index()
                .path(query.text("from"), query.text("to"), query.count("steps", 10, 50)),
        ),
        ["radar"] => ok(service.radar.answer()),
        ["radar", id, "cover"] => cover(service, id),
        ["shows"] => found(service.shows.answer()),
        ["search", "aliases"] => ok(&*service.search_meanings.answer()?),
        ["radio"] => items(service.index().radio(
            &query.list("seed"),
            &query.list("exclude"),
            query.count("limit", 25, 500),
        )),
        ["library", "duplicates"] => ok(service.duplicate_albums()?),
        ["tags"] => ok(json!({"tags": TAGS.as_slice()})),
        ["tags", tag, "tracks"] => items(service.index().tagged(tag, query.count("limit", 50, 500))),
        _ => no_such_endpoint(),
    }
}

fn cover(service: &Service, id: &str) -> Answer {
    let picture = service.radar.cover(id)?.ok_or_else(|| Refused::new(404, "no cover"))?;
    Ok(Reply {
        status: 200,
        kind: "image/jpeg",
        cache: Some("max-age=604800"),
        body: picture,
    })
}

fn post(service: &Service, asked: &Asked) -> Answer {
    match asked.path {
        ["tracks", "analysis"] => ok(service.summaries(&object(asked)?)?),
        ["smooth"] => ok(service.smooth(&object(asked)?)?),
        _ => no_such_endpoint(),
    }
}
