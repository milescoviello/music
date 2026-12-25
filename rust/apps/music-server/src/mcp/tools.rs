use std::sync::LazyLock;

use axum::http::Method;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Map, Value, json};

use super::arguments::Kind::{Anything, Flag, Number, Object, Text, Texts, Whole, Wholes};
use super::arguments::{Argument, Given, maybe, needed, schema, with};
use crate::subsonic::is_deleting;

const IN_A_PATH: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

pub struct Asked {
    pub method: Method,
    pub address: String,
    pub body: Option<Value>,
}

pub enum Next {
    Ask(Asked),
    ConfirmFirst(String),
}

type Decided = Result<Next, String>;

#[derive(Clone, Copy, PartialEq)]
enum Hint {
    Reading,
    Changing,
    Deleting,
}

pub struct Tool {
    pub name: &'static str,
    about: &'static str,
    hint: Hint,
    arguments: Vec<Argument>,
    decide: fn(&Given) -> Decided,
}

impl Tool {
    pub fn listed(&self) -> Value {
        let mut listed = json!({"name": self.name, "description": self.about, "inputSchema": schema(&self.arguments)});
        match self.hint {
            Hint::Reading => listed["annotations"] = json!({"readOnlyHint": true}),
            Hint::Deleting => listed["annotations"] = json!({"destructiveHint": true}),
            Hint::Changing => {}
        }
        listed
    }

    pub fn asked(&self, given: Map<String, Value>) -> Decided {
        (self.decide)(&Given::read(&self.arguments, given)?)
    }
}

fn encoded(id: &str) -> String {
    utf8_percent_encode(id, IN_A_PATH).to_string()
}

fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), String::from)
}

fn address(path: &str, query: &Map<String, Value>) -> String {
    let mut pairs = form_urlencoded::Serializer::new(String::new());
    for (name, value) in query {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                pairs.extend_pairs(items.iter().map(|item| (name, plain(item))));
            }
            value => {
                pairs.append_pair(name, &plain(value));
            }
        }
    }
    let query = pairs.finish();
    let mark = match (query.is_empty(), path.contains('?')) {
        (true, _) => "",
        (false, true) => "&",
        (false, false) => "?",
    };
    format!("{path}{mark}{query}")
}

fn read(path: &str, query: Value) -> Decided {
    Ok(Next::Ask(Asked {
        method: Method::GET,
        address: address(path, &query.as_object().cloned().unwrap_or_default()),
        body: None,
    }))
}

fn send(method: Method, path: &str, body: Value) -> Decided {
    Ok(Next::Ask(Asked {
        method,
        address: path.into(),
        body: Some(body),
    }))
}

fn delete(path: &str, query: Value) -> Decided {
    read(path, query).map(|next| match next {
        Next::Ask(asked) => Next::Ask(Asked {
            method: Method::DELETE,
            ..asked
        }),
        other => other,
    })
}

fn confirm_first(what: impl Into<String>) -> Decided {
    Ok(Next::ConfirmFirst(what.into()))
}

fn tool(
    hint: Hint,
    name: &'static str,
    arguments: impl IntoIterator<Item = Argument>,
    decide: fn(&Given) -> Decided,
    about: &'static str,
) -> Tool {
    Tool {
        name,
        about,
        hint,
        arguments: arguments.into_iter().collect(),
        decide,
    }
}

pub static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    let mut tools = playback();
    tools.extend(library());
    tools.extend(listening());
    tools.extend(getting());
    tools.extend(everything_else());
    tools
});

fn playback() -> Vec<Tool> {
    let what = || {
        [
            with("query", Text, ""),
            with("kind", Text, "search"),
            with("id", Text, ""),
            with("device", Text, ""),
        ]
    };
    vec![
        tool(
            Hint::Reading,
            "now_playing",
            [],
            |_| read("/v2/now", json!({})),
            "What is playing now and on which device, with the shared queue.",
        ),
        tool(
            Hint::Reading,
            "devices",
            [],
            |_| read("/v2/devices", json!({})),
            "Every device (iPhone, laptops): online or not, what each plays, which one is active.",
        ),
        tool(
            Hint::Changing,
            "play",
            what().into_iter().chain([with("shuffle", Flag, false)]),
            |given| {
                send(
                    Method::POST,
                    "/v2/play",
                    wanted(given, "shuffled", given.value("shuffle")),
                )
            },
            "Play something. kind: search (default; uses query: a song, album or artist name), song, album, artist, \
             playlist, radio (id = a seed song, or empty for library radio), liked. device: a name or id (\"phone\", \
             \"laptop\"); empty = where music plays now.",
        ),
        tool(
            Hint::Changing,
            "control",
            [
                needed("action", Text),
                with("device", Text, ""),
                maybe("seconds", Number),
                maybe("value", Number),
                maybe("index", Whole),
                maybe("to", Whole),
                maybe("repeat_mode", Text),
                maybe("on", Flag),
                with("confirm", Flag, false),
            ],
            control,
            "Control playback. action: play, pause, toggle, next, previous, seek (seconds), skip (seconds, +/-), \
             volume (value 0-1), speed (value 0.5-2), startOver, jump (index), remove (index), move (index, to), \
             shuffle (on), repeat (repeat_mode off|all|one), clearQueue (needs confirm).",
        ),
        tool(
            Hint::Reading,
            "queue",
            [],
            |_| read("/v2/queue", json!({})),
            "The shared queue: songs, position, shuffle, repeat, where it came from.",
        ),
        tool(
            Hint::Changing,
            "add_to_queue",
            what().into_iter().chain([with("where", Text, "later")]),
            |given| {
                let action = match given.text("where") {
                    "next" => "playNext",
                    "end" => "append",
                    _ => "addToUpNext",
                };
                send(Method::POST, "/v2/queue", wanted(given, "action", json!(action)))
            },
            "Add to the queue without replacing it. where: next (right after this song), later (Up Next), end.",
        ),
    ]
}

fn wanted(given: &Given, more: &str, value: Value) -> Value {
    json!({"kind": given.text("kind"), "id": given.unless_empty("id"), "query": given.unless_empty("query"),
           "device": given.unless_empty("device"), more: value})
}

fn control(given: &Given) -> Decided {
    if given.text("action") == "clearQueue" && !given.is_on("confirm") {
        return confirm_first("clear the whole queue");
    }
    let mut command = json!({"action": given.text("action"), "device": given.unless_empty("device")});
    for (name, asked) in [
        ("seconds", "seconds"),
        ("value", "value"),
        ("index", "index"),
        ("to", "to"),
        ("repeatMode", "repeat_mode"),
        ("shuffled", "on"),
    ] {
        let value = given.value(asked);
        if !value.is_null() {
            command[name] = value;
        }
    }
    send(Method::POST, "/v2/control", command)
}

fn library() -> Vec<Tool> {
    vec![
        tool(
            Hint::Reading,
            "search",
            [
                needed("query", Text),
                with("songs", Whole, 20),
                with("albums", Whole, 10),
                with("artists", Whole, 5),
            ],
            |given| {
                let counts = json!({"q": given.text("query"), "songs": given.value("songs"),
                                    "albums": given.value("albums"), "artists": given.value("artists")});
                read("/v2/search", counts)
            },
            "Search the library: artists, albums and songs.",
        ),
        tool(
            Hint::Reading,
            "get_item",
            [needed("kind", Text), needed("id", Text)],
            |given| {
                let folder = match given.text("kind") {
                    "playlist" => "playlists",
                    "song" => "songs",
                    _ => folder(given, "kind is artist, album, song or playlist")?,
                };
                read(&format!("/v2/{folder}/{}", encoded(given.text("id"))), json!({}))
            },
            "One artist (with albums and top songs), album (with songs), song, or playlist (with songs) by id.",
        ),
        tool(
            Hint::Reading,
            "albums",
            [
                with("list", Text, "newest"),
                with("size", Whole, 20),
                with("genre", Text, ""),
                maybe("from_year", Whole),
                maybe("to_year", Whole),
            ],
            |given| {
                let asked = json!({"type": given.text("list"), "size": given.value("size"),
                                   "genre": given.unless_empty("genre"), "fromYear": given.value("from_year"),
                                   "toYear": given.value("to_year")});
                read("/v2/albums", asked)
            },
            "Albums by list: newest (added), recent (played), frequent, random, starred, alphabeticalByName, byYear \
             (from_year/to_year), byGenre (genre).",
        ),
        tool(
            Hint::Reading,
            "playlists",
            [],
            |_| read("/v2/playlists", json!({})),
            "Every playlist.",
        ),
        tool(
            Hint::Changing,
            "create_playlist",
            [needed("name", Text), maybe("song_ids", Texts)],
            |given| {
                let made = json!({"name": given.text("name"), "songs": given.value("song_ids")});
                send(Method::POST, "/v2/playlists", made)
            },
            "Make a playlist, optionally with songs (ids).",
        ),
        tool(
            Hint::Changing,
            "edit_playlist",
            [
                needed("id", Text),
                maybe("name", Text),
                maybe("add_song_ids", Texts),
                maybe("remove_indexes", Wholes),
                with("confirm", Flag, false),
            ],
            edit_playlist,
            "Rename a playlist, add songs, or take songs off by their 0-based places (removing needs confirm).",
        ),
        tool(
            Hint::Deleting,
            "delete_playlist",
            [needed("id", Text), with("confirm", Flag, false)],
            |given| {
                if !given.is_on("confirm") {
                    return confirm_first("delete this playlist");
                }
                delete(&format!("/v2/playlists/{}", encoded(given.text("id"))), json!({}))
            },
            "Delete a playlist (needs confirm).",
        ),
        tool(
            Hint::Changing,
            "like",
            [
                needed("id", Text),
                with("kind", Text, "song"),
                with("liked", Flag, true),
            ],
            |given| {
                let thing = json!({"kind": given.text("kind"), "id": given.text("id")});
                if given.is_on("liked") {
                    send(Method::POST, "/v2/likes", thing)
                } else {
                    delete("/v2/likes", thing)
                }
            },
            "Like (or with liked=false, un-like) a song, album or artist.",
        ),
        tool(
            Hint::Changing,
            "rate",
            [needed("id", Text), needed("rating", Whole)],
            |given| {
                let rated = json!({"id": given.text("id"), "rating": given.value("rating")});
                send(Method::PUT, "/v2/ratings", rated)
            },
            "Rate a song, album or artist 1-5 (0 clears). Refused for anything rated in the app: its score and stars \
             change only there.",
        ),
        tool(
            Hint::Reading,
            "liked",
            [],
            |_| read("/v2/starred", json!({})),
            "Everything liked: artists, albums, songs.",
        ),
        tool(
            Hint::Reading,
            "lyrics",
            [needed("song_id", Text)],
            |given| {
                read(
                    &format!("/v2/songs/{}/lyrics", encoded(given.text("song_id"))),
                    json!({}),
                )
            },
            "A song's lyrics (timed where there are).",
        ),
        tool(
            Hint::Reading,
            "about",
            [needed("kind", Text), needed("id", Text)],
            |given| read(&sonic(given, "about")?, json!({})),
            "What a song, album or artist is about: summary, Genius and Wikipedia background.",
        ),
        tool(
            Hint::Reading,
            "similar",
            [needed("kind", Text), needed("id", Text), with("limit", Whole, 20)],
            |given| read(&sonic(given, "similar")?, json!({"limit": given.value("limit")})),
            "Sonically similar songs, albums or artists (by how they sound).",
        ),
    ]
}

fn folder(given: &Given, otherwise: &str) -> Result<&'static str, String> {
    match given.text("kind") {
        "song" => Ok("tracks"),
        "album" => Ok("albums"),
        "artist" => Ok("artists"),
        _ => Err(otherwise.into()),
    }
}

fn sonic(given: &Given, what: &str) -> Result<String, String> {
    let folder = folder(given, "kind is song, album or artist")?;
    Ok(format!("/v2/sonic/{folder}/{}/{what}", encoded(given.text("id"))))
}

fn edit_playlist(given: &Given) -> Decided {
    let removed = given.value("remove_indexes");
    let count = removed.as_array().map_or(0, Vec::len);
    if count > 0 && !given.is_on("confirm") {
        return confirm_first(format!("take {count} song(s) off the playlist"));
    }
    let changes = json!({"name": given.value("name"), "add": given.value("add_song_ids"), "remove": removed});
    let path = format!("/v2/playlists/{}", encoded(given.text("id")));
    send(Method::PATCH, &path, changes)
}

fn listening() -> Vec<Tool> {
    vec![
        tool(
            Hint::Reading,
            "stats",
            [
                with("period", Text, "week"),
                with("start", Text, ""),
                with("end", Text, ""),
                with("top", Whole, 10),
            ],
            |given| {
                let asked = json!({"period": given.text("period"), "start": given.unless_empty("start"),
                                   "end": given.unless_empty("end"), "top": given.value("top")});
                read("/v2/stats", asked)
            },
            "Listening totals and top artists, albums, songs. period: today, yesterday, week, month, year, last-year, \
             all; or start/end dates YYYY-MM-DD.",
        ),
        tool(
            Hint::Reading,
            "listening_of",
            [
                with("artist", Text, ""),
                with("album", Text, ""),
                with("song", Text, ""),
            ],
            |given| {
                let asked = json!({"artist": given.unless_empty("artist"), "album": given.unless_empty("album"),
                                   "song": given.unless_empty("song")});
                read("/v2/stats/about", asked)
            },
            "One artist, album or song across the whole history: plays, time, first and last play, by year.",
        ),
        tool(
            Hint::Reading,
            "history",
            [
                with("limit", Whole, 50),
                with("since", Number, 0),
                with("artist", Text, ""),
            ],
            |given| {
                let asked = json!({"limit": given.value("limit"), "since": given.value("since"),
                                   "artist": given.unless_empty("artist")});
                read("/v2/history", asked)
            },
            "Recent plays, newest first (since = unix seconds).",
        ),
    ]
}

fn getting() -> Vec<Tool> {
    vec![
        tool(
            Hint::Reading,
            "find_music",
            [needed("query", Text)],
            |given| read("/v2/catalog/search", json!({"q": given.text("query")})),
            "Search what can be got (YouTube Music's catalog), marked when the library already has it.",
        ),
        tool(
            Hint::Changing,
            "get_music",
            [
                needed("artist", Text),
                needed("title", Text),
                with("kind", Text, "album"),
                with("album_id", Text, ""),
                with("with_album", Flag, false),
            ],
            |given| {
                let asked = json!({"kind": given.text("kind"), "artist": given.text("artist"),
                                   "title": given.text("title"), "albumId": given.unless_empty("album_id"),
                                   "album_too": given.value("with_album")});
                send(Method::POST, "/v2/requests", asked)
            },
            "Request an album or song from Soulseek (lossless, checked, added to the library). album_id = the \
             catalog's albumId from find_music, when there is one.",
        ),
        tool(
            Hint::Reading,
            "requests",
            [],
            |_| read("/v2/requests", json!({})),
            "Soulseek requests and where each stands.",
        ),
    ]
}

fn everything_else() -> Vec<Tool> {
    vec![
        tool(
            Hint::Reading,
            "recent_events",
            [
                with("since", Whole, 0),
                with("types", Text, ""),
                with("limit", Whole, 50),
            ],
            |given| {
                let asked = json!({"since": given.value("since"), "types": given.unless_empty("types"),
                                   "limit": given.value("limit")});
                read("/v2/events", asked)
            },
            "What happened lately: playback, likes, playlists, new albums, requests, recaps (types = prefixes).",
        ),
        tool(
            Hint::Changing,
            "subsonic",
            [
                needed("method", Text),
                maybe("params", Object),
                with("confirm", Flag, false),
            ],
            |given| {
                let (method, params) = (given.text("method"), given.value("params"));
                if is_deleting(method, &params) && !given.is_on("confirm") {
                    return confirm_first(format!("call {method}, which deletes or removes something"));
                }
                let body = if params.is_null() { json!({}) } else { params };
                send(Method::POST, &format!("/v2/subsonic/{}", encoded(method)), body)
            },
            "Any Subsonic/OpenSubsonic API call (e.g. getAlbumList2, getSimilarSongs2, startScan), signed in as the \
             owner. Deleting methods need confirm.",
        ),
        tool(
            Hint::Changing,
            "api",
            [
                needed("method", Text),
                needed("path", Text),
                maybe("params", Object),
                maybe("body", Anything),
                with("confirm", Flag, false),
            ],
            api,
            "Any music API call: method GET/POST/PUT/PATCH/DELETE, path under /v2 (e.g. /v2/keys, /v2/webhooks, \
             /v2/navidrome/user, /v2/sonic/radio). The list is GET /openapi.json. DELETE needs confirm.",
        ),
    ]
}

fn takes_something_away(method: &str, path: &str, params: &Value, body: &Value) -> bool {
    let called = path
        .strip_prefix("/v2/subsonic/")
        .map(|rest| rest.split('?').next().unwrap_or(rest));
    let takes_songs_off =
        path.starts_with("/v2/playlists/") && body["remove"].as_array().is_some_and(|r| !r.is_empty());
    method == "DELETE"
        || takes_songs_off
        || called.is_some_and(|call| {
            is_deleting(call, params) || is_deleting(call, body) || path.contains("songIndexToRemove")
        })
}

fn api(given: &Given) -> Decided {
    let path = given.text("path");
    if !path.starts_with("/v2/") {
        return Err("path starts with /v2/".into());
    }
    let method = given.text("method").to_uppercase();
    let (params, body) = (given.value("params"), given.value("body"));
    if takes_something_away(&method, path, &params, &body) && !given.is_on("confirm") {
        return confirm_first(format!("{method} {path}"));
    }
    Ok(Next::Ask(Asked {
        method: Method::from_bytes(method.as_bytes()).map_err(|_| format!("no such method: {method}"))?,
        address: address(path, &params.as_object().cloned().unwrap_or_default()),
        body: (!body.is_null()).then_some(body),
    }))
}
