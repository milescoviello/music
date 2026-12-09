//! The terminal's pages beyond the library: now playing, the queue, devices, a score and
//! a note, Your Scores, About This Song and a Sonic Adventure, and what their buttons do.
//! (Swift: `LocalMorePages` and `LocalMoreActions`.) History and stats, lyrics, Rank Songs
//! and settings have files of their own.

use std::sync::{Arc, Mutex, OnceLock};

use futures::future::BoxFuture;
use serde_json::{Value, json};

use music_core::models::Song;

use crate::app::App;
use crate::local::{Route, action, action_asked, action_confirmed, done, failed};
use crate::opinions::{self, Basis, Item, PLACED_AT};

fn page(route: &str, title: &str) -> Value {
    json!({ "route": route, "title": title, "actions": [], "sections": [] })
}

fn joined(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn nonempty(text: String) -> Value {
    if text.is_empty() { Value::Null } else { json!(text) }
}

pub(crate) fn song_item(song: &Song) -> Value {
    json!({ "kind": "song", "id": song.id, "title": song.title, "artist": song.artist,
            "artistID": song.artist_id, "albumID": song.album_id, "art": song.cover_art })
}

fn said(message: &str) -> Value {
    done(message)
}

// MARK: The app's own parts

/// Play On lives in the desktop app; it says what the devices page shows and does what
/// its buttons ask. (Swift reads `PlayOn.players`.)
pub trait Devices: Send + Sync {
    fn page(&self, has_queue: bool) -> Value;
    fn perform(&self, name: String, ask: Value) -> BoxFuture<'static, Option<Value>>;
    /// `remote.enabled` and `remote.name`, set as the Devices page sets them.
    fn set_remote(&self, key: &str, value: &Value) -> bool;
    /// Settings > Devices & Remote Control's facts and paired devices.
    fn remote_sections(&self) -> Vec<Value>;
    /// Settings > Server API: the link and its keys.
    fn api_page(&self) -> BoxFuture<'static, Value>;
}

static DEVICES: OnceLock<Mutex<Option<Arc<dyn Devices>>>> = OnceLock::new();
/// The stream's volume, set as the desktop's slider sets it.
static VOLUME: OnceLock<Mutex<Option<(Arc<dyn Fn() -> f64 + Send + Sync>, Arc<dyn Fn(f64) + Send + Sync>)>>> =
    OnceLock::new();

pub fn set_devices(devices: Arc<dyn Devices>) {
    *DEVICES.get_or_init(Default::default).lock().unwrap() = Some(devices);
}

pub fn set_volume_hooks(read: Arc<dyn Fn() -> f64 + Send + Sync>, write: Arc<dyn Fn(f64) + Send + Sync>) {
    *VOLUME.get_or_init(Default::default).lock().unwrap() = Some((read, write));
}

pub(crate) fn devices() -> Option<Arc<dyn Devices>> {
    DEVICES.get().and_then(|d| d.lock().unwrap().clone())
}

// MARK: Pages

pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    let route = Route::new(route_text);
    match route.head() {
        "now" => Some(now(app).await),
        "queue" => Some(queue(app).await),
        "devices" => Some(device_page(app).await),
        "rate" => Some(rate(app, route.part(1).unwrap_or("song"), route.part(2).unwrap_or("")).await),
        "scores" => Some(scores(app)),
        "rank" => Some(crate::local_rank::page(app, &route).await),
        "about" => Some(about_song(app, route.part(1).unwrap_or("")).await),
        "adventure" => Some(adventure(app, route.part(1).unwrap_or(""), route.query("q")).await),
        "videos" => Some(videos(app, &route).await),
        _ => {
            if let Some(page) = crate::local_history::page_for(app, route_text).await {
                return Some(page);
            }
            if let Some(page) = crate::local_lyrics::page_for(app, route_text).await {
                return Some(page);
            }
            crate::local_settings::page_for(app, route_text).await
        }
    }
}

pub fn repeat_name(mode: crate::models::RepeatMode) -> &'static str {
    match mode {
        crate::models::RepeatMode::Off => "Off",
        crate::models::RepeatMode::All => "All",
        crate::models::RepeatMode::One => "One",
    }
}

fn speed_text(speed: f32) -> String {
    format!("{:.1}×", speed)
}

fn sleep_choices(app: &Arc<App>, current: Option<&Song>) -> Vec<Value> {
    let mut choices = Vec::new();
    if app.sleep_timer.lock().unwrap().is_armed() {
        choices.push(json!({ "label": "Turn Off", "value": "off" }));
    }
    for minutes in crate::sleep_timer::SleepTimer::MINUTE_OPTIONS {
        let label = if minutes == 60 {
            "1 Hour".to_string()
        } else {
            format!("{minutes} Minutes")
        };
        choices.push(json!({ "label": label, "value": minutes }));
    }
    choices.push(json!({ "label": "End of Track", "value": "track" }));
    if current.is_some_and(|song| song.album_id.is_some()) {
        choices.push(json!({ "label": "End of Album", "value": "album" }));
    }
    choices
}

fn choice_action(label: &str, name: &str, prompt: &str, choices: Vec<Value>) -> Value {
    let mut object = action(label, name, json!({})).as_object().cloned().unwrap_or_default();
    object.insert("ask".into(), json!("choice"));
    object.insert("prompt".into(), json!(prompt));
    object.insert("choices".into(), json!(choices));
    Value::Object(object)
}

fn checked(mut value: Value, on: bool) -> Value {
    value["checked"] = json!(on);
    value
}

pub async fn now(app: &Arc<App>) -> Value {
    let snapshot = app.engine().map(|e| e.snapshot());
    let Some(song) = snapshot.as_ref().and_then(|s| s.current.clone()) else {
        let mut p = page("now", "Now Playing");
        p["empty"] = json!("Nothing playing. Pick something from Home, Library or Search.");
        return p;
    };
    let snapshot = snapshot.unwrap();
    let queue = app.engine_ask(|e| e.playback.queue().clone()).await.unwrap_or_default();
    let mut p = page("now", &song.title);
    p["subtitle"] = nonempty(joined(&[song.artist.clone(), song.album.clone()]));
    p["art"] = json!(song.cover_art);
    p["item"] = song_item(&song);

    let mut facts = Vec::new();
    if !queue.source_description.is_empty() {
        facts.push(json!({ "title": "Playing From", "detail": queue.source_description }));
    }
    facts.push(json!({ "title": "Quality", "detail": app.quality(&song) }));
    let item = Item::song(&song);
    if let Some(score) = app.opinions.score_of_song(app, &song) {
        let mark = match score.basis {
            Basis::Yours => "yours",
            Basis::Picks => "picks",
            _ => "guess",
        };
        facts.push(json!({ "title": "Score", "detail": score.text(),
                           "open": Route::of(&["rate", "song", &song.id], &[]).text(), "marks": [mark] }));
    }
    let mut status = Vec::new();
    if app.downloads_center.is_downloaded_id(app, &song.id) {
        status.push("Downloaded".to_string());
    }
    if let Some(count) = song.play_count.filter(|c| *c > 0) {
        status.push(format!("{count} {}", if count == 1 { "play" } else { "plays" }));
    }
    if queue.order.len() > 1 {
        status.push(format!("{} of {}", queue.position + 1, queue.order.len()));
    }
    if let Some(dj) = app.guest_dj.dj() {
        status.push(format!("Guest DJ: {}", dj.name()));
    }
    if (snapshot.speed - 1.0).abs() > f32::EPSILON {
        status.push(speed_text(snapshot.speed));
    }
    if let Some(label) = app.sleep_label() {
        status.push(format!("Sleep: {label}"));
    }
    if !status.is_empty() {
        facts.push(json!({ "title": "Status", "detail": status.join(" · ") }));
    }
    p["sections"] = json!([{ "style": "facts", "rows": facts }]);

    let starred = app.user_state.song_starred(&song);
    let speeds: Vec<Value> = (5..=20)
        .map(|tenths| json!({ "label": format!("{:.1}×", tenths as f64 / 10.0), "value": tenths as f64 / 10.0 }))
        .collect();
    let mut djs = vec![json!({ "label": "Off", "value": "off" })];
    djs.extend(
        crate::guest_dj::GuestDJ::ALL
            .iter()
            .map(|dj| json!({ "label": dj.name(), "value": dj.raw() })),
    );
    let mut actions = vec![
        action(
            if snapshot.is_playing { "Pause" } else { "Play" },
            "transport",
            json!({ "what": "toggle" }),
        ),
        action("Previous", "transport", json!({ "what": "previous" })),
        action("Next", "transport", json!({ "what": "next" })),
        action("Start Over", "transport", json!({ "what": "startOver" })),
        checked(
            action(
                if starred { "Remove Favourite" } else { "Favourite" },
                "favourite",
                json!({ "kind": "song", "id": song.id, "on": !starred }),
            ),
            starred,
        ),
        checked(
            action(
                if queue.is_shuffled { "Shuffle Off" } else { "Shuffle On" },
                "transport",
                json!({ "what": "shuffle" }),
            ),
            queue.is_shuffled,
        ),
        checked(
            action(
                &format!("Repeat: {}", repeat_name(queue.repeat_mode)),
                "transport",
                json!({ "what": "repeat" }),
            ),
            queue.repeat_mode != crate::models::RepeatMode::Off,
        ),
        choice_action(
            &if (snapshot.speed - 1.0).abs() < f32::EPSILON {
                "Playback Speed".to_string()
            } else {
                format!("Playback Speed — {}", speed_text(snapshot.speed))
            },
            "speed",
            "Playback Speed",
            speeds,
        ),
        choice_action(
            &app.sleep_label()
                .map(|l| format!("Sleep Timer — {l}"))
                .unwrap_or_else(|| "Sleep Timer".into()),
            "sleep",
            "Sleep Timer",
            sleep_choices(app, Some(&song)),
        ),
        choice_action(
            &app.guest_dj
                .dj()
                .map(|dj| format!("Guest DJ — {}", dj.name()))
                .unwrap_or_else(|| "Guest DJ".into()),
            "guestDJ",
            "Guest DJ",
            djs,
        ),
        action(
            "Rate and Note…",
            "open",
            json!({ "route": Route::of(&["rate", "song", &song.id], &[]).text() }),
        ),
        action(
            "About This Song",
            "open",
            json!({ "route": Route::of(&["about", &song.id], &[]).text() }),
        ),
        action("Lyrics", "open", json!({ "route": "lyrics" })),
        action(
            "Show Similar Tracks",
            "open",
            json!({ "route": Route::of(&["similar", &song.id], &[]).text() }),
        ),
        action(
            "Sonic Adventure…",
            "open",
            json!({ "route": Route::of(&["adventure", &song.id], &[]).text() }),
        ),
        action("Rank Against the Queue", "open", json!({ "route": "rank?queue=1" })),
        action("Start Radio", "radio", json!({ "song": song.id })),
    ];
    actions.extend(crate::local_menus::navigation(&song));
    actions.push(action_asked(
        "Save Play Queue as Playlist…",
        "saveQueue",
        json!({ "text": queue.source_description }),
        "text",
        "Playlist name",
    ));
    actions.push(action_confirmed(
        "Clear Play Queue",
        "clearQueue",
        json!({}),
        "Clear the play queue? The track playing keeps playing.",
        true,
    ));
    if crate::video_service::VideoService::is_available(app) {
        actions.push(action("Watch in the Window", "window", json!({ "route": "video" })));
        actions.push(action(
            "Change Video…",
            "open",
            json!({ "route": Route::of(&["videos"], &[("song", &song.id)]).text() }),
        ));
    }
    actions.push(action("Spectrum", "open", json!({ "route": "spectrum" })));
    p["actions"] = json!(actions);
    let _ = item;
    p
}

pub const QUEUE_LIMIT: usize = 200;

pub async fn queue(app: &Arc<App>) -> Value {
    let queue = app.engine_ask(|e| e.playback.queue().clone()).await.unwrap_or_default();
    let current = app.engine().and_then(|e| e.snapshot().current.map(|s| s.id));
    let mut p = page("queue", "Queue");
    if !queue.source_description.is_empty() {
        p["subtitle"] = json!(format!("Playing from {}", queue.source_description));
    }
    let song_at = |order_index: usize| -> Option<Song> {
        queue.order.get(order_index).and_then(|i| queue.tracks.get(*i)).cloned()
    };
    let row = |order_index: usize, extra: &[&str]| -> Option<Value> {
        let song = song_at(order_index)?;
        let mut marks: Vec<String> = Vec::new();
        if app.user_state.is_starred_id(&song.id, song.starred.is_some()) {
            marks.push("favourite".into());
        }
        if app.downloads_center.is_downloaded_id(app, &song.id) {
            marks.push("downloaded".into());
        }
        if current.as_deref() == Some(song.id.as_str()) {
            marks.push("playing".into());
        }
        if app.guest_dj.is_pick(&song.id) {
            marks.push("dj".into());
        }
        for mark in extra {
            if !marks.iter().any(|m| m == mark) {
                marks.push(mark.to_string());
            }
        }
        crate::local_play::remember(vec![song.clone()], "queue/one");
        Some(json!({
            "title": song.title,
            "subtitle": nonempty(joined(&[song.artist.clone(), song.album.clone()])),
            "detail": crate::local::duration(song.duration),
            "art": song.cover_art,
            "do": action("Play Now", "queueJump", json!({ "index": order_index })),
            "item": song_item(&song),
            "list": "queue",
            "index": order_index,
            "marks": if marks.is_empty() { Value::Null } else { json!(marks) },
        }))
    };
    let mut sections = Vec::new();
    let end = queue.position.min(queue.order.len());
    let start_back = end.saturating_sub(QUEUE_LIMIT);
    if end > start_back {
        let rows: Vec<Value> = (start_back..end).rev().filter_map(|i| row(i, &[])).collect();
        sections.push(json!({ "title": "Back To", "rows": rows }));
    }
    if queue.position < queue.order.len() {
        if let Some(r) = row(queue.position, &["playing"]) {
            sections.push(json!({ "title": "Now Playing", "rows": [r] }));
        }
    }
    let start = queue.position + 1;
    let upcoming: Vec<Value> = if start < queue.order.len() {
        (start..queue.order.len().min(start + QUEUE_LIMIT))
            .filter_map(|i| row(i, &[]))
            .collect()
    } else {
        Vec::new()
    };
    let mut up_next = json!({ "title": "Up Next", "rows": upcoming });
    if up_next["rows"].as_array().is_some_and(|r| r.is_empty()) {
        up_next["footer"] = json!("Nothing queued");
    }
    sections.push(up_next);
    let autoplay = app.autoplay.view();
    if autoplay.is_active && !autoplay.options.is_empty() {
        let mut rows: Vec<Value> = autoplay
            .options
            .iter()
            .map(|option| {
                json!({
                    "title": option.title,
                    "subtitle": option.subtitle,
                    "art": option.cover_art,
                    "do": action("Choose", "autoplayChoose", json!({ "choice": option.choice.raw() })),
                    "marks": if autoplay.selected == Some(option.choice) { json!(["selected"]) } else { Value::Null },
                })
            })
            .collect();
        if !autoplay.upcoming.is_empty() {
            crate::local_play::remember(autoplay.upcoming.clone(), "autoplay");
            for (index, song) in autoplay.upcoming.iter().enumerate() {
                rows.push(json!({
                    "title": song.title,
                    "subtitle": nonempty(joined(&[song.artist.clone(), song.album.clone()])),
                    "detail": crate::local::duration(song.duration),
                    "art": song.cover_art,
                    "do": action("Play from Here", "autoplayPlay", json!({ "index": index })),
                    "item": song_item(song),
                    "list": "autoplay/one",
                    "index": 0,
                    "marks": ["autoplay"],
                }));
            }
        }
        sections.push(json!({ "title": "Autoplay", "rows": rows }));
    }
    p["sections"] = json!(sections);
    p["actions"] = json!([
        action_confirmed(
            "Clear Play Queue",
            "clearQueue",
            json!({}),
            "Clear the play queue? The track playing keeps playing.",
            true
        ),
        action_asked(
            "Save Play Queue as Playlist…",
            "saveQueue",
            json!({ "text": queue.source_description }),
            "text",
            "Playlist name"
        ),
        action(
            "Related",
            "open",
            json!({ "route": current.map(|id| Route::of(&["related", &id], &[]).text()).unwrap_or_else(|| "related".into()) })
        ),
    ]);
    if queue.order.is_empty() {
        p["empty"] = json!("Nothing queued");
    }
    p
}

async fn device_page(app: &Arc<App>) -> Value {
    let Some(devices) = devices() else {
        let mut p = page("devices", "Play On");
        p["empty"] = json!("Play On isn't available here.");
        return p;
    };
    let has_queue = app.engine().is_some_and(|e| e.snapshot().count > 0);
    devices.page(has_queue)
}

/// What a score is given to: a song, an album or an artist, as the server knows it.
pub async fn opinion_item(app: &Arc<App>, kind: &str, id: &str) -> Option<Item> {
    match kind {
        "album" => {
            let detail = app
                .client
                .read()
                .unwrap()
                .clone_for_tasks()
                .album_detail(id)
                .await
                .ok()?;
            Some(Item::album_ref(
                id,
                &detail.name,
                detail.artist.as_deref(),
                detail.cover_art.as_deref(),
            ))
        }
        "artist" => {
            let detail = app
                .client
                .read()
                .unwrap()
                .clone_for_tasks()
                .artist_detail(id)
                .await
                .ok()?;
            Some(Item::artist(id, &detail.name, detail.cover_art.as_deref()))
        }
        _ => {
            let song = crate::local_play::songs(app, &[id.to_string()])
                .await
                .into_iter()
                .next()?;
            Some(Item::song(&song))
        }
    }
}

/// "Your score · #3 of 40 by picks": where a score comes from. (Swift: `OpinionViews.basis`.)
pub fn basis(score: Option<&opinions::Score>, entry: Option<&opinions::Entry>, placed: usize) -> String {
    let mut parts = vec![match score.map(|s| s.basis) {
        Some(Basis::Yours) => "Your score".to_string(),
        Some(Basis::Picks) => "Where your picks put it".to_string(),
        Some(Basis::Guess) => "A guess from your listening and old stars".to_string(),
        Some(Basis::Stars) => "A guess from its old stars".to_string(),
        None => "No score yet".to_string(),
    }];
    match entry {
        Some(e) if e.rank.is_some() => parts.push(format!("#{} of {placed} by picks", e.rank.unwrap())),
        Some(e) if e.games > 0 => parts.push(format!("{} of {PLACED_AT} picks to place it", e.games)),
        _ => {}
    }
    parts.join(" · ")
}

async fn rate(app: &Arc<App>, kind: &str, id: &str) -> Value {
    let route = Route::of(&["rate", kind, id], &[]).text();
    let Some(item) = opinion_item(app, kind, id).await else {
        let mut p = page(&route, "Rate");
        p["empty"] = json!("Couldn't find that.");
        return p;
    };
    let store = &app.opinions;
    let score = store.score_of(app, &item, 0);
    let given = store.given(&item);
    let entry = store.entry(&item);
    let note = store.note(&item);
    let title = match kind {
        "album" => "Rate the Album",
        "artist" => "Rate the Artist",
        _ => "Rate the Song",
    };
    let mut p = page(&route, title);
    p["subtitle"] = nonempty(joined(&[Some(item.title.clone()), item.artist.clone()]));
    p["art"] = json!(item.cover_art);
    let placed = store.built().ranking.order.len();
    p["sections"] = json!([{ "style": "form", "rows": [
        { "title": "Your Score", "subtitle": basis(score.as_ref(), entry.as_ref(), placed),
          "setting": { "type": "number", "key": "score", "value": given.or(score.as_ref().map(|s| s.value)), "min": 0, "max": 10, "step": 0.1 } },
        { "title": "Your Note", "setting": { "type": "text", "key": "note", "value": note } },
    ]}]);
    let mut actions = vec![
        action_asked(
            "Set Score",
            "setScore",
            json!({ "kind": kind, "id": id }),
            "number",
            "Score, 0 to 10 in tenths",
        ),
        action_asked(
            "Write a Note",
            "setNote",
            json!({ "kind": kind, "id": id, "text": note }),
            "text",
            "Your Note",
        ),
    ];
    if let (Some(given), Some(picks)) = (given, entry.as_ref().and_then(|e| e.score)) {
        if (given - picks).abs() >= 1.0 {
            actions.push(action(
                &format!("Your picks put it at {}: use that", opinions::text(picks)),
                "setScore",
                json!({ "kind": kind, "id": id, "value": picks }),
            ));
        }
    }
    if given.is_some() {
        let mut back = action(
            "Take Back Your Score",
            "setScore",
            json!({ "kind": kind, "id": id, "value": null }),
        );
        back["destructive"] = json!(true);
        actions.push(back);
    }
    p["actions"] = json!(actions);
    p
}

pub use crate::local_rank::wins;

fn scores(app: &Arc<App>) -> Value {
    let summary = app.opinions.summary();
    let mut p = page("scores", "Your Scores");
    p["actions"] = json!([action("Rank Songs", "open", json!({ "route": "rank" }))]);
    let scored = summary.yours + summary.from_picks + summary.guessed;
    let mut sections = vec![json!({ "style": "facts", "rows": [
        { "title": "Songs with a score", "detail": scored.to_string() },
        { "title": "Yours · From picks · Guessed", "detail": format!("{} · {} · {}", summary.yours, summary.from_picks, summary.guessed) },
        { "title": "Average", "detail": summary.average.map(opinions::text).unwrap_or_else(|| "—".into()) },
        { "title": "Picks", "detail": format!("{}, {} this week", summary.picks, summary.last_week) },
        { "title": "Songs placed", "detail": summary.placed.to_string() },
        { "title": "Notes", "detail": summary.notes.to_string() },
    ], "footer": format!("Scores run from 0 to 10 in tenths. A song's is yours if you gave it one; else where your picks put it, once it has {PLACED_AT}; else a guess from what you have played and skipped this past month or two, its old stars and any picks it has.") })];
    let most = summary.spread.iter().copied().max().unwrap_or(1).max(1);
    sections.push(json!({ "title": "The Spread", "style": "bars", "rows": summary.spread.iter().enumerate().map(|(index, count)| json!({
        "title": index.to_string(), "detail": count.to_string(), "value": *count as f64 / most as f64,
    })).collect::<Vec<_>>() }));
    if !summary.top.is_empty() {
        crate::local_play::remember(summary.top.iter().map(|r| r.item.as_song()).collect(), "scores/top");
        sections.push(
            json!({ "title": "Top by Your Picks", "rows": summary.top.iter().enumerate().map(|(index, ranked)| json!({
            "title": format!("{}  {}", ranked.rank, ranked.item.title),
            "subtitle": ranked.item.artist,
            "detail": format!("{} · {} of {}", opinions::text(ranked.score), wins(ranked.wins), ranked.games),
            "art": ranked.item.cover_art,
            "do": action("Play", "playList", json!({ "list": "scores/top", "index": index })),
            "item": { "kind": "song", "id": ranked.item.id, "title": ranked.item.title, "artist": ranked.item.artist },
            "list": "scores/top", "index": index,
        })).collect::<Vec<_>>(), "more": "rank?tab=ranking" }),
        );
    }
    if !summary.disagreements.is_empty() {
        sections.push(
            json!({ "title": "Your Score and Your Picks Disagree", "rows": summary.disagreements.iter().map(|d| json!({
            "title": d.item.title, "subtitle": d.item.artist,
            "detail": format!("yours {} · picks {}", opinions::text(d.yours), opinions::text(d.picks)),
            "open": Route::of(&["rate", "song", &d.item.id], &[]).text(),
        })).collect::<Vec<_>>(), "footer": "A point or more apart." }),
        );
    }
    if !summary.albums.is_empty() {
        sections.push(json!({ "title": "Best-Scored Albums", "rows": summary.albums.iter().take(10).map(|g| json!({
            "title": g.title, "subtitle": g.artist, "detail": format!("{} · {} songs", opinions::text(g.average), g.songs),
            "open": g.id.as_ref().map(|id| Route::of(&["album", id], &[]).text()),
        })).collect::<Vec<_>>() }));
    }
    if !summary.artists.is_empty() {
        sections.push(
            json!({ "title": "Best-Scored Artists", "rows": summary.artists.iter().take(10).map(|g| json!({
            "title": g.title, "detail": format!("{} · {} songs", opinions::text(g.average), g.songs),
            "open": g.id.as_ref().map(|id| Route::of(&["artist", id], &[]).text()),
        })).collect::<Vec<_>>(), "footer": "By the average of their songs' scores, three songs or more." }),
        );
    }
    p["sections"] = json!(sections);
    p
}

/// A Sonic `SongAbout` as a section: what it is about, and where that came from.
pub fn about_section(about: &crate::about::SongAbout, title: &str) -> Value {
    let mut parts = Vec::new();
    if let Some(summary) = about.summary.as_ref().filter(|s| !s.text.is_empty()) {
        parts.push(summary.text.clone());
    }
    for section in &about.sections {
        parts.push(format!("{} ({})\n{}", section.heading, section.source, section.text));
    }
    let sources: Vec<String> = about.links.iter().map(|l| l.name.clone()).collect();
    json!({ "title": title, "style": "text", "text": parts.join("\n\n"),
            "footer": if sources.is_empty() { Value::Null } else { json!(format!("Sources: {}", sources.join(", "))) } })
}

async fn about_song(app: &Arc<App>, id: &str) -> Value {
    let route = Route::of(&["about", id], &[]).text();
    let Some(song) = crate::local_play::songs(app, &[id.to_string()])
        .await
        .into_iter()
        .next()
    else {
        let mut p = page(&route, "About This Song");
        p["empty"] = json!("The server doesn't know this song.");
        return p;
    };
    let mut p = page(&route, "About This Song");
    p["subtitle"] = nonempty(joined(&[Some(song.title.clone()), song.artist.clone()]));
    p["art"] = json!(song.cover_art);
    p["item"] = song_item(&song);
    match crate::about::song(app, &song.id, false).await {
        crate::about::AboutAnswer::About(found) => {
            let mut sections = vec![about_section(&found, "What it's about")];
            if !found.notes.is_empty() {
                sections.push(
                    json!({ "title": "Notes on the lyrics", "rows": found.notes.iter().map(|n| json!({
                    "title": format!("\u{201c}{}\u{201d}", n.fragment), "subtitle": n.text,
                })).collect::<Vec<_>>() }),
                );
            }
            p["sections"] = json!(sections);
            if let Some(flagged) = app.about_flags.flag(&found, crate::about::AboutKind::Song) {
                p["banner"] = json!(if flagged.note.is_empty() {
                    "Flagged for a fix".to_string()
                } else {
                    format!("Flagged for a fix: {}", flagged.note)
                });
                p["actions"] = json!([action("Unflag", "flagAbout", json!({ "song": id, "on": false }))]);
            } else {
                p["actions"] = json!([action_asked(
                    "Flag for a Fix",
                    "flagAbout",
                    json!({ "song": id, "on": true }),
                    "text",
                    "What's wrong? (optional)"
                )]);
            }
            if found.unavailable {
                p["empty"] = json!("Neither Genius nor Wikipedia has a page for it.");
            }
        }
        crate::about::AboutAnswer::Unknown => p["empty"] = json!("Nothing written about this song yet."),
        crate::about::AboutAnswer::Unreachable => p["empty"] = json!("Couldn't reach the music server. Try again."),
    }
    p
}

async fn adventure(app: &Arc<App>, from: &str, query: Option<&str>) -> Value {
    let route = match query {
        Some(q) => Route::of(&["adventure", from], &[("q", q)]).text(),
        None => Route::of(&["adventure", from], &[]).text(),
    };
    let Some(start) = crate::local_play::songs(app, &[from.to_string()])
        .await
        .into_iter()
        .next()
    else {
        let mut p = page(&route, "Sonic Adventure");
        p["empty"] = json!("Couldn't find that song.");
        return p;
    };
    let mut p = page(&route, "Sonic Adventure");
    p["subtitle"] = json!(format!("From {}", start.title));
    p["art"] = json!(start.cover_art);
    p["actions"] = json!([action_asked(
        "Where to?",
        "open",
        json!({ "route": route }),
        "text",
        "A song to end at"
    )]);
    let Some(query) = query.filter(|q| !q.is_empty()) else {
        p["empty"] = json!("Where to? Search for the song to end at.");
        return p;
    };
    let client = app.client.read().unwrap().clone_for_tasks();
    let found = client.search(query).await.ok().and_then(|r| r.song).unwrap_or_default();
    let rows: Vec<Value> = found
        .iter()
        .filter(|s| s.id != from)
        .take(20)
        .map(|song| {
            json!({
                "title": song.title, "subtitle": song.artist, "art": song.cover_art,
                "do": action("Go", "adventure", json!({ "from": from, "to": song.id })),
                "item": song_item(song),
            })
        })
        .collect();
    let empty = rows.is_empty();
    p["sections"] = json!([{ "title": "Where to?", "rows": rows }]);
    if empty {
        p["empty"] = json!("No Results");
    }
    p
}

/// Music videos: YouTube searched, a song's video chosen or put back to the automatic
/// pick. (Swift: `LocalRequestPages.videos`.)
async fn videos(app: &Arc<App>, route: &Route) -> Value {
    let mut p = page(&route.text(), "Music Videos");
    if !crate::video_service::VideoService::is_available(app) {
        p["empty"] = json!("YouTube Needs the Sonic Service.");
        return p;
    }
    let song = match route.query("song") {
        Some(id) => crate::local_play::songs(app, &[id.to_string()])
            .await
            .into_iter()
            .next(),
        None => None,
    };
    let query = route
        .query("q")
        .map(str::to_string)
        .or_else(|| {
            song.as_ref()
                .map(|s| format!("{} {}", s.artist.clone().unwrap_or_default(), s.title))
        })
        .unwrap_or_default();
    p["subtitle"] = json!(
        song.as_ref()
            .map(|s| format!("For {}", s.title))
            .unwrap_or_else(|| query.clone())
    );
    let search_route = match &song {
        Some(s) => Route::of(&["videos"], &[("song", &s.id)]).text(),
        None => Route::of(&["videos"], &[]).text(),
    };
    let mut actions = vec![action_asked(
        "Search YouTube",
        "open",
        json!({ "route": search_route }),
        "text",
        "Search YouTube or paste a link",
    )];
    if let Some(s) = &song {
        actions.push(action(
            "Use the Automatic Pick",
            "videoAutomatic",
            json!({ "song": s.id }),
        ));
    }
    p["actions"] = json!(actions);
    let found = if query.trim().is_empty() {
        None
    } else {
        app.video.search(app, &query).await
    };
    let Some(found) = found else {
        p["empty"] = json!(if query.is_empty() {
            "Search YouTube or paste a link."
        } else {
            "The search didn't go through. Try again in a moment."
        });
        return p;
    };
    let rows: Vec<Value> = found
        .iter()
        .map(|video| json!({
            "title": video.title,
            "subtitle": format!("{}{}", video.channel, if video.verified == Some(true) { " ✓" } else { "" }),
            "detail": video.duration.and_then(|d| crate::local::duration(Some(d as i64))),
            "do": song.as_ref().map(|s| action("Use This Video", "videoChoose", json!({ "song": s.id, "video": video }))),
        }))
        .collect();
    let empty = rows.is_empty();
    p["sections"] = json!([{ "rows": rows }]);
    if empty {
        p["empty"] = json!("No videos found. Try other words, or paste a YouTube link.");
    }
    p
}

// MARK: Actions

fn number(ask: &Value, key: &str) -> Option<f64> {
    ask[key]
        .as_f64()
        .or_else(|| ask[key].as_str().and_then(|s| s.trim().parse().ok()))
}

pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    Some(match name {
        "transport" => {
            let what = ask["what"].as_str().unwrap_or("");
            let value = number(ask, "value");
            match what {
                "toggle" => app.engine_send(|e| e.playback.toggle_play_pause()),
                "next" => app.engine_send(|e| e.playback.next()),
                "previous" => app.engine_send(|e| e.playback.previous()),
                "startOver" => app.engine_send(|e| e.playback.start_over()),
                "shuffle" => app.engine_send(|e| e.playback.toggle_shuffle()),
                "repeat" => app.engine_send(|e| e.playback.cycle_repeat()),
                "seek" => {
                    let to = value.unwrap_or(0.0);
                    app.engine_send(move |e| e.playback.seek(to))
                }
                "skip" => {
                    let by = value.unwrap_or(10.0);
                    app.engine_send(move |e| e.playback.skip_by(by))
                }
                "volume" => {
                    let hooks = VOLUME.get().and_then(|v| v.lock().unwrap().clone());
                    let Some((read, write)) = hooks else {
                        return Some(failed("No volume here"));
                    };
                    write(value.unwrap_or_else(|| read()).clamp(0.0, 1.0));
                }
                _ => return Some(failed("No such control")),
            }
            json!({ "ok": true })
        }
        "speed" => {
            let Some(value) = number(ask, "value").filter(|v| (0.5..=2.0).contains(v)) else {
                return Some(failed("0.5x to 2x"));
            };
            app.engine_send(move |e| e.playback.set_speed(value as f32));
            said(&format!("Playback Speed {:.1}×", value))
        }
        "sleep" => {
            let value = &ask["value"];
            match value.as_str() {
                Some("off") => {
                    app.cancel_sleep();
                    return Some(said("Sleep Timer off"));
                }
                Some("track") => app.arm_sleep_end_of_track(),
                Some("album") => {
                    let album = app.engine().and_then(|e| e.snapshot().current.and_then(|s| s.album_id));
                    let Some(album) = album else {
                        return Some(failed("Not playing an album"));
                    };
                    app.arm_sleep_end_of_album(&album);
                }
                _ => {
                    let minutes = value.as_i64().or_else(|| value.as_str().and_then(|s| s.parse().ok()));
                    let Some(minutes) = minutes.filter(|m| *m > 0) else {
                        return Some(failed("How long?"));
                    };
                    app.arm_sleep(minutes);
                }
            }
            said(&format!(
                "Sleep Timer — {}",
                app.sleep_label().unwrap_or_else(|| "on".into())
            ))
        }
        "guestDJ" => {
            let value = ask["value"].as_str().unwrap_or("off");
            let dj = crate::guest_dj::GuestDJ::from_raw(value);
            crate::guest_dj_service::GuestDJService::set_dj(app, dj);
            said(
                &app.guest_dj
                    .dj()
                    .map(|dj| format!("Guest DJ — {}", dj.name()))
                    .unwrap_or_else(|| "Guest DJ off".into()),
            )
        }
        "clearQueue" => {
            app.engine_send(|e| e.playback.clear_queue());
            said("Cleared the queue")
        }
        "saveQueue" => {
            let queue = app.engine_ask(|e| e.playback.queue().clone()).await.unwrap_or_default();
            let songs: Vec<Song> = queue
                .order
                .iter()
                .filter_map(|i| queue.tracks.get(*i).cloned())
                .collect();
            let name = ask["text"].as_str().unwrap_or("").trim().to_string();
            if name.is_empty() {
                return Some(failed("A playlist needs a name"));
            }
            let Some(made) = app.playlist_store.create(app, &name, &songs).await else {
                return Some(failed("Couldn't make the playlist"));
            };
            json!({ "ok": true, "message": format!("Saved as {}", made.name), "open": Route::of(&["playlist", &made.id], &[]).text() })
        }
        "autoplayChoose" => {
            let Some(choice) = ask["choice"]
                .as_i64()
                .and_then(crate::autoplay::AutoplayChoice::from_raw)
            else {
                return Some(failed("No such choice"));
            };
            crate::autoplay::AutoplayService::select(app, choice);
            json!({ "ok": true })
        }
        "autoplayPlay" => {
            let index = ask["index"].as_i64().unwrap_or(0).max(0) as usize;
            crate::autoplay::AutoplayService::play_from_upcoming(app, index);
            json!({ "ok": true })
        }
        "adventure" => {
            let (Some(from), Some(to)) = (ask["from"].as_str(), ask["to"].as_str()) else {
                return Some(failed("Couldn't find those songs"));
            };
            let found = crate::local_play::songs(app, &[from.to_string(), to.to_string()]).await;
            let start = found.iter().find(|s| s.id == from).cloned();
            let end = found.iter().find(|s| s.id == to).cloned();
            let (Some(start), Some(end)) = (start, end) else {
                return Some(failed("Couldn't find those songs"));
            };
            let title = end.title.clone();
            crate::station_service::StationService::play_adventure(app, start, end).await;
            said(&format!("A Sonic Adventure to {title}"))
        }
        "flagAbout" => {
            let Some(id) = ask["song"].as_str() else {
                return Some(failed("No song"));
            };
            let Some(song) = crate::local_play::songs(app, &[id.to_string()])
                .await
                .into_iter()
                .next()
            else {
                return Some(failed("No song"));
            };
            let on = ask["on"].as_bool().unwrap_or(true);
            let crate::about::AboutAnswer::About(about) = crate::about::song(app, &song.id, false).await else {
                return Some(failed("Couldn't reach the music server"));
            };
            let note = ask["text"].as_str().unwrap_or("");
            let sent = app
                .about_flags
                .send(
                    app,
                    &about,
                    crate::about::AboutKind::Song,
                    &song.title,
                    song.artist.as_deref(),
                    note,
                    !on,
                )
                .await;
            if sent {
                said(if on { "Flagged for a fix" } else { "Unflagged" })
            } else {
                failed("Couldn't reach the music server")
            }
        }
        "playOn" | "playHere" | "addComputer" | "pairCode" | "forgetComputer" => {
            let Some(devices) = devices() else {
                return Some(failed("Play On isn't available"));
            };
            return devices.perform(name.to_string(), ask.clone()).await;
        }
        "setScore" => {
            let (Some(kind), Some(id)) = (ask["kind"].as_str(), ask["id"].as_str()) else {
                return Some(failed("Couldn't find that"));
            };
            let Some(item) = opinion_item(app, kind, id).await else {
                return Some(failed("Couldn't find that"));
            };
            if ask.get("value").is_some_and(|v| v.is_null()) {
                crate::opinion_store::OpinionStore::set_score(app, None, &item);
                return Some(said("Took back the score"));
            }
            let value = number(ask, "value").or_else(|| number(ask, "text"));
            let Some(value) = value.filter(|v| (0.0..=10.0).contains(v)) else {
                return Some(failed("A score from 0 to 10"));
            };
            crate::opinion_store::OpinionStore::set_score(app, Some(value), &item);
            said(&format!("Scored {}", opinions::text(value)))
        }
        "videoChoose" => {
            let Some(id) = ask["song"].as_str() else {
                return Some(failed("No such video"));
            };
            let song = crate::local_play::songs(app, &[id.to_string()])
                .await
                .into_iter()
                .next();
            let video: Option<music_core::video::Video> = serde_json::from_value(ask["video"].clone()).ok();
            let (Some(song), Some(video)) = (song, video) else {
                return Some(failed("No such video"));
            };
            if app.video.choose(app, &song, &video).await {
                said("Your choice is kept for this song on every device.")
            } else {
                failed("Couldn't save the video choice.")
            }
        }
        "videoAutomatic" => {
            let Some(id) = ask["song"].as_str() else {
                return Some(failed("No song"));
            };
            let Some(song) = crate::local_play::songs(app, &[id.to_string()])
                .await
                .into_iter()
                .next()
            else {
                return Some(failed("No song"));
            };
            if app.video.use_automatic(app, &song).await {
                said("Back to the automatic pick")
            } else {
                failed("Couldn't save the video choice.")
            }
        }
        "setNote" => {
            let (Some(kind), Some(id)) = (ask["kind"].as_str(), ask["id"].as_str()) else {
                return Some(failed("Couldn't find that"));
            };
            let Some(item) = opinion_item(app, kind, id).await else {
                return Some(failed("Couldn't find that"));
            };
            let text = ask["text"].as_str().or_else(|| ask["value"].as_str()).unwrap_or("");
            crate::opinion_store::OpinionStore::set_note(app, text, &item);
            said("Saved the note")
        }
        _ => {
            if let Some(done) = crate::local_rank::perform(app, ask).await {
                return Some(done);
            }
            if let Some(done) = crate::local_history::perform(app, ask).await {
                return Some(done);
            }
            if let Some(done) = crate::local_lyrics::perform(app, ask).await {
                return Some(done);
            }
            return crate::local_settings::perform(app, ask).await;
        }
    })
}
