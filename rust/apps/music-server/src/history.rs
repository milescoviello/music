use axum::http::Method;
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::event_log::{Added, BATCH, EventLog};
use crate::imports::{self, Library};
use crate::library::live;
use crate::reply::{Answer, Refused, ok};
use crate::service::Service;
use crate::standing::ALL_TIME;
use crate::v1::{Asked, object};
use crate::{history_links, ratings, server_plays};

const MOST_ROW: i64 = 1 << 62;

#[derive(Deserialize)]
struct Sent {
    device: String,
    events: Vec<Box<RawValue>>,
}

#[derive(Serialize)]
struct Imported {
    source: &'static str,
    plays: usize,
    matched: usize,
    added: usize,
    first: Option<f64>,
    last: Option<f64>,
    #[serde(flatten)]
    counts: std::collections::BTreeMap<&'static str, usize>,
}

fn since(log: &EventLog, asked: &Asked) -> Answer {
    let query = asked.query;
    ok(log.since(
        query.between("since", 0, 0, MOST_ROW),
        query.text("device"),
        query.count("limit", BATCH, BATCH),
    )?)
}

fn add(log: &EventLog, asked: &Asked) -> Result<Added, Refused> {
    let sent: Sent = serde_json::from_slice(asked.body).map_err(|e| Refused::new(400, e.to_string()))?;
    log.add(&sent.device, &sent.events)
}

fn artists(body: &Value) -> Vec<(String, i64)> {
    body["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|artist| artist.is_object())
        .map(|artist| {
            let name = artist["name"].as_str().unwrap_or("").to_string();
            (name, artist["plays"].as_f64().unwrap_or(0.0) as i64)
        })
        .collect()
}

pub fn answer(service: &Service, asked: &Asked) -> Option<Answer> {
    let answered = match (asked.method, asked.path) {
        (&Method::GET, ["taste"]) => since(&service.plays, asked),
        (&Method::GET, ["opinions"]) => since(&service.opinions, asked),
        (&Method::GET, ["opinions", "rated"]) => rated(service, asked),
        (&Method::GET, ["history", "plays"]) => page(service, asked),
        (&Method::GET, ["history", "summary"]) => summary(service, asked),
        (&Method::GET, ["history", "links"]) => {
            let links = history_links::read(&service.config.data.join("history-links.json"));
            ok(json!({"links": links}))
        }
        (&Method::POST, ["taste"]) => add(&service.plays, asked).and_then(ok),
        (&Method::POST, ["opinions"]) => add(&service.opinions, asked).and_then(ok),
        (&Method::POST, ["history", "import"]) => import(service, asked),
        (&Method::POST, ["standing"]) => standing(service, asked),
        (&Method::POST, ["twin"]) => twin(service, asked),
        _ => return None,
    };
    Some(answered)
}

fn rated(service: &Service, asked: &Asked) -> Answer {
    let library = live(&service.config.library_db)?;
    ok(json!({"items": ratings::rated(&library, asked.query.text("user"))?}))
}

fn page(service: &Service, asked: &Asked) -> Answer {
    let query = asked.query;
    ok(server_plays::page(
        &live(&service.config.library_db)?,
        query.between("after", 0, 0, MOST_ROW),
        query.text("user"),
        query.count("limit", BATCH, BATCH),
    )?)
}

fn summary(service: &Service, asked: &Asked) -> Answer {
    ok(server_plays::summary(
        &live(&service.config.library_db)?,
        asked.query.text("user"),
    )?)
}

fn standing(service: &Service, asked: &Asked) -> Answer {
    let body = object(asked)?;
    let span = body["range"].as_str().unwrap_or(ALL_TIME);
    ok(json!({"items": service.standing.answer(&artists(&body), span), "source": "ListenBrainz"}))
}

fn twin(service: &Service, asked: &Asked) -> Answer {
    let body = object(asked)?;
    let year = body["year"]
        .as_i64()
        .or_else(|| body["year"].as_str()?.trim().parse().ok())
        .ok_or_else(|| Refused::new(400, "year must be a number"))?;
    ok(service.twins.answer(year as i32, &artists(&body)))
}

fn import(service: &Service, asked: &Asked) -> Answer {
    if asked.body.is_empty() {
        return Err(Refused::new(400, "an empty file"));
    }
    let name = asked.headers.get("x-file-name").and_then(|name| name.to_str().ok());
    let name = percent_decode_str(name.unwrap_or("")).decode_utf8_lossy();
    let upload = imports::read(&name, asked.body.to_vec()).map_err(|failed| match failed {
        imports::Failed::Unknown(why) => Refused::new(422, why),
        imports::Failed::Broken(why) => Refused::new(400, format!("could not read it: {why}")),
    })?;
    let library = Library::read(&live(&service.config.library_db)?, &service.aliases)?;
    let (events, matched) = upload.events(&library);
    let mut added = 0;
    for some in events.chunks(BATCH) {
        let some: Vec<Box<RawValue>> = some
            .iter()
            .map(serde_json::value::to_raw_value)
            .collect::<Result<_, _>>()
            .map_err(|e| Refused::new(500, e.to_string()))?;
        added += service.plays.add(&format!("import-{}", upload.source), &some)?.added;
    }
    let imported = Imported {
        source: upload.source,
        plays: events.len(),
        matched,
        added,
        first: events.iter().map(|event| event.at).min_by(f64::total_cmp),
        last: events.iter().map(|event| event.at).max_by(f64::total_cmp),
        counts: upload.counts,
    };
    eprintln!(
        "music-server: history import: {} plays from {}, {matched} in the library, {added} new",
        imported.plays, imported.source
    );
    ok(imported)
}
