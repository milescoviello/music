use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{Method, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use percent_encoding::percent_decode_str;

use crate::api::{self, Api};
use crate::mcp;
use crate::query::Query;
use crate::reply::{Refused, Reply, ok};
use crate::service::Service;
use crate::v1::{self, Asked};
use crate::videos;

const READ_ANYWAY: usize = 8 << 20;

fn segments(uri: &Uri) -> Vec<String> {
    uri.path()
        .split('/')
        .skip(2)
        .map(|part| percent_decode_str(part).decode_utf8_lossy().into_owned())
        .collect()
}

/// Read past the limit, up to a point: an answer sent before the body is read breaks the sender's
/// pipe, and it never sees the 413.
async fn read(body: Body, most: usize) -> Result<Vec<u8>, Refused> {
    let read = to_bytes(body, most.max(READ_ANYWAY)).await;
    read.ok()
        .filter(|body| body.len() <= most)
        .map(Vec::from)
        .ok_or_else(|| Refused::new(413, format!("at most {most} bytes")))
}

pub async fn first_version(State(service): State<Arc<Service>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = segments(&parts.uri);
    let borrowed: Vec<&str> = path.iter().map(String::as_str).collect();
    let body = match read(body, v1::most_bytes(&borrowed)).await {
        Ok(body) => body,
        Err(refused) => return Reply::from(refused).into_response(),
    };
    let answered = tokio::task::spawn_blocking(move || {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let query = Query::parse(parts.uri.query().unwrap_or(""));
        if parts.method == Method::GET && videos::api::is_raw(&path) {
            let is_allowed = v1::is_allowed(&service, &parts.headers) || query.text("token") == service.config.token;
            return if is_allowed {
                videos::api::raw(&service.videos, &path, &query, &parts.headers)
            } else {
                Reply::from(Refused::new(401, "token required")).into_response()
            };
        }
        let asked = Asked {
            method: &parts.method,
            path: &path,
            query: &query,
            headers: &parts.headers,
            body: &body,
        };
        let reply = v1::answer(&service, &asked).unwrap_or_else(|refused| {
            if refused.status >= 500 {
                eprintln!(
                    "music-server: {} {}: {}",
                    parts.method,
                    parts.uri.path(),
                    refused.message
                );
            }
            Reply::from(refused)
        });
        reply.into_response()
    })
    .await;
    answered.unwrap_or_else(|error| Reply::from(Refused::new(500, error.to_string())).into_response())
}

async fn healthy() -> Response {
    ok(serde_json::json!({"ok": true}))
        .unwrap_or_else(Reply::from)
        .into_response()
}

pub fn router(service: Arc<Service>) -> Router {
    Router::new()
        .route("/healthz", get(healthy))
        .route("/v1/{*rest}", any(first_version))
        .with_state(service)
}

pub fn all(api: &Arc<Api>) -> Router {
    let asked = api::router(api);
    router(api.service.clone())
        .merge(mcp::router(api, asked.clone()))
        .merge(asked)
}

#[cfg(test)]
mod tests;
