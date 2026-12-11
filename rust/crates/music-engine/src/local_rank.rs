//! Rank Songs for the terminal: the same pairs from the same pools as the window's Rank
//! Songs, a pair held until it is picked so asking for the page again shows it again, the
//! picks made here kept for Undo, and either song heard without it counting as a skip.
//! (Swift: `LocalRank`.)

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};

use music_core::models::Song;

use crate::app::App;
use crate::local::{Route, action, done, failed};
use crate::opinions::{self, Item, Outcome, PLACED_AT, Source};

struct State {
    source: Source,
    songs: Vec<Song>,
    pair: Option<(Item, Item)>,
    made: Vec<(String, (Item, Item))>,
}

/// One per scope: "all", "album/<id>", "artist/<id>", "queue".
fn states() -> &'static Mutex<HashMap<String, State>> {
    static STATES: OnceLock<Mutex<HashMap<String, State>>> = OnceLock::new();
    STATES.get_or_init(Default::default)
}

/// "3", "2.5": a song's wins.
pub fn wins(value: f64) -> String {
    if value == value.round() {
        format!("{}", value as i64)
    } else {
        format!("{:.1}", value)
    }
}

fn scope(route: &Route) -> (String, Vec<Source>, Source) {
    if let Some(album) = route.query("album") {
        return (
            format!("album/{album}"),
            vec![Source::Album, Source::Close, Source::Played, Source::Queue],
            Source::Album,
        );
    }
    if let Some(artist) = route.query("artist") {
        return (
            format!("artist/{artist}"),
            vec![Source::Artist, Source::Close, Source::Played, Source::Queue],
            Source::Artist,
        );
    }
    if route.query("queue").is_some() {
        return (
            "queue".into(),
            vec![Source::Close, Source::Played, Source::Queue],
            Source::Queue,
        );
    }
    (
        "all".into(),
        vec![Source::Close, Source::Played, Source::Queue],
        Source::Close,
    )
}

async fn ensure(app: &Arc<App>, route: &Route) -> (String, Vec<Source>) {
    let (key, sources, first) = scope(route);
    if states().lock().unwrap().contains_key(&key) {
        return (key, sources);
    }
    let client = app.tasks_client();
    let songs = if let Some(album) = route.query("album") {
        client
            .album_detail(album)
            .await
            .map(|d| d.songs().to_vec())
            .unwrap_or_default()
    } else if let Some(artist) = route.query("artist") {
        let theirs = client.artist_songs(artist).await.unwrap_or_default();
        crate::station_service::keeping(app, theirs, &app.library_scope()).await
    } else {
        Vec::new()
    };
    states().lock().unwrap().entry(key.clone()).or_insert(State {
        source: first,
        songs,
        pair: None,
        made: Vec::new(),
    });
    (key, sources)
}

async fn next(app: &Arc<App>, key: &str) {
    let queue = app.engine_ask(|e| e.playback.queue().clone()).await.unwrap_or_default();
    let mut states = states().lock().unwrap();
    let Some(state) = states.get_mut(key) else {
        return;
    };
    let store = &app.opinions;
    let first = if state.source == Source::Queue {
        queue.current().map(Item::song)
    } else {
        None
    };
    let pool = match state.source {
        Source::Album | Source::Artist => store.pool(app, state.source, &state.songs),
        Source::Queue => {
            let mut songs = queue.up_next();
            songs.extend(queue.earlier());
            songs.truncate(500);
            store.pool(app, Source::Queue, &songs)
        }
        Source::Close | Source::Played => store.pool(app, state.source, &[]),
    };
    state.pair = store.next_pair(app, &pool, first.as_ref());
}

fn with_query(route: &Route, set: &[(&str, Option<&str>)]) -> String {
    let mut query: Vec<(String, String)> = route.query_pairs();
    for (key, value) in set {
        query.retain(|(k, _)| k != key);
        if let Some(value) = value {
            query.push((key.to_string(), value.to_string()));
        }
    }
    let parts: Vec<&str> = route.parts().iter().map(String::as_str).collect();
    let pairs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Route::of(&parts, &pairs).text()
}

pub async fn page(app: &Arc<App>, route: &Route) -> Value {
    let (key, sources) = ensure(app, route).await;
    if let Some(source) = route.query("source").and_then(Source::from_raw) {
        let mut states = states().lock().unwrap();
        if let Some(state) = states.get_mut(&key)
            && state.source != source
        {
            state.source = source;
            state.pair = None;
        }
    }
    app.engine_send(|e| e.playback.is_comparing = true);
    let (source, songs) = {
        let states = states().lock().unwrap();
        let state = states.get(&key).unwrap();
        (state.source, state.songs.clone())
    };
    let mut title = "Rank Songs".to_string();
    if route.query("album").is_some()
        && let Some(name) = songs.first().and_then(|s| s.album.clone())
    {
        title = name;
    }
    if route.query("artist").is_some()
        && let Some(artist) = songs.first().and_then(|s| s.artist.clone())
    {
        title = artist;
    }
    if route.query("queue").is_some() {
        title = "Rank Against the Queue".into();
    }
    let mut page = json!({ "route": route.text(), "title": title, "actions": [], "sections": [] });
    let mut actions: Vec<Value> = sources
        .iter()
        .map(|s| {
            let mut a = action(
                &format!("From {}", s.title()),
                "open",
                json!({ "route": with_query(route, &[("source", Some(s.raw())), ("tab", None)]) }),
            );
            a["checked"] = json!(*s == source);
            a
        })
        .collect();
    let ranking_route = with_query(route, &[("tab", Some("ranking"))]);
    let picking_route = with_query(route, &[("tab", None)]);
    let store = &app.opinions;
    let built = store.built();

    if route.query("tab") == Some("ranking") {
        actions.insert(0, action("Pick", "open", json!({ "route": picking_route })));
        let all = store.ranked();
        let here: Option<HashSet<opinions::Subject>> = if songs.is_empty() {
            None
        } else {
            Some(songs.iter().map(|s| Item::song(s).subject()).collect())
        };
        let shown: Vec<&(Item, opinions::Entry)> = all
            .iter()
            .filter(|(item, _)| here.as_ref().is_none_or(|h| h.contains(&item.subject())))
            .collect();
        let list = format!("rank/{key}/ranking");
        crate::local_play::remember(shown.iter().map(|(item, _)| item.as_song()).collect(), &list);
        let rows: Vec<Value> = shown
            .iter()
            .enumerate()
            .map(|(index, (item, entry))| json!({
                "title": format!("{}  {}", entry.rank.unwrap_or(index + 1), item.title),
                "subtitle": item.artist,
                "detail": format!("{} · {} of {}", entry.score.map(opinions::text).unwrap_or_default(), wins(entry.wins), entry.games),
                "art": item.cover_art,
                "do": action("Play", "playList", json!({ "list": list, "index": index, "only": true })),
                "item": { "kind": "song", "id": item.id, "title": item.title, "artist": item.artist, "albumID": item.album_id },
                "list": list, "index": index,
            }))
            .collect();
        let mut sections = vec![json!({ "title": "Ranking", "rows": rows,
            "footer": format!("A song is placed after {PLACED_AT} picks. Its score here is where its picks put it; one you gave it yourself comes first everywhere else.") })];
        let unplaced: Vec<Song> = songs
            .iter()
            .filter(|s| built.ranking.score(&Item::song(s).subject()).is_none())
            .cloned()
            .collect();
        if !unplaced.is_empty() {
            let list = format!("rank/{key}/unplaced");
            crate::local_play::remember(unplaced.clone(), &list);
            let rows: Vec<Value> = unplaced
                .iter()
                .enumerate()
                .map(|(index, song)| {
                    let games = built.ranking.games(&Item::song(song).subject());
                    json!({
                        "title": song.title, "subtitle": song.artist, "detail": format!("{games} of {PLACED_AT}"),
                        "art": song.cover_art,
                        "do": action("Play", "playList", json!({ "list": list, "index": index })),
                        "item": crate::local_more::song_item(song), "list": list, "index": index,
                    })
                })
                .collect();
            sections.push(json!({ "title": "Not Placed Yet", "rows": rows }));
        }
        if shown.is_empty() {
            page["empty"] = json!(format!(
                "No Ranking Yet. Songs are placed once they have been picked {PLACED_AT} times."
            ));
        }
        page["sections"] = json!(sections);
        page["actions"] = json!(actions);
        return page;
    }

    actions.insert(0, action("Ranking", "open", json!({ "route": ranking_route })));
    let needs = states().lock().unwrap().get(&key).is_some_and(|s| s.pair.is_none());
    if needs {
        next(app, &key).await;
    }
    let pair = states().lock().unwrap().get(&key).and_then(|s| s.pair.clone());
    let Some((a, b)) = pair else {
        page["empty"] = json!(match source {
            Source::Queue => "Nothing to Compare. Put some songs in the queue first.",
            Source::Close =>
                "Nothing to Compare. Songs with a score show up here: rate a few, or pick from the most played.",
            Source::Album | Source::Artist => "Nothing to Compare. Not enough songs here to compare.",
            Source::Played => "Nothing to Compare. Songs show up here once you have played them a few times.",
        });
        page["actions"] = json!(actions);
        return page;
    };
    let playing = app
        .engine()
        .and_then(|e| e.snapshot().current)
        .map(|s| Item::song(&s).subject());
    let card = |item: &Item, side: &str| -> Value {
        let entry = built.ranking.entry(&item.subject());
        let score = store.score_of(app, item, 0);
        let mut detail = Vec::new();
        if let Some(score) = &score {
            detail.push(score.text());
        }
        if let Some(entry) = entry.filter(|e| e.games > 0) {
            detail.push(format!("{} of {}", wins(entry.wins), entry.games));
        }
        json!({
            "title": item.title, "subtitle": item.artist, "detail": detail.join(" · "), "art": item.cover_art,
            "do": action("This One", "pick", json!({ "scope": key, "result": side })),
            "item": { "kind": "song", "id": item.id, "title": item.title, "artist": item.artist, "albumID": item.album_id, "art": item.cover_art },
            "marks": if playing.as_ref() == Some(&item.subject()) { json!(["playing"]) } else { Value::Null },
        })
    };
    page["sections"] = json!([{ "title": "Which is better?", "style": "shelf", "rows": [card(&a, "a"), card(&b, "b")], "actions": [
        action("Hear the First", "hear", json!({ "scope": key, "side": "a" })),
        action("Hear the Second", "hear", json!({ "scope": key, "side": "b" })),
        action("Thirty Seconds On", "transport", json!({ "what": "skip", "value": 30 })),
        action("About the Same", "pick", json!({ "scope": key, "result": "tie" })),
        action("Can't Say", "pick", json!({ "scope": key, "result": "skip" })),
        action("Undo the Last Pick", "unpick", json!({ "scope": key })),
    ]}]);
    let picks = built.ledger.picks.iter().filter(|p| p.result != Outcome::Skip).count();
    page["subtitle"] = json!(format!(
        "{picks} picks · {} songs placed · from {}",
        built.ranking.order.len(),
        source.title().to_lowercase()
    ));
    page["actions"] = json!(actions);
    page
}

fn outcome(raw: &str) -> Option<Outcome> {
    match raw {
        "a" => Some(Outcome::A),
        "b" => Some(Outcome::B),
        "tie" => Some(Outcome::Tie),
        "skip" => Some(Outcome::Skip),
        _ => None,
    }
}

pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    match name {
        "pick" | "unpick" | "hear" => {}
        "rankDone" => {
            app.engine_send(|e| e.playback.is_comparing = false);
            return Some(json!({ "ok": true }));
        }
        _ => return None,
    }
    let Some(key) = ask["scope"].as_str().map(str::to_string) else {
        return Some(failed("Open Rank Songs again"));
    };
    if !states().lock().unwrap().contains_key(&key) {
        return Some(failed("Open Rank Songs again"));
    }
    Some(match name {
        "pick" => {
            let (pair, source) = {
                let states = states().lock().unwrap();
                let state = states.get(&key).unwrap();
                (state.pair.clone(), state.source)
            };
            let (Some((a, b)), Some(result)) = (pair, ask["result"].as_str().and_then(outcome)) else {
                return Some(failed("No pair to pick from"));
            };
            let id = crate::opinion_store::OpinionStore::pick(app, &a, &b, result, source);
            if let Some(state) = states().lock().unwrap().get_mut(&key) {
                state.made.push((id, (a, b)));
            }
            next(app, &key).await;
            json!({ "ok": true })
        }
        "unpick" => {
            let last = states().lock().unwrap().get_mut(&key).and_then(|s| s.made.pop());
            let Some((id, pair)) = last else {
                return Some(failed("Nothing to undo"));
            };
            crate::opinion_store::OpinionStore::unpick(app, &id);
            if let Some(state) = states().lock().unwrap().get_mut(&key) {
                state.pair = Some(pair);
            }
            done("Undid the last pick")
        }
        _ => {
            let pair = states().lock().unwrap().get(&key).and_then(|s| s.pair.clone());
            let Some((a, b)) = pair else {
                return Some(failed("No pair"));
            };
            let song = if ask["side"].as_str() == Some("b") {
                b.as_song()
            } else {
                a.as_song()
            };
            // Heard to judge it: pauses it if playing, else plays it now.
            app.engine_send(move |e| {
                let p = &mut e.playback;
                p.is_comparing = true;
                if p.current_song.as_ref().is_some_and(|c| c.id == song.id) {
                    p.toggle_play_pause();
                } else if p.queue().tracks.is_empty() {
                    p.play_songs(vec![song], 0, "Compare", false, 0.0, None);
                } else {
                    p.play_next(vec![song]);
                    p.next();
                }
            });
            json!({ "ok": true })
        }
    })
}
