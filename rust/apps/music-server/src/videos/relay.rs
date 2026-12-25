use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::Response;
use tokio::sync::mpsc;

use super::streams::Headers;
use super::{Done, Trouble, Videos, locked};

const PIECE: usize = 64 << 10;
/// Held for a slow player, before YouTube is made to wait.
const PIECES_AHEAD: usize = 8;
const MOST_TEXT: u64 = 16 << 20;
const PASSED_ON: [HeaderName; 2] = [header::CONTENT_LENGTH, header::CONTENT_RANGE];

pub struct Upstream(ureq::Agent);

type Answer = ureq::http::Response<ureq::Body>;

impl Default for Upstream {
    fn default() -> Upstream {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(20)));
        Upstream(config.build().into())
    }
}

impl Upstream {
    fn open(&self, url: &str, headers: &Headers, range: Option<&str>) -> Done<Answer> {
        let mut request = self.0.get(url);
        for (name, value) in headers {
            if !name.eq_ignore_ascii_case("accept-encoding") {
                request = request.header(name, value);
            }
        }
        if let Some(range) = range {
            request = request.header("Range", range);
        }
        request.call().map_err(|error| match error {
            ureq::Error::StatusCode(status) => Trouble::Upstream(status),
            other => Trouble::Failed(other.to_string()),
        })
    }

    pub fn text(&self, url: &str, headers: &Headers) -> Done<String> {
        let mut answer = self.open(url, headers, None)?;
        let body = answer.body_mut().with_config().limit(MOST_TEXT).read_to_vec();
        body.map(|text| String::from_utf8_lossy(&text).into_owned())
            .map_err(|e| Trouble::Failed(e.to_string()))
    }

    pub fn start(&self, url: &str, headers: &Headers, length: u64) -> Done<Vec<u8>> {
        let mut answer = self.open(url, headers, Some(&format!("bytes=0-{}", length - 1)))?;
        let mut start = Vec::new();
        let read = answer.body_mut().as_reader().take(length).read_to_end(&mut start);
        read.map_err(|e| Trouble::Failed(e.to_string()))?;
        Ok(start)
    }
}

/// Passed on as it comes, and dropped when the player moves on or seeks.
fn passed_on(answer: Answer, kind: &'static str) -> Response {
    let (parts, body) = answer.into_parts();
    let (send, mut pieces) = mpsc::channel::<std::io::Result<Bytes>>(PIECES_AHEAD);
    std::thread::spawn(move || {
        let mut body = body.into_reader();
        loop {
            let mut piece = vec![0; PIECE];
            let piece = match body.read(&mut piece) {
                Ok(0) => return,
                Ok(read) => {
                    piece.truncate(read);
                    Ok(Bytes::from(piece))
                }
                Err(error) => Err(error),
            };
            let is_over = piece.is_err();
            if send.blocking_send(piece).is_err() || is_over {
                return;
            }
        }
    });
    let pieces = futures_util::stream::poll_fn(move |context| pieces.poll_recv(context));
    let mut response = Response::new(Body::from_stream(pieces));
    *response.status_mut() = StatusCode::from_u16(parts.status.as_u16()).unwrap_or(StatusCode::OK);
    let headers = response.headers_mut();
    for name in PASSED_ON {
        let value = parts
            .headers
            .get(name.as_str())
            .and_then(|value| HeaderValue::from_bytes(value.as_bytes()).ok());
        headers.extend(value.map(|value| (name, value)));
    }
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

impl Videos {
    pub fn relay_stream(&self, id: &str, itag: &str, range: Option<&str>) -> Done<Response> {
        self.with_fresh_addresses(id, |resolved| {
            let stream = resolved.stream(itag).ok_or(Trouble::Missing("no such stream"))?;
            resolved.wait_until_available();
            let kind = match stream.extension.as_str() {
                "mp4" => "video/mp4",
                "m4a" => "audio/mp4",
                "webm" => "audio/webm",
                _ => "application/octet-stream",
            };
            Ok(passed_on(
                self.upstream.open(&stream.url, &stream.headers, range)?,
                kind,
            ))
        })
    }

    pub fn relay_segment(&self, id: &str, itag: &str, number: usize, range: Option<&str>) -> Done<Response> {
        self.with_fresh_addresses(id, |resolved| {
            let none = Trouble::Missing("no such segment");
            let hls = resolved.hls.as_ref().ok_or(none.clone())?;
            let known = || locked(&hls.segments).get(itag).cloned();
            let segments: Arc<Vec<String>> = match known() {
                Some(segments) => segments,
                None => {
                    self.media(id, itag, "")?;
                    known().ok_or(none.clone())?
                }
            };
            let address = segments.get(number).ok_or(none)?;
            let kind = match address.split('?').next().and_then(|path| path.rsplit('.').next()) {
                Some("aac") => "audio/aac",
                Some("mp4" | "m4s") => "video/mp4",
                _ => "video/mp2t",
            };
            Ok(passed_on(self.upstream.open(address, &hls.headers, range)?, kind))
        })
    }
}
