use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, Uri, header};
use axum::response::IntoResponse;
use serde_json::{Map, Value};

use super::library::{bytes, refuse_if_rated};
use super::{Answer, Call, Endpoint, Needs, Run, answer, endpoint, later};
use crate::keys::Scope;
use crate::reply::{Refused, Reply};
use crate::routes::first_version;
use crate::subsonic::{is_bytes, params, scope_for};
use crate::v1::HISTORY_EXPORT;

const OUR_OWN: [&str; 8] = ["key", "u", "t", "s", "p", "c", "v", "f"];
const ENVELOPE: [&str; 5] = ["status", "version", "type", "serverVersion", "openSubsonic"];
const ASKING: [&str; 7] = [
    "about/flag",
    "smooth",
    "standing",
    "twin",
    "tracks/analysis",
    "lyrics/readings",
    "lyrics/translate",
];

pub fn endpoints() -> Vec<Endpoint> {
    let (get, admin) = (Method::GET, Needs::Scope(Scope::Admin));
    let any_call = "Any Subsonic/OpenSubsonic call, signed in as the user";
    let own_api = "Navidrome's own API (its web page's): users, players, settings";
    let sonic_api = "Any of sonic's own endpoints (see the README): similar, radio, about, lyrics, videos…";
    let mut sonic = endpoint(get.clone(), "/sonic/{*path}", Needs::AKey, later(sonic), sonic_api);
    sonic.most_bytes = HISTORY_EXPORT;
    vec![
        endpoint(
            get.clone(),
            "/subsonic/{method}",
            Needs::AKey,
            Run::Blocking(subsonic),
            any_call,
        )
        .also([Method::POST])
        .noted(
            "Query parameters (repeat a name for a list) are passed on; the scope needed follows the method: reading \
             is `read`, likes/ratings/playlists `library`, the rest `admin`.",
        ),
        endpoint(get, "/navidrome/{*path}", admin, Run::Blocking(navidrome), own_api).also([
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ]),
        sonic.also([Method::POST, Method::PUT, Method::DELETE]),
    ]
}

fn needs(call: &Call, scope: Scope, what: &str) -> Result<(), Refused> {
    if call.allows(scope) {
        return Ok(());
    }
    Err(Refused::new(403, format!("{what} needs the '{}' scope", scope.name())))
}

fn is_json(call: &Call) -> bool {
    let kind = call.headers.get(header::CONTENT_TYPE);
    kind.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"))
}

fn subsonic(call: &Call) -> Answer {
    let method = call.named("method");
    needs(call, scope_for(method), method)?;
    let mut asked = Vec::new();
    for (name, value) in form_urlencoded::parse(call.uri.query().unwrap_or("").as_bytes()) {
        if !OUR_OWN.contains(&&*name) {
            asked.push((name.into_owned(), value.into_owned()));
        }
    }
    if call.method == Method::POST && is_json(call) && !call.body.is_empty() {
        let body: Map<String, Value> = call.object()?.as_object().cloned().unwrap_or_default();
        asked.retain(|(name, _)| !body.contains_key(name));
        asked.extend(params(&body));
    }
    if method == "setRating" {
        for (_, id) in asked.iter().filter(|(name, _)| name == "id") {
            refuse_if_rated(call, id)?;
        }
    }
    if is_bytes(method) {
        return bytes(call, method, &asked);
    }
    let mut found = call.api.subsonic.call(method, &asked)?;
    if let Some(found) = found.as_object_mut() {
        found.retain(|name, _| !ENVELOPE.contains(&name.as_str()));
    }
    answer(found)
}

fn navidrome(call: &Call) -> Answer {
    let is_empty = call.method == Method::GET || call.method == Method::DELETE || call.body.is_empty();
    let body = if is_empty { None } else { Some(call.json()?) };
    let query = call.uri.query().unwrap_or("");
    let path = call.named("path");
    let (status, answered) = call
        .api
        .subsonic
        .native(call.method.as_str(), path, query, body.as_ref())?;
    Ok(Reply::json(status, &answered).into_response())
}

fn scope_of(method: &Method, path: &str) -> Scope {
    let is_getting = path.starts_with("lyrics/find") || path.starts_with("grab/");
    match path {
        "taste" | "logs" => Scope::Library,
        _ if ASKING.contains(&path) || *method == Method::GET => Scope::Read,
        _ if is_getting => Scope::Get,
        _ => Scope::Admin,
    }
}

async fn sonic(call: Call) -> Answer {
    let path = call.named("path");
    needs(&call, scope_of(&call.method, path), "that")?;
    if path.starts_with("opinions") && call.method != Method::GET {
        return Err(Refused::new(403, "ratings and notes change only in the apps"));
    }
    let address = call.uri.path_and_query().map_or("", |address| address.as_str());
    let address = format!("/v1/{}", address.strip_prefix("/v2/sonic/").unwrap_or(""));
    let mut request = Request::new(Body::from(call.body));
    *request.uri_mut() = address.parse::<Uri>().map_err(|e| Refused::new(400, e.to_string()))?;
    *request.method_mut() = call.method;
    *request.headers_mut() = call.headers;
    Ok(first_version(State(call.api.service.clone()), request).await)
}
