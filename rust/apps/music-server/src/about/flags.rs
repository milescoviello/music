use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::text::start;
use crate::kept::replace;
use crate::reply::Refused;
use crate::times::now;

const KINDS: [&str; 3] = ["song", "album", "artist"];
const MOST_NAME: usize = 300;
const MOST_NOTE: usize = 1000;
const MOST_ID: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Flag {
    kind: String,
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    note: String,
    at: f64,
}

/// The About summaries flagged in the apps. Writing a summary again closes its flag, so that a fix needs
/// nothing else done.
pub struct Flags {
    data: PathBuf,
    writing: Mutex<()>,
}

impl Flags {
    pub fn new(data: &Path) -> Flags {
        Flags {
            data: data.into(),
            writing: Mutex::default(),
        }
    }

    fn path(&self) -> PathBuf {
        self.data.join("about-flags.json")
    }

    fn all(&self) -> BTreeMap<String, Flag> {
        let text = std::fs::read(self.path()).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn is_open(&self, flag: &Flag) -> bool {
        let summary = self
            .data
            .join(format!("{}-about-summaries/{}.json", flag.kind, flag.id));
        let written = summary.metadata().and_then(|file| file.modified()).ok();
        let written = written.and_then(|written| written.duration_since(UNIX_EPOCH).ok());
        written.is_none_or(|written| written.as_secs_f64() <= flag.at)
    }

    pub fn flag(&self, body: &Value) -> Result<Value, Refused> {
        let kind = body["kind"].as_str().filter(|kind| KINDS.contains(kind));
        let kind = kind.ok_or_else(|| Refused::new(400, format!("kind is one of {}", KINDS.join(", "))))?;
        let is_id = |id: &&str| {
            let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
            (1..=MOST_ID).contains(&id.len()) && id.bytes().all(is_plain)
        };
        let id = body["id"]
            .as_str()
            .filter(is_id)
            .ok_or_else(|| Refused::new(400, "an id"))?;
        let _turn = self.writing.lock().unwrap_or_else(|p| p.into_inner());
        let mut flags = self.all();
        let key = format!("{kind}/{id}");
        let is_cleared = body["clear"] == true;
        if is_cleared {
            flags.remove(&key);
        } else {
            let text = |name: &str, most: usize| start(body[name].as_str().unwrap_or("").trim(), most).to_string();
            let flag = Flag {
                kind: kind.into(),
                id: id.into(),
                title: text("title", MOST_NAME),
                artist: text("artist", MOST_NAME),
                note: text("note", MOST_NOTE),
                at: now(),
            };
            flags.insert(key, flag);
        }
        let text = serde_json::to_vec_pretty(&flags).map_err(|e| Refused::new(500, e.to_string()))?;
        replace(&self.path(), &text)?;
        Ok(json!({"flagged": !is_cleared}))
    }

    pub fn state(&self, kind: &str, id: &str) -> Option<Value> {
        let flag = self.all().remove(&format!("{kind}/{id}"))?;
        self.is_open(&flag).then(|| json!({"at": flag.at, "note": flag.note}))
    }

    pub fn open(&self) -> Vec<Flag> {
        let mut flags: Vec<Flag> = self.all().into_values().filter(|flag| self.is_open(flag)).collect();
        flags.sort_by(|a, b| a.at.total_cmp(&b.at));
        flags
    }
}
