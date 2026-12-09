//! The lyrics of the song playing, for the terminal: the window's lyrics pane's own
//! sources (kept lyrics, then the server's), its romanization and its translation from the
//! sonic service, each line with its start so the terminal can follow the song; and Fix
//! Lyrics, with the same `LyricsTiming` the window edits with. (Swift: `LocalLyrics`.)

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

use music_core::lyrics::{self, LyricsTiming};
use music_core::models::{Song, StructuredLyrics};

use crate::app::App;
use crate::local::{action, action_asked, done, failed};
use crate::lyrics_service::{FoundLyrics, LyricsService, Translation};

#[derive(Clone)]
struct Shown {
    song_id: String,
    kept_id: String,
    lyrics: Option<StructuredLyrics>,
    unanswered: bool,
    romanized: Option<Vec<Option<String>>>,
    translations: Option<Vec<Option<String>>>,
    notes: Option<Vec<Option<String>>>,
    note: Option<String>,
    timing: Option<LyricsTiming>,
    missing: Option<String>,
    /// Bumped by each new load, so a late answer for an old one is dropped.
    generation: u64,
}

fn shown() -> &'static Mutex<Option<Shown>> {
    static SHOWN: OnceLock<Mutex<Option<Shown>>> = OnceLock::new();
    SHOWN.get_or_init(Default::default)
}

fn update(generation: u64, f: impl FnOnce(&mut Shown)) {
    let mut kept = shown().lock().unwrap();
    if let Some(state) = kept.as_mut().filter(|s| s.generation == generation) {
        f(state);
    }
    drop(kept);
    crate::local::changed("lyrics");
}

fn stamp(milliseconds: i64) -> String {
    let ms = milliseconds.max(0);
    format!("{}:{:02}.{}", ms / 60_000, ms / 1000 % 60, ms / 100 % 10)
}

fn current_song(app: &App) -> Option<Song> {
    app.engine().and_then(|e| e.snapshot().current)
}

async fn load(app: &Arc<App>, song: &Song) -> Shown {
    if let Some(state) = shown().lock().unwrap().as_ref().filter(|s| s.song_id == song.id) {
        return state.clone();
    }
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let generation = GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let fetched = app.lyrics.fetch(app, song).await;
    let lyrics = lyrics::shown(&fetched.sets, lyrics::preferred_language().as_deref());
    let state = Shown {
        song_id: song.id.clone(),
        kept_id: fetched.kept_id.clone(),
        lyrics: lyrics.clone(),
        unanswered: fetched.unanswered,
        romanized: None,
        translations: None,
        notes: None,
        note: None,
        timing: None,
        missing: None,
        generation,
    };
    *shown().lock().unwrap() = Some(state.clone());
    if let Some(lyrics) = lyrics.filter(|l| !l.lines().is_empty()) {
        decorate(app, generation, &fetched.kept_id, lyrics);
    }
    state
}

/// Romanization at once, the translation in the background, as the pane does it.
fn decorate(app: &Arc<App>, generation: u64, kept_id: &str, lyrics: StructuredLyrics) {
    let app = app.clone();
    let kept_id = kept_id.to_string();
    let runtime = app.runtime.handle().clone();
    runtime.spawn(async move {
        let text: Vec<String> = lyrics.lines().iter().map(|l| l.value.clone()).collect();
        let language = lyrics::language::detect(&text, lyrics.lang.as_deref());
        let place = LyricsService::place_for(&app, &kept_id);
        let romanized = LyricsService::romanize(&app, &text, language.as_deref(), &kept_id, place).await;
        update(generation, |s| s.romanized = Some(romanized));
        let wanted = lyrics::language::lines_to_translate(&text);
        if lyrics::language::is_english(language.as_deref()) || wanted.is_empty() {
            return;
        }
        if let Some(kept) = app.lyrics.kept_translation(&app, &kept_id, &text) {
            update(generation, |s| {
                s.translations = Some(kept.translations.clone());
                s.notes = Some(kept.notes.clone());
            });
            return;
        }
        if app.is_server_silent() {
            update(generation, |s| {
                s.note = Some("Translations come from the music server, which isn't answering.".into())
            });
            return;
        }
        update(generation, |s| s.note = Some("Translating…".into()));
        let source: Vec<String> = wanted.iter().map(|i| text[*i].clone()).collect();
        let keep = app.downloads_center.is_downloaded_id(&app, &kept_id);
        for _ in 0..75 {
            let answer = LyricsService::translate(
                &app,
                &source,
                language.as_deref().unwrap_or(""),
                Some(&kept_id),
                Duration::from_secs(20),
                false,
            )
            .await;
            match answer {
                Ok(Translation::Done(answer)) => {
                    let (lines, notes) = lyrics::placed(&answer.lines, &answer.notes, &wanted, &text);
                    app.lyrics.save_translation(
                        &app,
                        &lines,
                        Some(&notes),
                        answer.engine.as_deref(),
                        &text,
                        &kept_id,
                        keep,
                    );
                    update(generation, |s| {
                        s.translations = Some(lines.clone());
                        s.notes = Some(notes.clone());
                        s.note = None;
                    });
                    return;
                }
                Ok(Translation::Translating) => tokio::time::sleep(Duration::from_secs(4)).await,
                Ok(Translation::Failed(why)) => {
                    update(generation, |s| s.note = Some(why));
                    return;
                }
                Err(_) => {
                    update(generation, |s| s.note = Some("Couldn't reach the translator.".into()));
                    return;
                }
            }
        }
        update(generation, |s| {
            s.note = Some("The translation is taking too long. Try again later.".into())
        });
    });
}

pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    if crate::local::Route::new(route_text).head() != "lyrics" {
        return None;
    }
    let Some(song) = current_song(app) else {
        return Some(
            json!({ "route": "lyrics", "title": "Lyrics", "actions": [], "sections": [], "empty": "Nothing playing." }),
        );
    };
    let state = load(app, &song).await;
    let settings = app.player_settings();
    let subtitle = [Some(song.title.clone()), song.artist.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut page = json!({
        "route": "lyrics", "title": "Lyrics",
        "subtitle": subtitle,
        "art": song.cover_art, "item": crate::local_more::song_item(&song), "actions": [], "sections": [],
    });
    if let Some(timing) = &state.timing {
        page["title"] = json!("Fix Lyrics");
        page["banner"] = json!(if timing.is_timed() && !timing.is_complete() {
            format!("{} of {} timed", timing.timed_count(), timing.lines().len())
        } else {
            "Click a line to time it".into()
        });
        page["sections"] = json!([{ "style": "lyrics", "rows": timing.lines().iter().enumerate().map(|(index, line)| json!({
            "title": if line.value.is_empty() { "♪".to_string() } else { line.value.clone() },
            "detail": line.start.map(stamp).unwrap_or_else(|| "Not timed".into()),
            "do": action("Time It Here", "lyricsTime", json!({ "index": index })),
            "marks": if timing.next() == Some(index) { json!(["next"]) } else { Value::Null },
            "time": line.start.map(|s| s as f64 / 1000.0),
        })).collect::<Vec<_>>() }]);
        page["actions"] = json!([
            action(
                if timing.next().is_none() {
                    "Every Line Timed"
                } else {
                    "Line Starts Now"
                },
                "lyricsNow",
                json!({})
            ),
            action_asked(
                "Edit Line",
                "lyricsEdit",
                json!({}),
                "text",
                "Line number, a space, and its words"
            ),
            action_asked("Delete Line", "lyricsDelete", json!({}), "number", "Line number"),
            action("Every Line 0.1 s Sooner", "lyricsShift", json!({ "value": -100 })),
            action("Every Line 0.1 s Later", "lyricsShift", json!({ "value": 100 })),
            action("Undo", "lyricsUndo", json!({})),
            action("Save", "lyricsSave", json!({})),
            action("Cancel", "lyricsCancel", json!({})),
        ]);
        return Some(page);
    }
    let mut romanize = action(
        "Romanize",
        "set",
        json!({ "key": "lyrics.romanize", "value": !settings.romanizes_lyrics }),
    );
    romanize["checked"] = json!(settings.romanizes_lyrics);
    let mut translate = action(
        "Translate to English",
        "set",
        json!({ "key": "lyrics.translate", "value": !settings.translates_lyrics }),
    );
    translate["checked"] = json!(settings.translates_lyrics);
    let mut actions = vec![romanize, translate];
    let Some(lyrics) = state.lyrics.as_ref().filter(|l| !l.lines().is_empty()) else {
        if state.unanswered {
            page["empty"] = json!("Can't Reach the Music Server.");
        } else {
            page["empty"] = json!(
                state
                    .missing
                    .clone()
                    .unwrap_or_else(|| "No Lyrics. There are no lyrics for this track.".into())
            );
            actions.push(action("Find Lyrics", "lyricsFind", json!({})));
        }
        page["actions"] = json!(actions);
        return Some(page);
    };
    actions.push(action("Fix Lyrics", "lyricsFix", json!({})));
    if !lyrics.synced {
        page["banner"] = json!("Lyrics not timed");
    }
    if let Some(note) = &state.note {
        page["banner"] = json!(note);
    }
    let offset = lyrics.offset.unwrap_or(0);
    let at =
        |list: &Option<Vec<Option<String>>>, index: usize| list.as_ref().and_then(|l| l.get(index).cloned().flatten());
    let rows: Vec<Value> = lyrics
        .lines()
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let mut under = Vec::new();
            if settings.romanizes_lyrics {
                if let Some(value) = at(&state.romanized, index) {
                    under.push(value);
                }
            }
            if settings.translates_lyrics {
                if let Some(value) = at(&state.translations, index) {
                    under.push(value);
                    if let Some(note) = at(&state.notes, index) {
                        under.push(note);
                    }
                }
            }
            let start = line.start.map(|s| (s + offset) as f64 / 1000.0);
            json!({
                "title": if line.value.is_empty() { "♪".to_string() } else { line.value.clone() },
                "do": start.map(|s| action("Play from Here", "transport", json!({ "what": "seek", "value": s }))),
                "time": start,
                "lines": if under.is_empty() { Value::Null } else { json!(under) },
            })
        })
        .collect();
    page["sections"] = json!([{ "style": "lyrics", "rows": rows }]);
    page["actions"] = json!(actions);
    Some(page)
}

fn with_timing(f: impl FnOnce(&mut LyricsTiming)) {
    if let Some(state) = shown().lock().unwrap().as_mut() {
        if let Some(timing) = state.timing.as_mut() {
            f(timing);
        }
    }
}

pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    if !name.starts_with("lyrics") {
        return None;
    }
    let Some(song) = current_song(app) else {
        return Some(failed("Nothing playing"));
    };
    let state = load(app, &song).await;
    let now = (app.engine_ask(|e| e.playback.elapsed_now()).await.unwrap_or(0.0) * 1000.0) as i64;
    let int = |key: &str| {
        ask[key]
            .as_i64()
            .or_else(|| ask[key].as_str().and_then(|s| s.trim().parse().ok()))
    };
    match name {
        "lyricsFind" => {
            return Some(match app.lyrics.find(app, &song.id).await {
                Ok(FoundLyrics::Found(found)) => {
                    let generation = state.generation;
                    update(generation, |s| {
                        s.lyrics = Some(found.clone());
                        s.missing = None;
                    });
                    decorate(app, generation, &state.kept_id, found);
                    done("Found lyrics on LRCLIB")
                }
                Ok(FoundLyrics::NotFound) => {
                    update(state.generation, |s| {
                        s.missing = Some("LRCLIB has no lyrics for this recording.".into())
                    });
                    done("LRCLIB has no lyrics for this recording.")
                }
                Ok(FoundLyrics::Instrumental) => {
                    update(state.generation, |s| {
                        s.missing = Some("LRCLIB lists this song as instrumental.".into())
                    });
                    done("LRCLIB lists this song as instrumental.")
                }
                Err(_) => failed("Can't reach the music server"),
            });
        }
        "lyricsFix" => {
            let Some(lyrics) = state.lyrics.clone() else {
                return Some(failed("No lyrics to fix"));
            };
            let mut made = LyricsTiming::new(&lyrics);
            if made.was_synced {
                let current = LyricsTiming::current(now, made.lines());
                let next = (0..made.lines().len())
                    .find(|i| current.is_none_or(|c| *i > c) && !made.lines()[*i].value.is_empty());
                made.mark(next);
            }
            update(state.generation, |s| s.timing = Some(made));
        }
        "lyricsCancel" => update(state.generation, |s| s.timing = None),
        "lyricsTime" => {
            let Some(index) = int("index") else {
                return Some(failed("Which line?"));
            };
            with_timing(|t| t.mark(Some(index.max(0) as usize)));
        }
        "lyricsNow" => with_timing(|t| t.time_next(now)),
        "lyricsShift" => {
            let by = int("value").unwrap_or(0);
            with_timing(|t| t.nudge(by));
        }
        "lyricsEdit" => {
            let text = ask["text"].as_str().unwrap_or("");
            let (number, words) = text.split_once(' ').unwrap_or((text, ""));
            let count = state.timing.as_ref().map(|t| t.lines().len()).unwrap_or(0);
            let Some(number) = number.trim().parse::<usize>().ok().filter(|n| (1..=count).contains(n)) else {
                return Some(failed("Line number, a space, and its words"));
            };
            let words = words.to_string();
            with_timing(|t| t.edit(number - 1, &words));
        }
        "lyricsDelete" => {
            let count = state.timing.as_ref().map(|t| t.lines().len()).unwrap_or(0);
            let number = int("value").or_else(|| int("text"));
            let Some(number) = number.filter(|n| *n >= 1 && (*n as usize) <= count && count > 1) else {
                return Some(failed("Which line?"));
            };
            with_timing(|t| t.delete(number as usize - 1));
        }
        "lyricsUndo" => with_timing(|t| t.undo()),
        "lyricsSave" => {
            let current = shown().lock().unwrap().clone();
            let Some(current) = current else {
                return Some(failed("Time every line first"));
            };
            let (Some(timing), Some(lyrics)) = (current.timing.clone(), current.lyrics.clone()) else {
                return Some(failed("Time every line first"));
            };
            if !timing.can_save() {
                return Some(failed("Time every line first"));
            }
            return Some(
                match app.lyrics.save_timed(app, &timing, &lyrics, &current.kept_id).await {
                    Ok(saved) => {
                        update(current.generation, |s| {
                            s.lyrics = Some(saved);
                            s.timing = None;
                        });
                        done("Saved")
                    }
                    Err(_) => failed("Can't reach the music server"),
                },
            );
        }
        _ => return Some(failed(&format!("No such action: {name}"))),
    }
    crate::local::changed("lyrics");
    Some(json!({ "ok": true }))
}
