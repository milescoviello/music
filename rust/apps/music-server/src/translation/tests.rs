use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

struct Fixture {
    folder: tempfile::TempDir,
    translations: Translations,
    calls: Arc<AtomicUsize>,
}

fn lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

fn fixture(drafts: bool, fails: bool) -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    let (translations, calls) = in_folder(folder.path(), drafts, fails);
    Fixture {
        folder,
        translations,
        calls,
    }
}

fn in_folder(folder: &Path, drafts: bool, fails: bool) -> (Translations, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let draft: Draft =
        Arc::new(move |_, lines| Ok(drafts.then(|| lines.iter().map(|line| format!("~{line}")).collect())));
    let ask: Ask = Arc::new(move |_, lines| {
        count.fetch_add(1, Ordering::Relaxed);
        if fails {
            return Err("no model".into());
        }
        Ok(lines.iter().map(|line| line.to_uppercase()).collect())
    });
    (Translations::with(folder, draft, ask, || ()).unwrap(), calls)
}

impl Fixture {
    fn ask(&self, words: &[&str], song: Option<&str>, made_only: bool) -> (u16, Value) {
        ask(&self.translations, words, song, made_only)
    }

    fn settled(&self, words: &[&str]) -> (u16, Value) {
        for _ in 0..500 {
            let answer = self.ask(words, None, false);
            let works = !locked(&self.translations.waiting).pending.is_empty();
            if answer.0 != 202 && answer.1.get("draft").is_none() && !works {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("still translating");
    }

    fn song(&self, song: Value) {
        std::fs::write(self.folder.path().join("song-translations/abc.json"), song.to_string()).unwrap();
    }
}

fn ask(translations: &Translations, words: &[&str], song: Option<&str>, made_only: bool) -> (u16, Value) {
    let reply = translations.answer(Asked {
        language: "ja",
        lines: &lines(words),
        song,
        made_only,
    });
    let reply = reply.unwrap_or_else(Reply::from);
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

#[test]
fn a_song_is_translated_once_then_kept() {
    let fixture = fixture(false, false);
    assert_eq!(fixture.ask(&["kimi", "boku"], None, false).0, 202);
    let made = (200, json!({"lines": ["KIMI", "BOKU"]}));
    assert_eq!(fixture.settled(&["kimi", "boku"]), made);
    let (again, calls) = in_folder(fixture.folder.path(), false, false);
    assert_eq!(ask(&again, &["kimi", "boku"], None, false), made);
    assert_eq!(
        (fixture.calls.load(Ordering::Relaxed), calls.load(Ordering::Relaxed)),
        (1, 0)
    );
}

#[test]
fn the_name_of_a_translation_is_the_one_it_always_had() {
    assert_eq!(
        key("ja", &lines(&["夜 \"の\"\n", "b\\\t\u{1}"])),
        "73574c237fd171bdf5dc575254098bcb573cbb99"
    );
}

#[test]
fn a_failure_is_said_and_not_tried_again_at_once() {
    let fixture = fixture(false, true);
    fixture.ask(&["kimi"], None, false);
    assert_eq!(fixture.settled(&["kimi"]), (503, json!({"error": "no model"})));
    assert_eq!(fixture.ask(&["kimi"], None, false).0, 503);
    assert_eq!(fixture.calls.load(Ordering::Relaxed), 1);
}

#[test]
fn a_draft_answers_at_once_and_the_model_replaces_it() {
    let fixture = fixture(true, false);
    assert_eq!(
        fixture.ask(&["kimi"], None, false),
        (200, json!({"lines": ["~kimi"], "draft": true}))
    );
    assert_eq!(fixture.settled(&["kimi"]), (200, json!({"lines": ["KIMI"]})));
    let left = std::fs::read_dir(fixture.folder.path().join("translations"))
        .unwrap()
        .count();
    assert_eq!(left, 1);
}

#[test]
fn a_whole_song_translation_answers_by_the_lines_words() {
    let fixture = fixture(false, false);
    fixture.song(
        json!({"language": "ru", "source": ["Ветер над рекой", "Не гаси свет", "La la"],
        "english": ["Wind over the river", "Don't turn off the light", null], "notes": [null, "an idiom", ""],
        "engine": "big"}),
    );
    let asked = ["не гаси свет!", "Ветер над рекой", "Ветер над рекой", "", "La la"];
    let (status, answer) = fixture.ask(&asked, Some("abc"), false);
    assert_eq!(status, 200);
    let river = "Wind over the river";
    assert_eq!(
        answer,
        json!({"lines": ["Don't turn off the light", river, river, "", "La la"],
            "notes": ["an idiom", null, null, null, null], "engine": "big"})
    );
    assert_eq!(fixture.ask(&["Ветер над рекой", "другое"], Some("abc"), false).0, 202);
    assert_eq!(fixture.ask(&["Ветер над рекой"], Some("../abc"), false).0, 202);
}

#[test]
fn asking_only_for_what_is_made_starts_nothing() {
    let fixture = fixture(true, false);
    fixture.song(json!({"source": ["zorvat mil"], "english": ["the far hill"]}));
    assert_eq!(
        fixture.ask(&["zorvat mil"], Some("abc"), true),
        (200, json!({"lines": ["the far hill"], "engine": "song"}))
    );
    assert_eq!(fixture.ask(&["kelu tasa"], Some("abc"), true).0, 404);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(fixture.calls.load(Ordering::Relaxed), 0);
    fixture.settled(&["kelu tasa"]);
    assert_eq!(
        fixture.ask(&["kelu tasa"], None, true),
        (200, json!({"lines": ["KELU TASA"]}))
    );
}

#[test]
fn too_few_or_too_many_lines_are_refused() {
    let fixture = fixture(false, false);
    assert_eq!(fixture.ask(&[], None, false).0, 400);
    assert_eq!(fixture.ask(&["a"; 401], None, false).0, 400);
}
