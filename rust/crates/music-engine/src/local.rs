//! The engine's pages and actions for its local clients (mcli): the requests screens as
//! data, built as the window's screens build them, so the two faces of the one app cannot
//! drift. (Swift: `LocalRequestPages`, with the page model in `LocalModel` and the calls
//! in `LocalActions`.) Pages, rows and actions are plain JSON: the client draws them and
//! sends them back.
//!
//! `POST /v1/local/page {"route": "requests"}` gives a page; `POST /v1/local/do` gives one
//! action of it. Whoever serves the engine plugs `page` and `perform` in as its local
//! route (PORT.md rule 8).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use music_core::grab::{AddMusicItem, GrabRequest, Library};
use serde_json::{Value, json};

use crate::app::App;

/// A route as the terminal sends it: its percent-decoded parts and query.
pub struct Route {
    parts: Vec<String>,
    query: HashMap<String, String>,
}

impl Route {
    pub fn new(text: &str) -> Route {
        let (path, query_text) = match text.split_once('?') {
            Some((path, query)) => (path, query),
            None => (text, ""),
        };
        let mut parts: Vec<String> = path.split('/').filter(|part| !part.is_empty()).map(decode).collect();
        let mut query = HashMap::new();
        if !query_text.is_empty() {
            for pair in query_text.split('&') {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                query.insert(decode(key), decode(value));
            }
        }
        if parts.is_empty() {
            parts.push("home".into());
        }
        Route { parts, query }
    }

    pub fn head(&self) -> &str {
        self.parts.first().map(|part| part.as_str()).unwrap_or("home")
    }

    /// A route the menus build: its parts and query pairs, written as `text` would.
    pub fn of(parts: &[&str], query: &[(&str, &str)]) -> Route {
        Route {
            parts: parts.iter().map(|part| part.to_string()).collect(),
            query: query
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        }
    }

    pub fn part(&self, index: usize) -> Option<&str> {
        self.parts.get(index).map(|part| part.as_str())
    }

    pub fn query(&self, key: &str) -> Option<&str> {
        self.query.get(key).map(|value| value.as_str())
    }

    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    pub fn query_pairs(&self) -> Vec<(String, String)> {
        self.query.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// The route as text, for a row's `open`: parts joined, the query sorted and encoded,
    /// keys as given and values escaped.
    pub fn text(&self) -> String {
        let path: Vec<String> = self.parts.iter().map(|part| encode(part)).collect();
        let path = path.join("/");
        if self.query.is_empty() {
            return path;
        }
        let mut keys: Vec<&String> = self.query.keys().collect();
        keys.sort();
        let pairs: Vec<String> = keys
            .iter()
            .map(|key| format!("{}={}", key, encode(&self.query[*key])))
            .collect();
        format!("{path}?{}", pairs.join("&"))
    }
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        let character = byte as char;
        if character.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(character);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn decode(text: &str) -> String {
    let mut bytes: Vec<u8> = Vec::new();
    let mut text = text.bytes().peekable();
    while let Some(byte) = text.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let mut hex = String::new();
        for _ in 0..2 {
            match text.next() {
                Some(byte) => hex.push(byte as char),
                None => break,
            }
        }
        match u8::from_str_radix(&hex, 16) {
            Ok(byte) => bytes.push(byte),
            Err(_) => bytes.push(b'%'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The asks for each item shown, kept so an action can name it by id.
fn items() -> &'static Mutex<HashMap<String, AddMusicItem>> {
    static ITEMS: OnceLock<Mutex<HashMap<String, AddMusicItem>>> = OnceLock::new();
    ITEMS.get_or_init(Default::default)
}

/// An action as Swift writes it: the label, the name under "do", then the args themselves
/// (so `perform` reads them straight off the action).
pub fn action(label: &str, name: &str, args: Value) -> Value {
    let mut object = args.as_object().cloned().unwrap_or_default();
    object.insert("label".into(), json!(label));
    object.insert("do".into(), json!(name));
    Value::Object(object)
}

pub fn action_asked(label: &str, name: &str, args: Value, ask: &str, prompt: &str) -> Value {
    let mut object = action(label, name, args).as_object().cloned().unwrap_or_default();
    object.insert("ask".into(), json!(ask));
    object.insert("prompt".into(), json!(prompt));
    Value::Object(object)
}

pub fn action_confirmed(label: &str, name: &str, args: Value, prompt: &str, destructive: bool) -> Value {
    let mut object = action(label, name, args).as_object().cloned().unwrap_or_default();
    object.insert("ask".into(), json!("confirm"));
    object.insert("prompt".into(), json!(prompt));
    object.insert("destructive".into(), json!(destructive));
    Value::Object(object)
}

pub fn done(message: &str) -> Value {
    json!({ "ok": true, "message": message })
}

pub fn done_open(message: &str, open: &str) -> Value {
    json!({ "ok": true, "message": message, "open": open })
}

pub fn failed(message: &str) -> Value {
    json!({ "ok": false, "message": message })
}

fn page(route: &str, title: &str) -> Value {
    json!({ "route": route, "title": title })
}

fn empty(page: Value, text: &str) -> Value {
    let mut object = page.as_object().cloned().unwrap_or_default();
    object.insert("empty".into(), json!(text));
    Value::Object(object)
}

fn joined(parts: &[Option<&str>]) -> String {
    parts
        .iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

/// "1:05" or "1:02:03", as the terminal's rows say it; nothing for no time.
pub fn duration(seconds: Option<i64>) -> Option<String> {
    let seconds = seconds.filter(|seconds| *seconds > 0)?;
    Some(if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    })
}

/// The page for a route: the requests screens, as the window's screens build them.
pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    let route = Route::new(route_text);
    match route.head() {
        "get" => Some(get(app, &route).await),
        "requests" => Some(requests(app).await),
        "request" => Some(request(app, route.part(1).unwrap_or("")).await),
        "soulseek" => Some(soulseek(app).await),
        // The pages beyond the requests screens (Swift: `LocalPages`), and for a route no
        // page answers, Swift's own "Not Found" page.
        _ => Some(match crate::local_pages::page_for(app, route_text).await {
            Some(page) => page,
            None => json!({ "route": route.text(), "title": "Not Found", "actions": [], "sections": [],
                            "empty": format!("There is no page called {}.", route.text()) }),
        }),
    }
}

/// What to ask for, kept so an action can name it by id; the buttons a page gives each.
fn ask_actions(item: AddMusicItem) -> Vec<Value> {
    items().lock().unwrap().insert(item.id(), item.clone());
    let id = json!(item.id());
    let mut actions = vec![action("Get It", "grabAsk", json!({ "item": id }))];
    if item.asks_for_library() {
        actions = Library::ALL
            .iter()
            .map(|library| {
                action(
                    &format!("Get It into {}", library.label()),
                    "grabAsk",
                    json!({ "item": id, "library": library.as_str() }),
                )
            })
            .collect();
    }
    actions.push(action(
        "Choose the Copy\u{2026}",
        "grabAsk",
        json!({ "item": id, "choose": true }),
    ));
    if matches!(item, AddMusicItem::Song { .. }) {
        actions.push(action(
            "Also Get Its Album",
            "grabAsk",
            json!({ "item": id, "albumToo": true }),
        ));
    }
    actions
}

/// Get Music: a song's album or its lossless replacement by id, else a catalog search.
async fn get(app: &Arc<App>, route: &Route) -> Value {
    let mut page = page(&route.text(), "Get Music");
    app.grab.refresh_availability(app, false).await;
    if !app.grab.is_available() {
        return empty(page, "Soulseek Needs the Server. The request service isn't answering.");
    }
    let by_album = route.query("album");
    let by_lossless = route.query("lossless");
    if let Some(id) = by_album.or(by_lossless) {
        if let Some(song) = song(app, id).await {
            let item = if by_album.is_some() {
                AddMusicItem::FullAlbum(song.clone())
            } else {
                AddMusicItem::Lossless(song.clone())
            };
            page["title"] = json!(if by_album.is_some() {
                "Get the Full Album"
            } else {
                "Get It Lossless"
            });
            page["subtitle"] = json!(format!("{} · {}", item.title(), item.artist()));
            page["art"] = json!(song.cover_art);
            page["actions"] = json!(ask_actions(item));
            page["sections"] = json!([{
                "style": "text",
                "text": if by_album.is_some() {
                    "The album this song is on, lossless, from Soulseek through your server."
                } else {
                    "Lossless only, best first: whole, free to send now, and quick."
                },
            }]);
            return page;
        }
    }
    let query = route.query("q").unwrap_or("");
    page["actions"] = json!([action_asked(
        "Search",
        "open",
        json!({ "route": "get" }),
        "text",
        "Songs and albums to get"
    )]);
    if query.is_empty() {
        return empty(page, "Search for a song or an album that isn't in your library.");
    }
    page["subtitle"] = json!(query);
    let found = match app.sonic.client(app).catalog_search(query, 12).await {
        Ok(found) => found,
        Err(_) => return empty(page, "The search didn't go through. Try again in a moment."),
    };
    let mut sections: Vec<Value> = Vec::new();
    if !found.songs.is_empty() {
        let mut rows: Vec<Value> = Vec::new();
        for song in &found.songs {
            let item = AddMusicItem::Song {
                artist: song.artist.clone(),
                title: song.title.clone(),
                album: song.album.clone(),
                album_id: song.album_id.clone(),
                seconds: song.seconds,
                video_id: song.video_id.clone(),
                cover: song.cover.clone(),
            };
            let actions = ask_actions(item.clone());
            let detail = match duration(song.seconds) {
                Some(text) if !song.have => json!(text),
                _ if song.have => json!("In your library"),
                _ => Value::Null,
            };
            rows.push(json!({
                "title": song.title,
                "subtitle": joined(&[Some(&song.artist), song.album.as_deref()]),
                "detail": detail,
                "do": if song.have { Value::Null } else { actions.first().cloned().unwrap_or(Value::Null) },
                "item": { "kind": "grab", "id": item.id(), "title": song.title, "artist": song.artist },
                "marks": if song.have { json!(["have"]) } else { Value::Null },
            }));
        }
        sections.push(json!({ "title": "Songs", "rows": rows }));
    }
    if !found.albums.is_empty() {
        let mut rows: Vec<Value> = Vec::new();
        for album in &found.albums {
            let item = AddMusicItem::Album {
                artist: album.artist.clone(),
                title: album.title.clone(),
                year: album.year.clone(),
                album_id: Some(album.album_id.clone()),
                cover: album.cover.clone(),
            };
            let actions = ask_actions(item.clone());
            let kind = capitalized(&album.kind);
            rows.push(json!({
                "title": album.title,
                "subtitle": joined(&[Some(&album.artist), album.year.as_deref(), Some(kind.as_str())]),
                "detail": if album.have { json!("In your library") } else { Value::Null },
                "do": if album.have { Value::Null } else { actions.first().cloned().unwrap_or(Value::Null) },
                "item": { "kind": "grab", "id": item.id(), "title": album.title, "artist": album.artist },
                "marks": if album.have { json!(["have"]) } else { Value::Null },
            }));
        }
        sections.push(json!({ "title": "Albums", "rows": rows }));
    }
    if sections.is_empty() {
        page["empty"] = json!("No Results");
    }
    page["sections"] = json!(sections);
    page
}

/// A song by id, as the pages showed it: the server's answer, cached by the caller's own
/// registry in Swift; here just the server's.
async fn song(app: &Arc<App>, id: &str) -> Option<music_core::models::Song> {
    app.client.read().unwrap().clone_for_tasks().song(id).await.ok()
}

/// A request in a list: what, where it stands, and the route to its page.
fn request_row(request: &GrabRequest) -> Value {
    let mut detail = request.detail().to_string();
    if let Some(progress) = &request.progress {
        if progress.total > 0 {
            detail.push_str(&format!(" · {}%", (progress.fraction() * 100.0) as i64));
        }
    }
    let kind = request.kind.as_deref().map(capitalized);
    json!({
        "title": request.title.as_deref().unwrap_or("Untitled"),
        "subtitle": joined(&[request.artist.as_deref(), kind.as_deref()]),
        "detail": detail,
        "open": Route::new(&format!("request/{}", request.id)).text(),
        "item": { "kind": "request", "id": request.id, "title": request.title, "artist": request.artist },
    })
}

pub async fn requests(app: &Arc<App>) -> Value {
    app.grab.refresh(app).await;
    let mut page = page("requests", "Requests");
    page["actions"] = json!([
        action_asked(
            "Get Music",
            "open",
            json!({ "route": "get" }),
            "text",
            "Songs and albums to get"
        ),
        action("Soulseek", "open", json!({ "route": "soulseek" })),
    ]);
    if !app.grab.is_available() {
        return empty(page, "The request service isn't answering.");
    }
    let requests = app.grab.requests();
    let rows: Vec<Value> = requests.iter().map(request_row).collect();
    page["sections"] = json!([{ "rows": rows }]);
    if requests.is_empty() {
        page["empty"] = json!("Nothing Asked For. Get Music finds songs and albums that aren't in your library.");
    }
    page
}

pub async fn request(app: &Arc<App>, id: &str) -> Value {
    let route = Route::new(&format!("request/{id}")).text();
    let Some(request) = app.grab.details(app, id).await else {
        return empty(page(&route, "Request"), "The request service isn't answering.");
    };
    let mut page = page(&route, request.title.as_deref().unwrap_or("Request"));
    let subtitle = joined(&[request.artist.as_deref(), Some(request.detail())]);
    if !subtitle.is_empty() {
        page["subtitle"] = json!(subtitle);
    }
    page["actions"] = json!([
        action("Try Again", "grabRetry", json!({ "request": id })),
        action_confirmed(
            "Cancel Request",
            "grabCancel",
            json!({ "request": id }),
            "Cancel this request?",
            true
        ),
    ]);
    let mut sections: Vec<Value> = Vec::new();
    for target in &request.targets {
        let mut rows = vec![json!({ "title": target.title, "subtitle": target.artist, "detail": target.detail })];
        if request.choose || target.choice.is_none() {
            for copy in &target.copies {
                let mut detail: Vec<String> = Vec::new();
                if copy.free == Some(true) {
                    detail.push("Free to send now".into());
                } else if let Some(queue) = copy.queue {
                    detail.push(format!("Queue {queue}"));
                }
                detail.push(music_core::grab::bytes(copy.bytes));
                rows.push(json!({
                    "title": copy.folder,
                    "subtitle": format!("{} · {} tracks · {}", copy.peer, copy.tracks, copy.formats.join(", ")),
                    "detail": detail.join(" · "),
                    "do": action("Pick a Copy", "grabChoose", json!({ "request": id, "target": target.key, "copy": copy.index })),
                    "marks": if target.choice == Some(copy.index) { json!(["selected"]) } else { Value::Null },
                }));
            }
        }
        sections.push(json!({ "title": capitalized(&target.kind), "rows": rows }));
    }
    page["sections"] = json!(sections);
    page
}

pub async fn soulseek(app: &Arc<App>) -> Value {
    app.grab.refresh_monitor(app).await;
    let mut page = page("soulseek", "Soulseek");
    let Some(monitor) = app.grab.monitor() else {
        return empty(page, "Can\u{2019}t Reach the Server.");
    };
    let status = &monitor.slskd;
    let status_detail = if !status.reachable {
        "Can't be reached".to_string()
    } else if status.connected == Some(true) {
        "Connected".to_string()
    } else {
        status.state.clone().unwrap_or_else(|| "Not connected".into())
    };
    let mut facts = vec![
        json!({ "title": "Status", "detail": status_detail }),
        json!({ "title": "Jobs running", "detail": monitor.running.to_string() }),
        json!({ "title": "Downloading", "detail": format!("{} · {} queued", monitor.downloads.downloading, monitor.downloads.queued) }),
    ];
    if let Some(shares) = &status.shares {
        facts.push(json!({
            "title": "Sharing",
            "detail": format!("{} files in {} folders{}", shares.files.unwrap_or(0), shares.folders.unwrap_or(0), if shares.scanning { ", scanning" } else { "" }),
        }));
    }
    if let Some(uploads) = &status.uploads {
        facts.push(json!({ "title": "Uploads", "detail": format!("{} sending · {} waiting", uploads.sending, uploads.waiting) }));
    }
    let mut sections = vec![json!({ "style": "facts", "rows": facts })];
    if monitor.downloads.folders.is_empty() {
        sections.push(json!({ "title": "Downloads", "style": "text", "text": "Nothing downloaded this week." }));
    } else {
        let rows: Vec<Value> = monitor
            .downloads
            .folders
            .iter()
            .map(|folder| {
                json!({
                    "title": folder.folder,
                    "subtitle": folder.user,
                    "detail": format!("{} files · {}", folder.files, music_core::grab::bytes(folder.bytes)),
                    "open": folder.job.as_deref().map(|job| Route::new(&format!("request/{job}")).text()),
                })
            })
            .collect();
        sections.push(json!({ "title": "Downloads", "rows": rows, "footer": "Under way first, then the last week's, newest first." }));
    }
    if !monitor.imports.is_empty() {
        let rows: Vec<Value> = monitor
            .imports
            .iter()
            .map(|item| {
                let kind = capitalized(&item.kind);
                json!({
                    "title": item.title.as_deref().unwrap_or("Import"),
                    "subtitle": joined(&[item.artist.as_deref(), Some(kind.as_str())]),
                    "detail": item.detail,
                    "open": Route::new(&format!("request/{}", item.job)).text(),
                })
            })
            .collect();
        sections.push(json!({ "title": "Imports", "rows": rows }));
    }
    page["sections"] = json!(sections);
    page
}

/// One action of a page or a menu, as `/v1/local/do` sends it: the calls the window's
/// buttons and menus make. `None` when the action is not one of these.
pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    match name {
        "grabAsk" => {
            let id = ask["item"].as_str()?;
            let item = items().lock().unwrap().get(id)?.clone();
            let library = ask["library"]
                .as_str()
                .and_then(Library::from_raw)
                .unwrap_or(Library::Music);
            let choose = ask["choose"].as_bool().unwrap_or(false);
            let album_too = ask["albumToo"].as_bool().unwrap_or(false);
            match app.grab.ask(app, &item.ask(library, choose, album_too)).await {
                Ok(request) => Some(done_open(
                    &format!("Asked for {}", item.title()),
                    &Route::new(&format!("request/{}", request.id)).text(),
                )),
                Err(error) => {
                    let message = error.to_string();
                    let message = if message.is_empty() {
                        "Couldn't ask for it".to_string()
                    } else {
                        message
                    };
                    Some(failed(&message))
                }
            }
        }
        "grabChoose" | "grabRetry" | "grabCancel" => {
            let id = ask["request"].as_str()?;
            let Some(request) = app.grab.details(app, id).await else {
                return Some(failed("No such request"));
            };
            match name {
                "grabChoose" => {
                    let target = ask["target"].as_str().unwrap_or("").to_string();
                    let copy = ask["copy"].as_i64().unwrap_or(0);
                    match app.grab.choose(app, &request, &target, copy).await {
                        Ok(_) => Some(done("Getting that copy")),
                        Err(error) => Some(failed(&error.to_string())),
                    }
                }
                "grabRetry" => match app.grab.retry(app, &request).await {
                    Ok(_) => Some(done("Trying again")),
                    Err(error) => Some(failed(&error.to_string())),
                },
                _ => match app.grab.cancel(app, &request).await {
                    Ok(_) => Some(json!({ "ok": true, "message": "Cancelled", "open": "requests" })),
                    Err(error) => Some(failed(&error.to_string())),
                },
            }
        }
        _ => None,
    }
}

/// The terminal's "what changed" channel (Swift: `LocalEvents`): the engine's own
/// events, mapped to the topics the pages watch, sent a fifth of a second apart at most,
/// so nothing is polled. The terminal then asks again for the page on screen.
/// What else may say a topic changed: a page's own news (lyrics loaded, a translation in).
/// (Swift: `LocalEvents.changed`.)
static CHANGED: OnceLock<crossbeam_channel::Sender<String>> = OnceLock::new();

pub fn changed(topic: &str) {
    if let Some(tx) = CHANGED.get() {
        let _ = tx.send(topic.to_string());
    }
}

pub fn watch(app: &Arc<App>, registry: Arc<crate::remote::http::Registry>) {
    let (tx, rx) = crossbeam_channel::unbounded::<String>();
    let _ = CHANGED.set(tx.clone());
    app.subscribe(move |event| {
        use crate::app::Event;
        let topic = match event {
            Event::UserState | Event::Scope | Event::Playlists => "library",
            Event::Opinions => "opinions",
            Event::Downloads => "downloads",
            Event::Mixes | Event::RecentPlays => "home",
            Event::ServerReturned | Event::ServerSilent => "server",
            _ => return,
        };
        let _ = tx.send(topic.to_string());
    });
    std::thread::Builder::new()
        .name("local events".into())
        .spawn(move || {
            let mut pending: std::collections::BTreeSet<String> = Default::default();
            loop {
                let Ok(topic) = rx.recv() else { return };
                pending.insert(topic);
                // The window: whatever arrives in the next fifth of a second joins this
                // batch, so a burst goes out as one.
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
                loop {
                    match rx.recv_deadline(deadline) {
                        Ok(more) => {
                            pending.insert(more);
                        }
                        Err(_) => break,
                    }
                }
                if pending.is_empty() {
                    continue;
                }
                // Sorted, as Swift's `pending.sorted()`.
                let topics: Vec<String> = pending.iter().cloned().collect();
                pending.clear();
                let frame =
                    crate::remote::events::frame("changed", &serde_json::json!({ "topics": topics }).to_string());
                registry.send_local(frame);
            }
        })
        .expect("a thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_reads_and_writes_itself() {
        let route = Route::new("request/a1");
        assert_eq!(route.head(), "request");
        assert_eq!(route.part(1), Some("a1"));
        assert_eq!(route.text(), "request/a1");

        let route = Route::new("get?q=glass%20harbor&album=s%201");
        assert_eq!(route.head(), "get");
        assert_eq!(route.query("q"), Some("glass harbor"));
        assert_eq!(route.query("album"), Some("s 1"));
        // The query comes back sorted and escaped, as Swift writes it.
        assert_eq!(route.text(), "get?album=s%201&q=glass%20harbor");

        let route = Route::new("");
        assert_eq!(route.head(), "home");
        assert_eq!(route.text(), "home");
    }

    #[test]
    fn a_time_says_itself() {
        assert_eq!(duration(Some(65)), Some("1:05".into()));
        assert_eq!(duration(Some(3723)), Some("1:02:03".into()));
        assert_eq!(duration(Some(0)), None);
        assert_eq!(duration(None), None);
    }
}
