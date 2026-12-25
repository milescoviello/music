use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use super::Kind::{Flag, Integer, Text};
use super::{Answer, Call, Endpoint, answer, changing, defaulting, optional, reading, required};
use crate::fetch::streamed;
use crate::keys::Scope;
use crate::reply::Refused;
use crate::subsonic::Params;

const PASSED_ON: [HeaderName; 7] = [
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::CACHE_CONTROL,
    header::ETAG,
    header::LAST_MODIFIED,
    header::CONTENT_TYPE,
];
const LISTS: &str = "Albums by a list: newest, recent, frequent, random, starred, byYear, byGenre…";

pub fn endpoints() -> Vec<Endpoint> {
    let (library, admin) = (Scope::Library, Scope::Admin);
    vec![
        reading("/search", search, "Artists, albums and songs matching words").with([
            required("q"),
            defaulting("artists", Integer, "5"),
            defaulting("albums", Integer, "10"),
            defaulting("songs", Integer, "20"),
        ]),
        reading("/artists", artists, "Every artist, A to Z"),
        reading("/artists/{artist_id}", artist, "An artist, its albums, its top songs"),
        reading("/albums", albums, LISTS).with([
            defaulting("type", Text, "newest"),
            defaulting("size", Integer, "20"),
            defaulting("offset", Integer, "0"),
            optional("fromYear", Integer),
            optional("toYear", Integer),
            optional("genre", Text),
        ]),
        reading("/albums/{album_id}", album, "An album and its songs"),
        reading("/songs/{song_id}", song, "A song"),
        reading(
            "/songs/{song_id}/lyrics",
            lyrics,
            "A song's lyrics, timed where there are",
        ),
        reading("/songs/{song_id}/stream", stream, "The song's audio (byte ranges work)")
            .with([optional("format", Text), optional("maxBitRate", Integer)]),
        reading("/cover/{cover_id}", cover, "Cover art").with([optional("size", Integer)]),
        reading("/starred", starred, "Everything liked"),
        changing(Method::POST, "/likes", library, like, "Like a song, album or artist"),
        changing(Method::DELETE, "/likes", library, unlike, "Take a like back")
            .with([defaulting("kind", Text, "song"), required("id")]),
        changing(Method::PUT, "/ratings", library, rate, "Rate 0 to 5 (0 clears)"),
        changing(
            Method::POST,
            "/library/scan",
            admin,
            scan,
            "Ask the music server to scan the library",
        )
        .with([defaulting("full", Flag, "false")])
        .without_a_body(),
    ]
}

pub fn playlist_endpoints() -> Vec<Endpoint> {
    let (library, one) = (Scope::Library, "/playlists/{playlist_id}");
    let change = "Rename, comment, add songs ({add: [ids]}) or take some off ({remove: [indexes]}, admin)";
    vec![
        reading("/playlists", playlists, "Every playlist"),
        reading(one, playlist, "A playlist and its songs"),
        changing(
            Method::POST,
            "/playlists",
            library,
            make_playlist,
            "Make a playlist: {name, songs: [ids]}",
        ),
        changing(Method::PATCH, one, library, change_playlist, change),
        changing(Method::DELETE, one, Scope::Admin, delete_playlist, "Delete a playlist"),
    ]
}

pub fn or_none(value: Value) -> Value {
    if value.is_null() { json!([]) } else { value }
}

fn or_empty(value: Value) -> Value {
    if value.is_null() { json!({}) } else { value }
}

pub fn text_of(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), String::from)
}

pub fn texts(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().map(text_of).collect()
}

fn params<'a>(given: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> Params {
    let given = given
        .into_iter()
        .filter_map(|(name, value)| Some((name.into(), value?.into())));
    given.collect()
}

fn search(call: &Call) -> Answer {
    let asked = [
        ("query", call.text("q")),
        ("artistCount", call.text("artists")),
        ("albumCount", call.text("albums")),
        ("songCount", call.text("songs")),
    ];
    let mut found = call.api.subsonic.ask("search3", &asked)?["searchResult3"].take();
    let mut of = |kind: &str| or_none(found[kind].take());
    answer(json!({"artists": of("artist"), "albums": of("album"), "songs": of("song")}))
}

fn artists(call: &Call) -> Answer {
    let found = call.api.subsonic.ask("getArtists", &[])?;
    let letters = found["artists"]["index"].as_array().into_iter().flatten();
    let artists: Vec<&Value> = letters
        .flat_map(|letter| letter["artist"].as_array().into_iter().flatten())
        .collect();
    answer(json!({"items": artists}))
}

fn artist(call: &Call) -> Answer {
    let subsonic = &call.api.subsonic;
    let mut artist = or_empty(subsonic.ask("getArtist", &[("id", call.named("artist_id"))])?["artist"].take());
    let name = artist["name"].as_str().unwrap_or("");
    let top = subsonic.ask("getTopSongs", &[("artist", name), ("count", "20")]);
    artist["topSongs"] = or_none(top.map_or(Value::Null, |mut top| top["topSongs"]["song"].take()));
    answer(artist)
}

fn albums(call: &Call) -> Answer {
    let size = call.count("size", 500).to_string();
    let asked = params([
        ("type", call.given("type")),
        ("size", Some(size.as_str())),
        ("offset", call.given("offset")),
        ("fromYear", call.given("fromYear")),
        ("toYear", call.given("toYear")),
        ("genre", call.given("genre")),
    ]);
    let mut found = call.api.subsonic.call("getAlbumList2", &asked)?;
    answer(json!({"items": or_none(found["albumList2"]["album"].take())}))
}

fn one(call: &Call, method: &str, id: &str, kind: &str) -> Answer {
    let mut found = call.api.subsonic.ask(method, &[("id", id)])?;
    answer(or_empty(found[kind].take()))
}

fn album(call: &Call) -> Answer {
    one(call, "getAlbum", call.named("album_id"), "album")
}

fn song(call: &Call) -> Answer {
    one(call, "getSong", call.named("song_id"), "song")
}

fn lyrics(call: &Call) -> Answer {
    let asked = [("id", call.named("song_id"))];
    let mut found = call.api.subsonic.ask("getLyricsBySongId", &asked)?;
    answer(json!({"items": or_none(found["lyricsList"]["structuredLyrics"].take())}))
}

pub fn bytes(call: &Call, method: &str, params: &Params) -> Answer {
    let range = call.headers.get(header::RANGE).and_then(|range| range.to_str().ok());
    let (parts, body) = call.api.subsonic.open(method, params, range)?.into_parts();
    let status = StatusCode::from_u16(parts.status.as_u16()).unwrap_or(StatusCode::OK);
    let mut headers = HeaderMap::new();
    for name in PASSED_ON {
        let value = parts.headers.get(name.as_str());
        let value = value.and_then(|value| HeaderValue::from_bytes(value.as_bytes()).ok());
        headers.extend(value.map(|value| (name, value)));
    }
    let response: Response = (status, headers, streamed(body)).into_response();
    Ok(response)
}

fn stream(call: &Call) -> Answer {
    let asked = params([
        ("id", Some(call.named("song_id"))),
        ("format", call.given("format")),
        ("maxBitRate", call.given("maxBitRate")),
    ]);
    bytes(call, "stream", &asked)
}

fn cover(call: &Call) -> Answer {
    let asked = params([("id", Some(call.named("cover_id"))), ("size", call.given("size"))]);
    bytes(call, "getCoverArt", &asked)
}

fn starred(call: &Call) -> Answer {
    let mut found = call.api.subsonic.ask("getStarred2", &[])?["starred2"].take();
    let mut of = |kind: &str| or_none(found[kind].take());
    answer(json!({"artists": of("artist"), "albums": of("album"), "songs": of("song")}))
}

fn mark(call: &Call, method: &str, kind: &str, id: &str) -> Result<(), Refused> {
    if id.is_empty() {
        return Err(Refused::new(400, "id is needed"));
    }
    let name = match kind {
        "album" => "albumId",
        "artist" => "artistId",
        _ => "id",
    };
    call.api.subsonic.ask(method, &[(name, id)])?;
    Ok(())
}

fn id_in(body: &Value) -> String {
    let id = &body["id"];
    if id.is_null() { String::new() } else { text_of(id) }
}

fn like(call: &Call) -> Answer {
    let body = call.object()?;
    mark(call, "star", body["kind"].as_str().unwrap_or("song"), &id_in(&body))?;
    answer(json!({"liked": true}))
}

fn unlike(call: &Call) -> Answer {
    mark(call, "unstar", call.text("kind"), call.text("id"))?;
    answer(json!({"liked": false}))
}

pub fn refuse_if_rated(call: &Call, id: &str) -> Result<(), Refused> {
    if call.api.service.opinions.is_scored(id)? {
        let why = "rated in the app: its score and stars change only there";
        return Err(Refused::new(409, why));
    }
    Ok(())
}

fn rate(call: &Call) -> Answer {
    let body = call.object()?;
    let rating = body["rating"].as_i64().or(body.get("rating").is_none().then_some(0));
    let rating = rating
        .filter(|rating| (0..=5).contains(rating))
        .ok_or_else(|| Refused::new(400, "rating is 0 to 5"))?;
    let id = id_in(&body);
    if id.is_empty() {
        return Err(Refused::new(400, "id is needed"));
    }
    refuse_if_rated(call, &id)?;
    let asked = [("id", id.as_str()), ("rating", &rating.to_string())];
    call.api.subsonic.ask("setRating", &asked)?;
    answer(json!({"rating": rating}))
}

fn scan(call: &Call) -> Answer {
    let full = if call.flag("full") { "true" } else { "false" };
    let mut found = call.api.subsonic.ask("startScan", &[("fullScan", full)])?;
    answer(or_empty(found["scanStatus"].take()))
}

fn playlists(call: &Call) -> Answer {
    let mut found = call.api.subsonic.ask("getPlaylists", &[])?;
    answer(json!({"items": or_none(found["playlists"]["playlist"].take())}))
}

fn playlist(call: &Call) -> Answer {
    one(call, "getPlaylist", call.named("playlist_id"), "playlist")
}

fn make_playlist(call: &Call) -> Answer {
    let body = call.object()?;
    let name = body["name"].as_str().filter(|name| !name.is_empty());
    let songs = texts(&body["songs"]);
    let mut asked = params([("name", name.or(Some("New Playlist")))]);
    asked.extend(songs.into_iter().map(|song| ("songId".into(), song)));
    let mut made = call.api.subsonic.call("createPlaylist", &asked)?;
    answer(or_empty(made["playlist"].take()))
}

fn change_playlist(call: &Call) -> Answer {
    let body = call.object()?;
    let removed = texts(&body["remove"]);
    if !removed.is_empty() && !call.allows(Scope::Admin) {
        let why = "taking songs off a playlist needs the 'admin' scope";
        return Err(Refused::new(403, why));
    }
    if removed.iter().any(|place| place.parse::<usize>().is_err()) {
        return Err(Refused::new(400, "remove is a list of places, from 0"));
    }
    let id = call.named("playlist_id");
    let public = body["public"].as_bool().map(|public| public.to_string());
    let mut asked = params([
        ("playlistId", Some(id)),
        ("name", body["name"].as_str()),
        ("comment", body["comment"].as_str()),
        ("public", public.as_deref()),
    ]);
    let added = texts(&body["add"]).into_iter().map(|song| ("songIdToAdd".into(), song));
    asked.extend(added);
    asked.extend(removed.into_iter().map(|place| ("songIndexToRemove".into(), place)));
    call.api.subsonic.call("updatePlaylist", &asked)?;
    playlist(call)
}

fn delete_playlist(call: &Call) -> Answer {
    let id = call.named("playlist_id");
    call.api.subsonic.ask("deletePlaylist", &[("id", id)])?;
    answer(json!({"deleted": id}))
}
