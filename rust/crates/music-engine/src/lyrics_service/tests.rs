use super::*;
use crate::app::App;
use music_core::paths::Paths;
use music_core::settings::Settings;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn app(tag: &str) -> Arc<App> {
    let dir = std::env::temp_dir().join(format!(
        "music-wants-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    App::with(Paths::new(Some(dir), None), Settings::memory())
}

fn set(synced: bool, lang: Option<&str>, lines: &[&str]) -> StructuredLyrics {
    StructuredLyrics {
        display_artist: None,
        display_title: None,
        lang: lang.map(str::to_string),
        offset: None,
        synced,
        line: Some(
            lines
                .iter()
                .map(|v| LyricLine {
                    start: synced.then_some(0),
                    value: (*v).to_string(),
                })
                .collect(),
        ),
    }
}

#[test]
fn no_lyrics_asks_for_them_until_marked() {
    let app = app("none");
    let a = app.clone();
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert_eq!(
        wants,
        Wants {
            lyrics: true,
            ..Default::default()
        }
    );
    LyricsService::mark(&a, Mark::NoLyrics, "s1", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert!(wants.is_empty());
    let later = SystemTime::now() + Duration::from_secs(LYRICS_RETRY.as_secs() + 1);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, later, Place::Download));
    assert_eq!(
        wants,
        Wants {
            lyrics: true,
            ..Default::default()
        }
    );
}

#[test]
fn synced_lyrics_without_word_timing_ask_for_it() {
    let app = app("words");
    let a = app.clone();
    a.lyrics
        .save(&a, &[set(true, None, &["one two"])], "s1", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert!(wants.words, "a synced set with no words file wants them");
    LyricsService::save_words(&a, &[], "s1", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert!(!wants.words, "kept, even empty: not asked again yet");
    let later = SystemTime::now() + Duration::from_secs(WORDS_RETRY.as_secs() + 1);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, later, Place::Download));
    assert!(wants.words, "after the retry time, asked again");
    a.lyrics
        .save(&a, &[set(false, None, &["one two"])], "s2", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s2", false, SystemTime::now(), Place::Download));
    assert!(!wants.words, "unsynced lyrics are not timed");
}

#[test]
fn non_english_lyrics_want_a_translation_until_one_is_kept() {
    let app = app("translate");
    let a = app.clone();
    let lines = ["こんにちは世界", "さようなら"];
    a.lyrics
        .save(&a, &[set(true, Some("ja"), &lines)], "s1", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert!(wants.translation, "a Japanese set with no translation wants one");
    let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let entry = serde_json::json!({ "source": text, "translations": text.iter().map(|t| Some(t.clone())).collect::<Vec<_>>(), "notes": null, "engine": null });
    std::fs::write(
        a.paths.lyrics.join("s1.translation.json"),
        serde_json::to_vec(&entry).unwrap(),
    )
    .unwrap();
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert!(!wants.translation, "a kept translation settles it");
    a.lyrics
        .save(&a, &[set(false, Some("en"), &["hello world"])], "s2", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s2", false, SystemTime::now(), Place::Download));
    assert!(wants.is_empty(), "English lyrics want nothing more");
}

#[test]
fn readings_are_asked_only_where_the_desktop_reads_them() {
    let app = app("readings");
    let a = app.clone();
    let lines = ["こんにちは世界"];
    a.lyrics
        .save(&a, &[set(true, Some("ja"), &lines)], "s1", Place::Download);
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", true, SystemTime::now(), Place::Download));
    assert!(wants.readings, "the desktop's tokenizer needs the service's readings");
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
    assert!(!wants.readings, "the phone reads them itself");
    let tokens: Vec<Vec<music_core::lyrics::romanizer::Token>> = vec![vec![]];
    LyricsService::save_readings(
        &a,
        &tokens,
        &lines.iter().map(|l| l.to_string()).collect::<Vec<_>>(),
        "s1",
        Place::Download,
    );
    let wants = a
        .runtime
        .block_on(a.lyrics.wants(&a, "s1", true, SystemTime::now(), Place::Download));
    assert!(!wants.readings);
}
