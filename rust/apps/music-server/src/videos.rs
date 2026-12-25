pub mod api;
mod extractor;
pub mod picking;
mod picks;
mod playlists;
mod relay;
mod streams;
pub mod youtube_music;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use self::extractor::Extractor;
use self::picking::{Item, Video, core_title, is_video_id, official_pick, score, song_key};
use self::picks::Picks;
use self::playlists::{Index, Master, Variant, nearest};
use self::relay::Upstream;
use self::streams::{Hls, Resolved, Stream};
use self::youtube_music::{Kind, YouTubeMusic};
use crate::fetch::{self, Bytes};
use crate::reply::Refused;
use crate::times::now;

const LIKELY: f64 = 15.0;
/// When YouTube Music has no official video of the song, only a strong match will do.
const NEAR_CERTAIN: f64 = 40.0;
const FIRST_LOOK: u64 = 64 << 10;
const FURTHEST_LOOK: u64 = 4 << 20;
const MOST_KEPT: usize = 200;
const MOST_THUMBNAILS: usize = 1000;
const GONE: [u16; 3] = [403, 404, 410];

pub struct Videos {
    extractor: Arc<Extractor>,
    picks: Picks,
    pub youtube_music: YouTubeMusic,
    upstream: Upstream,
    pictures: Bytes,
    resolved: Mutex<HashMap<String, Arc<Mutex<Option<Arc<Resolved>>>>>>,
    thumbnails: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    warming: Mutex<()>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    Missing(&'static str),
    Wrong(&'static str),
    Upstream(u16),
    Failed(String),
}

type Done<T> = Result<T, Trouble>;

impl From<Trouble> for Refused {
    fn from(trouble: Trouble) -> Refused {
        match trouble {
            Trouble::Missing(why) => Refused::new(404, why),
            Trouble::Wrong(why) => Refused::new(400, why),
            Trouble::Upstream(status @ (404 | 416)) => Refused::new(status, format!("YouTube said {status}")),
            Trouble::Upstream(status) => Refused::new(502, format!("YouTube said {status}")),
            Trouble::Failed(why) => Refused::new(502, why),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Wanted<'a> {
    /// Carried on to the addresses a playlist names, for a player that sends no headers of ours.
    pub suffix: &'a str,
    pub height: Option<u32>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToOpen {
    id: String,
    title: String,
    channel: String,
    duration: f64,
    width: u32,
    height: u32,
    video: String,
    audio: String,
    audio_codec: String,
}

fn locked<T>(kept: &Mutex<T>) -> MutexGuard<'_, T> {
    kept.lock().unwrap_or_else(|p| p.into_inner())
}

impl Videos {
    pub fn open(data: &Path, installed: PathBuf) -> Result<Videos, String> {
        Ok(Videos {
            extractor: Arc::new(Extractor::new(data.join("yt-dlp"), installed)),
            picks: Picks::open(&data.join("videos.db")).map_err(|e| format!("videos.db: {e}"))?,
            youtube_music: YouTubeMusic::default(),
            upstream: Upstream::default(),
            pictures: fetch::bytes(fetch::PROJECT, Duration::from_secs(10)),
            resolved: Mutex::default(),
            thumbnails: Mutex::default(),
            warming: Mutex::default(),
        })
    }

    pub fn keep_current(&self) {
        let extractor = self.extractor.clone();
        std::thread::spawn(move || extractor.update_weekly());
    }

    pub fn search(&self, query: &str, limit: usize) -> Done<Vec<Item>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let asked = format!("ytsearch{}:{query}", (limit + 4).clamp(1, 30));
        let found = self
            .extractor
            .ask(&["--flat-playlist", &asked])
            .map_err(Trouble::Failed)?;
        let entries = found["entries"].as_array().into_iter().flatten();
        Ok(entries.filter_map(Item::read).take(limit).collect())
    }

    pub fn find(
        self: &Arc<Videos>,
        artist: &str,
        title: &str,
        seconds: Option<f64>,
        warm: bool,
    ) -> Result<Value, Refused> {
        let key = song_key(artist, title);
        let mut pick = self.picks.get(&key)?.filter(picks::Pick::is_fresh);
        if pick.is_none() {
            let video = self.look_for(artist, title, seconds)?;
            self.picks.put(&key, video.as_ref(), false)?;
            pick = self.picks.get(&key)?;
        }
        let pick = pick.ok_or_else(|| Refused::new(500, "the pick was not kept"))?;
        if let Some(video) = pick.video.as_ref().filter(|_| warm) {
            let (videos, id) = (self.clone(), video.id.clone());
            std::thread::spawn(move || videos.warm(&id));
        }
        Ok(json!({"video": pick.video, "manual": pick.is_by_hand, "offset": pick.offset}))
    }

    /// When YouTube Music answered and has no official video, a search does, but never the album track
    /// over a still picture: that is the song again.
    fn look_for(&self, artist: &str, title: &str, seconds: Option<f64>) -> Result<Option<Video>, Refused> {
        let query = format!("{artist} {}", core_title(title));
        let tracks = match self.youtube_music.search(&query, Kind::Videos) {
            Ok(found) => match official_pick(&found, artist, title, seconds) {
                Some(video) => return Ok(Some(video)),
                None => self.youtube_music.search(&query, Kind::Songs).ok(),
            },
            Err(why) => {
                eprintln!("music-server: {why}");
                None
            }
        };
        let mut items = self.search(&format!("{query} official video"), 10)?;
        if let Some(tracks) = &tracks {
            let ids: Vec<&str> = tracks.iter().filter_map(|track| track.video_id.as_deref()).collect();
            items.retain(|item| !item.is_album_track() && !ids.contains(&item.video.id.as_str()));
        }
        let scored = items.iter().map(|item| (score(item, artist, title, seconds), item));
        let best = scored.reduce(|best, other| {
            let is_better = (other.0, other.1.views.unwrap_or(0)) > (best.0, best.1.views.unwrap_or(0));
            if is_better { other } else { best }
        });
        let enough = if tracks.is_some() { NEAR_CERTAIN } else { LIKELY };
        Ok(best
            .filter(|(score, _)| *score >= enough)
            .map(|(_, item)| item.video.clone()))
    }

    pub fn choose(self: &Arc<Videos>, artist: &str, title: &str, video: &Value) -> Result<Value, Refused> {
        let id = video["id"].as_str().filter(|id| is_video_id(id));
        let text = |name: &str| video[name].as_str().unwrap_or("").to_string();
        let video = Video {
            id: id.ok_or_else(|| Refused::new(400, "not a YouTube video id"))?.into(),
            title: text("title"),
            channel: text("channel"),
            duration: video["duration"].as_f64(),
        };
        self.picks.put(&song_key(artist, title), Some(&video), true)?;
        self.find(artist, title, None, false)
    }

    pub fn reset(&self, artist: &str, title: &str) -> Result<(), Refused> {
        Ok(self.picks.delete(&song_key(artist, title))?)
    }

    /// What a player asks for first, made before it is asked for.
    fn warm(&self, id: &str) {
        let _one_at_a_time = locked(&self.warming);
        let warmed = self.resolve(id).and_then(|resolved| match self.hls(&resolved) {
            Some((_, master)) => {
                let first = master.media.iter().take(2);
                first
                    .map(|(itag, _)| itag.clone())
                    .try_for_each(|itag| self.media(id, &itag, "").map(|_| ()))
            }
            None => resolved
                .videos
                .iter()
                .chain(&resolved.audio)
                .try_for_each(|stream| self.index(&resolved, stream).map(|_| ())),
        });
        if let Err(trouble) = warmed {
            eprintln!(
                "music-server: could not make {id} ready: {}",
                Refused::from(trouble).message
            );
        }
    }

    fn slot(&self, id: &str) -> Arc<Mutex<Option<Arc<Resolved>>>> {
        let mut resolved = locked(&self.resolved);
        if resolved.len() > MOST_KEPT {
            resolved.retain(|_, slot| {
                let is_waited_for = Arc::strong_count(slot) > 1;
                is_waited_for || locked(slot).as_ref().is_some_and(|resolved| resolved.expires > now())
            });
        }
        resolved.entry(id.to_string()).or_default().clone()
    }

    fn resolve(&self, id: &str) -> Done<Arc<Resolved>> {
        if !is_video_id(id) {
            return Err(Trouble::Wrong("not a YouTube video id"));
        }
        let slot = self.slot(id);
        let mut kept = locked(&slot);
        if let Some(resolved) = kept.as_ref().filter(|resolved| resolved.expires > now()) {
            return Ok(resolved.clone());
        }
        let address = format!("https://www.youtube.com/watch?v={id}");
        let info = self
            .extractor
            .ask(&["--no-playlist", &address])
            .map_err(Trouble::Failed)?;
        let resolved = Arc::new(Resolved::read(&info));
        *kept = Some(resolved.clone());
        Ok(resolved)
    }

    /// The addresses YouTube gives can be refused before the time it gives for them.
    fn forget(&self, id: &str) {
        *locked(&self.slot(id)) = None;
    }

    fn with_fresh_addresses<T>(&self, id: &str, get: impl Fn(&Resolved) -> Done<T>) -> Done<T> {
        match get(&*self.resolve(id)?) {
            Err(Trouble::Upstream(status)) if GONE.contains(&status) => {
                eprintln!("music-server: a stream of {id} was refused ({status}): asking YouTube again");
                self.forget(id);
                get(&*self.resolve(id)?)
            }
            answer => answer,
        }
    }

    /// Nothing when the video has no HLS that can be used, and its separate streams are.
    fn hls<'a>(&self, resolved: &'a Resolved) -> Option<&'a (String, Master)> {
        let Hls { url, headers, text, .. } = resolved.hls.as_ref()?;
        let read = || {
            let text = self.upstream.text(url, headers);
            let text = text
                .map_err(|trouble| eprintln!("music-server: no HLS: {}", Refused::from(trouble).message))
                .ok()?;
            let master = playlists::master(&text, "", None)?;
            Some((text, master))
        };
        text.get_or_init(read).as_ref()
    }

    fn index<'a>(&self, resolved: &Resolved, stream: &'a Stream) -> Done<&'a Index> {
        if let Some(index) = stream.index.get() {
            return Ok(index);
        }
        resolved.wait_until_available();
        let mut length = FIRST_LOOK;
        loop {
            let start = self.upstream.start(&stream.url, &stream.headers, length)?;
            if let Some(index) = Index::read(&start) {
                return Ok(stream.index.get_or_init(|| index));
            }
            if (start.len() as u64) < length || length >= FURTHEST_LOOK {
                return Err(Trouble::Missing("the stream has no index"));
            }
            length *= 4;
        }
    }

    pub fn master(&self, id: &str, wanted: Wanted) -> Done<String> {
        self.with_fresh_addresses(id, |resolved| {
            if let Some((text, master)) = self.hls(resolved) {
                if wanted.suffix.is_empty() && wanted.height.is_none() {
                    return Ok(master.playlist.clone());
                }
                let master = playlists::master(text, wanted.suffix, wanted.height);
                return master
                    .map(|master| master.playlist)
                    .ok_or(Trouble::Missing("no stream this player can play"));
            }
            let none = Trouble::Missing("no stream this player can play");
            let audio = resolved.audio.as_ref().ok_or(none.clone())?;
            let variant = |stream: &Stream| {
                let peak = self.index(resolved, stream)?.peak();
                Ok(Variant {
                    itag: stream.itag.clone(),
                    codec: stream.codec.clone(),
                    width: stream.width,
                    height: stream.height,
                    rate: if stream.rate > 0.0 { stream.rate } else { 30.0 },
                    peak,
                    average: if stream.bits > 0.0 { stream.bits } else { peak },
                })
            };
            let audio = variant(audio)?;
            let tiers = nearest(resolved.videos.iter().map(|stream| stream.tier), wanted.height);
            let videos = resolved.videos.iter().filter(|stream| tiers.contains(&stream.tier));
            let videos: Vec<Variant> = videos.filter_map(|stream| variant(stream).ok()).collect();
            if videos.is_empty() {
                return Err(none);
            }
            Ok(playlists::of_streams(&videos, &audio, wanted.suffix))
        })
    }

    pub fn stream_playlist(&self, id: &str, itag: &str, suffix: &str) -> Done<String> {
        self.with_fresh_addresses(id, |resolved| {
            let stream = resolved
                .stream(itag)
                .filter(|stream| ["mp4", "m4a"].contains(&stream.extension.as_str()));
            let stream = stream.ok_or(Trouble::Missing("no such stream"))?;
            let address = format!("{itag}.{}{suffix}", stream.extension);
            Ok(self.index(resolved, stream)?.playlist(&address))
        })
    }

    pub fn media(&self, id: &str, itag: &str, suffix: &str) -> Done<String> {
        self.with_fresh_addresses(id, |resolved| {
            let none = Trouble::Missing("no such playlist");
            let (_, master) = self.hls(resolved).ok_or(none.clone())?;
            let (_, address) = master
                .media
                .iter()
                .find(|(other, _)| other == itag)
                .ok_or(none.clone())?;
            let hls = resolved.hls.as_ref().ok_or(none)?;
            let text = self.upstream.text(address, &hls.headers)?;
            let (playlist, segments) = playlists::media(&text, address, itag, suffix);
            locked(&hls.segments).insert(itag.to_string(), Arc::new(segments));
            Ok(playlist)
        })
    }

    /// The desktop's: one video stream and the best audio, to open directly.
    pub fn to_open(&self, id: &str, wanted: Wanted) -> Done<ToOpen> {
        let resolved = self.resolve(id)?;
        let answer = |size: [u32; 2], video: String, audio: String, codec: &str| ToOpen {
            id: id.into(),
            title: resolved.title.clone(),
            channel: resolved.channel.clone(),
            duration: resolved.duration,
            width: size[0],
            height: size[1],
            video: format!("v1/video/{id}/{video}{}", wanted.suffix),
            audio: format!("v1/video/{id}/{audio}{}", wanted.suffix),
            audio_codec: codec.into(),
        };
        if let Some((text, _)) = self.hls(&resolved) {
            let master = playlists::master(text, "", wanted.height).ok_or(Trouble::Missing("no video stream"))?;
            let (video, audio) = (format!("h{}.m3u8", master.tallest), format!("h{}.m3u8", master.audio));
            return Ok(answer([master.width, master.height], video, audio, "aac"));
        }
        let tiers = nearest(resolved.videos.iter().map(|stream| stream.tier), wanted.height);
        let video = resolved
            .videos
            .iter()
            .find(|stream| tiers.first() == Some(&stream.tier));
        let video = video.ok_or(Trouble::Missing("no video stream"))?;
        let audio = resolved
            .opus
            .as_ref()
            .or(resolved.audio.as_ref())
            .ok_or(Trouble::Missing("no audio stream"))?;
        let file = |stream: &Stream| format!("{}.{}", stream.itag, stream.extension);
        Ok(answer(
            [video.width, video.height],
            file(video),
            file(audio),
            &audio.codec,
        ))
    }

    pub fn thumbnail(&self, id: &str) -> Option<Arc<Vec<u8>>> {
        if !is_video_id(id) {
            return None;
        }
        if let Some(kept) = locked(&self.thumbnails).get(id) {
            return Some(kept.clone());
        }
        let (_, picture) = (self.pictures)(&format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")).ok()?;
        let picture = Arc::new(picture);
        let mut kept = locked(&self.thumbnails);
        if kept.len() >= MOST_THUMBNAILS {
            kept.clear();
        }
        kept.insert(id.to_string(), picture.clone());
        Some(picture)
    }
}
