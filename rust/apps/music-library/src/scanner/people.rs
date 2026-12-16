//! A song's participants as the copied rows name them: each role's people with their ids, sort
//! names and MusicBrainz ids paired by place, the album artists being the artists when the file
//! names none, and performers with what they played or sang.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::ids;
use super::tags::{FileTags, split};

/// The roles besides artist and album artist.
pub const ROLES: &[&str] = &[
    "composer",
    "lyricist",
    "arranger",
    "conductor",
    "engineer",
    "mixer",
    "producer",
    "remixer",
    "djmixer",
    "director",
    "performer",
];
pub const UNKNOWN_ARTIST: &str = "[Unknown Artist]";
pub const VARIOUS_ARTISTS: &str = "Various Artists";
const VARIOUS_ARTISTS_MBID: &str = "89ad4ac3-39f7-470e-963a-56509c546377";
/// What separates the names in one ARTIST or ALBUMARTIST value, and in one value of the other roles.
const ARTIST_SEPARATORS: &[&str] = &[" / ", " feat. ", " feat ", " ft. ", " ft ", "; "];
const ROLE_SEPARATORS: &[&str] = &["/", ";"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub sort: String,
    pub mbid: String,
    pub sub_role: String,
}

/// True as a tag writes it: `1`, `t` or `true` in any case.
pub fn is_true(value: &str) -> bool {
    matches!(value, "1" | "t" | "T" | "true" | "TRUE" | "True")
}

/// A role's values: from the multi-valued tag (`artists`) when there is one, else from the plain
/// one, whose single value is split into names.
fn artist_values(tags: &FileTags, many: &str, one: &str) -> Vec<String> {
    let many = tags.all(many);
    if !many.is_empty() {
        return many;
    }
    let one = tags.all(one);
    if one.len() == 1 {
        split(&one, ARTIST_SEPARATORS)
    } else {
        one
    }
}

/// People from names, each paired with the sort name and id in the same place, each once.
fn people(names: Vec<String>, sorts: &[String], mbids: &[String]) -> Vec<Person> {
    let mut listed: Vec<Person> = Vec::new();
    for (place, name) in names.into_iter().enumerate() {
        let id = ids::artist(&name);
        if listed.iter().any(|p| p.id == id) {
            continue;
        }
        listed.push(Person {
            id,
            name,
            sort: sorts.get(place).cloned().unwrap_or_default(),
            mbid: mbids.get(place).cloned().unwrap_or_default(),
            sub_role: String::new(),
        });
    }
    listed
}

fn performers(tags: &FileTags) -> Vec<Person> {
    let mut listed: Vec<Person> = Vec::new();
    for (sub_role, value) in &tags.performers {
        for name in split(std::slice::from_ref(value), ROLE_SEPARATORS) {
            let id = ids::artist(&name);
            if !listed.iter().any(|p| p.id == id && p.sub_role == *sub_role) {
                listed.push(Person {
                    id,
                    name,
                    sub_role: sub_role.clone(),
                    ..Default::default()
                });
            }
        }
    }
    listed
}

/// Every role the song has, with its people.
pub fn cast(tags: &FileTags) -> BTreeMap<String, Vec<Person>> {
    let mut names = artist_values(tags, "artists", "artist");
    if names.is_empty() {
        names.push(UNKNOWN_ARTIST.into());
    }
    let artists = people(
        names,
        &artist_values(tags, "artistssort", "artistsort"),
        &tags.all("musicbrainz_artistid"),
    );
    let mut names = artist_values(tags, "albumartists", "albumartist");
    if names.is_empty() {
        names.push(UNKNOWN_ARTIST.into());
    }
    let mut album_artists = people(
        names,
        &artist_values(tags, "albumartistssort", "albumartistsort"),
        &tags.all("musicbrainz_albumartistid"),
    );
    if album_artists.len() == 1 && album_artists[0].name == UNKNOWN_ARTIST {
        album_artists = if is_true(&tags.first("compilation")) {
            people(vec![VARIOUS_ARTISTS.into()], &[], &[VARIOUS_ARTISTS_MBID.into()])
        } else {
            artists.clone()
        };
    }
    let mut cast = BTreeMap::from([
        ("artist".to_string(), artists),
        ("albumartist".to_string(), album_artists),
    ]);
    for role in ROLES {
        let listed = match *role {
            "performer" => performers(tags),
            "composer" | "lyricist" => people(
                split(&tags.all(role), ROLE_SEPARATORS),
                &tags.all(&format!("{role}sort")),
                &tags.all(&format!("musicbrainz_{role}id")),
            ),
            other => people(
                split(&tags.all(other), ROLE_SEPARATORS),
                &[],
                &tags.all(&format!("musicbrainz_{other}id")),
            ),
        };
        if !listed.is_empty() {
            cast.insert(role.to_string(), listed);
        }
    }
    // A person without a MusicBrainz id takes the one an artist or album artist of that name has.
    let known: Vec<(String, String)> = ["artist", "albumartist"]
        .iter()
        .flat_map(|role| cast[*role].iter())
        .filter(|p| !p.mbid.is_empty())
        .map(|p| (p.name.clone(), p.mbid.clone()))
        .collect();
    for person in cast.values_mut().flatten().filter(|p| p.mbid.is_empty()) {
        if let Some((_, mbid)) = known.iter().rev().find(|(name, _)| *name == person.name) {
            person.mbid = mbid.clone();
        }
    }
    cast
}

/// The participants column: each role's people by id and name, performers with their role.
pub fn participants(cast: &BTreeMap<String, Vec<Person>>) -> Map<String, Value> {
    cast.iter()
        .map(|(role, listed)| {
            let entries = listed
                .iter()
                .map(|p| {
                    let mut entry = json!({"id": p.id, "name": p.name});
                    if !p.sub_role.is_empty() {
                        entry["subRole"] = json!(p.sub_role);
                    }
                    entry
                })
                .collect();
            (role.clone(), Value::Array(entries))
        })
        .collect()
}

fn in_role_order(cast: &BTreeMap<String, Vec<Person>>) -> impl Iterator<Item = &Person> {
    ["albumartist", "artist"]
        .iter()
        .chain(ROLES)
        .flat_map(move |role| cast.get(*role).into_iter().flatten())
}

/// Every participant's name, each followed by its sort name, once each: what searches for
/// people match.
pub fn search_names(cast: &BTreeMap<String, Vec<Person>>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for person in in_role_order(cast) {
        for text in [&person.name, &person.sort] {
            if !text.is_empty() && !names.contains(text) {
                names.push(text.clone());
            }
        }
    }
    names
}

/// Each artist the song names, once.
pub fn artist_rows(cast: &BTreeMap<String, Vec<Person>>) -> Vec<Person> {
    let mut rows: Vec<Person> = Vec::new();
    for person in in_role_order(cast) {
        if !rows.iter().any(|r| r.id == person.id) {
            rows.push(Person {
                sub_role: String::new(),
                ..person.clone()
            });
        }
    }
    rows
}

/// The display artist and album artist: the tags as written, joined, else the first participant.
pub fn display(tags: &FileTags, cast: &BTreeMap<String, Vec<Person>>) -> (String, String) {
    let shown = |one: &str, many: &str| {
        [tags.all(one), tags.all(many)]
            .into_iter()
            .find(|v| !v.is_empty())
            .map(|v| v.join(" • "))
    };
    (
        shown("artist", "artists").unwrap_or_else(|| cast["artist"][0].name.clone()),
        shown("albumartist", "albumartists").unwrap_or_else(|| cast["albumartist"][0].name.clone()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(pairs: &[(&str, &[&str])]) -> FileTags {
        FileTags {
            tags: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn one_artist_value_is_split_and_the_album_artists_are_the_artists_when_none_is_named() {
        let mut file = tags(&[
            ("artist", &["Artist A feat. Artist B"]),
            ("artistsort", &["A, Artist feat. B, Artist"]),
            ("musicbrainz_artistid", &["00000000-0000-0000-0000-00000000000a"]),
            ("composer", &["Composer A/Artist A"]),
        ]);
        file.performers = vec![
            ("Vocals".into(), "Artist A".into()),
            ("".into(), "Artist B; Artist C".into()),
        ];
        let cast = cast(&file);
        let names = |role: &str| -> Vec<&str> { cast[role].iter().map(|p| p.name.as_str()).collect() };
        assert_eq!(names("artist"), ["Artist A", "Artist B"]);
        assert_eq!(names("albumartist"), ["Artist A", "Artist B"]);
        assert_eq!(cast["albumartist"][0].sort, "A, Artist");
        assert_eq!(names("composer"), ["Composer A", "Artist A"]);
        assert_eq!(cast["composer"][1].mbid, "00000000-0000-0000-0000-00000000000a");
        assert_eq!(names("performer"), ["Artist A", "Artist B", "Artist C"]);
        let column = participants(&cast);
        assert_eq!(column["performer"][0]["subRole"], "Vocals");
        assert!(column["performer"][1].get("subRole").is_none());
        assert_eq!(
            display(&file, &cast),
            ("Artist A feat. Artist B".into(), "Artist A".into())
        );
        assert_eq!(
            search_names(&cast),
            [
                "Artist A",
                "A, Artist",
                "Artist B",
                "B, Artist",
                "Composer A",
                "Artist C"
            ]
        );
        assert_eq!(artist_rows(&cast).len(), 4);
    }

    #[test]
    fn a_compilation_without_album_artists_is_various_artists() {
        let cast = cast(&tags(&[("artist", &["Artist A"]), ("compilation", &["1"])]));
        assert_eq!(cast["albumartist"][0].name, VARIOUS_ARTISTS);
        assert_eq!(cast["albumartist"][0].mbid, VARIOUS_ARTISTS_MBID);
    }
}
