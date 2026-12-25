use std::time::Duration;

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use futures_util::stream;
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::time::timeout;

const PING_EVERY: Duration = Duration::from_secs(15);

pub fn frame(event: &str, data: &str) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

pub fn news(event: &str, data: &impl Serialize) -> String {
    frame(event, &serde_json::to_string(data).unwrap_or_default())
}

pub trait Feed: Send + 'static {
    fn next(&mut self) -> impl Future<Output = Option<String>> + Send;
}

impl Feed for mpsc::Receiver<String> {
    fn next(&mut self) -> impl Future<Output = Option<String>> + Send {
        self.recv()
    }
}

pub fn response(first: Vec<String>, feed: impl Feed) -> Response {
    let rest = stream::unfold(feed, |mut feed| async move {
        let text = match timeout(PING_EVERY, feed.next()).await {
            Ok(text) => text?,
            Err(_) => ": ping\n\n".into(),
        };
        Some((text, feed))
    });
    let frames = stream::iter(first).chain(rest).map(Ok::<_, std::convert::Infallible>);
    let headers = [
        (CONTENT_TYPE, "text/event-stream; charset=utf-8"),
        (CACHE_CONTROL, "no-store"),
    ];
    let mut response = (headers, Body::from_stream(frames)).into_response();
    let buffering = axum::http::HeaderValue::from_static("no");
    response.headers_mut().insert("x-accel-buffering", buffering);
    response
}
