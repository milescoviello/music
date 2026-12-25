use serde_json::json;

use super::*;

fn starts(text: &str) -> Vec<(Option<i64>, String)> {
    lines_of(text)
        .into_iter()
        .map(|line| (line.start, line.words))
        .collect()
}

fn line(start: Option<i64>, words: &str) -> Line {
    Line {
        start,
        words: words.into(),
    }
}

#[test]
fn case_accents_and_punctuation_do_not_matter_and_every_script_stays() {
    assert_eq!(normalised("Won’t   WAIT, café!"), "won t wait cafe");
    assert_eq!(normalised("Don't, STOP"), "don t stop");
    assert_eq!(normalised("ねぇ 今日は雨かな"), "ねぇ 今日は雨かな");
    assert_eq!(normalised("Straße Ａ１ ♪"), "strasse a1");
    assert_eq!(normalised("…"), "");
}

#[test]
fn a_lyrics_file_is_read_as_the_library_server_reads_it() {
    let timed =
        "[ar: The Lanterns]\r\n[offset:+200]\r\n[00:05.00][00:20.00]The  chorus\r\n[00:10.5]Verse\n[00:12.00]\n";
    assert_eq!(
        starts(timed),
        [
            (Some(5000), "The chorus".into()),
            (Some(10_500), "Verse".into()),
            (Some(20_000), "The chorus".into())
        ]
    );
    assert_eq!(starts("[1:02:345]a"), [(Some(62_345), "a".into())]);
    assert_eq!(
        starts("[Chorus]\n\n First light \n"),
        [(None, "[Chorus]".into()), (None, "First light".into())]
    );
    assert_eq!(starts("[ti:Nothing]\n"), []);
}

#[test]
fn only_the_first_of_several_stored_lyrics_is_read() {
    let stored = json!([
        {"lang": "eng", "synced": true, "line": [{"start": 0, "value": "one"}, {"start": 5, "value": " "},
            {"start": 2000, "value": "two"}]},
        {"line": [{"value": "zwei"}]}]);
    assert_eq!(
        stored_lines(&stored.to_string()),
        [line(Some(0), "one"), line(Some(2000), "two")]
    );
    let untimed = json!([{"synced": false, "line": [{"start": 0, "value": "one"}]}]);
    assert_eq!(stored_lines(&untimed.to_string()), [line(None, "one")]);
    assert_eq!(stored_lines("one\n\ntwo\n"), [line(None, "one"), line(None, "two")]);
    assert_eq!(stored_lines("[]"), []);
}

#[test]
fn songs_with_lyrics_in_their_tags_are_read_from_the_library() {
    let library = Connection::open_in_memory().unwrap();
    library
        .execute_batch(
            r#"create table media_file (id text, title text, artist text, lyrics text, missing integer);
            insert into media_file values ('1', 'Has', 'A', '[{"line":[{"value":"words here"}]}]', 0),
                ('2', 'Empty', 'A', '[]', 0), ('3', 'None', 'A', null, 0),
                ('4', 'Gone', 'A', '[{"line":[{"value":"words"}]}]', 1), ('5', 'Blank', 'A', '[{"line":[]}]', 0);"#,
        )
        .unwrap();
    let songs = in_tags(&library).unwrap();
    assert_eq!(songs.iter().map(|song| song.id.as_str()).collect::<Vec<_>>(), ["1"]);
}

#[test]
fn what_a_lyrics_site_adds_to_the_words_is_left_out() {
    let words = |lines: &[&str]| lines.iter().map(|words| line(Some(1), words)).collect::<Vec<_>>();
    let copied = words(&[
        "9 ContributorsPaper Moons Lyrics",
        "walkin' home slow",
        "You might also like",
        "the end12Embed",
    ]);
    assert_eq!(without_the_page(copied), words(&["walkin' home slow", "the end"]));
    let page = words(&["7 ContributorsAlbum History Lyrics", "Discographies: Song A, Song B"]);
    assert_eq!(without_the_page(page), []);
    let ordinary = words(&["Contributors to the cause", "we embed it"]);
    assert_eq!(without_the_page(ordinary.clone()), ordinary);
}
