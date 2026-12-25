use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::looked_up::{LookedUp, summary};
use super::text::{
    DISAMBIGUATION, SONG_WORDS, capped, first_name, letters, names, plain, quoted, same_artist, same_title, start,
    words as any_of,
};
use super::web::{self, Web, article_address, words};
use super::{Asked, Found, Link, Section, answered};
use crate::lyrics::lrclib::plain_title;
use crate::reply::Refused;

const MOST_LETTERS: usize = 2000;
const MOST_NOTE_LETTERS: usize = 1500;
const SHORTEST_NOTE: usize = 25;
const MOST_NOTES: usize = 40;
const MOST_PARTS: usize = 5;

static WANTED: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        "background|writing|written|composition|lyric|meaning|theme|inspiration|recording|concept|content|\
         interpretation|origin|development|production|история|создани|текст|背景|制作|歌詞",
    )
});
static UNWANTED: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        "release|chart|personnel|track ?list|video|reference|credit|certif|accolade|cover|live|version|reception|\
         legacy|performance|in popular culture|external|see also|notes",
    )
});

pub struct SongAbout {
    looked_up: LookedUp,
    summaries: PathBuf,
    web: Web,
}

#[derive(Clone, Copy)]
pub struct Song<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub language: Option<&'a str>,
}

impl SongAbout {
    pub fn open(data: &Path, web: Web) -> Result<SongAbout, String> {
        let summaries = data.join("song-about-summaries");
        std::fs::create_dir_all(&summaries).map_err(|e| format!("{}: {e}", summaries.display()))?;
        Ok(SongAbout {
            looked_up: LookedUp::songs(data.join("song-about.db")).map_err(|e| format!("song-about.db: {e}"))?,
            summaries,
            web,
        })
    }

    pub fn answer(&self, asked: &Asked, song: Song) -> Result<Option<Value>, Refused> {
        let found = if asked.stored_only {
            self.looked_up.stored("song", asked.id)?
        } else {
            let fetch = || fetch(&self.web, song);
            Some(self.looked_up.found("song", asked.id, asked.refresh, fetch)?)
        };
        let names = json!({"id": asked.id, "title": song.title, "artist": song.artist, "album": song.album});
        Ok(found.map(|found| {
            let mut summary = summary(&self.summaries, asked.id);
            if let Some(summary) = &mut summary
                && summary.basis != "lyrics"
            {
                summary.basis = "sources".into();
            }
            answered(names, found, summary.as_ref())
        }))
    }
}

fn fetch(web: &Web, song: Song) -> web::Asked<Found> {
    let (mut sections, mut links, mut found) = (Vec::new(), Vec::new(), Found::new());
    let mut notes = Vec::new();
    if let Some((page, referents)) = on_genius(web, song)? {
        let url = page["url"].as_str().map(String::from);
        let about = words(&page["description"]["plain"]);
        if !about.is_empty() && about != "?" {
            sections.push(Section {
                source: "Genius".into(),
                heading: "About".into(),
                text: capped(about, MOST_LETTERS),
                url: url.clone(),
            });
        }
        notes = noted(&referents);
        links.push(Link {
            name: "Genius".into(),
            url,
        });
        let released = words(&page["release_date_for_display"]);
        if !released.is_empty() {
            found.insert("released".into(), json!(released));
        }
        let writers = page["writer_artists"].as_array().into_iter().flatten();
        let writers: Vec<&str> = writers.filter_map(|writer| writer["name"].as_str()).collect();
        if !writers.is_empty() {
            found.insert("writers".into(), json!(writers));
        }
    }
    let is_code = |code: &&str| (2..=3).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_lowercase());
    let own = song.language.filter(is_code).filter(|code| *code != "en");
    for language in ["en"].into_iter().chain(own) {
        let Some((url, parts)) = on_wikipedia(web, song, language)? else {
            continue;
        };
        let source = source_name(language);
        sections.extend(parts.into_iter().map(|(heading, text)| Section {
            source: source.clone(),
            heading: if heading.is_empty() { "Overview".into() } else { heading },
            text,
            url: Some(url.clone()),
        }));
        links.push(Link {
            name: "Wikipedia".into(),
            url: Some(url),
        });
        break;
    }
    found.insert("sections".into(), json!(sections));
    found.insert("notes".into(), json!(notes));
    found.insert("links".into(), json!(links));
    Ok(found)
}

pub fn source_name(language: &str) -> String {
    if language == "en" {
        "Wikipedia".into()
    } else {
        format!("Wikipedia ({language})")
    }
}

/// Left out: the empty, the voted down, those that only repeat their line, and one already shown for
/// another of the same line's repeats.
fn noted(referents: &[Value]) -> Vec<Value> {
    let mut seen: Vec<String> = Vec::new();
    let mut notes = Vec::new();
    for referent in referents {
        let annotation = &referent["annotations"][0];
        let body = words(&annotation["body"]["plain"]);
        let fragment = words(&referent["fragment"]);
        let same = plain(body);
        let is_voted_down = annotation["votes_total"].as_i64().unwrap_or(0) < 0;
        if fragment.is_empty()
            || is_voted_down
            || letters(body) < SHORTEST_NOTE
            || plain(fragment).contains(&same)
            || seen.contains(&same)
        {
            continue;
        }
        seen.push(same);
        let reviewed = matches!(referent["classification"].as_str(), Some("accepted" | "verified"));
        notes.push(
            json!({"fragment": fragment, "text": capped(body, MOST_NOTE_LETTERS), "url": referent["url"],
            "reviewed": reviewed}),
        );
        if notes.len() == MOST_NOTES {
            break;
        }
    }
    notes
}

/// Several pages can share a title, a studio album's and a later live album's: the one on this album
/// is taken, else the first.
fn on_genius(web: &Web, song: Song) -> web::Asked<Option<(Value, Vec<Value>)>> {
    let Song {
        title, artist, album, ..
    } = song;
    let clean = plain_title(title);
    let mut queries = vec![
        format!("{title} {artist}"),
        format!("{clean} {artist}"),
        format!("{clean} {}", first_name(artist)),
    ];
    queries.dedup();
    let is_this = |hit: &Value| {
        let theirs = hit["primary_artist"]["name"].as_str().or(hit["artist_names"].as_str());
        same_title(words(&hit["title"]), title) && same_artist(theirs.unwrap_or(""), artist)
    };
    for query in queries {
        let mut hits = web.genius_hits("song", &query)?;
        hits.retain(is_this);
        if hits.is_empty() {
            continue;
        }
        let mut first = None;
        for hit in hits.iter().take(if album.is_empty() { 1 } else { 3 }) {
            let Some(page) = web.genius_page("song", &hit["id"])? else {
                continue;
            };
            let is_on_it = plain(words(&page["album"]["name"])) == plain(album);
            if is_on_it || first.is_none() {
                first = Some((hit["id"].clone(), page));
            }
            if is_on_it {
                break;
            }
        }
        let Some((id, page)) = first else {
            return Ok(None);
        };
        let notes = web.genius_notes(&id)?;
        return Ok(Some((page, notes)));
    }
    Ok(None)
}

type Article = (String, Vec<(String, String)>);

/// The song's own article: its title starts with the song's, and its opening names the artist and calls
/// it a song.
fn on_wikipedia(web: &Web, song: Song, language: &str) -> web::Asked<Option<Article>> {
    let clean = plain_title(song.title);
    let title = plain(&clean);
    if letters(&title) < 2 {
        return Ok(None);
    }
    for page in web.articles(language, &format!("\"{clean}\" {}", song.artist), "6")? {
        if !plain(&page).starts_with(&title) {
            continue;
        }
        let Some((name, parts)) = web.article(language, &page)? else {
            continue;
        };
        let opening = &parts[0].text;
        let named = plain(opening);
        let is_the_song = !DISAMBIGUATION.is_match(start(opening, 300))
            && names(song.artist).iter().any(|name| named.contains(name.as_str()))
            && SONG_WORDS.is_match(start(opening, 600));
        if is_the_song {
            let parts = quoted(&parts, &WANTED, &UNWANTED, MOST_PARTS, MOST_LETTERS);
            return Ok(Some((article_address(language, &name), parts)));
        }
    }
    Ok(None)
}
