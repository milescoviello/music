//! Up Next's key warnings: each queued song's key, from the server's analysis (asked for a
//! hundred at a time as songs come into the queue), and the songs whose key does not mix
//! with the one before them.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

use crate::app::{App, Event};

/// Songs asked about at once: what the server's batch takes.
const BATCH: usize = 100;

#[derive(Default)]
pub struct QueueKeys {
    /// A song's key (tonic, scale); `None` once asked and the server had none.
    keys: Mutex<Keys>,
    asking: Mutex<HashSet<String>>,
}

#[derive(Deserialize)]
struct Key {
    tonic: String,
    scale: String,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    key: Option<Key>,
}

#[derive(Deserialize)]
struct Answer {
    items: Vec<Item>,
}

type Keys = HashMap<String, Option<(String, String)>>;

/// The songs of `ids` whose key does not mix with the one before, by `keys`.
fn clashing(keys: &Keys, ids: &[String]) -> HashSet<String> {
    ids.windows(2)
        .filter(|pair| {
            let (Some(Some(a)), Some(Some(b))) = (keys.get(&pair[0]), keys.get(&pair[1])) else {
                return false;
            };
            music_core::analysis::keys_mix((&a.0, &a.1), (&b.0, &b.1)) == Some(false)
        })
        .map(|pair| pair[1].clone())
        .collect()
}

impl QueueKeys {
    /// Of `ids`, in play order, the songs whose key does not mix with the one before them, by
    /// the keys known now. Keys not known are asked for; the screens are told
    /// (`TrackAnalysis`) when they come.
    pub fn clashes(app: &Arc<App>, ids: &[String]) -> HashSet<String> {
        let me = &app.sonic.queue_keys;
        let missing: Vec<String> = {
            let keys = me.keys.lock().unwrap();
            let mut asking = me.asking.lock().unwrap();
            let missing: Vec<String> = ids
                .iter()
                .filter(|id| !keys.contains_key(*id) && !asking.contains(*id))
                .take(BATCH)
                .cloned()
                .collect();
            asking.extend(missing.iter().cloned());
            missing
        };
        if !missing.is_empty() {
            let app = app.clone();
            app.runtime.spawn({
                let app = app.clone();
                async move { Self::ask(&app, missing).await }
            });
        }
        clashing(&me.keys.lock().unwrap(), ids)
    }

    async fn ask(app: &Arc<App>, ids: Vec<String>) {
        let me = &app.sonic.queue_keys;
        let client = app.sonic.client(app);
        let answer = client
            .post(
                "v1/tracks/analysis",
                &serde_json::json!({ "ids": ids }),
                Duration::from_secs(20),
            )
            .await;
        let parsed = match answer {
            Ok((body, 200)) => serde_json::from_slice::<Answer>(&body).map_err(|e| e.to_string()),
            Ok((_, status)) => Err(format!("the server answered {status}")),
            Err(error) => Err(error.to_string()),
        };
        {
            let mut asking = me.asking.lock().unwrap();
            for id in &ids {
                asking.remove(id);
            }
        }
        match parsed {
            Ok(answer) => {
                let mut keys = me.keys.lock().unwrap();
                for item in answer.items {
                    keys.insert(item.id, item.key.map(|k| (k.tonic, k.scale)));
                }
                drop(keys);
                app.emit(Event::TrackAnalysis);
            }
            Err(why) => app.log("queue keys", &format!("could not ask the server: {why}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_whose_key_does_not_mix_with_the_one_before_is_marked() {
        let key = |t: &str, s: &str| Some((t.to_string(), s.to_string()));
        let keys: Keys = [
            ("a".to_string(), key("C", "major")),
            ("b".to_string(), key("G", "major")),
            ("c".to_string(), key("F#", "minor")),
            ("d".to_string(), None),
        ]
        .into_iter()
        .collect();
        let ids: Vec<String> = ["a", "b", "c", "d", "unknown"].iter().map(|s| s.to_string()).collect();
        assert_eq!(clashing(&keys, &ids), HashSet::from(["c".to_string()]));
    }
}
