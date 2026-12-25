use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::kept::replace;
use crate::times::now;

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    updated: Option<f64>,
    items: Vec<Value>,
}

/// A list that takes minutes to work out: the last one is answered at once, and a stale one is worked
/// out again behind it.
pub struct Refreshed {
    path: PathBuf,
    good_for: f64,
    refreshing: AtomicBool,
}

impl Refreshed {
    pub fn new(path: PathBuf, good_for: f64) -> Refreshed {
        Refreshed {
            path,
            good_for,
            refreshing: AtomicBool::new(false),
        }
    }

    fn kept(&self) -> Kept {
        let text = std::fs::read(&self.path).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn starts(&self) -> bool {
        let is_stale = self
            .kept()
            .updated
            .is_none_or(|updated| now() - updated > self.good_for);
        is_stale && !self.refreshing.swap(true, Ordering::AcqRel)
    }

    pub fn finish(&self, built: Result<Vec<Value>, String>) {
        let kept = built.and_then(|items| {
            let updated = Some(now());
            let text = serde_json::to_vec(&Kept { updated, items }).map_err(|e| e.to_string())?;
            replace(&self.path, &text).map_err(|e| e.to_string())
        });
        if let Err(why) = kept {
            eprintln!("music-server: could not refresh {}: {why}", self.path.display());
        }
        self.refreshing.store(false, Ordering::Release);
    }

    pub fn answer(&self, keep: impl Fn(&Value) -> bool) -> Value {
        let mut kept = self.kept();
        kept.items.retain(keep);
        json!({"items": kept.items, "updated": kept.updated, "refreshing": self.refreshing.load(Ordering::Acquire)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_list_is_refreshed_once_and_kept_when_that_fails() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("list.json");
        let list = Refreshed::new(path.clone(), 3600.0);
        assert!(list.starts() && !list.starts());
        assert_eq!(
            list.answer(|_| true),
            json!({"items": [], "updated": null, "refreshing": true})
        );
        list.finish(Ok(vec![json!(1), json!(2)]));
        assert!(!list.starts());
        assert_eq!(list.answer(|item| item == 2)["items"], json!([2]));
        std::fs::write(&path, json!({"updated": now() - 4000.0, "items": [7]}).to_string()).unwrap();
        assert!(list.starts());
        list.finish(Err("down".into()));
        assert_eq!(list.answer(|_| true)["items"], json!([7]));
    }
}
