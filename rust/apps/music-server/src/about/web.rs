use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use super::text::{Part, parts};
use crate::fetch::{Failed, Fetch};

const GENIUS: &str = "https://genius.com/api";
const HITS: &str = "5";
const PLAIN: (&str, &str) = ("text_format", "plain");
const IN_AN_ADDRESS: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'_')
    .remove(b'.')
    .remove(b'-')
    .remove(b'~')
    .remove(b'(')
    .remove(b')');

#[derive(Clone)]
pub struct Web(pub Fetch);

pub type Asked<T> = Result<T, Failed>;

pub fn words(value: &Value) -> &str {
    value.as_str().map_or("", str::trim)
}

fn get(fetch: &Fetch, address: &str, query: &[(&str, &str)]) -> Asked<Value> {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(query)
        .finish();
    match fetch(&format!("{address}?{query}")) {
        Err(failed) if failed.status == Some(404) => Ok(Value::Null),
        answer => answer,
    }
}

pub fn article_address(language: &str, title: &str) -> String {
    let title = title.replace(' ', "_");
    format!(
        "https://{language}.wikipedia.org/wiki/{}",
        utf8_percent_encode(&title, IN_AN_ADDRESS)
    )
}

impl Web {
    pub fn genius_hits(&self, kind: &str, query: &str) -> Asked<Vec<Value>> {
        let address = format!("{GENIUS}/search/{kind}");
        let found = get(&self.0, &address, &[("q", query), ("per_page", HITS)])?;
        let sections = found["response"]["sections"].as_array().into_iter().flatten();
        let hits = sections.filter_map(|section| section["hits"].as_array()).flatten();
        Ok(hits
            .filter(|hit| hit["type"] == kind)
            .map(|hit| hit["result"].clone())
            .collect())
    }

    pub fn genius_page(&self, kind: &str, id: &Value) -> Asked<Option<Value>> {
        let mut found = get(&self.0, &format!("{GENIUS}/{kind}s/{id}"), &[PLAIN])?;
        Ok(Some(found["response"][kind].take()).filter(|page| !page.is_null()))
    }

    pub fn genius_notes(&self, song: &Value) -> Asked<Vec<Value>> {
        let query = [("song_id", &*song.to_string()), PLAIN, ("per_page", "50")];
        let mut found = get(&self.0, &format!("{GENIUS}/referents"), &query)?;
        Ok(match found["response"]["referents"].take() {
            Value::Array(notes) => notes,
            _ => Vec::new(),
        })
    }

    pub fn articles(&self, language: &str, query: &str, most: &str) -> Asked<Vec<String>> {
        let address = format!("https://{language}.wikipedia.org/w/api.php");
        let query = [
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query),
            ("srlimit", most),
            ("format", "json"),
        ];
        let found = get(&self.0, &address, &query)?;
        let hits = found["query"]["search"].as_array().into_iter().flatten();
        Ok(hits.map(|hit| words(&hit["title"]).to_string()).collect())
    }

    /// The article's title, after a redirect, and its parts, the opening first.
    pub fn article(&self, language: &str, title: &str) -> Asked<Option<(String, Vec<Part>)>> {
        let address = format!("https://{language}.wikipedia.org/w/api.php");
        let query = [
            ("action", "query"),
            ("prop", "extracts"),
            ("explaintext", "1"),
            ("exsectionformat", "wiki"),
            ("titles", title),
            ("redirects", "1"),
            ("format", "json"),
        ];
        let found = get(&self.0, &address, &query)?;
        let page = found["query"]["pages"]
            .as_object()
            .and_then(|pages| pages.values().next());
        Ok(page.and_then(|page| {
            let parts = parts(page["extract"].as_str().unwrap_or(""));
            let has_an_opening = parts.first().is_some_and(|part| part.heading.is_empty());
            let title = page["title"].as_str().unwrap_or(title);
            has_an_opening.then(|| (title.to_string(), parts))
        }))
    }
}
