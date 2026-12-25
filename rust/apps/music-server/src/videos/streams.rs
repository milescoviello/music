use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

use regex::Regex;
use serde_json::Value;

use super::playlists::{Index, Master, TALLEST, tier};
use crate::names::pattern;
use crate::times::now;

const KEPT_FOR: f64 = 4.0 * 3600.0;
/// Taken off the time YouTube gives, so that a stream does not run out while it is played.
const TO_SPARE: f64 = 600.0;

static EXPIRES: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:/expire/|[?&]expire=)(\d+)"));

pub type Headers = Vec<(String, String)>;

#[derive(Default)]
pub struct Stream {
    pub itag: String,
    pub url: String,
    pub headers: Headers,
    pub extension: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub rate: f64,
    pub bits: f64,
    pub tier: u32,
    pub index: OnceLock<Index>,
}

pub struct Hls {
    pub url: String,
    pub headers: Headers,
    pub text: OnceLock<Option<(String, Master)>>,
    pub segments: Mutex<HashMap<String, Arc<Vec<String>>>>,
}

pub struct Resolved {
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub videos: Vec<Stream>,
    pub audio: Option<Stream>,
    /// Better than AAC, and only the desktop plays it.
    pub opus: Option<Stream>,
    pub hls: Option<Hls>,
    pub expires: f64,
    available_at: f64,
}

fn headers(format: &Value) -> Headers {
    let headers = format["http_headers"].as_object().into_iter().flatten();
    headers
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
        .collect()
}

fn better(kept: &mut Option<Stream>, stream: Stream) {
    if kept.as_ref().is_none_or(|kept| stream.bits > kept.bits) {
        *kept = Some(stream);
    }
}

impl Resolved {
    pub fn read(info: &Value) -> Resolved {
        let mut videos: HashMap<u32, Option<Stream>> = HashMap::new();
        let (mut audio, mut opus, mut hls) = (None, None, None);
        let (mut expires, mut available_at) = (now() + KEPT_FOR, 0.0_f64);
        for format in info["formats"].as_array().into_iter().flatten() {
            let text = |name: &str| format[name].as_str().unwrap_or("");
            let number = |name: &str| format[name].as_f64().unwrap_or(0.0);
            let protocol = text("protocol");
            let is_hls = protocol == "m3u8_native" && !text("manifest_url").is_empty();
            if is_hls && hls.is_none() {
                hls = Some(Hls {
                    url: text("manifest_url").into(),
                    headers: headers(format),
                    text: OnceLock::new(),
                    segments: Mutex::default(),
                });
            }
            let address = if is_hls { text("manifest_url") } else { text("url") };
            if !is_hls && (protocol != "https" || address.is_empty()) {
                continue;
            }
            let until = EXPIRES.captures(address).and_then(|found| found[1].parse::<f64>().ok());
            expires = until.map_or(expires, |until| expires.min(until - TO_SPARE));
            if is_hls {
                continue;
            }
            available_at = available_at.max(number("available_at"));
            let (video, sound) = (text("vcodec"), text("acodec"));
            let is_silent = matches!(sound, "" | "none");
            let is_sound = matches!(video, "" | "none");
            let itag = text("format_id").to_string();
            let (width, height) = (number("width") as u32, number("height") as u32);
            let stream = Stream {
                tier: tier(&itag, width, height),
                itag,
                url: address.into(),
                headers: headers(format),
                extension: text("ext").into(),
                codec: if is_sound { sound } else { video }.into(),
                width,
                height,
                rate: number("fps"),
                bits: number("tbr") * 1000.0,
                index: OnceLock::new(),
            };
            let kind = (stream.codec.as_str(), stream.extension.as_str());
            match kind {
                (codec, "mp4") if is_silent && codec.starts_with("avc1") && height > 0 && stream.tier <= TALLEST => {
                    better(videos.entry(stream.tier).or_default(), stream);
                }
                (codec, "m4a") if is_sound && codec.starts_with("mp4a") => better(&mut audio, stream),
                ("opus", "webm") if is_sound => better(&mut opus, stream),
                _ => {}
            }
        }
        let mut videos: Vec<Stream> = videos.into_values().flatten().collect();
        videos.sort_by_key(|stream| std::cmp::Reverse(stream.tier));
        Resolved {
            title: info["title"].as_str().unwrap_or("").into(),
            channel: info["channel"].as_str().unwrap_or("").into(),
            duration: info["duration"].as_f64().unwrap_or(0.0),
            videos,
            audio,
            opus,
            hls,
            expires,
            available_at,
        }
    }

    pub fn stream(&self, itag: &str) -> Option<&Stream> {
        let sounds = self.audio.iter().chain(&self.opus);
        self.videos.iter().chain(sounds).find(|stream| stream.itag == itag)
    }

    /// YouTube refuses these streams for their first seconds; its HLS has no such wait.
    pub fn wait_until_available(&self) {
        let wait = self.available_at - now();
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64((wait + 0.3).min(15.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_best_stream_of_each_kind_a_player_plays_is_kept() {
        let video = |id: &str, codec: &str, size: [u32; 2], bits: f64| {
            json!({"format_id": id, "protocol": "https", "url": "https://a.example/v?expire=99", "ext": "mp4",
                "vcodec": codec, "acodec": "none", "width": size[0], "height": size[1], "fps": 24, "tbr": bits})
        };
        let sound = |id: &str, codec: &str, ext: &str, bits: f64| {
            json!({"format_id": id, "protocol": "https", "url": "https://a.example/a", "ext": ext, "vcodec": "none",
                "acodec": codec, "tbr": bits, "available_at": 5, "http_headers": {"User-Agent": "x"}})
        };
        let info = json!({"title": "Low Tide", "channel": "Glass Harbor", "duration": 241, "formats": [
            video("137", "avc1.640028", [1920, 1080], 2000.0), video("136", "avc1.4d401f", [1280, 720], 900.0),
            video("298", "avc1.4d4020", [1280, 720], 1500.0), video("248", "vp9", [1920, 1080], 1500.0),
            video("264", "avc1.640032", [2560, 1440], 9000.0), sound("139", "mp4a.40.5", "m4a", 48.0),
            sound("140", "mp4a.40.2", "m4a", 129.0), sound("251", "opus", "webm", 140.0),
            {"protocol": "m3u8_native", "manifest_url": "https://m.example/expire/5000000000/x"}]});
        let resolved = Resolved::read(&info);
        let itags: Vec<&str> = resolved.videos.iter().map(|stream| stream.itag.as_str()).collect();
        assert_eq!(itags, ["137", "298"]);
        assert_eq!(
            (resolved.stream("140").unwrap().bits, resolved.expires),
            (129_000.0, 99.0 - TO_SPARE)
        );
        assert!(resolved.stream("139").is_none() && resolved.stream("251").is_some());
        assert_eq!(resolved.hls.unwrap().url, "https://m.example/expire/5000000000/x");
        assert_eq!(resolved.audio.unwrap().headers, [("User-Agent".into(), "x".into())]);
    }
}
