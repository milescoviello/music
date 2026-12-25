use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use super::Kind::{Integer, Text};
use super::library::{or_none, text_of, texts};
use super::{
    Answer, Api, Call, Endpoint, Needs, Run, answer, blocking, changing, done, endpoint, later, optional, reading,
    required,
};
use crate::devices::{Followed, Frame, Known, PATIENCE};
use crate::keys::Scope;
use crate::reply::{Refused, Reply};

const NOW_PATIENCE: Duration = Duration::from_secs(3);
const RADIO_SONGS: usize = 50;

pub fn endpoints() -> Vec<Endpoint> {
    let play = |path, run: Run, summary| endpoint(Method::POST, path, Needs::Scope(Scope::Play), run, summary);
    vec![
        reading("/devices", devices, "Every device, linked now or before"),
        reading("/now", now, "What plays now, and where"),
        play(
            "/devices/{device}/command",
            later(device_command),
            "One RemoteCommand to a device: {action: play|pause|toggle|next|previous|seek|skip|volume|…}",
        ),
        play(
            "/control",
            later(control),
            "Play, pause, next, seek… where music is (or a named device)",
        ),
        play(
            "/play",
            later(play_this),
            "Play something somewhere: {kind: song|album|artist|playlist|radio|search|liked, id?, query?, device?, \
             shuffled?}",
        ),
        play(
            "/queue",
            later(add_to_queue),
            "Add to the queue: {action: playNext|addToUpNext|append, kind/id or songs: [ids], device?}",
        ),
        reading("/queue", queue, "The shared queue (the session)"),
        reading(
            "/session/events",
            session_events,
            "The shared queue, as it changes (server-sent events)",
        ),
    ]
}

pub fn link_endpoints() -> Vec<Endpoint> {
    let play = |method, path, run, summary| changing(method, path, Scope::Play, run, summary);
    let rpc = endpoint(
        Method::GET,
        "/devices/{device}/v1/{*op}",
        Needs::Scope(Scope::Play),
        later(relay_rpc),
        "",
    );
    vec![
        play(Method::GET, "/devices/{device}/v1/info", relay_info, ""),
        play(Method::GET, "/devices/{device}/v1/events", relay_events, ""),
        play(Method::GET, "/devices/{device}/v1/now/events", relay_now_events, ""),
        endpoint(
            Method::GET,
            "/devices/{device}/v1/now",
            Needs::Scope(Scope::Play),
            later(relay_now),
            "",
        ),
        rpc.also([Method::POST]),
        play(
            Method::GET,
            "/link",
            link,
            "A device's link: server-sent events down to it",
        )
        .with([
            required("device"),
            optional("name", Text),
            optional("kind", Text),
            optional("version", Text),
            optional("addresses", Text),
            optional("port", Integer),
        ]),
        play(
            Method::POST,
            "/link/frames",
            link_frames,
            "What a device tells its followers, posted up",
        )
        .with([required("device")]),
        play(Method::POST, "/link/reply", link_reply, "A device's answer to an rpc"),
    ]
}

fn devices(call: &Call) -> Answer {
    let active = call.api.hub.active().map(|device| device.known.id);
    answer(json!({"items": call.api.hub.listing(), "active": active}))
}

#[derive(Serialize)]
struct Now<'a> {
    playing: bool,
    device: Value,
    session: Option<&'a RawValue>,
}

fn now(call: &Call) -> Answer {
    let hub = &call.api.hub;
    let Some(device) = hub.active() else {
        return answer(json!({"playing": false, "device": null}));
    };
    answer(Now {
        playing: device.is_playing(),
        device: device.json(),
        session: hub.session().as_deref(),
    })
}

fn queue(call: &Call) -> Answer {
    match call.api.hub.session() {
        Some(session) => answer(&*session),
        None => answer(json!({})),
    }
}

fn session_events(call: &Call) -> Answer {
    Ok(call.api.hub.follow_session())
}

async fn command(api: &Api, device: Option<&str>, command: Value) -> Result<Value, Refused> {
    let target = api.hub.find(device).ok_or_else(|| {
        let why = device.map_or("no devices yet".into(), |device| format!("no device called '{device}'"));
        Refused::new(404, why)
    })?;
    let asked = api
        .hub
        .ask(&target.id, "command", PATIENCE, json!({"command": command}));
    let (status, _) = asked.await.map_err(|why| Refused::new(504, why))?;
    if status >= 400 {
        return Err(Refused::new(409, format!("{} could not do that now", target.name)));
    }
    Ok(json!({"device": target.id, "deviceName": target.name, "done": true}))
}

async fn device_command(call: Call) -> Answer {
    answer(command(&call.api, Some(call.named("device")), call.object()?).await?)
}

async fn control(call: Call) -> Answer {
    let mut body = call.object()?;
    let device = body["device"].as_str().map(String::from);
    if let Some(body) = body.as_object_mut() {
        body.remove("device");
    }
    if body["action"].is_null() {
        return Err(Refused::new(400, "action is needed"));
    }
    answer(command(&call.api, device.as_deref(), body).await?)
}

struct Found {
    songs: Vec<Value>,
    source: String,
    index: usize,
    is_shuffled: bool,
}

struct Wanted<'a> {
    api: &'a Api,
    body: &'a Value,
}

impl Wanted<'_> {
    fn found(&self, songs: Value, source: &Value) -> Found {
        Found {
            songs: match songs {
                Value::Array(songs) => songs,
                _ => Vec::new(),
            },
            source: source.as_str().unwrap_or("").into(),
            index: self.body["index"].as_u64().unwrap_or(0) as usize,
            is_shuffled: self.body["shuffled"].as_bool().unwrap_or(false),
        }
    }

    fn one(&self, method: &str, kind: &str, id: &str) -> Result<Value, Refused> {
        Ok(self.api.subsonic.ask(method, &[("id", id)])?[kind].take())
    }

    fn song(&self, id: &str, with_album: bool) -> Result<Found, Refused> {
        let song = self.one("getSong", "song", id)?;
        let Some(album) = song["albumId"].as_str().filter(|_| with_album) else {
            let title = song["title"].clone();
            return Ok(self.found(json!([song]), &title));
        };
        let mut found = self.album(album)?;
        found.index = found.songs.iter().position(|song| song["id"] == id).unwrap_or(0);
        Ok(found)
    }

    fn album(&self, id: &str) -> Result<Found, Refused> {
        let mut album = self.one("getAlbum", "album", id)?;
        Ok(self.found(album["song"].take(), &album["name"]))
    }

    fn playlist(&self, id: &str) -> Result<Found, Refused> {
        let mut playlist = self.one("getPlaylist", "playlist", id)?;
        Ok(self.found(playlist["entry"].take(), &playlist["name"]))
    }

    fn artist(&self, id: &str) -> Result<Found, Refused> {
        let artist = self.one("getArtist", "artist", id)?;
        let mut found = self.found(Value::Null, &artist["name"]);
        for album in artist["album"].as_array().into_iter().flatten() {
            found
                .songs
                .extend(self.album(album["id"].as_str().unwrap_or(""))?.songs);
        }
        found.is_shuffled = self.body["shuffled"].as_bool().unwrap_or(true);
        Ok(found)
    }

    fn radio(&self, id: &str) -> Result<Found, Refused> {
        if id.is_empty() {
            let size = RADIO_SONGS.to_string();
            let mut found = self.api.subsonic.ask("getRandomSongs", &[("size", &size)])?;
            return Ok(self.found(found["randomSongs"]["song"].take(), &json!("Library Radio")));
        }
        let near = self.api.service.index().radio(&[id.into()], &[], RADIO_SONGS);
        let songs = near.into_iter().flatten().filter_map(|hit| {
            let song = self.one("getSong", "song", &hit.id).ok()?;
            (!song.is_null()).then_some(song)
        });
        Ok(self.found(songs.collect(), &json!("Radio")))
    }

    fn search(&self, query: &str) -> Result<Found, Refused> {
        let asked = [
            ("query", query),
            ("artistCount", "1"),
            ("albumCount", "1"),
            ("songCount", "1"),
        ];
        let found = self.api.subsonic.ask("search3", &asked)?["searchResult3"].take();
        let id = |kind: &str| found[kind][0]["id"].as_str();
        let title = found["song"][0]["title"].as_str().unwrap_or("").to_lowercase();
        let is_the_song = title == query.trim().to_lowercase();
        match (id("song"), id("album"), id("artist")) {
            (Some(song), _, _) if is_the_song => self.song(song, true),
            (_, Some(album), _) => self.album(album),
            (_, _, Some(artist)) => self.artist(artist),
            (Some(song), _, _) => self.song(song, true),
            _ => Ok(self.found(Value::Null, &json!(query))),
        }
    }

    fn find(&self) -> Result<Found, Refused> {
        let id = match &self.body["id"] {
            Value::Null => String::new(),
            id => text_of(id),
        };
        match self.body["kind"].as_str().unwrap_or("search") {
            "song" => self.song(&id, self.body["withAlbum"] == true),
            "album" => self.album(&id),
            "playlist" => self.playlist(&id),
            "artist" => self.artist(&id),
            "radio" => self.radio(&id),
            "liked" => {
                let mut found = self.api.subsonic.ask("getStarred2", &[])?;
                Ok(self.found(or_none(found["starred2"]["song"].take()), &json!("Liked Songs")))
            }
            "search" => match self.body["query"].as_str().filter(|query| !query.is_empty()) {
                Some(query) => self.search(query),
                None => Err(Refused::new(400, "query is needed to play by search")),
            },
            _ => {
                let why = "kind is song, album, artist, playlist, radio, liked or search";
                Err(Refused::new(400, why))
            }
        }
    }
}

async fn find(api: &Arc<Api>, body: &Value) -> Result<Found, Refused> {
    let (api, body) = (api.clone(), body.clone());
    blocking(move || {
        let wanted = Wanted { api: &api, body: &body };
        wanted.find()
    })
    .await
}

async fn play_this(call: Call) -> Answer {
    let body = call.object()?;
    let found = find(&call.api, &body).await?;
    if found.songs.is_empty() {
        return Err(Refused::new(404, "nothing to play there"));
    }
    let (count, first) = (found.songs.len(), found.songs[0]["title"].clone());
    let playing = json!({"action": "playSongs", "songs": found.songs, "index": found.index, "source": found.source,
                         "shuffled": found.is_shuffled});
    let mut result = command(&call.api, body["device"].as_str(), playing).await?;
    result["songs"] = json!(count);
    result["source"] = json!(found.source);
    result["first"] = first;
    answer(result)
}

async fn add_to_queue(call: Call) -> Answer {
    let body = call.object()?;
    let action = body["action"].as_str().unwrap_or("addToUpNext");
    if !["playNext", "addToUpNext", "append"].contains(&action) {
        return Err(Refused::new(400, "action is playNext, addToUpNext or append"));
    }
    let ids = texts(&body["songs"]);
    let songs = if ids.is_empty() {
        find(&call.api, &body).await?.songs
    } else {
        let api = call.api.clone();
        let find = move || {
            let songs = ids
                .iter()
                .map(|id| Ok(api.subsonic.ask("getSong", &[("id", id)])?["song"].take()));
            songs.collect::<Result<Vec<Value>, Refused>>()
        };
        blocking(find).await?
    };
    let songs: Vec<Value> = songs.into_iter().filter(|song| !song.is_null()).collect();
    let adding = json!({"action": action, "songs": songs});
    answer(command(&call.api, body["device"].as_str(), adding).await?)
}

fn no_such_device() -> Refused {
    Refused::new(404, "no such device")
}

fn relay_info(call: &Call) -> Answer {
    let device = call.api.hub.known(call.named("device")).ok_or_else(no_such_device)?;
    answer(json!({"id": device.id, "name": device.name, "version": 2, "addresses": device.addresses}))
}

fn relay_events(call: &Call) -> Answer {
    let followed = call.api.hub.follow(call.named("device"), Followed::Events);
    followed.ok_or_else(no_such_device)
}

fn relay_now_events(call: &Call) -> Answer {
    let followed = call.api.hub.follow(call.named("device"), Followed::Now);
    followed.ok_or_else(no_such_device)
}

/// Asked of the device itself, so that a handoff starts from where the song is now; its last frame
/// serves only when it does not answer.
async fn relay_now(call: Call) -> Answer {
    let (hub, device) = (&call.api.hub, call.named("device"));
    let asked = json!({"method": "GET", "path": "/v1/now"});
    match hub.ask(device, "http", NOW_PATIENCE, asked).await {
        Ok((200, now)) if !now.is_null() => answer(now),
        _ => answer(
            hub.last_now(device)
                .ok_or_else(|| Refused::new(404, "nothing known of it"))?,
        ),
    }
}

async fn relay_rpc(call: Call) -> Answer {
    let is_empty = call.method != Method::POST || call.body.is_empty();
    let body = if is_empty { Value::Null } else { call.json()? };
    let path = format!("/v1/{}", call.named("op"));
    let asked = json!({"method": call.method.as_str(), "path": path, "body": body});
    let answered = call.api.hub.ask(call.named("device"), "http", PATIENCE, asked).await;
    let (status, body) = answered.map_err(|why| Refused::new(504, why))?;
    if body.is_null() {
        return done(status);
    }
    Ok(Reply::json(status, &body).into_response())
}

fn link(call: &Call) -> Answer {
    let device = call.text("device");
    let is_anothers = call
        .key
        .as_ref()
        .is_some_and(|key| key.kind == "device" && key.device.as_deref().is_some_and(|theirs| theirs != device));
    if is_anothers {
        return Err(Refused::new(403, "this key belongs to another device"));
    }
    let told = Known {
        id: device.into(),
        name: call.given("name").unwrap_or("").into(),
        kind: call.given("kind").unwrap_or("").into(),
        version: call.given("version").unwrap_or("").into(),
        addresses: call.query.list("addresses"),
        port: call.number("port"),
        ..Known::default()
    };
    Ok(call.api.hub.link(told))
}

fn link_frames(call: &Call) -> Answer {
    let frames: Vec<Frame> = serde_json::from_slice(&call.body).map_err(|e| {
        Refused::new(
            422,
            format!("the body is a list of frames, each with a name and data: {e}"),
        )
    })?;
    if !call.api.hub.take(call.text("device"), frames) {
        return Err(Refused::new(409, "link first: GET /v2/link"));
    }
    done(204)
}

fn link_reply(call: &Call) -> Answer {
    let mut body = call.object()?;
    let status = body["status"].as_u64().and_then(|status| u16::try_from(status).ok());
    let answered = (status.unwrap_or(200), body["body"].take());
    if !call.api.hub.reply(body["rid"].as_str().unwrap_or(""), answered) {
        return Err(Refused::new(410, "nobody is waiting for that answer any more"));
    }
    let response: Response = StatusCode::NO_CONTENT.into_response();
    Ok(response)
}
