use std::path::PathBuf;

pub const MODEL_URL: &str = "https://essentia.upf.edu/models/feature-extractors/musicnn/msd-musicnn-1.onnx";
pub const MODEL_NAME: &str = "msd-musicnn-1";
pub const ANALYSIS_VERSION: i64 = 4;

pub const TAGS: [&str; 50] = [
    "rock",
    "pop",
    "alternative",
    "indie",
    "electronic",
    "female vocalists",
    "dance",
    "00s",
    "alternative rock",
    "jazz",
    "beautiful",
    "metal",
    "chillout",
    "male vocalists",
    "classic rock",
    "soul",
    "indie rock",
    "Mellow",
    "electronica",
    "80s",
    "folk",
    "90s",
    "chill",
    "instrumental",
    "punk",
    "oldies",
    "blues",
    "hard rock",
    "ambient",
    "acoustic",
    "experimental",
    "female vocalist",
    "guitar",
    "Hip-Hop",
    "70s",
    "party",
    "country",
    "easy listening",
    "sexy",
    "catchy",
    "funk",
    "electro",
    "heavy metal",
    "Progressive rock",
    "60s",
    "rnb",
    "indie pop",
    "sad",
    "House",
    "happy",
];

#[derive(Debug, Clone)]
pub struct Config {
    pub library_db: PathBuf,
    pub path_map: Vec<(String, String)>,
    pub data: PathBuf,
    pub host: String,
    pub port: u16,
    pub token: String,
    pub also_at: Vec<String>,
    pub ticketmaster_key: String,
    pub shows_place: String,
    pub shows_radius: i64,
    pub library_url: String,
    pub grab_url: String,
    pub video_tool: PathBuf,
    pub ollama: String,
    pub translate_model: String,
    pub workers: usize,
    pub analyser: PathBuf,
    pub beat_network: PathBuf,
    pub japanese_dictionary: PathBuf,
    pub resync_hours: f64,
}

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

fn listed(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(String::from)
        .collect()
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        let text = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_string());
        fn number<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
            match std::env::var(name) {
                Ok(raw) => raw
                    .trim()
                    .parse()
                    .map_err(|_| format!("{name} is not a number: {raw:?}")),
                Err(_) => Ok(default),
            }
        }
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Ok(Config {
            library_db: text("SONIC_NAVIDROME_DB", "/navidrome/navidrome.db").into(),
            path_map: path_map(&text("SONIC_PATH_MAP", "")),
            data: text("SONIC_DATA", "data").into(),
            host: text("SONIC_HOST", "0.0.0.0"),
            port: number("SONIC_PORT", 8650)?,
            token: text("SONIC_TOKEN", ""),
            also_at: listed(&text("SONIC_ALSO_AT", "")),
            ticketmaster_key: text("SONIC_TICKETMASTER_KEY", ""),
            shows_place: text("SONIC_SHOWS_PLACE", ""),
            shows_radius: number("SONIC_SHOWS_RADIUS", 60)?,
            grab_url: text("SONIC_GRAB_URL", "http://127.0.0.1:8661"),
            video_tool: text("SONIC_YT_DLP", "/usr/local/lib/yt-dlp/yt-dlp_linux").into(),
            ollama: text("SONIC_OLLAMA", "http://127.0.0.1:11434"),
            translate_model: text("SONIC_TRANSLATE_MODEL", "huihui_ai/qwen3.5-abliterated:4b"),
            library_url: text("SONIC_NAVIDROME_URL", "http://127.0.0.1:4533"),
            workers: number("SONIC_WORKERS", cores)?,
            analyser: text("SONIC_ANALYSER", "/usr/local/bin/music-analyse").into(),
            japanese_dictionary: text("SONIC_JAPANESE_DICTIONARY", "/usr/local/share/unidic-lite").into(),
            beat_network: text("SONIC_BEAT_NETWORK", "/usr/local/share/beat-this-small.onnx").into(),
            resync_hours: number("SONIC_RESYNC_HOURS", 6.0)?,
        })
    }

    pub fn database(&self) -> PathBuf {
        self.data.join("sonic.db")
    }

    pub fn lyric_files(&self) -> PathBuf {
        self.data.join("lyric-files.db")
    }

    pub fn model(&self) -> PathBuf {
        self.data.join(format!("{MODEL_NAME}.onnx"))
    }

    pub fn local_path(&self, stored: &str) -> Option<String> {
        if self.path_map.is_empty() {
            return Some(stored.to_string());
        }
        self.path_map.iter().find_map(|(source, target)| {
            let rest = stored.strip_prefix(source.as_str())?;
            (rest.is_empty() || rest.starts_with('/')).then(|| format!("{target}{rest}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_mapped_longest_root_first() {
        let mut config = Config::from_env().unwrap();
        config.path_map = path_map("/music=/mnt/a,/music/my_music=/mnt/b");
        assert_eq!(
            config.local_path("/music/my_music/x.flac").as_deref(),
            Some("/mnt/b/x.flac")
        );
        assert_eq!(
            config.local_path("/music/other/x.flac").as_deref(),
            Some("/mnt/a/other/x.flac")
        );
        assert_eq!(config.local_path("/elsewhere/x.flac"), None);
        assert_eq!(config.local_path("/musical/x.flac"), None);
    }
}
