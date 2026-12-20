//! Words timed by hand (`music_core::word_timing`), saved to the sonic service, which keeps
//! them before any timing it found, and kept as the song's word timing at once. Each line
//! timed then starts with its first word: the lyrics saved with the lines moved.

use std::time::Duration;

use music_core::lyrics::LyricsTiming;
use music_core::models::StructuredLyrics;
use music_core::word_timing::{SavedLine, TimingSources, WordTimingSession};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::lyrics_service::{LyricsService, Place};

#[derive(Serialize)]
struct SignIn {
    u: String,
    t: String,
    s: String,
}

#[derive(Serialize)]
struct Body<'a> {
    id: &'a str,
    lines: &'a [SavedLine],
    auth: SignIn,
}

#[derive(Deserialize)]
struct Refusal {
    error: Option<String>,
}

/// `lyrics`: the set the session was made from.
pub async fn save(
    app: &App,
    song_id: &str,
    session: &WordTimingSession,
    lyrics: &StructuredLyrics,
) -> Result<(), String> {
    let lines = session.saved();
    if lines.is_empty() {
        return Err("Time at least one word first.".into());
    }
    if app.is_test_copy() {
        return Err("A test copy doesn't write to the server.".into());
    }
    let Some((username, password)) = app.sign_in_secret() else {
        return Err("Sign in to the server first.".into());
    };
    let salt = music_core::subsonic::SubsonicAuth::make_salt();
    let auth = SignIn {
        t: music_core::subsonic::SubsonicAuth::token(&password, &salt),
        u: username,
        s: salt,
    };
    let body = Body {
        id: song_id,
        lines: &lines,
        auth,
    };
    let (data, status) = app
        .sonic
        .client(app)
        .post("v1/lyrics/words/save", &body, Duration::from_secs(30))
        .await
        .map_err(|e| e.to_string())?;
    if status != 200 {
        let reason = serde_json::from_slice::<Refusal>(&data).ok().and_then(|r| r.error);
        return Err(match (status, reason) {
            (404, Some(r)) if r == "no such endpoint" => {
                "The sonic service is too old to save word timing. Update it on the server.".into()
            }
            (_, Some(r)) => r,
            (status, None) => format!("The sonic service answered {status}."),
        });
    }
    let shown: Vec<_> = lines.iter().map(SavedLine::word_line).collect();
    let place = if app.downloads_center.is_downloaded_id(app, song_id) {
        Place::Download
    } else {
        Place::Cache
    };
    LyricsService::save_words(app, &shown, song_id, place);
    app.log(
        "lyrics",
        &format!("saved {} words timed by hand for {song_id}", session.timed_count()),
    );
    let mut timing = LyricsTiming::new(lyrics);
    timing.follow(&session.line_starts());
    if !timing.has_changes() {
        return Ok(());
    }
    if !timing.can_save() {
        return Err("The words are saved; the line starts couldn't follow them, as a line has no time.".into());
    }
    app.lyrics
        .save_timed(app, &timing, lyrics, song_id)
        .await
        .map(|_| ())
        .map_err(|why| format!("The words are saved; the line starts couldn't follow them: {why}"))
}

/// Where the song's line and word timing came from (`GET v1/lyrics/<id>/timing`).
pub async fn sources(app: &App, song_id: &str) -> Result<TimingSources, String> {
    app.sonic
        .client(app)
        .get(&format!("v1/lyrics/{song_id}/timing"), &[], Duration::from_secs(10))
        .await
        .map_err(|e| e.to_string())
}
