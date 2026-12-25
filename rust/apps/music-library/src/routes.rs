use std::process::Stdio;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State as Shared};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post, put};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

use crate::auth::Users;
use crate::browse::{self, Answer};
use crate::catalogue::{Context, Query};
use crate::database::Library;
use crate::envelope::{SubsonicError, answer, to_xml};
use crate::media::{self, Media};
use crate::native::{self, NativeError};
use crate::songs_answer::SongsAnswer;
use crate::state::State;
use crate::{annotations, lists, playlists, queue, scan, times};

pub struct Server {
    pub library: Library,
    pub state: State,
    pub handle: std::sync::OnceLock<std::sync::Weak<Server>>,
}

const SLOW: std::time::Duration = std::time::Duration::from_secs(1);

enum Handler {
    Answer(fn(&Context) -> Answer),
    Songs(fn(&Context) -> Result<Option<SongsAnswer>, SubsonicError>),
    Media(fn(&Context) -> Result<Media, SubsonicError>),
}

fn handler(name: &str) -> Option<Handler> {
    use Handler::{Answer as A, Media as M, Songs as S};
    Some(match name {
        "ping" => A(browse::ping),
        "getLicense" => A(browse::license),
        "getOpenSubsonicExtensions" => A(browse::extensions),
        "getMusicFolders" => A(browse::music_folders),
        "getIndexes" => A(browse::indexes),
        "getArtists" => A(browse::artists),
        "getArtist" => A(browse::artist),
        "getAlbum" => A(browse::album),
        "getSong" => A(browse::song),
        "getSongs" => A(browse::songs),
        "getGenres" => A(browse::genres),
        "getMusicDirectory" => A(browse::directory),
        "getArtistInfo" | "getArtistInfo2" => A(browse::artist_info),
        "getAlbumInfo" | "getAlbumInfo2" => A(browse::album_info),
        "getUser" => A(browse::user),
        "getAlbumList2" => A(lists::album_list),
        "getRandomSongs" => A(lists::random_songs),
        "getSongsByGenre" => A(lists::songs_by_genre),
        "getStarred2" => A(lists::starred),
        "search3" => A(lists::search),
        "getTopSongs" => A(lists::top_songs),
        "getSimilarSongs2" => A(lists::similar_songs),
        "getLyricsBySongId" => A(lists::song_lyrics),
        "star" => A(annotations::star),
        "unstar" => A(annotations::unstar),
        "setRating" => A(annotations::set_rating),
        "scrobble" => A(annotations::scrobble),
        "getNowPlaying" => A(annotations::now_playing),
        "getPlaylists" => A(playlists::playlists),
        "getPlaylist" => S(playlists::playlist),
        "createPlaylist" => A(playlists::create),
        "updatePlaylist" => A(playlists::update),
        "deletePlaylist" => A(playlists::delete),
        "getPlayQueue" => S(queue::play_queue),
        "savePlayQueue" => A(queue::save_play_queue),
        "getBookmarks" => A(queue::bookmarks),
        "createBookmark" => A(queue::create_bookmark),
        "deleteBookmark" => A(queue::delete_bookmark),
        "getScanStatus" | "startScan" => A(scan::status),
        "stream" => M(media::stream),
        "download" => M(media::download),
        "getCoverArt" => M(media::cover),
        "getSpectrumCheck" => A(crate::spectrum::check),
        _ => return None,
    })
}

enum Outcome {
    Document(Value),
    Json(String),
    Media(Media),
}

pub fn scan_now(server: &Server, full: bool) {
    if !server.state.begin_scan() {
        return;
    }
    match crate::scanner::scan(&server.library, &server.state, full) {
        Ok(report)
            if report.added + report.changed + report.moved + report.missing > 0 || !report.unreadable.is_empty() =>
        {
            eprintln!(
                "music-library: scanned: {} added, {} changed, {} moved, {} missing",
                report.added, report.changed, report.moved, report.missing
            );
            for line in report.unreadable {
                eprintln!("music-library: unreadable: {line}");
            }
        }
        Ok(_) => {}
        Err(error) => eprintln!("music-library: the scan failed: {error}"),
    }
    server.state.info.want_pictures();
    server.state.end_scan();
}

fn subsonic(server: &Server, name: &str, query: Query, base_url: String) -> Outcome {
    let failed = |error: SubsonicError| Outcome::Document(answer(Map::new(), Some(&error)));
    let Some(chosen) = handler(name) else {
        return failed(SubsonicError::new(0, format!("Not supported here: {name}")));
    };
    let now = times::now();
    let user = match (Users {
        library: &server.library,
        now: now as i64,
    })
    .check(&query)
    {
        Ok(user) => user,
        Err(error) => return failed(error),
    };
    let context = match Context::new(&server.library, &server.state, user, query, base_url, now) {
        Ok(context) => context,
        Err(error) => return failed(error),
    };
    if name == "startScan" {
        if !context.is_admin() {
            return failed(SubsonicError::new(50, "Only an administrator can start a scan"));
        }
        let full = context.query.flag("fullScan", false);
        if let Some(server) = server.handle.get().and_then(std::sync::Weak::upgrade) {
            std::thread::spawn(move || scan_now(&server, full));
        }
        return match crate::scan::status(&context) {
            Ok(payload) => Outcome::Document(answer(payload, None)),
            Err(error) => failed(error),
        };
    }
    match chosen {
        Handler::Answer(work) => match work(&context) {
            Ok(payload) => Outcome::Document(answer(payload, None)),
            Err(error) => failed(error),
        },
        Handler::Songs(work) => match work(&context).and_then(|found| songs(&context, found)) {
            Ok(outcome) => outcome,
            Err(error) => failed(error),
        },
        Handler::Media(work) => match work(&context) {
            Ok(media) => Outcome::Media(media),
            Err(error) => failed(error),
        },
    }
}

fn songs(context: &Context, found: Option<SongsAnswer>) -> Result<Outcome, SubsonicError> {
    let Some(found) = found else {
        return Ok(Outcome::Document(answer(Map::new(), None)));
    };
    if context
        .query
        .get("f")
        .is_some_and(|format| format.eq_ignore_ascii_case("json"))
    {
        return Ok(Outcome::Json(found.json(context)?));
    }
    Ok(Outcome::Document(answer(found.whole(context)?, None)))
}

fn json_response(text: String) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], text).into_response()
}

fn document_response(document: &Value, query: &Query) -> Response {
    match query.get("f").unwrap_or("xml").to_lowercase().as_str() {
        "json" => json_response(document.to_string()),
        "jsonp" => {
            let callback = query.get("callback").unwrap_or("callback");
            (
                [(header::CONTENT_TYPE, "application/javascript")],
                format!("{callback}({document});"),
            )
                .into_response()
        }
        _ => ([(header::CONTENT_TYPE, "application/xml")], to_xml(document)).into_response(),
    }
}

fn base_url(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost");
    format!("http://{host}")
}

async fn rest(Shared(server): Shared<Arc<Server>>, Path(name): Path<String>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let mut query = Query::parse(parts.uri.query().unwrap_or(""));
    let form = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
    if parts.method == Method::POST && form {
        match axum::body::to_bytes(body, 1 << 20).await {
            Ok(bytes) => query.extend(Query::parse(&String::from_utf8_lossy(&bytes))),
            Err(_) => return (StatusCode::BAD_REQUEST, "unreadable form").into_response(),
        }
    }
    let name = name.trim_end_matches(".view").to_string();
    let base = base_url(&parts.headers);
    let asked = query.clone();
    let worker = server.clone();
    let started = std::time::Instant::now();
    let method = name.clone();
    let outcome = match tokio::task::spawn_blocking(move || subsonic(&worker, &name, asked, base)).await {
        Ok(outcome) => outcome,
        Err(error) => Outcome::Document(answer(
            Map::new(),
            Some(&SubsonicError::new(0, format!("The server failed: {error}"))),
        )),
    };
    let took = started.elapsed();
    if took >= SLOW {
        eprintln!("music-library: {method} took {:.1} s", took.as_secs_f64());
    }
    match outcome {
        Outcome::Document(document) => document_response(&document, &query),
        Outcome::Json(text) => json_response(text),
        Outcome::Media(media) => media_response(media, parts.headers).await,
    }
}

async fn media_response(media: Media, headers: HeaderMap) -> Response {
    match media {
        Media::File {
            path,
            content_type,
            download,
        } => {
            let mut request = Request::new(Body::empty());
            *request.headers_mut() = headers;
            let mut response = match ServeFile::new(&path).oneshot(request).await {
                Ok(response) => response.map(Body::new),
                Err(never) => match never {},
            };
            if let Ok(value) = HeaderValue::from_str(&content_type) {
                response.headers_mut().insert(header::CONTENT_TYPE, value);
            }
            // A cover's id changes with its picture, so it is kept as long as Navidrome let
            // clients keep it: every page asks for the same covers again.
            if content_type.starts_with("image/") {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=315360000"),
                );
            }
            if let Some(name) = download
                && let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", name.replace('"', "")))
            {
                response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
            }
            response
        }
        Media::Convert {
            argv,
            keep,
            content_type,
        } => converted(argv, keep, content_type),
    }
}

fn converted(argv: Vec<String>, keep: Option<std::path::PathBuf>, content_type: String) -> Response {
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(8);
    tokio::spawn(async move {
        let Some((program, arguments)) = argv.split_first() else {
            return;
        };
        let mut child = match tokio::process::Command::new(program)
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                let _ = sender.send(Err(error)).await;
                return;
            }
        };
        let Some(mut output) = child.stdout.take() else { return };
        let partial = keep.as_ref().map(|k| k.with_extension("part"));
        let mut sink = match &partial {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                tokio::fs::File::create(path).await.ok()
            }
            None => None,
        };
        let mut buffer = vec![0u8; 65536];
        let mut whole = true;
        loop {
            match output.read(&mut buffer).await {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = Bytes::copy_from_slice(&buffer[..n]);
                    if let Some(file) = sink.as_mut()
                        && file.write_all(&chunk).await.is_err()
                    {
                        sink = None;
                    }
                    if sender.send(Ok(chunk)).await.is_err() {
                        whole = false;
                        break;
                    }
                }
                Err(_) => {
                    whole = false;
                    break;
                }
            }
        }
        let finished = whole && child.wait().await.map(|s| s.success()).unwrap_or(false);
        if let (Some(mut file), Some(partial), Some(keep)) = (sink, partial, keep) {
            let _ = file.flush().await;
            if finished {
                let _ = tokio::fs::rename(&partial, &keep).await;
            } else {
                let _ = tokio::fs::remove_file(&partial).await;
            }
        }
    });
    (
        [(header::CONTENT_TYPE, content_type)],
        Body::from_stream(Chunks(receiver)),
    )
        .into_response()
}

struct Chunks(tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl futures_core::Stream for Chunks {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(context)
    }
}

fn native_error(error: NativeError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, axum::Json(json!({"error": error.message}))).into_response()
}

async fn login(Shared(server): Shared<Arc<Server>>, body: Bytes) -> Response {
    let Ok(asked) = serde_json::from_slice::<Value>(&body) else {
        return native_error(NativeError {
            status: 400,
            message: "Expected a JSON body".into(),
        });
    };
    let (username, password) = (
        asked["username"].as_str().unwrap_or("").to_string(),
        asked["password"].as_str().unwrap_or("").to_string(),
    );
    let worker = server.clone();
    let signed = tokio::task::spawn_blocking(move || {
        Users {
            library: &worker.library,
            now: times::now() as i64,
        }
        .login(&username, &password)
    })
    .await;
    match signed {
        Ok(Ok(Some(answer))) => axum::Json(answer).into_response(),
        Ok(Ok(None)) => native_error(NativeError {
            status: 401,
            message: "Invalid username or password".into(),
        }),
        Ok(Err(error)) => native_error(error.into()),
        Err(error) => native_error(NativeError {
            status: 500,
            message: error.to_string(),
        }),
    }
}

type NativeWork = Box<dyn FnOnce(&Context) -> Result<(Value, Option<i64>), NativeError> + Send>;

async fn native_call(server: Arc<Server>, headers: HeaderMap, query: Query, work: NativeWork) -> Response {
    let bearer = headers
        .get("x-nd-authorization")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let base = base_url(&headers);
    let result = tokio::task::spawn_blocking(move || -> Result<(Value, Option<i64>, String), NativeError> {
        let now = times::now();
        let users = Users {
            library: &server.library,
            now: now as i64,
        };
        let user = users.bearer(bearer.as_deref())?.ok_or(NativeError {
            status: 401,
            message: "Not signed in".into(),
        })?;
        let refreshed = users.issue(&user)?;
        let context = Context::new(&server.library, &server.state, user, query, base, now)?;
        let (body, total) = work(&context)?;
        Ok((body, total, refreshed))
    })
    .await;
    match result {
        Ok(Ok((body, total, token))) => {
            let mut response = axum::Json(body).into_response();
            if let Ok(value) = HeaderValue::from_str(&token) {
                response.headers_mut().insert("x-nd-authorization", value);
            }
            if let Some(total) = total
                && let Ok(value) = HeaderValue::from_str(&total.to_string())
            {
                response.headers_mut().insert("X-Total-Count", value);
            }
            response
        }
        Ok(Err(error)) => native_error(error),
        Err(error) => native_error(NativeError {
            status: 500,
            message: error.to_string(),
        }),
    }
}

async fn api_songs(Shared(server): Shared<Arc<Server>>, request: Request) -> Response {
    let query = Query::parse(request.uri().query().unwrap_or(""));
    native_call(
        server,
        request.headers().clone(),
        query,
        Box::new(|c| native::songs(c).map(|(b, t)| (b, Some(t)))),
    )
    .await
}

async fn api_albums(Shared(server): Shared<Arc<Server>>, request: Request) -> Response {
    let query = Query::parse(request.uri().query().unwrap_or(""));
    native_call(
        server,
        request.headers().clone(),
        query,
        Box::new(|c| native::albums(c).map(|(b, t)| (b, Some(t)))),
    )
    .await
}

async fn api_move(
    Shared(server): Shared<Arc<Server>>,
    Path((playlist, position)): Path<(String, usize)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let insert_before = serde_json::from_slice::<Value>(&body).ok().and_then(|v| {
        v["insert_before"]
            .as_str()
            .and_then(|s| s.parse::<usize>().ok())
            .or(v["insert_before"].as_u64().map(|n| n as usize))
    });
    let Some(insert_before) = insert_before else {
        return native_error(NativeError {
            status: 400,
            message: "insert_before must be a number".into(),
        });
    };
    native_call(
        server,
        headers,
        Query::default(),
        Box::new(move |c| {
            playlists::move_track(c, &playlist, position, insert_before)?;
            Ok((json!({"id": position}), None))
        }),
    )
    .await
}

pub fn router(server: Arc<Server>) -> Router {
    let web = ServeDir::new(&server.state.config.web);
    Router::new()
        .route("/", get(|| async { Redirect::to("/app/") }))
        .nest_service("/app", web)
        .route("/rest/{name}", any(rest))
        .route("/auth/login", post(login))
        .route("/api/song", get(api_songs))
        .route("/api/album", get(api_albums))
        .route("/api/playlist/{playlist}/tracks/{position}", put(api_move))
        .with_state(server)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn covers_are_kept_by_clients_and_songs_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cover.jpg");
        std::fs::write(&path, b"jpeg bytes").unwrap();
        let file = |content_type: &str| Media::File {
            path: path.clone(),
            content_type: content_type.into(),
            download: None,
        };
        let cover = media_response(file("image/jpeg"), HeaderMap::new()).await;
        assert_eq!(cover.headers()[header::CACHE_CONTROL], "public, max-age=315360000");
        let song = media_response(file("audio/flac"), HeaderMap::new()).await;
        assert!(song.headers().get(header::CACHE_CONTROL).is_none());
    }
}
