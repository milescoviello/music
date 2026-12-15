//! Copies of one recording counted as one song in the history's counts and charts: the
//! server's groups, found by fingerprint, so copies whose titles or artists are written
//! differently ("Song A" and "Song A (Remastered)") are one song. Copies tagged alike were
//! one song already. Each copy's key is mapped to its group's where the play counts and
//! the charts form a song's key; the files and the server's counts are left as they are.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::app::{App, Event};

const REFRESH: Duration = Duration::from_secs(6 * 3600);

static GROUP_KEYS: RwLock<Option<Arc<HashMap<String, String>>>> = RwLock::new(None);

/// The key a song's plays count under: its group's, for a copy of a recording held more than
/// once, else its own.
pub fn counted_as(key: String) -> String {
    match GROUP_KEYS.read().unwrap().as_ref().and_then(|keys| keys.get(&key)) {
        Some(group) => group.clone(),
        None => key,
    }
}

#[derive(Debug, Deserialize)]
pub struct Copy {
    pub title: String,
    pub artist: String,
}

#[derive(Deserialize)]
struct Answer {
    groups: Vec<Vec<Copy>>,
}

/// Each copy's key to its group's: the first copy's, as the server orders them. A copy whose
/// key is its group's already is left out.
pub fn group_keys(groups: &[Vec<Copy>]) -> HashMap<String, String> {
    let mut keys = HashMap::new();
    for group in groups {
        let Some(first) = group.first() else { continue };
        let target = crate::play_counts::own_key(&first.title, &first.artist);
        for copy in &group[1..] {
            let key = crate::play_counts::own_key(&copy.title, &copy.artist);
            if key != target {
                keys.insert(key, target.clone());
            }
        }
    }
    keys
}

pub fn use_groups(keys: HashMap<String, String>) {
    *GROUP_KEYS.write().unwrap() = Some(Arc::new(keys));
}

#[derive(Default)]
pub struct SameRecordings {
    asked: Mutex<Option<Instant>>,
}

impl SameRecordings {
    /// Asks the server for the groups every six hours; when they change, the counts are made
    /// again and the charts told to rebuild.
    pub async fn load(&self, app: &App) {
        {
            let mut asked = self.asked.lock().unwrap();
            if asked.is_some_and(|at| at.elapsed() < REFRESH) {
                return;
            }
            *asked = Some(Instant::now());
        }
        let client = app.sonic.client(app);
        let answer: Result<Answer, _> = client.get("v1/tracks/duplicates", &[], Duration::from_secs(30)).await;
        match answer {
            Ok(answer) => {
                let keys = group_keys(&answer.groups);
                let changed = GROUP_KEYS.read().unwrap().as_deref() != Some(&keys);
                app.log(
                    "recordings",
                    &format!("{} recordings held more than once", answer.groups.len()),
                );
                if changed {
                    use_groups(keys);
                    app.history.recount();
                    app.emit(Event::HistoryRelinked);
                }
            }
            Err(error) => {
                *self.asked.lock().unwrap() = None;
                app.log("recordings", &format!("could not ask the server: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(title: &str, artist: &str) -> Copy {
        Copy {
            title: title.into(),
            artist: artist.into(),
        }
    }

    #[test]
    fn copies_tagged_differently_count_as_their_groups_first() {
        let keys = group_keys(&[vec![
            copy("Copy Test Song", "Test Artist"),
            copy("Copy Test Song (Remastered)", "Test Artist"),
            copy("copy test song", "TEST ARTIST"),
        ]]);
        let first = crate::play_counts::own_key("Copy Test Song", "Test Artist");
        assert_eq!(keys.len(), 1);
        assert_eq!(
            keys.get(&crate::play_counts::own_key(
                "Copy Test Song (Remastered)",
                "Test Artist"
            )),
            Some(&first)
        );
    }
}
