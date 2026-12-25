use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;

fn dictionary(language: &str) -> Vec<Value> {
    let word =
        |word: &str, gloss: &str, forms: Value| json!({"word": word, "senses": [{"glosses": [gloss]}], "forms": forms});
    let romanized = |text: &str| json!([{"form": text, "tags": ["romanization"]}]);
    match language {
        "ja" => vec![
            word("港", "harbour, port", romanized("minato")),
            word(
                "そよ風",
                "breeze",
                json!([{"form": "そよかぜ", "tags": ["hiragana"]}, {"form": "soyokaze", "tags": ["romanization"]}]),
            ),
            word(
                "愛する",
                "to love",
                json!([{"form": "あいして", "tags": ["te-form"]}, {"form": "aisuru", "tags": ["romanization"]}]),
            ),
            word("町", "town", romanized("machi")),
            word("恋", "love", romanized("koi")),
            word("鯉", "koi, a carp", romanized("koi")),
            word("機械", "machine", romanized("kikai")),
            word(
                "始める",
                "to begin",
                json!([{"form": "始めました", "tags": ["polite"]}, {"form": "hajimeru", "tags": ["romanization"]}]),
            ),
        ],
        "ru" => vec![
            word("кровь", "blood", json!([{"form": "кро́ви", "tags": ["genitive"]}])),
            word("сад", "garden", json!([])),
        ],
        "es" => vec![
            word("cantar", "to sing", json!([{"form": "cantando", "tags": ["gerund"]}])),
            json!({"word": "cantando", "senses": [{"glosses": ["gerund of cantar"], "form_of": [{"word": "cantar"}]}]}),
            json!({"word": "Cantando", "pos": "name", "senses": [{"glosses": ["a surname"]}]}),
        ],
        "de" => vec![
            word("Liebe", "love", json!([{"form": "Liebes", "tags": ["genitive"]}])),
            word("Lied", "song", json!([])),
        ],
        _ => vec![],
    }
}

struct Fixture {
    folder: tempfile::TempDir,
    downloaded: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    fn new() -> Fixture {
        let folder = tempfile::tempdir().unwrap();
        Connection::open(folder.path().join("library.db"))
            .unwrap()
            .execute_batch(
                "create table media_file (id text, title text, album_id text, artist_id text, missing integer);
                create table album (id text, name text);
                create table artist (id text, name text);
                insert into media_file values ('s1', 'Low Tide', 'al1', 'ar1', 0), ('s2', 'そよかぜの港', 'al2', 'ar2', 0),
                    ('s3', 'Soyokaze no Minato', 'al3', 'ar2', 0), ('s4', 'Река крови', 'al4', 'ar3', 0),
                    ('s5', 'Cantando', 'al5', 'ar4', 0), ('s6', 'Aishite', 'al3', 'ar2', 0),
                    ('s7', 'Hajimemashita', 'al3', 'ar2', 0), ('s8', 'Soyokazenominato', 'al3', 'ar2', 0),
                    ('s9', 'Liebeslied', 'al6', 'ar5', 0), ('s10', 'Machine Heart', 'al3', 'ar2', 0),
                    ('s12', 'Koi', 'al3', 'ar2', 0), ('gone', 'Сад', 'al4', 'ar3', 1);
                insert into album values ('al1', 'Tidewater'), ('al4', 'Песни'), ('al5', 'Canciones');
                insert into artist values ('ar1', 'Glass Harbor'), ('ar3', 'Тестовая группа');",
            )
            .unwrap();
        let translations = folder.path().join("song-translations");
        std::fs::create_dir(&translations).unwrap();
        for (song, language) in [
            ("s3", "ja"),
            ("s5", "es"),
            ("s6", "ja"),
            ("s7", "ja"),
            ("s8", "ja"),
            ("s9", "de"),
            ("s10", "ja"),
            ("s12", "ja"),
            ("s1", "en"),
        ] {
            let translation = json!({"language": language}).to_string();
            std::fs::write(translations.join(format!("{song}.json")), translation).unwrap();
        }
        Fixture {
            folder,
            downloaded: Arc::default(),
        }
    }

    fn meanings(&self, english_at_least: u32) -> SearchMeanings {
        let downloaded = self.downloaded.clone();
        let download: Download = Box::new(move |language| {
            downloaded.lock().unwrap().push(language.to_string());
            let lines: String = dictionary(language).iter().map(|entry| format!("{entry}\n")).collect();
            Ok(Box::new(std::io::Cursor::new(lines.into_bytes())))
        });
        let library = self.folder.path().join("library.db");
        SearchMeanings::with(self.folder.path(), library, download, english_at_least)
    }

    fn add(&self, id: &str, title: &str) {
        let library = Connection::open(self.folder.path().join("library.db")).unwrap();
        let row = [id, title];
        library
            .execute("insert into media_file values (?, ?, 'al4', 'ar3', 0)", row)
            .unwrap();
    }
}

fn words<'a>(answer: &'a Answer, id: &str) -> Vec<&'a str> {
    answer
        .get(id)
        .map_or_else(Vec::new, |[words]| words.split(' ').collect())
}

#[test]
fn a_name_means_the_same_in_its_script_in_latin_letters_and_inflected() {
    let fixture = Fixture::new();
    let meanings = fixture.meanings(ENGLISH_AT_LEAST);
    assert!(meanings.look_up().unwrap() > 0);
    let answer = meanings.answer().unwrap();
    for (id, expected) in [
        ("s2", vec!["breeze", "harbour"]),
        ("s3", vec!["breeze", "harbour"]),
        ("s8", vec!["breeze", "harbour"]),
        ("s4", vec!["blood"]),
        ("s5", vec!["sing"]),
        ("s6", vec!["love"]),
        ("s7", vec!["begin"]),
        ("s9", vec!["love", "song"]),
    ] {
        let words = words(&answer, id);
        assert!(expected.iter().all(|word| words.contains(word)), "{id}: {words:?}");
    }
    assert!(
        !words(&answer, "s5")
            .iter()
            .any(|word| ["gerund", "surname"].contains(word))
    );
    assert!(!["s1", "ar1", "gone"].iter().any(|id| answer.contains_key(*id)));
    let mut downloaded = fixture.downloaded.lock().unwrap().clone();
    downloaded.sort();
    assert_eq!(downloaded, ["de", "es", "ja", "ru", "uk", "zh"]);
}

#[test]
fn an_english_word_in_a_foreign_title_is_looked_up_whole_and_not_split() {
    let fixture = Fixture::new();
    let meanings = fixture.meanings(1);
    meanings.look_up().unwrap();
    meanings.look_up().unwrap();
    let answer = meanings.answer().unwrap();
    assert!(!words(&answer, "s10").contains(&"town"));
    assert!(words(&answer, "s12").contains(&"love"));
}

#[test]
fn a_dictionary_is_downloaded_once_and_new_words_are_looked_up_in_the_kept_one() {
    let fixture = Fixture::new();
    let meanings = fixture.meanings(ENGLISH_AT_LEAST);
    meanings.look_up().unwrap();
    assert_eq!(meanings.look_up().unwrap(), 0);
    let downloads = fixture.downloaded.lock().unwrap().len();
    fixture.add("s11", "Сад");
    assert!(!words(&meanings.answer().unwrap(), "s11").contains(&"garden"));
    assert!(meanings.look_up().unwrap() > 0);
    assert!(words(&meanings.answer().unwrap(), "s11").contains(&"garden"));
    assert_eq!(fixture.downloaded.lock().unwrap().len(), downloads);

    let path = fixture.folder.path().join("meanings/ru.json");
    let mut kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    kept["downloaded"] = json!(now() - REFRESH_AFTER - 1.0);
    std::fs::write(&path, kept.to_string()).unwrap();
    meanings.look_up().unwrap();
    assert_eq!(fixture.downloaded.lock().unwrap().len(), downloads + 1);
}
