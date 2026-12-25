use std::collections::HashMap;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::{Arc, LazyLock};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{MethodFilter, get, on};
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::devices::Hub;
use crate::events::Bus;
use crate::keys::{Key, KeyStore, Scope};
use crate::listening::Listening;
use crate::query::Query;
use crate::recaps::Recaps;
use crate::reply::{Refused, Reply};
use crate::service::Service;
use crate::subsonic::Subsonic;
use crate::watch::{self, LibraryWatch};

mod events;
mod keys;
mod library;
mod listening;
mod passthrough;
mod playback;
mod reference;
mod requests;
#[cfg(test)]
pub mod tests;

const MOST_BYTES: usize = 32 << 20;
const ADMIN_PAGE: &str = include_str!("admin.html");

pub struct Api {
    pub service: Arc<Service>,
    pub keys: KeyStore,
    pub bus: Arc<Bus>,
    pub hub: Arc<Hub>,
    pub subsonic: Subsonic,
    pub listening: Listening,
}

impl Api {
    pub fn open(service: Arc<Service>) -> Result<Api, String> {
        let Config {
            data,
            library_db,
            library_url,
            ..
        } = &service.config;
        let bus = Arc::new(Bus::open(data));
        Ok(Api {
            keys: KeyStore::open(&data.join("keys.db")).map_err(|e| format!("keys.db: {e}"))?,
            hub: Arc::new(Hub::open(data, bus.clone())),
            bus,
            subsonic: Subsonic::new(library_url, data),
            listening: Listening::new(data.join("taste.db"), library_db.clone()),
            service,
        })
    }

    pub fn watch(self: &Arc<Self>) {
        let config = &self.service.config;
        let library = LibraryWatch::new(&config.library_db);
        let recaps = Recaps::new(config.data.join("recaps.json"));
        let api = self.clone();
        std::thread::spawn(move || library.run_forever(&api.bus));
        let api = self.clone();
        std::thread::spawn(move || watch::watch_requests(&api.service, &api.bus));
        let api = self.clone();
        std::thread::spawn(move || recaps.run_forever(&api.service, &api.listening, &api.bus));
    }
}

pub type Answer = Result<Response, Refused>;
type Later = Pin<Box<dyn Future<Output = Answer> + Send>>;

enum Run {
    Blocking(fn(&Call) -> Answer),
    Async(Box<dyn Fn(Call) -> Later + Send + Sync>),
}

fn later<F: Future<Output = Answer> + Send + 'static>(run: fn(Call) -> F) -> Run {
    Run::Async(Box::new(move |call| Box::pin(run(call))))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Needs {
    Nothing,
    AKey,
    Scope(Scope),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Integer,
    Number,
    Flag,
}

impl Kind {
    fn is_right(self, given: &str) -> bool {
        match self {
            Kind::Text => true,
            Kind::Integer => given.parse::<i64>().is_ok(),
            Kind::Number => given.parse::<f64>().is_ok(),
            Kind::Flag => matches!(given, "true" | "false" | "1" | "0" | "yes" | "no"),
        }
    }
}

struct Parameter {
    name: &'static str,
    kind: Kind,
    default: &'static str,
    is_required: bool,
}

const fn optional(name: &'static str, kind: Kind) -> Parameter {
    defaulting(name, kind, "")
}

const fn defaulting(name: &'static str, kind: Kind, default: &'static str) -> Parameter {
    Parameter {
        name,
        kind,
        default,
        is_required: false,
    }
}

const fn required(name: &'static str) -> Parameter {
    Parameter {
        name,
        kind: Kind::Text,
        default: "",
        is_required: true,
    }
}

pub struct Endpoint {
    methods: Vec<Method>,
    path: &'static str,
    tag: &'static str,
    needs: Needs,
    summary: &'static str,
    note: &'static str,
    query: Vec<Parameter>,
    takes_a_body: bool,
    is_listed: bool,
    most_bytes: usize,
    run: Run,
}

fn endpoint(method: Method, path: &'static str, needs: Needs, run: Run, summary: &'static str) -> Endpoint {
    Endpoint {
        takes_a_body: matches!(method, Method::POST | Method::PUT | Method::PATCH),
        methods: vec![method],
        path,
        tag: "",
        needs,
        summary,
        note: "",
        query: Vec::new(),
        is_listed: !summary.is_empty(),
        most_bytes: MOST_BYTES,
        run,
    }
}

fn reading(path: &'static str, run: fn(&Call) -> Answer, summary: &'static str) -> Endpoint {
    let needs = Needs::Scope(Scope::Read);
    endpoint(Method::GET, path, needs, Run::Blocking(run), summary)
}

fn changing(
    method: Method,
    path: &'static str,
    scope: Scope,
    run: fn(&Call) -> Answer,
    summary: &'static str,
) -> Endpoint {
    endpoint(method, path, Needs::Scope(scope), Run::Blocking(run), summary)
}

impl Endpoint {
    fn with(mut self, query: impl IntoIterator<Item = Parameter>) -> Endpoint {
        self.query.extend(query);
        self
    }

    fn also(mut self, methods: impl IntoIterator<Item = Method>) -> Endpoint {
        self.methods.extend(methods);
        self
    }

    fn without_a_body(mut self) -> Endpoint {
        self.takes_a_body = false;
        self
    }

    fn noted(mut self, note: &'static str) -> Endpoint {
        self.note = note;
        self
    }
}

fn tagged(tag: &'static str, endpoints: Vec<Endpoint>) -> impl Iterator<Item = Endpoint> {
    endpoints.into_iter().map(move |mut endpoint| {
        endpoint.tag = tag;
        endpoint
    })
}

static ENDPOINTS: LazyLock<Vec<Endpoint>> = LazyLock::new(|| {
    tagged("keys", keys::endpoints())
        .chain(tagged(
            "server",
            vec![reading("/status", status, "The server, its parts, and what is linked")],
        ))
        .chain(tagged("library", library::endpoints()))
        .chain(tagged("playlists", library::playlist_endpoints()))
        .chain(tagged("playback", playback::endpoints()))
        .chain(tagged("link", playback::link_endpoints()))
        .chain(tagged("history", listening::endpoints()))
        .chain(tagged("requests", requests::endpoints()))
        .chain(tagged("events", events::endpoints()))
        .chain(tagged("passthrough", passthrough::endpoints()))
        .collect()
});

pub struct Call {
    pub api: Arc<Api>,
    pub key: Option<Key>,
    endpoint: &'static Endpoint,
    method: Method,
    uri: Uri,
    path: HashMap<String, String>,
    query: Query,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Call {
    fn allows(&self, scope: Scope) -> bool {
        self.key.as_ref().is_some_and(|key| key.allows(scope))
    }

    fn named(&self, name: &str) -> &str {
        self.path.get(name).map_or("", String::as_str)
    }

    fn given(&self, name: &str) -> Option<&str> {
        let default = || {
            let parameter = self.endpoint.query.iter().find(|parameter| parameter.name == name)?;
            Some(parameter.default).filter(|default| !default.is_empty())
        };
        self.query.get(name).or_else(default)
    }

    fn text(&self, name: &str) -> &str {
        self.given(name).unwrap_or("")
    }

    fn number<T: FromStr>(&self, name: &str) -> Option<T> {
        self.given(name)?.parse().ok()
    }

    fn count(&self, name: &str, most: usize) -> usize {
        self.number::<i64>(name)
            .map_or(0, |count| count.clamp(0, most as i64) as usize)
    }

    fn flag(&self, name: &str) -> bool {
        matches!(self.text(name), "true" | "1" | "yes")
    }

    fn json(&self) -> Result<Value, Refused> {
        serde_json::from_slice(&self.body).map_err(|e| Refused::new(422, format!("the body is not JSON: {e}")))
    }

    fn object(&self) -> Result<Value, Refused> {
        let body = self.json()?;
        if !body.is_object() {
            return Err(Refused::new(422, "the body is a JSON object"));
        }
        Ok(body)
    }

    fn check(&self) -> Result<(), Refused> {
        for parameter in &self.endpoint.query {
            let Parameter { name, kind, .. } = parameter;
            match self.query.get(name) {
                None if parameter.is_required => return Err(Refused::new(422, format!("{name} is needed"))),
                Some(given) if !kind.is_right(given) => {
                    return Err(Refused::new(422, format!("{name} is not right: {given:?}")));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn answer(body: impl Serialize) -> Answer {
    Ok(Reply::json(200, &body).into_response())
}

fn done(status: u16) -> Answer {
    Ok(StatusCode::from_u16(status).unwrap_or(StatusCode::OK).into_response())
}

pub fn refusal(refused: Refused) -> Response {
    Reply::json(
        refused.status,
        &json!({"error": refused.message, "detail": refused.message}),
    )
    .into_response()
}

pub fn token_of(headers: &HeaderMap, query: &Query) -> Option<String> {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let bearer = header(header::AUTHORIZATION.as_str()).and_then(|value| {
        let (kind, token) = value.split_once(' ')?;
        kind.eq_ignore_ascii_case("bearer").then_some(token.trim())
    });
    let token = bearer.or_else(|| header("x-music-key")).or_else(|| query.get("key"));
    token.map(String::from)
}

pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Refused> + Send + 'static,
) -> Result<T, Refused> {
    let worked = tokio::task::spawn_blocking(work).await;
    worked.unwrap_or_else(|error| Err(Refused::new(500, error.to_string())))
}

fn status(call: &Call) -> Answer {
    let api = &call.api;
    answer(json!({
        "server": "music-server/2", "sonic": api.service.status()?, "navidrome": api.subsonic.status(),
        "devices": api.hub.listing(), "events": {"types": crate::events::TYPES.len()}, "time": crate::times::now(),
    }))
}

fn known(call: &Call, needs: Needs) -> Result<Option<Key>, Refused> {
    if needs == Needs::Nothing {
        return Ok(None);
    }
    let token = token_of(&call.headers, &call.query);
    let key = call.api.keys.check(token.as_deref())?;
    match needs {
        Needs::Scope(scope) if !key.allows(scope) => {
            let why = format!("this key cannot do that: it needs the '{}' scope", scope.name());
            Err(Refused::new(403, why))
        }
        _ => Ok(Some(key)),
    }
}

async fn run(api: Arc<Api>, endpoint: &'static Endpoint, path: HashMap<String, String>, request: Request) -> Answer {
    let (parts, body) = request.into_parts();
    let most = endpoint.most_bytes;
    let mut call = Call {
        api,
        key: None,
        endpoint,
        query: Query::parse(parts.uri.query().unwrap_or("")),
        method: parts.method,
        uri: parts.uri,
        path,
        headers: parts.headers,
        body: Vec::new(),
    };
    let mut call = blocking(move || {
        call.key = known(&call, endpoint.needs)?;
        call.check()?;
        Ok(call)
    })
    .await?;
    call.body = to_bytes(body, most)
        .await
        .map_err(|_| Refused::new(413, format!("at most {most} bytes")))?
        .into();
    match &endpoint.run {
        Run::Blocking(run) => blocking(move || run(&call)).await,
        Run::Async(run) => run(call).await,
    }
}

fn is_a_failure(refused: &Refused) -> bool {
    refused.status >= 500 && !matches!(refused.status, 503 | 504)
}

pub fn router(api: &Arc<Api>) -> Router {
    let mut router = Router::new();
    for endpoint in ENDPOINTS.iter() {
        let methods = endpoint
            .methods
            .iter()
            .filter_map(|method| MethodFilter::try_from(method.clone()).ok());
        let Some(methods) = methods.reduce(MethodFilter::or) else {
            continue;
        };
        let api = api.clone();
        let answering = move |Path(path): Path<HashMap<String, String>>, request: Request| async move {
            let asked = format!("{} {}", request.method(), request.uri().path());
            run(api, endpoint, path, request).await.unwrap_or_else(|refused| {
                if is_a_failure(&refused) {
                    eprintln!("music-server: {asked}: {}", refused.message);
                }
                refusal(refused)
            })
        };
        router = router.route(&format!("/v2{}", endpoint.path), on(methods, answering));
    }
    router
        .route("/v2/events/ws", get(events::socket).with_state(api.clone()))
        .route("/openapi.json", get(|| async { axum::Json(reference::document()) }))
        .route("/docs", get(|| async { axum::response::Html(reference::PAGE) }))
        .route("/admin", get(admin))
        .route("/", get(|| async { Redirect::temporary("/admin") }))
        .fallback(|| async { refusal(Refused::new(404, "Not Found")) })
        .method_not_allowed_fallback(|| async { refusal(Refused::new(405, "Method Not Allowed")) })
}

async fn admin() -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (headers, Body::from(ADMIN_PAGE)).into_response()
}
