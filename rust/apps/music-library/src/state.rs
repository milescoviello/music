//! What the server holds between requests: where things are, and what each player is playing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// From the environment: `LIBRARY_DATA` (the library database, artwork and caches),
/// `LIBRARY_NAVIDROME_DB` (the database a copy is made from), `LIBRARY_PORT`,
/// `LIBRARY_PATH_MAP`: `/music/music=/mnt/media/music,...`, the libraries' paths as the
/// database keeps them, mapped to where the files are here, and `LIBRARY_WEB`, the built web
/// player served at `/app/`, and `LIBRARY_SONIC_URL`, the sonic service.
#[derive(Debug, Clone)]
pub struct Config {
    pub data: PathBuf,
    pub navidrome_db: PathBuf,
    pub port: u16,
    pub path_map: Vec<(String, String)>,
    /// The language artist biographies are asked for in.
    pub deezer_language: String,
    pub web: PathBuf,
    pub sonic_url: String,
}

impl Config {
    pub fn from_env() -> Config {
        let get = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_string());
        Config {
            data: PathBuf::from(get("LIBRARY_DATA", "data")),
            navidrome_db: PathBuf::from(get("LIBRARY_NAVIDROME_DB", "/navidrome/navidrome.db")),
            port: get("LIBRARY_PORT", "4533").parse().unwrap_or(4533),
            path_map: path_map(&get("LIBRARY_PATH_MAP", "")),
            deezer_language: get("LIBRARY_DEEZER_LANGUAGE", "en"),
            web: PathBuf::from(get("LIBRARY_WEB", "/usr/local/share/music-web")),
            sonic_url: get("LIBRARY_SONIC_URL", "http://127.0.0.1:8650"),
        }
    }

    pub fn database(&self) -> PathBuf {
        self.data.join("library.db")
    }

    /// Where a file the database knows by `stored` is here; None when no mapping covers it.
    pub fn local_path(&self, stored: &str) -> Option<PathBuf> {
        if self.path_map.is_empty() {
            return Some(PathBuf::from(stored));
        }
        self.path_map.iter().find_map(|(source, target)| {
            (stored == source || stored.starts_with(&format!("{source}/")))
                .then(|| PathBuf::from(format!("{target}{}", &stored[source.len()..])))
        })
    }
}

/// `a=b,c=d` as pairs, the longest source first, so a nested root wins over its parent.
pub fn path_map(raw: &str) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = raw
        .split(',')
        .filter_map(|item| item.split_once('='))
        .map(|(source, target)| {
            (
                source.trim_end_matches('/').to_string(),
                target.trim_end_matches('/').to_string(),
            )
        })
        .collect();
    pairs.sort_by_key(|(source, _)| std::cmp::Reverse(source.len()));
    pairs
}

/// One player's song, as its last scrobble without `submission` said.
#[derive(Debug, Clone)]
pub struct Playing {
    pub song_id: String,
    pub at: f64,
    pub username: String,
}

pub struct State {
    pub config: Config,
    /// By user id and player name.
    pub now_playing: Mutex<HashMap<(String, String), Playing>>,
    /// Artist information from Deezer, and the lookups waiting for it.
    pub info: crate::artist_info::Info,
    scanning: AtomicBool,
}

pub const NOW_PLAYING_SECONDS: f64 = 3600.0;

impl State {
    pub fn new(config: Config) -> State {
        State {
            config,
            now_playing: Mutex::new(HashMap::new()),
            info: crate::artist_info::Info::default(),
            scanning: AtomicBool::new(false),
        }
    }

    pub fn scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst)
    }

    /// Marks a scan as running; false when one already is.
    pub fn begin_scan(&self) -> bool {
        !self.scanning.swap(true, Ordering::SeqCst)
    }

    pub fn end_scan(&self) {
        self.scanning.store(false, Ordering::SeqCst);
    }

    pub fn artwork(&self) -> PathBuf {
        self.config.data.join("artwork")
    }

    pub fn covers(&self) -> PathBuf {
        self.config.data.join("covers")
    }

    pub fn transcodes(&self) -> PathBuf {
        self.config.data.join("transcodes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_path_maps_to_the_file_here_by_the_longest_root() {
        let config = Config {
            data: PathBuf::from("data"),
            navidrome_db: PathBuf::new(),
            port: 4533,
            path_map: path_map("/music=/mnt/all,/music/my_music=/mnt/mine"),
            deezer_language: "en".into(),
            web: PathBuf::new(),
            sonic_url: String::new(),
        };
        assert_eq!(
            config.local_path("/music/my_music/A/b.flac"),
            Some(PathBuf::from("/mnt/mine/A/b.flac"))
        );
        assert_eq!(
            config.local_path("/music/other/c.mp3"),
            Some(PathBuf::from("/mnt/all/other/c.mp3"))
        );
        assert_eq!(config.local_path("/elsewhere/d.mp3"), None);
    }
}
