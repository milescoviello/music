//! Subsonic's answer around every result, in JSON (`f=json`) or XML (the default, and what
//! older clients read), and its errors.

use serde_json::{Map, Value, json};

pub const VERSION: &str = "1.16.1";
pub const SERVER: &str = "sonic";

/// An answer with `status="failed"`: 0 a generic failure, 10 a missing parameter, 40 a wrong
/// username or password, 43 conflicting sign-ins, 44 a wrong API key, 50 not allowed, 70 not
/// found.
#[derive(Debug, Clone, PartialEq)]
pub struct SubsonicError {
    pub code: i64,
    pub message: String,
}

impl SubsonicError {
    pub fn new(code: i64, message: impl Into<String>) -> SubsonicError {
        SubsonicError {
            code,
            message: message.into(),
        }
    }

    pub fn missing(name: &str) -> SubsonicError {
        SubsonicError::new(10, format!("Required parameter is missing: {name}"))
    }

    pub fn not_found(what: &str) -> SubsonicError {
        SubsonicError::new(70, format!("{what} not found"))
    }
}

impl From<rusqlite::Error> for SubsonicError {
    fn from(error: rusqlite::Error) -> SubsonicError {
        SubsonicError::new(0, format!("The library database failed: {error}"))
    }
}

pub fn answer(payload: Map<String, Value>, failed: Option<&SubsonicError>) -> Value {
    let mut body = json!({
        "status": if failed.is_some() { "failed" } else { "ok" },
        "version": VERSION, "type": SERVER, "serverVersion": env!("CARGO_PKG_VERSION"), "openSubsonic": true,
    });
    if let Some(error) = failed {
        body["error"] = json!({"code": error.code, "message": error.message});
    }
    for (key, value) in payload {
        body[key] = value;
    }
    json!({ "subsonic-response": body })
}

/// The same answer as Subsonic's XML: plain values are attributes, objects and lists of
/// objects are elements, and a list of plain values repeats its element with the value as
/// text (`<isrc>...</isrc>`).
pub fn to_xml(document: &Value) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    if let Some(body) = document.get("subsonic-response") {
        element(&mut out, "subsonic-response", body, Some("http://subsonic.org/restapi"));
    }
    out
}

fn element(out: &mut String, name: &str, value: &Value, namespace: Option<&str>) {
    out.push('<');
    out.push_str(name);
    if let Some(namespace) = namespace {
        out.push_str(&format!(" xmlns=\"{namespace}\""));
    }
    let mut children = String::new();
    if let Value::Object(map) = value {
        for (key, item) in map {
            match item {
                Value::Object(_) => element(&mut children, key, item, None),
                Value::Array(entries) => {
                    for entry in entries {
                        if entry.is_object() {
                            element(&mut children, key, entry, None);
                        } else {
                            children.push_str(&format!("<{key}>{}</{key}>", escape(&text(entry))));
                        }
                    }
                }
                Value::Null => {}
                _ => out.push_str(&format!(" {key}=\"{}\"", escape(&text(item)))),
            }
        }
    }
    if children.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        out.push_str(&children);
        out.push_str(&format!("</{name}>"));
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_puts_plain_values_in_attributes_and_lists_in_elements() {
        let mut payload = Map::new();
        payload.insert(
            "song".into(),
            json!({"id": "s1", "title": "Song \"A\" & B", "isrc": ["X1", "X2"], "genres": [{"name": "Rock"}]}),
        );
        let xml = to_xml(&answer(payload, None));
        assert!(
            xml.contains(r#"<song id="s1" title="Song &quot;A&quot; &amp; B">"#),
            "{xml}"
        );
        assert!(xml.contains("<isrc>X1</isrc><isrc>X2</isrc>"));
        assert!(xml.contains(r#"<genres name="Rock"/>"#));
        let failed = to_xml(&answer(Map::new(), Some(&SubsonicError::not_found("Song"))));
        assert!(
            failed.contains(r#"status="failed""#) && failed.contains(r#"<error code="70" message="Song not found"/>"#)
        );
    }
}
