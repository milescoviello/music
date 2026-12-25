use axum::http::Method;
use axum::response::IntoResponse;
use serde_json::json;

use super::Kind::Integer;
use super::{Answer, Call, Endpoint, answer, changing, defaulting, reading, required};
use crate::keys::Scope;
use crate::reply::Refused;
use crate::requests::ask;

pub fn endpoints() -> Vec<Endpoint> {
    let make = "Get an album or song: {kind: album|song, artist, title, albumId?, album_too?}";
    vec![
        reading(
            "/catalog/search",
            search,
            "Albums and songs to get, marked when the library has them",
        )
        .with([required("q"), defaulting("limit", Integer, "12")]),
        reading("/requests", list, "Soulseek requests, newest first"),
        changing(Method::POST, "/requests", Scope::Get, make_one, make),
        changing(
            Method::POST,
            "/requests/{request_id}/{action}",
            Scope::Get,
            act,
            "choose, retry or cancel a request",
        ),
    ]
}

fn search(call: &Call) -> Answer {
    let service = &call.api.service;
    let (music, limit) = (&service.videos.youtube_music, call.count("limit", 30));
    let found = service
        .catalog
        .search(music, service.songs(), call.text("q").trim(), limit);
    answer(found.map_err(|why| Refused::new(502, why))?)
}

fn list(call: &Call) -> Answer {
    Ok(call.api.service.requests.forward("requests", None).into_response())
}

fn make_one(call: &Call) -> Answer {
    let mut body = call.object()?;
    if body["library"].is_null() {
        body["library"] = json!("my_music");
    }
    Ok(ask(&call.api.service, "requests", body).into_response())
}

fn act(call: &Call) -> Answer {
    let action = call.named("action");
    if !["choose", "retry", "cancel"].contains(&action) {
        return Err(Refused::new(404, "the actions are choose, retry and cancel"));
    }
    let body = if call.body.is_empty() {
        json!({})
    } else {
        call.object()?
    };
    let rest = format!("requests/{}/{action}", call.named("request_id"));
    Ok(call.api.service.requests.forward(&rest, Some(&body)).into_response())
}
