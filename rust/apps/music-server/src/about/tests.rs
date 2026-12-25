use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use super::flags::Flags;
use super::record::{Record, RecordAbout};
use super::song::{Song, SongAbout};
use super::text::{Part, capped, parts, same_album, same_artist, same_name, same_title};
use super::*;
use crate::fetch::{Failed, Fetch};

const DAY: f64 = 86_400.0;
const SONG_SEARCH: &str = "https://genius.com/api/search/song";
const ALBUM_SEARCH: &str = "https://genius.com/api/search/album";
const ARTIST_SEARCH: &str = "https://genius.com/api/search/artist";
const NOTES: &str = "https://genius.com/api/referents";
const WIKI_SEARCH: &str = "https://en.wikipedia.org/w/api.php?action=query&list=search";
const WIKI_PAGE: &str = "https://en.wikipedia.org/w/api.php?action=query&prop=extracts";

#[derive(Default)]
struct Pages {
    pages: Vec<(String, Value)>,
    asked: usize,
    is_down: bool,
}

struct Fixture {
    folder: tempfile::TempDir,
    pages: Arc<Mutex<Pages>>,
    web: Web,
}

fn failed(status: Option<u16>) -> Failed {
    Failed {
        status,
        message: "no".into(),
    }
}

impl Fixture {
    fn new(pages: Vec<(&str, Value)>) -> Fixture {
        let pages = Arc::new(Mutex::new(Pages {
            pages: pages.into_iter().map(|(start, page)| (start.into(), page)).collect(),
            ..Pages::default()
        }));
        let kept = pages.clone();
        let fetch: Fetch = Arc::new(move |url| {
            let mut pages = kept.lock().unwrap();
            pages.asked += 1;
            if pages.is_down {
                return Err(failed(None));
            }
            let found = pages
                .pages
                .iter()
                .rev()
                .find(|(start, _)| url.starts_with(start.as_str()));
            found.map(|(_, page)| page.clone()).ok_or_else(|| failed(Some(404)))
        });
        Fixture {
            folder: tempfile::tempdir().unwrap(),
            pages,
            web: Web(fetch),
        }
    }

    fn set(&self, start: &str, page: Value) {
        self.pages.lock().unwrap().pages.push((start.into(), page));
    }

    fn asked(&self) -> usize {
        self.pages.lock().unwrap().asked
    }

    fn down(&self, is_down: bool) {
        self.pages.lock().unwrap().is_down = is_down;
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn older(&self, file: &str, days: f64) {
        let connection = Connection::open(self.path().join(file)).unwrap();
        connection
            .execute("update about set at = at - ?", [days * DAY])
            .unwrap();
    }

    fn summary(&self, kind: &str, id: &str, summary: Value) {
        let folder = self.path().join(format!("{kind}-about-summaries"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{id}.json")), summary.to_string()).unwrap();
    }

    fn song(&self, asked: &Asked, song: Song) -> Option<Value> {
        SongAbout::open(self.path(), self.web.clone())
            .unwrap()
            .answer(asked, song)
            .unwrap()
    }

    fn harbour(&self) -> Value {
        self.song(&once("a"), HARBOUR).unwrap()
    }

    fn record(&self, asked: &Asked, record: Record) -> Option<Value> {
        RecordAbout::open(self.path(), self.web.clone())
            .unwrap()
            .answer(asked, record)
            .unwrap()
    }
}

const HARBOUR: Song = Song {
    title: "Glass Harbour",
    artist: "The Velvet Oranges",
    album: "",
    language: None,
};
const NIGHTS: Record = Record::Album {
    name: "Harbour Nights",
    artist: "The Velvet Oranges",
};
const CHOIR: Record = Record::Artist {
    name: "Low Orbit Choir",
    songs: &[],
};

fn once(id: &str) -> Asked<'_> {
    Asked {
        id,
        refresh: false,
        stored_only: false,
    }
}

fn stored(id: &str) -> Asked<'_> {
    Asked {
        stored_only: true,
        ..once(id)
    }
}

fn hits(kind: &str, hits: &[(i64, &str, &str)]) -> Value {
    let hits: Vec<Value> = hits
        .iter()
        .map(|(id, name, artist)| {
            let by = json!({"name": artist, "id": 44});
            json!({"type": kind, "result": {"id": id, "title": name, "name": name, "primary_artist": by, "artist": by}})
        })
        .collect();
    json!({"response": {"sections": [{"type": kind, "hits": hits}]}})
}

fn article(title: &str, extract: &str) -> Value {
    json!({"query": {"pages": {"1": {"title": title, "extract": extract}}}})
}

fn found(titles: &[&str]) -> Value {
    let titles: Vec<Value> = titles.iter().map(|title| json!({"title": title})).collect();
    json!({"query": {"search": titles}})
}

fn song_pages() -> Vec<(&'static str, Value)> {
    vec![
        (SONG_SEARCH, hits("song", &[(1, "Glass Harbour", "The Velvet Oranges")])),
        (
            "https://genius.com/api/songs/1",
            json!({"response": {"song": {"url": "https://genius.com/song", "release_date_for_display": "June 8, 1999",
                "album": {"name": "Harbour Nights"}, "description": {"plain": "The second song off Harbour Nights."},
                "writer_artists": [{"name": "Ada Marsh"}, {"name": "Ben Tully"}]}}}),
        ),
        (
            NOTES,
            json!({"response": {"referents": [
                {"fragment": "Out past the glass harbour lights", "classification": "unreviewed", "url": "https://genius.com/1",
                    "annotations": [{"votes_total": 3, "body": {"plain": "The singer's hometown pier."}}]},
                {"fragment": "A voted-down note", "annotations": [{"votes_total": -2,
                    "body": {"plain": "Wrong, and long enough to be shown."}}]},
                {"fragment": "An empty note", "annotations": [{"votes_total": 5, "body": {"plain": ""}}]},
                {"fragment": "The tide will turn, the tide will turn again", "annotations": [
                    {"body": {"plain": "the tide will turn, the tide will turn"}}]},
                {"fragment": "Out past the glass harbour lights again", "annotations": [
                    {"body": {"plain": "The singer's hometown pier."}}]}]}}),
        ),
        (WIKI_SEARCH, found(&["Glass Harbour (song)"])),
        (
            WIKI_PAGE,
            article(
                "Glass Harbour (song)",
                "\"Glass Harbour\" is a single by the Velvet Oranges from Harbour Nights.\n\n\
                 == Background ==\nMarsh wrote it about the coast.\n\n=== Setting ===\nA pier.\n\n\
                 == Charts ==\nNumber 37.\n\n== Cover versions ==\nA band covered it.\n\n\
                 === Composition ===\nThe cover's composition.",
            ),
        ),
    ]
}

fn album_pages() -> Vec<(&'static str, Value)> {
    vec![
        (
            ALBUM_SEARCH,
            hits("album", &[(7, "Harbour Nights", "The Velvet Oranges")]),
        ),
        (
            "https://genius.com/api/albums/7",
            json!({"response": {"album": {"url": "https://genius.com/albums/7", "release_date_for_display": "July 17, 2015",
                "description_annotation": {"annotations": [{"body": {"plain": "A warm sonic wave."}}]}}}}),
        ),
        (
            WIKI_SEARCH,
            found(&["Harbour Nights (Quiet Engines song)", "Harbour Nights (album)"]),
        ),
        (
            WIKI_PAGE,
            article(
                "Harbour Nights (album)",
                "Harbour Nights is the third studio album by the band the Velvet Oranges.\n\n\
                 == Background ==\nThey moved to the coast.\n\n=== Title ===\nAn old lighthouse.\n\n\
                 == Track listing ==\n1. Glass Harbour\n\n== Critical reception ==\nAcclaim.\n\n\
                 == Charts ==\nNumber one.\n\n=== Weekly charts ===\nAustralia 1",
            ),
        ),
    ]
}

fn artist_pages() -> Vec<(&'static str, Value)> {
    vec![
        (ARTIST_SEARCH, hits("artist", &[(3, "Low Orbit Choir", "")])),
        (
            "https://genius.com/api/artists/3",
            json!({"response": {"artist": {"url": "https://genius.com/artists/3",
                "description": {"plain": "A band from Leeds."}}}}),
        ),
        (WIKI_SEARCH, found(&["Low Orbit Choir"])),
        (
            WIKI_PAGE,
            article(
                "Low Orbit Choir",
                "Low Orbit Choir is a British indie rock band from Leeds.\n\n== History ==\n\n\
                 === 1997–2001: Formation ===\nThey formed at school.\n\n=== 2016–2020: Return ===\nA reunion.\n\n\
                 == Band members ==\nAda Marsh\n\n== Discography ==\n\n=== Studio albums ===\nPaper Moons",
            ),
        ),
    ]
}

fn sections(answer: &Value) -> Vec<(String, String)> {
    let sections = answer["sections"].as_array().into_iter().flatten();
    let text = |value: &Value| value.as_str().unwrap().to_string();
    sections
        .map(|section| (text(&section["source"]), text(&section["heading"])))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(source, heading)| (source.to_string(), heading.to_string()))
        .collect()
}

#[test]
fn titles_are_alike_apart_from_their_tags() {
    for (theirs, ours, expected) in [
        ("Glass Harbour", "Glass Harbour (2006 Remaster)", true),
        ("Песня ветра (Wind Song)", "Песня ветра", true),
        ("Harbour", "Glass Harbour", false),
        ("Paper", "Paper Moons Rising", false),
        ("Glass Harbour - Live in Leeds", "Glass Harbour", false),
        ("Slow Comet (Sunfold Remix)", "Slow Comet (Sunfold remix)", true),
        ("ひかりの港 (hikari no minato)", "Hikari no Minato", true),
        ("ひかりの港 (Hikari no Minato)", "ひかりの港", true),
        ("Песня ветра (Pesnya vetra)", "Pesnya Vetra", true),
        ("ひかりの港 (hikari no minato)", "Hikari", false),
        (
            "ひかりの港 (hikari no minato) (Instrumental)",
            "Hikari no Minato",
            false,
        ),
        ("Glass Harbour (Pier Song)", "Pier Song", false),
    ] {
        assert_eq!(same_title(theirs, ours), expected, "{theirs} / {ours}");
    }
}

#[test]
fn artists_and_albums_are_told_from_their_namesakes() {
    assert!(same_artist("ЗВЁЗДНЫЙ САД (ZVYOZDNY SAD)", "Звёздный сад"));
    assert!(same_artist("Ada Marsh", "Ada Marsh & Ben Tully"));
    assert!(same_artist("Lantern Choir", "Lantern Choir • Cleo Ray"));
    assert!(!same_artist("The Velvet Oranges", "Low Orbit Choir"));
    assert!(same_name("Zvyozdny Sad (band)", "Звёздный сад (Zvyozdny Sad)"));
    assert!(!same_name("Hart", "Hart & Vale"));
    assert!(same_album("Harbour Nights (Deluxe)", "Harbour Nights"));
    assert!(same_album("Neon Tide", "N>E>O>N T>I>D>E"));
    assert!(!same_album("Glass Harbour Extra Music", "Glass Harbour"));
}

#[test]
fn an_article_is_divided_by_its_headings_and_cut_at_a_sentence() {
    let part = |heading: &str, under: &str, text: &str| Part {
        heading: heading.into(),
        under: under.into(),
        text: text.into(),
    };
    assert_eq!(
        parts("Opening.\n\n== One ==\n\n=== Two ===\nText\nmore\n== Three==\nx = y"),
        [
            part("", "", "Opening."),
            part("Two", "One", "Text\nmore"),
            part("Three", "Three", "x = y")
        ]
    );
    assert_eq!(capped("a\n\n\n\nb ", 10), "a\n\nb");
    assert_eq!(capped("One two. Three four five", 12), "One two. …");
    assert_eq!(capped("One. Two three four five", 12), "One. Two thr …");
    assert_eq!(capped("ひかりの港。遠くへ", 7), "ひかりの港。 …");
}

#[test]
fn a_songs_pages_are_quoted_with_where_they_came_from() {
    let answer = Fixture::new(song_pages()).harbour();
    let expected = [
        ("Genius", "About"),
        ("Wikipedia", "Overview"),
        ("Wikipedia", "Background"),
        ("Wikipedia", "Setting"),
    ];
    assert_eq!(sections(&answer), pairs(&expected));
    assert_eq!(answer["writers"], json!(["Ada Marsh", "Ben Tully"]));
    assert_eq!(
        (&answer["released"], &answer["summary"]),
        (&json!("June 8, 1999"), &Value::Null)
    );
    assert_eq!(
        answer["links"][1]["url"],
        "https://en.wikipedia.org/wiki/Glass_Harbour_(song)"
    );
    assert_eq!(
        answer["notes"],
        json!([{"fragment": "Out past the glass harbour lights", "text": "The singer's hometown pier.",
            "url": "https://genius.com/1", "reviewed": false}])
    );
}

#[test]
fn a_page_of_something_else_is_not_the_songs() {
    for (title, extract) in [
        (
            "Glass Harbour",
            "Glass Harbour may refer to:\n\n\"Glass Harbour\", a song by the Velvet Oranges",
        ),
        (
            "Glass Harbour (album)",
            "Glass Harbour is the debut album by the Velvet Oranges.",
        ),
        ("Glass Harbour (song)", "\"Glass Harbour\" is a song by Quiet Engines."),
    ] {
        let fixture = Fixture::new(song_pages());
        fixture.set(WIKI_PAGE, article(title, extract));
        assert_eq!(sections(&fixture.harbour()), pairs(&[("Genius", "About")]), "{extract}");
    }
    let fixture = Fixture::new(vec![(
        SONG_SEARCH,
        hits("song", &[(1, "Glass Harbour", "Quiet Engines")]),
    )]);
    let answer = fixture.harbour();
    assert_eq!((&answer["sections"], &answer["links"]), (&json!([]), &json!([])));
}

#[test]
fn of_two_pages_of_one_title_the_one_on_this_album_is_taken() {
    let fixture = Fixture::new(song_pages());
    let both = [
        (2, "Glass Harbour", "The Velvet Oranges"),
        (1, "Glass Harbour", "The Velvet Oranges"),
    ];
    fixture.set(SONG_SEARCH, hits("song", &both));
    fixture.set(
        "https://genius.com/api/songs/2",
        json!({"response": {"song": {"album": {"name": "Live at the Harbour"}, "description": {"plain": "Live."}}}}),
    );
    let song = Song {
        album: "Harbour Nights",
        ..HARBOUR
    };
    let answer = fixture.song(&once("a"), song).unwrap();
    assert_eq!(answer["sections"][0]["text"], "The second song off Harbour Nights.");
}

#[test]
fn a_song_in_another_language_falls_back_to_its_wikipedia() {
    let fixture = Fixture::new(vec![
        (
            "https://ru.wikipedia.org/w/api.php?action=query&list=search",
            found(&["Песня ветра (песня)"]),
        ),
        (
            "https://ru.wikipedia.org/w/api.php?action=query&prop=extracts",
            article(
                "Песня ветра (песня)",
                "«Песня ветра» — песня группы «Звёздный сад».\n\n== История песни ==\nНаписана в 1987 году.",
            ),
        ),
    ]);
    let song = Song {
        title: "Песня ветра",
        artist: "Звёздный сад",
        album: "",
        language: Some("ru"),
    };
    let expected = [("Wikipedia (ru)", "Overview"), ("Wikipedia (ru)", "История песни")];
    assert_eq!(sections(&fixture.song(&once("a"), song).unwrap()), pairs(&expected));
}

#[test]
fn what_was_found_is_kept_and_nothing_is_asked_again_after_a_month() {
    let fixture = Fixture::new(song_pages());
    assert!(fixture.song(&stored("a"), HARBOUR).is_none());
    assert_eq!(fixture.asked(), 0);
    fixture.harbour();
    let asked = fixture.asked();
    fixture.older("song-about.db", 100.0);
    fixture.harbour();
    fixture.older("song-about.db", 300.0);
    assert_eq!(sections(&fixture.song(&stored("a"), HARBOUR).unwrap()).len(), 4);
    assert_eq!(fixture.asked(), asked);
    fixture.harbour();
    assert!(fixture.asked() > asked);

    let nothing = Fixture::new(vec![]);
    nothing.harbour();
    let asked = nothing.asked();
    nothing.older("song-about.db", 29.0);
    nothing.harbour();
    assert_eq!(nothing.asked(), asked);
    nothing.older("song-about.db", 2.0);
    nothing.harbour();
    assert!(nothing.asked() > asked);
}

#[test]
fn a_failure_says_so_and_never_replaces_what_was_found() {
    let fixture = Fixture::new(song_pages());
    fixture.down(true);
    assert_eq!(fixture.harbour()["unavailable"], true);
    fixture.down(false);
    fixture.older("song-about.db", 0.05);
    assert_eq!(sections(&fixture.harbour()).len(), 4);
    fixture.down(true);
    let again = Asked {
        refresh: true,
        ..once("a")
    };
    let answer = fixture.song(&again, HARBOUR).unwrap();
    assert_eq!((sections(&answer).len(), answer.get("unavailable")), (4, None));
}

#[test]
fn a_summary_comes_with_sources_of_its_own() {
    let fixture = Fixture::new(vec![]);
    let own = json!({"name": "Interview", "url": "https://example.com/i"});
    let links = json!([own, {"name": "Bad", "url": "javascript:x"}]);
    fixture.summary(
        "song",
        "a",
        json!({"text": " From an interview. ", "basis": "songs", "links": links}),
    );
    let answer = fixture.harbour();
    assert_eq!(
        answer["summary"],
        json!({"text": "From an interview.", "basis": "sources"})
    );
    assert_eq!(answer["links"], json!([own]));
    fixture.summary("song", "a", json!({"text": "The coast.", "basis": "lyrics"}));
    assert_eq!(fixture.harbour()["summary"]["basis"], "lyrics");
}

#[test]
fn an_albums_pages_are_quoted_without_its_tracks_and_charts() {
    let fixture = Fixture::new(album_pages());
    let answer = fixture.record(&once("al"), NIGHTS).unwrap();
    let expected = [
        ("Genius", "About"),
        ("Wikipedia", "Overview"),
        ("Wikipedia", "Background"),
        ("Wikipedia", "Title"),
        ("Wikipedia", "Critical reception"),
    ];
    assert_eq!(sections(&answer), pairs(&expected));
    assert_eq!(
        (&answer["kind"], &answer["released"]),
        (&json!("album"), &json!("July 17, 2015"))
    );
    assert_eq!(
        answer["links"][1]["url"],
        "https://en.wikipedia.org/wiki/Harbour_Nights_(album)"
    );
    let asked = fixture.asked();
    assert_eq!(sections(&fixture.record(&stored("al"), NIGHTS).unwrap()).len(), 5);
    assert!(fixture.record(&stored("other"), NIGHTS).is_none());
    assert_eq!(fixture.asked(), asked);
}

#[test]
fn a_page_of_something_else_is_not_the_albums() {
    for extract in [
        "Harbour Nights is an album by Quiet Engines.",
        "\"Harbour Nights\" is a song by The Velvet Oranges, released as a single.",
        "\"Harbour Nights\" is a song by The Velvet Oranges from their album of the same name.",
    ] {
        let fixture = Fixture::new(album_pages());
        fixture.set(WIKI_PAGE, article("Harbour Nights", extract));
        let answer = fixture.record(&once("al"), NIGHTS).unwrap();
        assert_eq!(sections(&answer), pairs(&[("Genius", "About")]), "{extract}");
    }
}

#[test]
fn an_artists_story_leaves_out_members_and_discography() {
    let fixture = Fixture::new(artist_pages());
    let answer = fixture.record(&once("ar"), CHOIR).unwrap();
    let expected = [
        ("Genius", "About"),
        ("Wikipedia", "Overview"),
        ("Wikipedia", "1997–2001: Formation"),
        ("Wikipedia", "2016–2020: Return"),
    ];
    assert_eq!(sections(&answer), pairs(&expected));
    let village = Fixture::new(artist_pages());
    village.set(
        WIKI_PAGE,
        article("Low Orbit Choir", "Low Orbit Choir is a village in Bulgaria."),
    );
    assert_eq!(
        sections(&village.record(&once("ar"), CHOIR).unwrap()),
        pairs(&[("Genius", "About")])
    );
}

#[test]
fn a_namesake_without_the_artists_songs_is_not_the_artist() {
    let songs = ["Paper Moons".to_string()];
    let choir = Record::Artist {
        name: "Low Orbit Choir",
        songs: &songs,
    };
    let fixture = Fixture::new(artist_pages());
    fixture.set(SONG_SEARCH, hits("song", &[(9, "Paper Moons", "Low Orbit Choir")]));
    let answer = fixture.record(&once("ar"), choir).unwrap();
    assert_eq!(sections(&answer)[0].0, "Wikipedia");
    fixture.set(ARTIST_SEARCH, hits("artist", &[(44, "Low Orbit Choir", "")]));
    fixture.set(
        "https://genius.com/api/artists/44",
        json!({"response": {"artist": {"description": {"plain": "Them."}}}}),
    );
    let answer = fixture.record(&once("ar2"), choir).unwrap();
    assert_eq!(answer["sections"][0]["text"], "Them.");
}

#[test]
fn a_summary_can_set_a_namesakes_pages_aside() {
    let fixture = Fixture::new(artist_pages());
    let own = json!([{"name": "Interview", "url": "https://example.com/i"}]);
    fixture.summary(
        "artist",
        "ar",
        json!({"text": "A producer.", "basis": "songs", "sources": "own", "links": own}),
    );
    let answer = fixture.record(&once("ar"), CHOIR).unwrap();
    assert_eq!((fixture.asked(), answer.get("sections")), (0, None));
    assert_eq!(answer["summary"], json!({"text": "A producer.", "basis": "sources"}));
    assert_eq!(answer["links"], own);
    fixture.summary("album", "al", json!({"text": "Change.", "basis": "songs"}));
    assert_eq!(
        fixture.record(&once("al"), NIGHTS).unwrap()["summary"]["basis"],
        "songs"
    );
}

#[test]
fn a_flag_is_open_until_it_is_taken_back_or_the_summary_written_again() {
    let fixture = Fixture::new(vec![]);
    let flags = Flags::new(fixture.path());
    fixture.summary("song", "abc", json!({"text": "The sea."}));
    std::thread::sleep(std::time::Duration::from_millis(20));
    let flagged = flags.flag(&json!({"kind": "song", "id": "abc", "note": " wrong band ", "title": "Glass Harbour"}));
    assert_eq!(flagged.unwrap(), json!({"flagged": true}));
    assert_eq!(flags.state("song", "abc").unwrap()["note"], "wrong band");
    assert!(flags.state("album", "abc").is_none());
    flags.flag(&json!({"kind": "artist", "id": "xyz"})).unwrap();
    assert_eq!(flags.open().len(), 2);
    std::thread::sleep(std::time::Duration::from_millis(20));
    fixture.summary("song", "abc", json!({"text": "The sea, by the right band."}));
    assert!(flags.state("song", "abc").is_none());
    let cleared = flags
        .flag(&json!({"kind": "artist", "id": "xyz", "clear": true}))
        .unwrap();
    assert_eq!((cleared, flags.open().len()), (json!({"flagged": false}), 0));
    for wrong in [
        json!({"kind": "tune", "id": "a"}),
        json!({"kind": "song", "id": "../a"}),
        json!({"kind": "song"}),
    ] {
        assert_eq!(flags.flag(&wrong).unwrap_err().status, 400);
    }
}
