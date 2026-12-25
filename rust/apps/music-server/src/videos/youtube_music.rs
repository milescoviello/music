use std::sync::LazyLock;
use std::time::Duration;

use chrono::Utc;
use regex::Regex;
use serde_json::{Value, json};

use crate::fetch;
use crate::names::pattern;

const ADDRESS: &str = "https://music.youtube.com/youtubei/v1";
const PATIENCE: Duration = Duration::from_secs(20);
const RESPONSIVE: &str = "musicResponsiveListItemRenderer";
const TWO_COLUMNS: &str = "twoColumnBrowseResultsRenderer";

static LENGTH: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(\d+:)*\d+:\d+$"));
static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\d{4}$"));
static VIEWS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\d[^ ]* "));

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Songs,
    Videos,
    Albums,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Named {
    pub name: String,
    pub id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub title: String,
    pub artists: Vec<Named>,
    pub album: Option<Named>,
    pub seconds: Option<i64>,
    pub year: Option<String>,
    pub video_id: Option<String>,
    pub kind: Option<String>,
    pub album_kind: Option<String>,
    pub album_id: Option<String>,
    pub cover: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Album {
    pub title: String,
    pub artists: Vec<Named>,
    pub year: Option<String>,
    pub tracks: usize,
    pub songs: Vec<Found>,
}

/// What YouTube Music's own web player asks.
pub struct YouTubeMusic {
    agent: ureq::Agent,
}

fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(String::from)
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn page_id(run: &Value) -> Option<String> {
    text(&run["navigationEndpoint"]["browseEndpoint"]["browseId"])
}

fn runs(item: &Value, column: usize) -> &[Value] {
    items(&item["flexColumns"][column]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"])
}

pub fn seconds(length: &str) -> Option<i64> {
    LENGTH.is_match(length).then_some(())?;
    length
        .split(':')
        .try_fold(0, |total, part| Some(total * 60 + part.parse::<i64>().ok()?))
}

fn largest(thumbnails: &Value) -> Option<String> {
    let thumbnails = &thumbnails["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"];
    let largest = items(thumbnails)
        .iter()
        .rev()
        .max_by_key(|picture| picture["width"].as_i64().unwrap_or(0));
    text(&largest?["url"])
}

/// A line under a title: its parts are told apart by where they lead and how they look, with a
/// separator between each two.
fn read_runs(found: &mut Found, runs: &[Value]) {
    for run in runs.iter().step_by(2) {
        let words = run["text"].as_str().unwrap_or("");
        if run.get("navigationEndpoint").is_some() {
            let named = Named {
                name: words.into(),
                id: page_id(run),
            };
            let is_album = named
                .id
                .as_ref()
                .is_some_and(|id| id.starts_with("MPRE") || id.contains("release_detail"));
            if is_album {
                found.album = Some(named);
            } else {
                found.artists.push(named);
            }
        } else if LENGTH.is_match(words) {
            found.seconds = seconds(words);
        } else if YEAR.is_match(words) {
            found.year = Some(words.into());
        } else if !VIEWS.is_match(words) && !words.is_empty() {
            found.artists.push(Named {
                name: words.into(),
                id: None,
            });
        }
    }
}

/// The line can open with what the thing is ("Song", "Album"), which leads nowhere, before its artist.
fn without_the_kind(runs: &[Value]) -> &[Value] {
    let leads = |at: usize| runs.get(at).is_some_and(|run| run.get("navigationEndpoint").is_some());
    let words = runs.first().and_then(|run| run["text"].as_str()).unwrap_or("");
    let is_words = !LENGTH.is_match(words) && !YEAR.is_match(words) && !VIEWS.is_match(words);
    let is_apart = runs.get(1).is_some_and(|run| run["text"] == " • ");
    if runs.len() > 2 && !leads(0) && is_words && is_apart {
        &runs[2..]
    } else {
        runs
    }
}

fn found(item: &Value, kind: Kind) -> Found {
    let play = &item["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"];
    let watch = &play["playNavigationEndpoint"]["watchEndpoint"];
    let mut found = Found {
        title: runs(item, 0)
            .first()
            .and_then(|run| text(&run["text"]))
            .unwrap_or_default(),
        cover: largest(item),
        ..Found::default()
    };
    let mut line = runs(item, 1).to_vec();
    if !runs(item, 2).is_empty() {
        line.push(json!({"text": ""}));
        line.extend_from_slice(runs(item, 2));
    }
    if kind == Kind::Albums {
        found.album_kind = line.first().and_then(|run| text(&run["text"]));
        found.album_id = page_id(item);
    } else {
        found.video_id = text(&watch["videoId"]);
        let configs = &watch["watchEndpointMusicSupportedConfigs"]["watchEndpointMusicConfig"];
        found.kind = text(&configs["musicVideoType"]);
    }
    read_runs(&mut found, without_the_kind(&line));
    found
}

fn search_results(answer: &Value, kind: Kind) -> Vec<Found> {
    let tab = &answer["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"];
    let whole = if tab.is_null() { &answer["contents"] } else { tab };
    let sections = items(&whole["sectionListRenderer"]["contents"]);
    let shelves = sections.iter().flat_map(|section| {
        let shelf = ["musicShelfRenderer", "itemSectionRenderer"].map(|name| items(&section[name]["contents"]));
        shelf.concat()
    });
    let rows = shelves.filter_map(|mut row| row.get_mut(RESPONSIVE).map(Value::take));
    rows.map(|row| found(&row, kind)).collect()
}

fn album(answer: &Value) -> Option<Album> {
    let columns = &answer["contents"][TWO_COLUMNS];
    let first = &columns["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0];
    let header = &first["musicResponsiveHeaderRenderer"];
    let title = text(&header["title"]["runs"][0]["text"])?;
    let mut about = Found::default();
    read_runs(&mut about, items(&header["subtitle"]["runs"]).get(2..).unwrap_or(&[]));
    let mut by = Found::default();
    read_runs(&mut by, items(&header["straplineTextOne"]["runs"]));
    let shelf = &columns["secondaryContents"]["sectionListRenderer"]["contents"][0]["musicShelfRenderer"];
    let songs: Vec<Found> = items(&shelf["contents"])
        .iter()
        .filter_map(|row| row.get(RESPONSIVE))
        .map(|row| {
            let mut song = Found {
                title: runs(row, 0)
                    .first()
                    .and_then(|run| text(&run["text"]))
                    .unwrap_or_default(),
                ..Found::default()
            };
            read_runs(&mut song, runs(row, 1));
            let length = &row["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"];
            let length = length["simpleText"].as_str().or(length["runs"][0]["text"].as_str());
            song.seconds = length.and_then(seconds);
            song
        })
        .collect();
    let counted = items(&header["secondSubtitle"]["runs"]);
    let digits: String = counted
        .first()
        .filter(|_| counted.len() > 1)
        .map_or_else(String::new, |run| {
            run["text"]
                .as_str()
                .unwrap_or("")
                .chars()
                .filter(char::is_ascii_digit)
                .collect()
        });
    Some(Album {
        title,
        artists: by.artists,
        year: about.year,
        tracks: digits.parse().unwrap_or(songs.len()),
        songs,
    })
}

impl Default for YouTubeMusic {
    fn default() -> YouTubeMusic {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(PATIENCE))
            .user_agent(fetch::PROJECT);
        YouTubeMusic {
            agent: config.build().into(),
        }
    }
}

impl YouTubeMusic {
    fn ask(&self, call: &str, mut body: Value) -> Result<Value, String> {
        let version = Utc::now().format("1.%Y%m%d.01.00").to_string();
        body["context"] =
            json!({"client": {"clientName": "WEB_REMIX", "clientVersion": version, "hl": "en"}, "user": {}});
        let mut answer = self
            .agent
            .post(format!("{ADDRESS}/{call}?alt=json"))
            .header("Content-Type", "application/json")
            .header("Origin", "https://music.youtube.com")
            .send(body.to_string())
            .map_err(|e| format!("YouTube Music: {e}"))?;
        let answer = answer.body_mut().read_to_vec().map_err(|e| e.to_string())?;
        serde_json::from_slice(&answer).map_err(|e| e.to_string())
    }

    pub fn search(&self, query: &str, kind: Kind) -> Result<Vec<Found>, String> {
        let only = match kind {
            Kind::Songs => "II",
            Kind::Videos => "IQ",
            Kind::Albums => "IY",
        };
        let params = format!("EgWKAQ{only}AWoMEA4QChADEAQQCRAF");
        let answer = self.ask("search", json!({"query": query, "params": params}))?;
        Ok(search_results(&answer, kind))
    }

    pub fn album(&self, id: &str) -> Result<Option<Album>, String> {
        Ok(album(&self.ask("browse", json!({"browseId": id}))?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(runs: Value) -> Value {
        json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": runs}}})
    }

    fn leads(words: &str, id: &str) -> Value {
        json!({"text": words, "navigationEndpoint": {"browseEndpoint": {"browseId": id}}})
    }

    fn row(columns: Value) -> Value {
        json!({RESPONSIVE: {"flexColumns": columns,
            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_1"}},
            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "small", "width": 60},
                {"url": "big", "width": 544}]}}},
            "overlay": {"musicItemThumbnailOverlayRenderer": {"content": {"musicPlayButtonRenderer":
                {"playNavigationEndpoint": {"watchEndpoint": {"videoId": "abcdefghijk",
                    "watchEndpointMusicSupportedConfigs": {"watchEndpointMusicConfig": {"musicVideoType": "KIND"}}}}}}}}}})
    }

    fn dot() -> Value {
        json!({"text": " • "})
    }

    fn searched(row: Value, kind: Kind) -> Found {
        let shelf = json!({"musicShelfRenderer": {"contents": [row]}});
        let content = json!({"sectionListRenderer": {"contents": [{"messageRenderer": {}}, shelf]}});
        let answer =
            json!({"contents": {"tabbedSearchResultsRenderer": {"tabs": [{"tabRenderer": {"content": content}}]}}});
        search_results(&answer, kind).remove(0)
    }

    #[test]
    fn a_song_has_its_artists_album_and_length() {
        let line = json!([{"text": "Song"}, dot(), leads("Glass Harbor", "UC1"), {"text": " & "}, {"text": "Mira Vale"},
            dot(), leads("Salt Year", "MPREb_1"), dot(), {"text": "4:01"}]);
        let found = searched(
            row(json!([
                column(json!([{"text": "Low Tide"}])),
                column(line),
                column(json!([{"text": "8M plays"}]))
            ])),
            Kind::Songs,
        );
        assert_eq!(
            found
                .artists
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>(),
            ["Glass Harbor", "Mira Vale"]
        );
        assert_eq!(
            (found.title.as_str(), found.seconds, found.cover.as_deref()),
            ("Low Tide", Some(241), Some("big"))
        );
        assert_eq!(found.album.unwrap().id.as_deref(), Some("MPREb_1"));
        assert_eq!(
            (found.video_id.as_deref(), found.kind.as_deref()),
            (Some("abcdefghijk"), Some("KIND"))
        );
    }

    #[test]
    fn an_album_has_its_kind_year_and_page() {
        let line = json!([{"text": "EP"}, dot(), leads("Glass Harbor", "UC1"), dot(), {"text": "2009"}]);
        let found = searched(
            row(json!([column(json!([{"text": "Salt Year"}])), column(line)])),
            Kind::Albums,
        );
        assert_eq!(
            (found.album_kind.as_deref(), found.year.as_deref()),
            (Some("EP"), Some("2009"))
        );
        assert_eq!((found.album_id.as_deref(), found.artists.len()), (Some("MPREb_1"), 1));
    }

    #[test]
    fn an_albums_page_lists_its_songs() {
        let song = |title: &str, by: Value| {
            let mut row = row(json!([column(json!([{"text": title}])), column(by)]));
            row[RESPONSIVE]["fixedColumns"] = json!([{"musicResponsiveListItemFixedColumnRenderer":
                {"text": {"runs": [{"text": "1:02:03"}]}}}]);
            row
        };
        let header = json!({"title": {"runs": [{"text": "Salt Year"}]},
            "subtitle": {"runs": [{"text": "Album"}, dot(), {"text": "2009"}]},
            "straplineTextOne": {"runs": [leads("Glass Harbor", "UC1")]},
            "secondSubtitle": {"runs": [{"text": "12 songs"}, dot(), {"text": "40 minutes"}]}});
        let shelf =
            json!({"contents": [song("Low Tide", json!([])), song("Paper Moons", json!([leads("Guest", "UC2")]))]});
        let page = json!({"contents": {TWO_COLUMNS: {
            "tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicResponsiveHeaderRenderer": header}]}}}}],
            "secondaryContents": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": shelf}]}}}}});
        let album = album(&page).unwrap();
        assert_eq!(
            (album.title.as_str(), album.year.as_deref(), album.tracks),
            ("Salt Year", Some("2009"), 12)
        );
        assert_eq!((album.songs[0].seconds, album.songs[0].artists.len()), (Some(3723), 0));
        assert_eq!(album.songs[1].artists[0].name, "Guest");
        assert_eq!(super::album(&json!({})), None);
    }
}
