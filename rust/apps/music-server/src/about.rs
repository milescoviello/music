pub mod api;
pub mod flags;
mod looked_up;
pub mod record;
pub mod song;
mod text;
mod web;

use serde::Serialize;
use serde_json::{Map, Value, json};

pub use self::web::Web;

#[derive(Debug, Clone, Serialize)]
struct Section {
    source: String,
    heading: String,
    text: String,
    url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Link {
    name: String,
    url: Option<String>,
}

pub struct Asked<'a> {
    pub id: &'a str,
    pub refresh: bool,
    /// What was looked up before, however old, and nothing fetched: the apps keep About with every
    /// download, which would otherwise send hundreds of lookups to Genius in a row.
    pub stored_only: bool,
}

type Found = Map<String, Value>;

/// The summary's own sources are shown when Genius and Wikipedia did not already give them.
fn answered(names: Value, found: Found, summary: Option<&looked_up::Summary>) -> Value {
    let mut answer = names;
    for (name, value) in found {
        answer[name] = value;
    }
    answer["summary"] = summary.map_or(
        Value::Null,
        |summary| json!({"text": summary.text, "basis": summary.basis}),
    );
    let given = answer["links"].as_array().cloned().unwrap_or_default();
    let is_new = |link: &&Link| given.iter().all(|known| known["url"].as_str() != link.url.as_deref());
    let own = summary.map_or(&[][..], |summary| &summary.links);
    let extra: Vec<Value> = own.iter().filter(is_new).map(|link| json!(link)).collect();
    if !extra.is_empty() {
        answer["links"] = Value::Array([given, extra].concat());
    }
    answer
}

#[cfg(test)]
mod tests;
