use super::*;

struct Counts(HashMap<String, u32>);

impl Plays for Counts {
    fn song(&self, song: &Song) -> u32 {
        self.0.get(&song.id).copied().unwrap_or(0)
    }
    fn album(&self, album: &Album) -> u32 {
        self.0.get(&album.id).copied().unwrap_or(0)
    }
    fn artist(&self, name: &str) -> u32 {
        self.0.get(name).copied().unwrap_or(0)
    }
}

fn song(id: &str, title: &str, artist: &str, album: &str) -> Song {
    Song {
        id: id.into(),
        title: title.into(),
        artist: Some(artist.into()),
        album: Some(album.into()),
        album_id: Some(format!("al-{album}")),
        artist_id: Some(format!("ar-{artist}")),
        ..Default::default()
    }
}

fn index(songs: Vec<Song>, plays: &[(&str, u32)]) -> LibrarySearch {
    let mut artists: Vec<Artist> = Vec::new();
    for s in &songs {
        let name = s.artist.clone().unwrap_or_default();
        if !artists.iter().any(|a| a.name == name) {
            artists.push(Artist {
                id: format!("ar-{name}"),
                name,
                ..Default::default()
            });
        }
    }
    let listing = Listing {
        songs,
        albums: Vec::new(),
        artists,
        built_at: SwiftDate(0.0),
    };
    let counts = Counts(plays.iter().map(|(k, v)| (k.to_string(), *v)).collect());
    LibrarySearch::new(listing, &counts)
}

fn titles(found: &Found) -> Vec<String> {
    found.results.song.iter().flatten().map(|s| s.title.clone()).collect()
}

fn library() -> Vec<Song> {
    vec![
        song("1", "Low Tide", "Glass Harbor", "Tidewater"),
        song("2", "Low Tide (Night Version)", "Glass Harbor", "Tidewater"),
        song("3", "Lower Lights", "Paper Gulls", "Field Lines"),
        song("4", "Lonely Road", "Iron Meadow", "Second Album"),
        song("5", "Pale Orchid", "Mira Vale", "Moth Songs"),
        song("6", "Звёздный сад", "Тестовая группа", "Песни"),
        song("7", "そよかぜの港", "テストバンド", "First Album"),
    ]
}

#[test]
fn the_start_of_a_title_finds_the_song_played_most_first() {
    let found = index(library(), &[("4", 40), ("1", 2)]).search("lo");
    assert_eq!(titles(&found)[0], "Lonely Road");
    let found = index(library(), &[("1", 40), ("4", 2)]).search("lo");
    assert_eq!(titles(&found)[0], "Low Tide");
}

#[test]
fn the_title_itself_comes_before_longer_titles_holding_it() {
    let found = index(library(), &[("2", 3)]).search("low tide");
    assert_eq!(titles(&found)[..2], ["Low Tide", "Low Tide (Night Version)"]);
}

#[test]
fn a_letter_wrong_missing_or_swapped_still_finds_it() {
    let search = index(library(), &[]);
    for typed in ["pale orhcid", "pale orchd", "pake orchid", "palle orchid"] {
        assert_eq!(
            titles(&search.search(typed)).first().map(String::as_str),
            Some("Pale Orchid"),
            "{typed}"
        );
    }
}

#[test]
fn words_from_the_artist_and_the_title_together_find_the_song() {
    let search = index(library(), &[]);
    assert_eq!(titles(&search.search("glass harbor low tide"))[0], "Low Tide");
    assert_eq!(titles(&search.search("tide glass"))[0], "Low Tide");
    assert!(
        titles(&search.search("glass orchid")).is_empty(),
        "every word must be found"
    );
}

#[test]
fn a_name_in_another_script_is_found_by_its_sound_and_the_other_way() {
    let search = index(library(), &[]);
    assert_eq!(titles(&search.search("zvezdnyi sad"))[0], "Звёздный сад");
    assert_eq!(titles(&search.search("звездный"))[0], "Звёздный сад", "ё is е");
    assert_eq!(titles(&search.search("soyokaze"))[0], "そよかぜの港");
    assert_eq!(
        titles(&search.search("ソヨカゼ"))[0],
        "そよかぜの港",
        "katakana finds hiragana"
    );
    assert_eq!(
        titles(&search.search("の港"))[0],
        "そよかぜの港",
        "a word inside a name without spaces"
    );
}

#[test]
fn kana_typed_finds_a_title_filed_in_latin_letters() {
    let mut songs = library();
    songs.push(song("9", "Soyokaze no Minato", "Test Band", "Second Album"));
    let search = index(songs, &[]);
    assert!(titles(&search.search("そよかぜのみなと")).contains(&"Soyokaze no Minato".to_string()));
}

#[test]
fn both_copies_of_a_recording_are_one_result() {
    let mut songs = library();
    songs.push(song("1b", "Low Tide", "Glass Harbor", "Tidewater"));
    let found = index(songs, &[]).search("low tide");
    assert_eq!(titles(&found).iter().filter(|t| *t == "Low Tide").count(), 1);
}

#[test]
fn an_artist_typed_whole_is_the_top_result() {
    let found = index(library(), &[]).search("glass harbor");
    assert!(matches!(found.top, Some(TopResult::Artist(ref a)) if a.name == "Glass Harbor"));
}

#[test]
fn folding_keeps_kana_marks_and_drops_latin_accents() {
    assert_eq!(fold("Café & Crème"), "cafe and creme");
    assert_eq!(fold("ガイド"), "がいど");
    assert_eq!(fold("Ｆｕｌｌ　Ｗｉｄｔｈ"), "full width");
    assert_eq!(latin(&fold("Звёздный сад")), "zvezdnyi sad");
}

#[test]
fn edits_count_a_swap_as_one() {
    let letters = |w: &str| w.chars().collect::<Vec<_>>();
    assert_eq!(text::edits(&letters("orhcid"), &letters("orchid"), 2), 1);
    assert_eq!(text::edits(&letters("orchd"), &letters("orchid"), 2), 1);
    assert_eq!(
        text::edits(&letters("abcdef"), &letters("uvwxyz"), 2),
        3,
        "stops past the limit"
    );
}

#[test]
fn ways_of_spelling_one_sound_are_one() {
    assert_eq!(skeleton("sosedya"), skeleton("sosedia"));
    assert_eq!(skeleton("khorosho"), skeleton("horosho"));
    assert_eq!(skeleton("ulitse"), skeleton("ulice"));
    assert_eq!(
        latin(&fold("Мои соседи")),
        "moi sosedi",
        "a soft sign is not a break between words"
    );
}

#[test]
fn a_title_in_another_script_typed_as_it_sounds_however_spelt() {
    let mut songs = library();
    songs.push(song("8", "Мои соседи", "Тестовая группа", "Песни"));
    let search = index(songs, &[]);
    for typed in ["moi sosedi", "moy sosedy", "moi sosed"] {
        assert_eq!(
            titles(&search.search(typed)).first().map(String::as_str),
            Some("Мои соседи"),
            "{typed}"
        );
    }
}
