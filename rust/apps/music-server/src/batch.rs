use std::collections::BTreeSet;
use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MOST_IDS: usize = 100;
const FEWEST_FRAMES: usize = 256;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Document {
    vocals: Option<Value>,
    key: Option<Value>,
    summary: Option<Value>,
    loudness: Option<Value>,
    tempo: Option<Value>,
    fingerprint: Option<Value>,
}

pub fn candidates(body: &Value) -> Result<Vec<String>, String> {
    let ids = body["ids"]
        .as_array()
        .filter(|ids| (1..=MOST_IDS).contains(&ids.len()))
        .ok_or_else(|| format!("expected 1 to {MOST_IDS} ids"))?;
    let readable = |id: &str| !id.trim().is_empty() && !id.chars().any(char::is_control);
    let mut kept: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        let id = id
            .as_str()
            .filter(|id| readable(id))
            .ok_or("expected nonblank string ids without control characters")?;
        if !kept.iter().any(|known| known == id) {
            kept.push(id.to_string());
        }
    }
    Ok(kept)
}

fn fingerprint(document: &Document) -> Option<(u64, [u8; 32])> {
    let print = document.fingerprint.as_ref()?;
    let rate = print["rate"].as_f64().filter(|rate| rate.is_finite() && *rate > 0.0)?;
    let frames = STANDARD.decode(print["data"].as_str()?).ok()?;
    (frames.len() >= FEWEST_FRAMES * 4 && frames.len() % 4 == 0)
        .then(|| (rate.to_bits(), Sha256::digest(&frames).into()))
}

fn field(section: &Option<Value>, name: &str) -> Value {
    section.as_ref().map_or(Value::Null, |section| section[name].clone())
}

pub fn summaries<E>(ids: &[String], mut read: impl FnMut(&str) -> Result<Option<Document>, E>) -> Result<Value, E> {
    let mut items = Vec::with_capacity(ids.len());
    let mut alike: HashMap<(u64, [u8; 32]), BTreeSet<&str>> = HashMap::new();
    for id in ids {
        let document = read(id)?.unwrap_or_default();
        let instrumental = field(&document.vocals, "instrumental");
        let (tonic, scale) = (field(&document.key, "tonic"), field(&document.key, "scale"));
        let named = |value: &Value| value.as_str().is_some_and(|name| !name.is_empty());
        items.push(json!({
            "id": id,
            "instrumental": if instrumental.is_boolean() { instrumental } else { Value::Null },
            "energy": field(&document.summary, "energy"),
            "loudnessLufs": field(&document.loudness, "integrated"),
            "bpm": field(&document.tempo, "bpm"),
            "key": if named(&tonic) && named(&scale) { json!({"tonic": tonic, "scale": scale}) } else { Value::Null },
        }));
        if let Some(print) = fingerprint(&document) {
            alike.entry(print).or_default().insert(id);
        }
    }
    let mut groups: Vec<BTreeSet<&str>> = alike.into_values().filter(|group| group.len() > 1).collect();
    groups.sort();
    let duplicates: Vec<Value> = groups
        .iter()
        .map(|ids| json!({"comparison": "exactFingerprint", "ids": ids}))
        .collect();
    Ok(json!({"items": items, "duplicates": duplicates}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(documents: &HashMap<&str, Value>, ids: &[&str]) -> Value {
        let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        summaries(&ids, |id| {
            documents
                .get(id)
                .map(|document| serde_json::from_value(document.clone()))
                .transpose()
        })
        .unwrap()
    }

    #[test]
    fn false_zero_and_unknown_stay_apart() {
        let documents = HashMap::from([
            (
                "a",
                json!({"vocals": {"instrumental": false}, "summary": {"energy": 0}, "loudness": {"integrated": -23},
                       "tempo": {"bpm": 120.5}, "key": {"tonic": "A", "scale": "minor", "strength": 0.7}}),
            ),
            ("b", json!({"vocals": {"instrumental": true}})),
            ("c", json!({"vocals": null})),
            ("d", json!({"vocals": {"instrumental": 1}})),
        ]);
        let found = read(&documents, &["b", "a", "c", "d", "missing"]);
        assert_eq!(
            found["items"][1],
            json!({"id": "a", "instrumental": false, "energy": 0, "loudnessLufs": -23, "bpm": 120.5,
                   "key": {"tonic": "A", "scale": "minor"}})
        );
        let instrumental: Vec<&Value> = found["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &i["instrumental"])
            .collect();
        assert_eq!(
            instrumental,
            [&json!(true), &json!(false), &json!(null), &json!(null), &json!(null)]
        );
        assert_eq!(found["duplicates"], json!([]));
    }

    #[test]
    fn only_exact_copies_are_grouped() {
        let raw: Vec<u8> = (0..1024).map(|i| i as u8).collect();
        let mut near = raw.clone();
        near[1023] = 0xfe;
        let print = |data: &[u8], rate: i64| json!({"fingerprint": {"rate": rate, "data": STANDARD.encode(data)}});
        let documents = HashMap::from([
            ("a", print(&raw, 43)),
            ("b", print(&near, 43)),
            ("c", print(&raw, 43)),
            ("d", print(&raw, 42)),
            ("e", print(&raw[..4], 43)),
            ("f", print(&raw[..4], 43)),
            ("g", json!({"fingerprint": {"rate": 43, "data": "!"}})),
        ]);
        let found = read(&documents, &["g", "f", "e", "d", "c", "b", "a"]);
        assert_eq!(
            found["duplicates"],
            json!([{"comparison": "exactFingerprint", "ids": ["a", "c"]}])
        );
    }

    #[test]
    fn a_list_that_is_not_ids_is_refused() {
        for ids in [
            json!([]),
            json!(vec!["a"; 101]),
            json!("abc"),
            json!([1]),
            json!([" "]),
            json!(["a\nb"]),
        ] {
            assert!(candidates(&json!({"ids": ids})).is_err());
        }
        assert_eq!(candidates(&json!({"ids": ["b", "a", "b"]})).unwrap(), ["b", "a"]);
    }
}
