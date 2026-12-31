use std::sync::{Arc, LazyLock};

use axum::http::{HeaderMap, Method, header};
use axum::response::{IntoResponse, Response};
use regex::Regex;
use serde_json::{Value, json};

use super::{Done, Trouble, Videos, Wanted, playlists};
use crate::names::pattern;
use crate::query::Query;
use crate::reply::{Answer, Refused, Reply, ok};
use crate::v1::{Asked, object};

const PLAYLIST: &str = "application/vnd.apple.mpegurl";
const TALLEST_ASKED: i64 = 4320;

static HLS_PLAYLIST: LazyLock<Regex> = LazyLock::new(|| pattern(r"^h(\d+)\.m3u8$"));
static STREAM: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(\d+)\.(m3u8|mp4|m4a|webm)$"));
static SEGMENTS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^h(\d+)$"));
static SEGMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(\d+)\.(?:ts|mp4|m4s|aac)$"));

fn suffix(query: &Query) -> String {
    let token = query.text("token");
    if token.is_empty() {
        return String::new();
    }
    let quoted = percent_encoding::utf8_percent_encode(token, percent_encoding::NON_ALPHANUMERIC);
    format!("?token={quoted}")
}

fn height(query: &Query) -> Option<u32> {
    Some(query.between("height", 0, 0, TALLEST_ASKED) as u32).filter(|height| *height > 0)
}

pub fn answer(videos: &Arc<Videos>, asked: &Asked) -> Option<Answer> {
    let query = asked.query;
    let named = [query.text("artist"), query.text("title")];
    let seconds = query.number("duration").filter(|seconds: &f64| *seconds > 0.0);
    let answered = match (asked.method, asked.path) {
        (&Method::GET, ["video", "search"]) => {
            let found = videos.search(query.text("q"), query.count("limit", 12, 30));
            found
                .map_err(Refused::from)
                .and_then(|items| ok(json!({"items": items})))
        }
        (&Method::GET, ["video", "match"]) => videos
            .find(named[0], named[1], seconds, query.flag("warm"))
            .and_then(ok),
        (&Method::PUT, ["video", "match"]) => object(asked).and_then(|body| choose(videos, &body)),
        (&Method::DELETE, ["video", "match"]) => {
            videos.reset(named[0], named[1]).and_then(|()| ok(json!({"ok": true})))
        }
        (&Method::GET, ["video", id, "streams"]) => {
            let suffix = suffix(query);
            let wanted = Wanted {
                suffix: &suffix,
                height: height(query),
            };
            videos.to_open(id, wanted).map_err(Refused::from).and_then(ok)
        }
        _ => return None,
    };
    Some(answered)
}

fn choose(videos: &Arc<Videos>, body: &Value) -> Answer {
    if !body["video"].is_object() {
        return Err(Refused::new(400, "video must be an object"));
    }
    let text = |name: &str| body[name].as_str().unwrap_or("");
    ok(videos.choose(text("artist"), text("title"), &body["video"])?)
}

/// A player fetches these without our headers, so the token can come in the address.
pub fn is_raw(path: &[&str]) -> bool {
    match path {
        ["video", _, name] => {
            matches!(*name, "master.m3u8" | "thumb") || HLS_PLAYLIST.is_match(name) || STREAM.is_match(name)
        }
        ["video", _, segments, name] => SEGMENTS.is_match(segments) && SEGMENT.is_match(name),
        _ => false,
    }
}

fn text(kind: &'static str, text: String) -> Response {
    let headers = [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-store")];
    (headers, text).into_response()
}

pub fn raw(videos: &Videos, path: &[&str], query: &Query, headers: &HeaderMap) -> Response {
    raw_answer(videos, path, query, headers)
        .unwrap_or_else(|trouble| Reply::from(Refused::from(trouble)).into_response())
}

fn raw_answer(videos: &Videos, path: &[&str], query: &Query, headers: &HeaderMap) -> Done<Response> {
    let suffix = suffix(query);
    let range = headers.get(header::RANGE).and_then(|range| range.to_str().ok());
    let number = |pattern: &Regex, name: &str| pattern.captures(name).map(|found| found[1].to_string());
    match path {
        ["video", id, "thumb"] => {
            let picture = videos.thumbnail(id).ok_or(Trouble::Missing("no thumbnail"))?;
            let headers = [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "max-age=604800"),
            ];
            Ok((headers, picture.to_vec()).into_response())
        }
        ["video", id, "master.m3u8"] => {
            let wanted = Wanted {
                suffix: &suffix,
                height: height(query),
            };
            let playlist = videos.master(id, wanted)?;
            Ok(text(
                PLAYLIST,
                match query.text("sound") {
                    "0" => playlists::picture_only(&playlist),
                    _ => playlist,
                },
            ))
        }
        ["video", id, name] => {
            if let Some(itag) = number(&HLS_PLAYLIST, name) {
                return Ok(text(PLAYLIST, videos.media(id, &itag, &suffix)?));
            }
            let itag = number(&STREAM, name).ok_or(Trouble::Missing("no such stream"))?;
            if name.ends_with(".m3u8") {
                return Ok(text(PLAYLIST, videos.stream_playlist(id, &itag, &suffix)?));
            }
            videos.relay_stream(id, &itag, range)
        }
        ["video", id, segments, name] => {
            let found = number(&SEGMENTS, segments).zip(number(&SEGMENT, name));
            let (itag, name) = found.ok_or(Trouble::Missing("no such segment"))?;
            let place = name.parse().map_err(|_| Trouble::Missing("no such segment"))?;
            videos.relay_segment(id, &itag, place, range)
        }
        _ => Err(Trouble::Missing("no such stream")),
    }
}
