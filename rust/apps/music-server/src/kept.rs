use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use serde::de::DeserializeOwned;

pub struct Kept<T> {
    path: PathBuf,
    slots: Mutex<HashMap<String, T>>,
}

impl<T: Clone + Serialize + DeserializeOwned> Kept<T> {
    pub fn read(path: PathBuf) -> Kept<T> {
        let slots = std::fs::read(&path)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        Kept {
            path,
            slots: Mutex::new(slots),
        }
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<String, T>> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn get(&self, slot: &str) -> Option<T> {
        self.slots().get(slot).cloned()
    }

    pub fn put(&self, slot: String, value: T) {
        self.slots().insert(slot, value);
    }

    pub fn save(&self) {
        let written = serde_json::to_vec(&*self.slots())
            .map_err(std::io::Error::other)
            .and_then(|text| replace(&self.path, &text));
        if let Err(error) = written {
            eprintln!("music-server: could not keep {}: {error}", self.path.display());
        }
    }
}

pub fn replace(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let partial = path.with_extension("tmp");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}
