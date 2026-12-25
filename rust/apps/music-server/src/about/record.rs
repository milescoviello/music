use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::looked_up::{LookedUp, Summary, summary};
use super::song::source_name;
use super::text::{
    DISAMBIGUATION, Part, SONG_WORDS, capped, first_name, letters, names, plain, quoted, same_album, same_artist,
    same_name, start, words as any_of,
};
use super::web::{self, Web, article_address, words};
use super::{Asked, Found, Link, Section, answered};
use crate::lyrics::lrclib::plain_title;
use crate::names::pattern;
use crate::reply::Refused;

const MOST_LETTERS: usize = 2400;
const MOST_PARTS: usize = 7;

static ALBUM_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        r"\b(album|EP|extended play|mixtape|mini-album|compilation|soundtrack|LP|record)s?\b|альбом|アルバム|専輯|专辑|앨범",
    )
});
/// Music words only: "group", "act" or "artist" alone say as much about a painter.
static ARTIST_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        r"\b(band|musician|singer|rapper|songwriter|vocalist|guitarist|pianist|drummer|bassist|composer|record producer|DJ|disc jockey|VTuber|virtual YouTuber|idol|orchestra|supergroup|(?:musical|music|rock|pop|hip[- ]hop|punk|metal|indie|electronic|folk|jazz|girl|boy|idol|vocal|rap|dance|synth-?pop|J-pop|K-pop)(?: music)? (?:group|duo|trio|act|project|collective|ensemble|unit))s?\b|групп|певе|певиц|музыкант|исполнител|歌手|バンド|音楽グループ|アイドル|ユニット|歌い手|作曲家|シンガー|가수|밴드|그룹",
    )
});
static ALBUM_WANTED: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        "background|recording|production|writing|written|composition|music|lyric|theme|concept|title|artwork|packaging|\
         inspiration|development|content|style|reception|legacy|история|запис|背景|制作|音楽性",
    )
});
static ALBUM_UNWANTED: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        "track ?list|personnel|chart|certif|release history|reference|external|see also|notes|accolade|ranking|sales|\
         commercial|tour|video|credit|year-end|weekly|bonus|edition|участники|клип",
    )
});
static ARTIST_WANTED: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        r"history|background|early|career|formation|biography|origin|style|influence|artistry|legacy|image|sound|\d{4}|история|経歴|来歴|音楽性",
    )
});
static ARTIST_UNWANTED: LazyLock<Regex> = LazyLock::new(|| {
    any_of(
        "discograph|member|personnel|line-?up|award|accolade|nominat|tour|reference|external|see also|notes|filmograph|\
         bibliograph|video|lawsuit|legal|controvers|personal life|philanthrop|endorse|equipment|gear",
    )
});
static LAST_BRACKET: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*\([^)]*\)$"));

#[derive(Clone, Copy)]
pub enum Record<'a> {
    Album {
        name: &'a str,
        artist: &'a str,
    },
    /// `songs` tell the artist from a namesake: Genius has several pages of some names.
    Artist {
        name: &'a str,
        songs: &'a [String],
    },
}

impl Record<'_> {
    fn kind(&self) -> &'static str {
        match self {
            Record::Album { .. } => "album",
            Record::Artist { .. } => "artist",
        }
    }
}

pub struct RecordAbout {
    looked_up: LookedUp,
    data: PathBuf,
    web: Web,
}

struct Page {
    text: String,
    url: Option<String>,
    released: Option<String>,
}

struct Article {
    language: &'static str,
    url: String,
    parts: Vec<(String, String)>,
}

fn folder(data: &Path, kind: &str) -> PathBuf {
    data.join(format!("{kind}-about-summaries"))
}

impl RecordAbout {
    pub fn open(data: &Path, web: Web) -> Result<RecordAbout, String> {
        for kind in ["album", "artist"] {
            let folder = folder(data, kind);
            std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        Ok(RecordAbout {
            looked_up: LookedUp::records(data.join("record-about.db")).map_err(|e| format!("record-about.db: {e}"))?,
            data: data.into(),
            web,
        })
    }

    fn summary(&self, record: Record, id: &str) -> Option<Summary> {
        let kind = record.kind();
        let mut summary = summary(&folder(&self.data, kind), id)?;
        if kind == "artist" || summary.basis != "songs" {
            summary.basis = "sources".into();
        }
        Some(summary)
    }

    /// A summary can say that the pages its name finds are someone else's: then it is the whole answer.
    pub fn answer(&self, asked: &Asked, record: Record) -> Result<Option<Value>, Refused> {
        let summary = self.summary(record, asked.id);
        let kind = record.kind();
        let found = if summary.as_ref().is_some_and(|summary| summary.is_all_there_is) {
            Found::new()
        } else if asked.stored_only {
            match self.looked_up.stored(kind, asked.id)? {
                None if summary.is_none() => return Ok(None),
                found => found.unwrap_or_default(),
            }
        } else {
            let fetch = || fetch(&self.web, record);
            self.looked_up.found(kind, asked.id, asked.refresh, fetch)?
        };
        let (title, artist) = match record {
            Record::Album { name, artist } => (name, artist),
            Record::Artist { name, .. } => (name, name),
        };
        let names = json!({"id": asked.id, "kind": kind, "title": title, "artist": artist});
        Ok(Some(answered(names, found, summary.as_ref())))
    }
}

fn fetch(web: &Web, record: Record) -> web::Asked<Found> {
    let (mut sections, mut links, mut found) = (Vec::new(), Vec::new(), Found::new());
    let (page, article) = match record {
        Record::Album { name, artist } => (album_on_genius(web, name, artist)?, album_article(web, name, artist)?),
        Record::Artist { name, songs } => (artist_on_genius(web, name, songs)?, artist_article(web, name)?),
    };
    if let Some(page) = page {
        if !page.text.is_empty() && page.text != "?" {
            sections.push(Section {
                source: "Genius".into(),
                heading: "About".into(),
                text: capped(&page.text, MOST_LETTERS),
                url: page.url.clone(),
            });
        }
        links.push(Link {
            name: "Genius".into(),
            url: page.url,
        });
        if let Some(released) = page.released {
            found.insert("released".into(), json!(released));
        }
    }
    if let Some(article) = article {
        let source = source_name(article.language);
        sections.extend(article.parts.into_iter().map(|(heading, text)| Section {
            source: source.clone(),
            heading: if heading.is_empty() { "Overview".into() } else { heading },
            text,
            url: Some(article.url.clone()),
        }));
        links.push(Link {
            name: source,
            url: Some(article.url),
        });
    }
    found.insert("sections".into(), json!(sections));
    found.insert("links".into(), json!(links));
    Ok(found)
}

fn page(page: &Value, hit: &Value, text: &Value) -> Page {
    let filled = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(String::from);
    Page {
        text: words(text).into(),
        url: filled(&page["url"]).or_else(|| filled(&hit["url"])),
        released: filled(&page["release_date_for_display"]),
    }
}

fn album_on_genius(web: &Web, name: &str, artist: &str) -> web::Asked<Option<Page>> {
    let mut queries = vec![
        format!("{name} {artist}"),
        format!("{} {}", plain_title(name), first_name(artist)),
    ];
    queries.dedup();
    for query in queries {
        let hits = web.genius_hits("album", &query)?;
        let is_this =
            |hit: &&Value| same_album(words(&hit["name"]), name) && same_artist(words(&hit["artist"]["name"]), artist);
        if let Some(hit) = hits.iter().find(is_this) {
            let album = web.genius_page("album", &hit["id"])?;
            return Ok(album.map(|album| {
                let text = &album["description_annotation"]["annotations"][0]["body"]["plain"];
                page(&album, hit, text)
            }));
        }
    }
    Ok(None)
}

fn artist_on_genius(web: &Web, name: &str, songs: &[String]) -> web::Asked<Option<Page>> {
    let hits = web.genius_hits("artist", name)?;
    for hit in hits.iter().filter(|hit| same_name(words(&hit["name"]), name)).take(3) {
        if !songs.is_empty() && !has_a_song(web, &hit["id"], name, songs)? {
            continue;
        }
        let artist = web.genius_page("artist", &hit["id"])?;
        return Ok(artist.map(|artist| Page {
            released: None,
            ..page(&artist, hit, &artist["description"]["plain"])
        }));
    }
    Ok(None)
}

fn has_a_song(web: &Web, id: &Value, name: &str, songs: &[String]) -> web::Asked<bool> {
    for title in songs.iter().take(3) {
        let hits = web.genius_hits("song", &format!("{title} {name}"))?;
        if hits.iter().any(|hit| &hit["primary_artist"]["id"] == id) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// English first, then the language of the script the name is written in.
fn languages(name: &str) -> Vec<&'static str> {
    let own = name.chars().find_map(|letter| match letter {
        '\u{400}'..='\u{4ff}' => Some("ru"),
        '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' => Some("ja"),
        '\u{ac00}'..='\u{d7af}' => Some("ko"),
        _ => None,
    });
    std::iter::once("en").chain(own).collect()
}

type Fits<'a> = &'a dyn Fn(&str, &[Part], &str) -> Option<Vec<(String, String)>>;

fn first_that_fits(
    web: &Web,
    language: &'static str,
    titles: Vec<String>,
    query: &str,
    fits: Fits,
) -> web::Asked<Option<Article>> {
    let mut tried: HashSet<String> = HashSet::new();
    let mut waiting = titles;
    for is_searched in [false, true] {
        if is_searched {
            waiting = web.articles(language, query, "5")?;
        }
        for candidate in std::mem::take(&mut waiting) {
            if !tried.insert(candidate.clone()) {
                continue;
            }
            let Some((title, parts)) = web.article(language, &candidate)? else {
                continue;
            };
            if title != candidate && !tried.insert(title.clone()) {
                continue;
            }
            let opening = &parts[0].text;
            if DISAMBIGUATION.is_match(start(opening, 300)) {
                continue;
            }
            if let Some(parts) = fits(&title, &parts, opening) {
                return Ok(Some(Article {
                    language,
                    url: article_address(language, &title),
                    parts,
                }));
            }
        }
    }
    Ok(None)
}

/// The title track's page names the album too, after calling itself a song.
fn album_article(web: &Web, name: &str, artist: &str) -> web::Asked<Option<Article>> {
    let clean = plain_title(name);
    let title = plain(&clean);
    if letters(&title) < 2 {
        return Ok(None);
    }
    let fits = |page: &str, parts: &[Part], opening: &str| {
        let album = ALBUM_WORDS.find(start(opening, 600))?;
        let named = plain(start(opening, 800));
        let is_this = plain(page).starts_with(&title)
            && names(artist).iter().any(|name| named.contains(name.as_str()))
            && !SONG_WORDS.is_match(&opening[..album.start()]);
        is_this.then(|| quoted(parts, &ALBUM_WANTED, &ALBUM_UNWANTED, MOST_PARTS, MOST_LETTERS))
    };
    for language in languages(&format!("{name} {artist}")) {
        let word = match language {
            "ru" => "альбом",
            "ja" => "アルバム",
            "ko" => "앨범",
            _ => "album",
        };
        let mut titles = vec![format!("{clean} ({word})"), clean.clone()];
        let mut query = format!("\"{clean}\" {artist}");
        if language == "en" {
            titles.insert(0, format!("{clean} ({artist} album)"));
            titles.insert(2, format!("{clean} (EP)"));
            query += " album";
        }
        if let Some(found) = first_that_fits(web, language, titles, &query, &fits)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn artist_article(web: &Web, name: &str) -> web::Asked<Option<Article>> {
    if letters(&plain(name)) < 2 {
        return Ok(None);
    }
    let fits = |page: &str, parts: &[Part], opening: &str| {
        let is_this = same_name(page, name) || same_name(&LAST_BRACKET.replace(page, ""), name);
        (is_this && ARTIST_WORDS.is_match(start(opening, 500)))
            .then(|| quoted(parts, &ARTIST_WANTED, &ARTIST_UNWANTED, MOST_PARTS, MOST_LETTERS))
    };
    for language in languages(name) {
        let kinds: &[&str] = match language {
            "ru" => &["группа", "певец", "певица"],
            "ja" => &["バンド", "歌手", "ユニット"],
            "ko" => &["가수", "밴드"],
            _ => &["band", "musician", "singer", "rapper", "group", "duo"],
        };
        let titles = kinds.iter().map(|kind| format!("{name} ({kind})"));
        let titles = std::iter::once(name.to_string()).chain(titles).collect();
        let mut query = format!("\"{name}\"");
        if language == "en" {
            query += " band";
        }
        if let Some(found) = first_that_fits(web, language, titles, &query, &fits)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}
