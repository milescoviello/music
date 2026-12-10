//! The commands: every page of the app (`mcli open ROUTE`, and a name for each), every
//! action (`mcli do`, `mcli act ROUTE N`), and the everyday presses by name. Each prints a
//! readable view, or the engine's JSON with `--json`.

use crate::engine::{route, Engine, Failure, Result};
use crate::text;
use serde_json::{json, Value};
use std::io::IsTerminal;

pub struct Out {
    pub json: bool,
    pub width: usize,
}

impl Out {
    pub fn show(&self, value: &Value) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
        } else if value.get("sections").is_some() {
            print_page(value, self.width);
        } else if let Some(message) = value.get("message").and_then(Value::as_str) {
            println!("{message}");
            if let Some(made) = value.get("value").and_then(Value::as_str) {
                println!("{made}");
            }
        } else if value.get("ok").is_some() {
            if value["ok"].as_bool() != Some(true) {
                println!("Couldn't do that");
            }
        } else {
            println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
        }
    }
}

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Every row on a page, in order, as `act` numbers them.
pub fn rows(page: &Value) -> Vec<Value> {
    page["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|section| section["rows"].as_array().cloned().unwrap_or_default())
        .collect()
}

pub fn print_page(page: &Value, width: usize) {
    let width = width.clamp(40, 160);
    let title = s(page, "title");
    println!("{title}");
    let subtitle = s(page, "subtitle");
    if !subtitle.is_empty() {
        println!("{}", text::fit(&subtitle, width));
    }
    let banner = s(page, "banner");
    if !banner.is_empty() {
        println!("[{banner}]");
    }
    let actions: Vec<String> = page["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| s(a, "label"))
        .collect();
    if !actions.is_empty() {
        println!("{}", text::fit(&format!("Actions: {}", actions.join(" · ")), width));
    }
    let mut number = 0;
    for section in page["sections"].as_array().into_iter().flatten() {
        println!();
        let heading = s(section, "title");
        if !heading.is_empty() {
            println!("{heading}");
        }
        let style = s(section, "style");
        let body = s(section, "text");
        if !body.is_empty() {
            for line in text::wrap(&body, width) {
                println!("  {line}");
            }
        }
        for row in section["rows"].as_array().into_iter().flatten() {
            number += 1;
            let mut detail = s(row, "detail");
            if let Some(setting) = row.get("setting").filter(|v| !v.is_null()) {
                detail = setting_text(setting);
            }
            if style == "lyrics" {
                if let Some(time) = row["time"].as_f64() {
                    detail = text::clock(time);
                }
            }
            let mut title = s(row, "title");
            if let Some(marks) = row["marks"].as_array() {
                if marks.iter().any(|m| m == "playing") {
                    title = format!("▶ {title}");
                }
                if marks.iter().any(|m| m == "favourite") {
                    title = format!("{title} ♥");
                }
            }
            let subtitle = s(row, "subtitle");
            let left = if subtitle.is_empty() {
                title
            } else {
                format!("{title} — {subtitle}")
            };
            if style == "bars" {
                let share = row["value"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
                let bar = "█".repeat((share * 30.0).round() as usize);
                println!(
                    "  {:>4}  {}  {}  {}",
                    number,
                    text::pad(&left, 18),
                    text::pad(&bar, 30),
                    detail
                );
                continue;
            }
            let room = width.saturating_sub(8 + text::width(&detail) + 2);
            println!("  {:>4}  {}  {}", number, text::pad(&left, room), detail);
            if let Some(lines) = row["lines"].as_array() {
                for line in lines.iter().filter_map(Value::as_str) {
                    println!("        {}", text::fit(line, width - 8));
                }
            }
        }
        let footer = s(section, "footer");
        if !footer.is_empty() {
            for line in text::wrap(&footer, width - 2) {
                println!("  {line}");
            }
        }
        let more = s(section, "more");
        if !more.is_empty() {
            println!("  More: mcli open {more}");
        }
    }
    let empty = s(page, "empty");
    if !empty.is_empty() {
        println!();
        println!("{empty}");
    }
}

pub fn setting_text(setting: &Value) -> String {
    let value = &setting["value"];
    match s(setting, "type").as_str() {
        "toggle" => {
            if value.as_bool() == Some(true) {
                "On".into()
            } else {
                "Off".into()
            }
        }
        "choice" => setting["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["value"] == *value)
            .map(|c| s(c, "label"))
            .unwrap_or_default(),
        "secret" => {
            if value.as_str().map(|v| !v.is_empty()).unwrap_or(false) {
                "••••".into()
            } else {
                String::new()
            }
        }
        _ => match value {
            Value::Null => "—".into(),
            Value::Number(n) => {
                let v = n.as_f64().unwrap_or(0.0);
                if v.fract() == 0.0 {
                    format!("{v:.0}")
                } else {
                    format!("{v:.1}")
                }
            }
            Value::String(t) => t.clone(),
            other => other.to_string(),
        },
    }
}

const HELP: &str = "mcli — the Music app in a terminal. One engine, two faces: the window and this.

  mcli                     the full-screen app (also: mcli tui)
  mcli now                 what is playing
  mcli play [WORDS]        play a search's first song, or resume
       --album/--artist/--playlist NAME, --shuffle
  mcli pause | resume | toggle | next | prev
  mcli seek 1:23 | +10 | -10      mcli volume 40 | +5 | -5
  mcli speed 1.5   mcli shuffle [on|off]   mcli repeat [off|all|one]
  mcli queue [add WORDS [--next|--up-next] | remove N | move N M | jump N | clear | save NAME]
  mcli search WORDS        mcli lyrics [--follow]
  mcli home | library | albums | artists | playlists | genres | favourites | tracks
       | folders | downloads | mixes | stations | stats | charts | history | scores
       | requests | soulseek | devices | settings [PAGE] | recap [YEAR] | day DATE
  mcli album NAME | artist NAME | playlist NAME | genre NAME | mix N
  mcli open ROUTE          any page by its route (album/<id>, albums?sort=newest, ...)
  mcli act ROUTE N [ACTION]  row N of a page: Enter on it, or one of its menu's actions
  mcli menu ROUTE N        what row N's menu offers
  mcli do ACTION [k=v ...] an action by name, as pages give them
  mcli like | unlike       the song playing     mcli rate 8.7 [--album|--artist]
  mcli note TEXT           mcli radio [WORDS]   mcli sleep 30|track|album|off
  mcli dj NAME|off         mcli rank [a|b|tie|skip|undo]
  mcli playon NAME [--move]  mcli here [--move]
  mcli set KEY VALUE       a setting (keys: mcli settings PAGE --json)
  mcli signin ADDRESS USER PASSWORD   mcli signout
  mcli events              the engine's live stream, one line each
  mcli window [ROUTE]      open the desktop window (on a page)
  mcli doctor              what works and what doesn't
  mcli quit                end a headless engine

  --json before or after any command prints the engine's JSON.";

pub fn help() {
    println!("{HELP}");
}

pub fn run(args: Vec<String>, json_out: bool) -> Result<()> {
    let out = Out {
        json: json_out,
        width: if std::io::stdout().is_terminal() {
            crate::term::size().0
        } else {
            100
        },
    };
    let command = args.first().map(String::as_str).unwrap_or("tui");
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    let words = |from: usize| -> String {
        rest.iter()
            .skip(from)
            .filter(|w| !w.starts_with("--"))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let flag = |name: &str| rest.iter().any(|w| w == name);
    let option = |name: &str| -> Option<String> {
        let index = rest.iter().position(|w| w == name)?;
        let values: Vec<String> = rest
            .iter()
            .skip(index + 1)
            .take_while(|w| !w.starts_with("--"))
            .cloned()
            .collect();
        (!values.is_empty()).then(|| values.join(" "))
    };

    match command {
        "help" | "-h" | "--help" => {
            help();
            return Ok(());
        }
        "version" | "--version" => {
            println!("mcli {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "doctor" => return doctor(&out),
        _ => {}
    }
    let engine = Engine::find_or_start()?;
    let page = |route: &str| -> Result<()> {
        out.show(&engine.page(route)?);
        Ok(())
    };
    let act = |action: Value| -> Result<()> {
        let done = engine.act(&action)?;
        if done["ok"].as_bool() == Some(false) {
            return Err(Failure(s(&done, "message")));
        }
        if let Some(open) = done.get("open").and_then(Value::as_str) {
            if out.json {
                out.show(&done);
            } else {
                if let Some(message) = done.get("message").and_then(Value::as_str) {
                    println!("{message}");
                }
                out.show(&engine.page(open)?);
            }
            return Ok(());
        }
        out.show(&done);
        Ok(())
    };
    let press = |action: Value| -> Result<()> {
        engine.command(action)?;
        Ok(())
    };

    match command {
        "tui" => crate::tui::run(engine),
        "now" => {
            let mut page = engine.page("now")?;
            if let Ok(now) = engine.get("/v1/now") {
                page["state"] = now["state"].clone();
            }
            if out.json {
                out.show(&page);
            } else {
                let state = &page["state"];
                if state["song"].is_null() {
                    println!("Nothing playing");
                } else {
                    let playing = state["isPlaying"].as_bool().unwrap_or(false);
                    println!("{} {}", if playing { "▶" } else { "⏸" }, s(&page, "title"));
                    println!("  {}", s(&page, "subtitle"));
                    println!(
                        "  {} / {}",
                        text::clock(state["elapsed"].as_f64().unwrap_or(0.0)),
                        text::clock(state["duration"].as_f64().unwrap_or(0.0))
                    );
                    for row in rows(&page) {
                        println!("  {}: {}", s(&row, "title"), s(&row, "detail"));
                    }
                }
            }
            Ok(())
        }
        "play" => {
            let shuffled = flag("--shuffle");
            if let Some(name) = option("--album") {
                let id = find(&engine, "album", &name)?;
                return act(json!({"do": "playAlbum", "album": id, "shuffled": shuffled}));
            }
            if let Some(name) = option("--artist") {
                let id = find(&engine, "artist", &name)?;
                let artist = engine.page(&format!("artist/{}", crate::engine::percent(&id)))?;
                let label = if shuffled { "Shuffle" } else { "Play" };
                let action = artist["actions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|a| s(a, "label") == label)
                    .cloned()
                    .ok_or_else(|| Failure("the artist has no songs to play".into()))?;
                return act(action);
            }
            if let Some(name) = option("--playlist") {
                let id = find(&engine, "playlist", &name)?;
                return act(json!({"do": "playPlaylist", "playlist": id, "shuffled": shuffled}));
            }
            let query = words(0);
            if query.is_empty() {
                return press(json!({"action": "play"}));
            }
            let results = engine.page(&route("search", &[("q", &query)]))?;
            let song = rows(&results)
                .into_iter()
                .find(|r| r["item"]["kind"] == "song")
                .ok_or_else(|| Failure(format!("nothing found for {query}")))?;
            act(song["do"].clone())
        }
        "pause" => press(json!({"action": "pause"})),
        "resume" => press(json!({"action": "play"})),
        "toggle" => press(json!({"action": "toggle"})),
        "next" => press(json!({"action": "next"})),
        "prev" | "previous" => press(json!({"action": "previous"})),
        "seek" => {
            let value = rest.first().ok_or_else(|| Failure("seek 1:23, +10 or -10".into()))?;
            if let Some(by) = value
                .strip_prefix('+')
                .or_else(|| value.strip_prefix('-').map(|_| value.as_str()))
            {
                let seconds: f64 = by.parse().map_err(|_| Failure("seek +10 or -10".into()))?;
                return press(json!({"action": "skip", "seconds": seconds}));
            }
            press(json!({"action": "seek", "seconds": parse_clock(value)?}))
        }
        "volume" => {
            let Some(value) = rest.first() else {
                let now = engine.get("/v1/now")?;
                println!("{}", (now["state"]["volume"].as_f64().unwrap_or(1.0) * 100.0).round());
                return Ok(());
            };
            let current = engine.get("/v1/now")?["state"]["volume"].as_f64().unwrap_or(1.0) * 100.0;
            let level = if value.starts_with('+') || value.starts_with('-') {
                current
                    + value
                        .parse::<f64>()
                        .map_err(|_| Failure("volume 40, +5 or -5".into()))?
            } else {
                value
                    .parse::<f64>()
                    .map_err(|_| Failure("volume 40, +5 or -5".into()))?
            };
            press(json!({"action": "volume", "value": (level / 100.0).clamp(0.0, 1.0)}))
        }
        "speed" => {
            let value: f64 = rest
                .first()
                .and_then(|v| v.trim_end_matches('x').parse().ok())
                .ok_or_else(|| Failure("speed 0.5 to 2".into()))?;
            act(json!({"do": "speed", "value": value}))
        }
        "shuffle" => match rest.first().map(String::as_str) {
            Some("on") => press(json!({"action": "shuffle", "shuffled": true})),
            Some("off") => press(json!({"action": "shuffle", "shuffled": false})),
            _ => act(json!({"do": "transport", "what": "shuffle"})),
        },
        "repeat" => match rest.first().map(String::as_str) {
            Some(mode @ ("off" | "all" | "one")) => press(json!({"action": "repeat", "repeatMode": mode})),
            _ => act(json!({"do": "transport", "what": "repeat"})),
        },
        "queue" => queue(&engine, &out, &rest, &act),
        "search" => page(&route("search", &[("q", &words(0))])),
        "lyrics" => {
            if flag("--follow") {
                return follow_lyrics(&engine);
            }
            page("lyrics")
        }
        "home" | "library" | "artists" | "playlists" | "genres" | "favourites" | "favorites" | "tracks" | "folders"
        | "downloads" | "mixes" | "stations" | "stats" | "history" | "scores" | "requests" | "soulseek" | "devices"
        | "queue-page" | "rank-page" => page(command),
        "albums" => page(&match option("--sort") {
            Some(sort) => route("albums", &[("sort", &sort)]),
            None => "albums".into(),
        }),
        "charts" => page(&route(
            "charts",
            &[("span", &option("--span").unwrap_or_else(|| "month".into()))],
        )),
        "recap" | "wrapped" => page(&format!(
            "recap/{}",
            rest.first().cloned().unwrap_or_else(|| current_year().to_string())
        )),
        "day" => page(&format!(
            "day/{}",
            rest.first().ok_or_else(|| Failure("day 2026-12-01".into()))?
        )),
        "settings" => page(&match rest.first() {
            Some(sub) if !sub.starts_with("--") => format!("settings/{sub}"),
            _ => "settings".into(),
        }),
        "album" | "artist" | "playlist" => {
            let id = find(&engine, command, &words(0))?;
            page(&format!("{command}/{}", crate::engine::percent(&id)))
        }
        "genre" => page(&format!("genre/{}", crate::engine::percent(&words(0)))),
        "mix" => {
            let mixes = engine.page("mixes")?;
            let n: usize = rest.first().and_then(|v| v.parse().ok()).unwrap_or(1);
            let row = rows(&mixes)
                .get(n.saturating_sub(1))
                .cloned()
                .ok_or_else(|| Failure("no such mix".into()))?;
            page(&s(&row, "open"))
        }
        "open" | "page" => page(rest.first().map(String::as_str).unwrap_or("home")),
        "act" => {
            let target = rest.first().ok_or_else(|| Failure("act ROUTE N [ACTION]".into()))?;
            let n: usize = rest
                .get(1)
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| Failure("act ROUTE N [ACTION]".into()))?;
            let shown = engine.page(target)?;
            let row = rows(&shown)
                .get(n.saturating_sub(1))
                .cloned()
                .ok_or_else(|| Failure(format!("{target} has no row {n}")))?;
            let label: String = rest.iter().skip(2).cloned().collect::<Vec<_>>().join(" ");
            if label.is_empty() {
                if let Some(open) = row.get("open").and_then(Value::as_str) {
                    return page(open);
                }
                if row["do"].is_object() {
                    return act(row["do"].clone());
                }
                return Err(Failure(
                    "that row does nothing on its own: name one of its menu's actions".into(),
                ));
            }
            let menu = engine.menu(&json!({"item": row["item"], "list": row["list"], "index": row["index"]}))?;
            let action = menu
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|s| s.as_array().cloned().unwrap_or_default())
                .find(|a| {
                    s(a, "label")
                        .trim_end_matches('…')
                        .eq_ignore_ascii_case(label.trim_end_matches('…'))
                })
                .ok_or_else(|| Failure(format!("row {n}'s menu has no {label}")))?;
            act(fill_asks(action, &rest[3.min(rest.len())..])?)
        }
        "menu" => {
            let target = rest.first().ok_or_else(|| Failure("menu ROUTE N".into()))?;
            let n: usize = rest
                .get(1)
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| Failure("menu ROUTE N".into()))?;
            let shown = engine.page(target)?;
            let row = rows(&shown)
                .get(n.saturating_sub(1))
                .cloned()
                .ok_or_else(|| Failure(format!("{target} has no row {n}")))?;
            let menu = engine.menu(&json!({"item": row["item"], "list": row["list"], "index": row["index"]}))?;
            if out.json {
                out.show(&menu);
            } else {
                for section in menu.as_array().into_iter().flatten() {
                    for action in section.as_array().into_iter().flatten() {
                        println!("  {}", s(action, "label"));
                    }
                    println!();
                }
            }
            Ok(())
        }
        "do" => {
            let name = rest
                .first()
                .ok_or_else(|| Failure("do ACTION [key=value ...]".into()))?;
            let mut action = json!({"do": name});
            for pair in rest.iter().skip(1) {
                if let Some((key, value)) = pair.split_once('=') {
                    action[key] = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_string()));
                }
            }
            act(action)
        }
        "like" | "unlike" | "favourite" | "unfavourite" => {
            let now = engine.page("now")?;
            let id = now["item"]["id"]
                .as_str()
                .ok_or_else(|| Failure("nothing playing".into()))?
                .to_string();
            let on = command == "like" || command == "favourite";
            act(json!({"do": "favourite", "kind": "song", "id": id, "on": on}))
        }
        "rate" | "score" => {
            let value = rest
                .first()
                .ok_or_else(|| Failure("rate 0 to 10 (or rate none)".into()))?;
            let (kind, id) = current_subject(&engine, flag("--album"), flag("--artist"))?;
            let score = if value == "none" || value == "off" {
                Value::Null
            } else {
                json!(value.parse::<f64>().map_err(|_| Failure("rate 0 to 10".into()))?)
            };
            act(json!({"do": "setScore", "kind": kind, "id": id, "value": score}))
        }
        "note" => {
            let (kind, id) = current_subject(&engine, flag("--album"), flag("--artist"))?;
            act(json!({"do": "setNote", "kind": kind, "id": id, "text": words(0)}))
        }
        "radio" => {
            let query = words(0);
            if query.is_empty() {
                let now = engine.page("now")?;
                let id = now["item"]["id"]
                    .as_str()
                    .ok_or_else(|| Failure("nothing playing: radio WORDS".into()))?
                    .to_string();
                return act(json!({"do": "radio", "song": id}));
            }
            let results = engine.page(&route("search", &[("q", &query)]))?;
            let found = rows(&results);
            if let Some(artist) = found
                .iter()
                .find(|r| r["item"]["kind"] == "artist" && s(r, "title").eq_ignore_ascii_case(&query))
            {
                return act(json!({"do": "artistRadio", "artist": artist["item"]["id"], "name": artist["title"]}));
            }
            let song = found
                .into_iter()
                .find(|r| r["item"]["kind"] == "song")
                .ok_or_else(|| Failure(format!("nothing found for {query}")))?;
            act(json!({"do": "radio", "song": song["item"]["id"]}))
        }
        "sleep" => {
            let value = rest.first().cloned().unwrap_or_else(|| "off".into());
            let parsed: Value = value.parse::<i64>().map(|m| json!(m)).unwrap_or(json!(value));
            act(json!({"do": "sleep", "value": parsed}))
        }
        "dj" => act(json!({"do": "guestDJ", "value": rest.first().cloned().unwrap_or_else(|| "off".into())})),
        "rank" => {
            let Some(choice) = rest.first() else {
                return page("rank");
            };
            let pairs = engine.page("rank")?;
            let scope = pairs["sections"][0]["actions"][0]["scope"].clone();
            let action = match choice.as_str() {
                "a" | "1" | "first" => json!({"do": "pick", "result": "a", "scope": scope}),
                "b" | "2" | "second" => json!({"do": "pick", "result": "b", "scope": scope}),
                "tie" | "same" => json!({"do": "pick", "result": "tie", "scope": scope}),
                "skip" => json!({"do": "pick", "result": "skip", "scope": scope}),
                "undo" => json!({"do": "unpick", "scope": scope}),
                _ => return Err(Failure("rank a|b|tie|skip|undo".into())),
            };
            engine.act(&action)?;
            page("rank")
        }
        "playon" => {
            let name = words(0).to_lowercase();
            let devices = engine.page("devices")?;
            let row = rows(&devices)
                .into_iter()
                .find(|r| s(r, "title").to_lowercase().contains(&name) && r["item"]["id"] != "here")
                .ok_or_else(|| Failure(format!("no device called {name}")))?;
            act(json!({"do": "playOn", "device": row["item"]["id"], "value": flag("--move")}))
        }
        "here" => act(json!({"do": "playHere", "value": flag("--move") || !flag("--separately")})),
        "set" => {
            let key = rest.first().ok_or_else(|| Failure("set KEY VALUE".into()))?;
            let value = rest.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
            let parsed = match value.as_str() {
                "on" | "true" | "yes" => json!(true),
                "off" | "false" | "no" => json!(false),
                _ => serde_json::from_str(&value).unwrap_or(json!(value)),
            };
            act(json!({"do": "set", "key": key, "value": parsed}))
        }
        "signin" => {
            if rest.len() < 3 {
                return Err(Failure("signin ADDRESS USER PASSWORD".into()));
            }
            act(json!({"do": "signIn", "server": rest[0], "user": rest[1], "password": rest[2..].join(" ")}))
        }
        "signout" => act(json!({"do": "signOut"})),
        "window" => act(json!({"do": "window", "route": rest.first()})),
        "quit" => press(json!({"action": "quit"})),
        "events" => {
            let only: Vec<String> = option("--type")
                .map(|t| t.split(',').map(String::from).collect())
                .unwrap_or_default();
            engine.follow("/v1/events", |name, data| {
                if only.is_empty() || only.iter().any(|t| t == name) {
                    if out.json {
                        println!("{}", json!({"event": name, "data": data}));
                    } else {
                        println!("{name} {}", summary(name, &data));
                    }
                }
                true
            })
        }
        other => Err(Failure(format!("no command {other}: mcli help"))),
    }
}

/// The first album, artist or playlist matching a name, by id.
fn find(engine: &Engine, kind: &str, name: &str) -> Result<String> {
    if name.is_empty() {
        return Err(Failure(format!("which {kind}?")));
    }
    let candidates = if kind == "playlist" {
        rows(&engine.page("playlists")?)
    } else {
        rows(&engine.page(&route("search", &[("q", name)]))?)
    };
    let lower = name.to_lowercase();
    let of_kind: Vec<Value> = candidates.into_iter().filter(|r| r["item"]["kind"] == kind).collect();
    let exact = of_kind.iter().find(|r| s(r, "title").to_lowercase() == lower);
    let close = of_kind.iter().find(|r| s(r, "title").to_lowercase().contains(&lower));
    exact
        .or(close)
        .or(of_kind.first())
        .and_then(|r| r["item"]["id"].as_str().map(String::from))
        .ok_or_else(|| Failure(format!("no {kind} called {name}")))
}

fn current_subject(engine: &Engine, album: bool, artist: bool) -> Result<(String, String)> {
    let now = engine.page("now")?;
    let item = &now["item"];
    if item.is_null() {
        return Err(Failure("nothing playing".into()));
    }
    if album {
        return Ok((
            "album".into(),
            item["albumID"]
                .as_str()
                .ok_or_else(|| Failure("no album".into()))?
                .to_string(),
        ));
    }
    if artist {
        return Ok((
            "artist".into(),
            item["artistID"]
                .as_str()
                .ok_or_else(|| Failure("no artist".into()))?
                .to_string(),
        ));
    }
    Ok(("song".into(), item["id"].as_str().unwrap_or_default().to_string()))
}

/// An action that asks for something, given it from the command line.
fn fill_asks(mut action: Value, given: &[String]) -> Result<Value> {
    let ask = s(&action, "ask");
    let text = given.join(" ");
    match ask.as_str() {
        "" | "confirm" => {}
        "choice" => {
            let choice = action["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|c| s(c, "label").eq_ignore_ascii_case(&text))
                .cloned()
                .ok_or_else(|| {
                    Failure(format!(
                        "choose one of: {}",
                        action["choices"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|c| s(c, "label"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                })?;
            action["value"] = choice["value"].clone();
        }
        _ => {
            if text.is_empty() {
                return Err(Failure(format!(
                    "{} needs: {}",
                    s(&action, "label"),
                    s(&action, "prompt")
                )));
            }
            action["text"] = json!(text);
            if let Ok(number) = text.parse::<f64>() {
                action["value"] = json!(number);
            }
        }
    }
    Ok(action)
}

fn queue(engine: &Engine, out: &Out, rest: &[String], act: &dyn Fn(Value) -> Result<()>) -> Result<()> {
    let number = |at: usize| -> Result<i64> {
        rest.get(at)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Failure("which row? (mcli queue)".into()))
    };
    // Rows as `mcli queue` numbers them, to the queue's own order indices.
    let order = |n: i64| -> Result<Value> {
        let page = engine.page("queue")?;
        let row = rows(&page)
            .get((n - 1).max(0) as usize)
            .cloned()
            .ok_or_else(|| Failure(format!("no row {n}")))?;
        Ok(row["index"].clone())
    };
    match rest.first().map(String::as_str) {
        None | Some("list") => {
            out.show(&engine.page("queue")?);
            Ok(())
        }
        Some("add") => {
            let next = rest.iter().any(|w| w == "--next");
            let up_next = rest.iter().any(|w| w == "--up-next");
            let query: String = rest
                .iter()
                .skip(1)
                .filter(|w| !w.starts_with("--"))
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            let results = engine.page(&route("search", &[("q", &query)]))?;
            let song = rows(&results)
                .into_iter()
                .find(|r| r["item"]["kind"] == "song")
                .ok_or_else(|| Failure(format!("nothing found for {query}")))?;
            let name = if next {
                "playNext"
            } else if up_next {
                "addToUpNext"
            } else {
                "append"
            };
            act(json!({"do": name, "songs": [song["item"]["id"]]}))
        }
        Some("remove") => act(json!({"do": "queueRemove", "index": order(number(1)?)?})),
        Some("jump") => act(json!({"do": "queueJump", "index": order(number(1)?)?})),
        Some("move") => {
            let from = order(number(1)?)?;
            let to = order(number(2)?)?;
            let (f, t) = (from.as_i64().unwrap_or(0), to.as_i64().unwrap_or(0));
            act(json!({"do": "queueMove", "from": f, "to": if t > f { t + 1 } else { t }}))
        }
        Some("clear") => act(json!({"do": "clearQueue"})),
        Some("save") => {
            act(json!({"do": "saveQueue", "text": rest.iter().skip(1).cloned().collect::<Vec<_>>().join(" ")}))
        }
        Some(other) => Err(Failure(format!("queue {other}? add, remove, move, jump, clear, save"))),
    }
}

fn follow_lyrics(engine: &Engine) -> Result<()> {
    let page = engine.page("lyrics")?;
    let lines: Vec<(f64, String)> = rows(&page)
        .iter()
        .filter_map(|r| Some((r["time"].as_f64()?, s(r, "title"))))
        .collect();
    if lines.is_empty() {
        crate::cli::print_page(&page, 100);
        return Ok(());
    }
    let mut shown: Option<usize> = None;
    let started = std::time::Instant::now();
    let now = engine.get("/v1/now")?;
    let mut elapsed = now["state"]["elapsed"].as_f64().unwrap_or(0.0);
    let mut playing = now["state"]["isPlaying"].as_bool().unwrap_or(false);
    let mut base = started.elapsed().as_secs_f64();
    let song = now["state"]["song"]["id"].clone();
    let (sender, receiver) = std::sync::mpsc::channel::<Value>();
    let follower = engine.clone();
    std::thread::spawn(move || {
        let _ = follower.follow("/v1/events", |name, data| name != "state" || sender.send(data).is_ok());
    });
    loop {
        while let Ok(state) = receiver.try_recv() {
            if state["song"]["id"] != song {
                return Ok(());
            }
            elapsed = state["elapsed"].as_f64().unwrap_or(elapsed);
            playing = state["isPlaying"].as_bool().unwrap_or(playing);
            base = started.elapsed().as_secs_f64();
        }
        let at = elapsed
            + if playing {
                started.elapsed().as_secs_f64() - base
            } else {
                0.0
            };
        let current = lines.iter().rposition(|(time, _)| *time <= at);
        if current != shown {
            if let Some(index) = current {
                println!("{}", lines[index].1);
            }
            shown = current;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn summary(name: &str, data: &Value) -> String {
    match name {
        "state" => format!(
            "{} {} {}/{}",
            if data["isPlaying"].as_bool() == Some(true) {
                "playing"
            } else {
                "paused"
            },
            s(&data["song"], "title"),
            text::clock(data["elapsed"].as_f64().unwrap_or(0.0)),
            text::clock(data["duration"].as_f64().unwrap_or(0.0))
        ),
        "queue" => format!("{} songs from {}", data["count"], s(data, "source")),
        "hello" => s(data, "name"),
        "changed" => data["topics"].to_string(),
        _ => data.to_string(),
    }
}

fn parse_clock(text: &str) -> Result<f64> {
    let mut total = 0.0;
    for part in text.split(':') {
        total = total * 60.0 + part.parse::<f64>().map_err(|_| Failure("seek 1:23".into()))?;
    }
    Ok(total)
}

fn current_year() -> i64 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    1970 + (seconds as f64 / 31_556_952.0) as i64
}

fn doctor(out: &Out) -> Result<()> {
    let mut checks: Vec<(String, bool, String)> = Vec::new();
    let file = crate::engine::engine_file();
    checks.push((
        "engine.json".into(),
        file.as_ref().map(|f| f.exists()).unwrap_or(false),
        file.map(|f| f.display().to_string())
            .unwrap_or_else(|| "no XDG_RUNTIME_DIR".into()),
    ));
    match Engine::running() {
        Some(engine) => {
            checks.push((
                "engine".into(),
                true,
                format!(
                    "pid {}, port {}{}",
                    engine.pid,
                    engine.port,
                    if engine.headless { ", headless" } else { "" }
                ),
            ));
            match engine.get("/v1/info") {
                Ok(info) => checks.push(("control server".into(), true, s(&info, "name"))),
                Err(e) => checks.push(("control server".into(), false, e.to_string())),
            }
            match engine.page("settings") {
                Ok(page) => {
                    let server = rows(&page)
                        .iter()
                        .find(|r| s(r, "title") == "Status")
                        .map(|r| s(r, "detail"))
                        .unwrap_or_else(|| "signed out".into());
                    checks.push(("local API".into(), true, "pages and actions".into()));
                    checks.push(("music server".into(), server == "Connected", server));
                }
                Err(e) => checks.push(("local API".into(), false, e.to_string())),
            }
        }
        None => checks.push((
            "engine".into(),
            false,
            "not running: mcli starts `sonic --headless` when needed".into(),
        )),
    }
    if out.json {
        println!(
            "{}",
            json!(checks
                .iter()
                .map(|(n, ok, d)| json!({"check": n, "ok": ok, "detail": d}))
                .collect::<Vec<_>>())
        );
    } else {
        for (name, ok, detail) in &checks {
            println!("{} {:<16} {}", if *ok { "ok  " } else { "FAIL" }, name, detail);
        }
    }
    if checks.iter().all(|(_, ok, _)| *ok) {
        Ok(())
    } else {
        Err(Failure("not everything works: see above".into()))
    }
}
