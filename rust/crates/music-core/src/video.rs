//! Music videos, from the sonic service (`server/sonic/sonic/video.py`): a song's official
//! video found on YouTube, the pick made by hand that replaces it, and the addresses a
//! player opens. (Swift: `VideoClient`.)
//!
//! Those addresses are the service's, not YouTube's. It writes the HLS playlists itself
//! from YouTube's own streams and relays their bytes, so a video plays in the system
//! player with no ads, and from a phone away from home (YouTube's stream addresses only
//! work from the address that asked for them).

use serde::{Deserialize, Serialize};
use url::Url;

use crate::sonic::{Configuration, SonicClient, SonicError, SonicErrorKind};

/// One video the service knows: a search result, or a song's match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub verified: Option<bool>,
    #[serde(default)]
    pub views: Option<i64>,
    /// The service's reading of what the video is of -- "Artist - Song (Official
    /// Video)" -- for asking the library to get it.
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub song: Option<String>,
}

impl Video {
    /// "3:41"
    pub fn duration_text(&self) -> Option<String> {
        let duration = self.duration.filter(|duration| *duration > 0.0)?;
        let seconds = duration.round() as i64;
        Some(if seconds >= 3600 {
            format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
        } else {
            format!("{}:{:02}", seconds / 60, seconds % 60)
        })
    }

    /// "Channel · 3:41"
    pub fn subtitle(&self) -> String {
        let channel = if self.channel.is_empty() {
            None
        } else {
            Some(self.channel.clone())
        };
        let parts: Vec<Option<String>> = vec![channel, self.duration_text()];
        parts.iter().flatten().cloned().collect::<Vec<_>>().join(" · ")
    }
}

/// A song's video: chosen by hand (`manual`), found by the service, or none (`video`
/// nil). `offset` is how far into the video the song's first second is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub video: Option<Video>,
    pub manual: bool,
    pub offset: f64,
}

/// What the desktop opens: the tallest video stream and the best audio, as paths on
/// the service.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Streams {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub video: String,
    pub audio: String,
    #[serde(rename = "audioCodec")]
    pub audio_codec: String,
}

/// How tall music videos play, from the Streaming settings. Auto is every height up to
/// 1080p, which the player picks among by the connection; a height is that one, or the
/// nearest under it the video has, and stays there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoQuality {
    #[default]
    Auto,
    P1080,
    P720,
    P480,
    P360,
}

impl VideoQuality {
    pub const ALL: [VideoQuality; 5] = [
        VideoQuality::Auto,
        VideoQuality::P1080,
        VideoQuality::P720,
        VideoQuality::P480,
        VideoQuality::P360,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P480 => "480p",
            Self::P360 => "360p",
        }
    }

    pub fn max_height(&self) -> Option<i64> {
        match self {
            Self::Auto => None,
            Self::P1080 => Some(1080),
            Self::P720 => Some(720),
            Self::P480 => Some(480),
            Self::P360 => Some(360),
        }
    }

    pub fn from_raw(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::Auto),
            1080 => Some(Self::P1080),
            720 => Some(Self::P720),
            480 => Some(Self::P480),
            360 => Some(Self::P360),
            _ => None,
        }
    }

    pub fn as_raw(&self) -> i64 {
        match self {
            Self::Auto => 0,
            Self::P1080 => 1080,
            Self::P720 => 720,
            Self::P480 => 480,
            Self::P360 => 360,
        }
    }
}

/// The music videos' side of the sonic service.
#[derive(Clone)]
pub struct VideoClient {
    sonic: SonicClient,
    http: reqwest::Client,
}

impl VideoClient {
    pub fn new(configuration: Configuration) -> Self {
        Self {
            sonic: SonicClient::new(configuration),
            http: reqwest::Client::new(),
        }
    }

    pub fn with_route(
        configuration: Configuration,
        route: Option<std::sync::Arc<crate::server_route::ServerRoute>>,
    ) -> Self {
        Self {
            sonic: SonicClient::with_route(configuration, route),
            http: reqwest::Client::new(),
        }
    }

    pub fn configuration(&self) -> Configuration {
        self.sonic.configuration.clone()
    }

    // MARK: - Calls

    /// YouTube's results for a search, best first.
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Video>, SonicError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let answer = self
            .send(
                "GET",
                "v1/video/search",
                &[("q".into(), trimmed.into()), ("limit".into(), limit.to_string())],
                None,
                20,
            )
            .await?;
        #[derive(Deserialize)]
        struct Items {
            items: Vec<Video>,
        }
        Ok(serde_json::from_slice::<Items>(&answer).map_err(unreadable)?.items)
    }

    /// The song's video, found the first time it is asked for. `warm` has the service open
    /// the video's streams ahead, so the switch to it is immediate.
    pub async fn find(
        &self,
        artist: &str,
        title: &str,
        duration: Option<f64>,
        warm: bool,
    ) -> Result<Match, SonicError> {
        let mut query: Vec<(String, String)> = vec![("artist".into(), artist.into()), ("title".into(), title.into())];
        if let Some(duration) = duration.filter(|duration| *duration > 0.0) {
            query.push(("duration".into(), (duration.round() as i64).to_string()));
        }
        if warm {
            query.push(("warm".into(), "1".into()));
        }
        let answer = self.send("GET", "v1/video/match", &query, None, 30).await?;
        serde_json::from_slice(&answer).map_err(unreadable)
    }

    /// The video this song gets from now on.
    pub async fn choose(&self, video: &Video, artist: &str, title: &str) -> Result<Match, SonicError> {
        #[derive(Serialize)]
        struct Choice<'a> {
            artist: &'a str,
            title: &'a str,
            video: &'a Video,
        }
        let body = serde_json::to_vec(&Choice { artist, title, video }).map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        let answer = self.send("PUT", "v1/video/match", &[], Some(body), 15).await?;
        serde_json::from_slice(&answer).map_err(unreadable)
    }

    /// Back to the automatic pick.
    pub async fn use_automatic(&self, artist: &str, title: &str) -> Result<(), SonicError> {
        self.send(
            "DELETE",
            "v1/video/match",
            &[("artist".into(), artist.into()), ("title".into(), title.into())],
            None,
            15,
        )
        .await?;
        Ok(())
    }

    pub async fn streams(&self, video_id: &str, quality: VideoQuality) -> Result<Streams, SonicError> {
        let query: Vec<(String, String)> = quality
            .max_height()
            .map(|height| vec![("height".into(), height.to_string())])
            .unwrap_or_default();
        let answer = self
            .send("GET", &format!("v1/video/{video_id}/streams"), &query, None, 30)
            .await?;
        serde_json::from_slice(&answer).map_err(unreadable)
    }

    // MARK: - Addresses

    /// What AVPlayer opens: every height, adaptive, with the audio -- or, for a chosen
    /// quality, the one height.
    pub fn master_url(&self, video_id: &str, quality: VideoQuality) -> Option<Url> {
        let extra: Vec<(String, String)> = quality
            .max_height()
            .map(|height| vec![("height".into(), height.to_string())])
            .unwrap_or_default();
        self.media_url(&format!("v1/video/{video_id}/master.m3u8"), &extra)
    }

    pub fn thumbnail_url(&self, video_id: &str) -> Option<Url> {
        self.media_url(&format!("v1/video/{video_id}/thumb"), &[])
    }

    /// A path the service named (`Streams.video`), as an address. The token, when there is
    /// one, rides on the address: a player fetching it cannot add our header.
    pub fn media_url(&self, path: &str, extra: &[(String, String)]) -> Option<Url> {
        // The service names its paths with the token already on; it is not doubled.
        let bare = path.split('?').next().unwrap_or(path);
        let mut items: Vec<(String, String)> = extra.to_vec();
        if let Some(token) = self
            .sonic
            .configuration
            .token
            .as_deref()
            .filter(|token| !token.is_empty())
        {
            items.push(("token".into(), token.into()));
        }
        self.sonic.url(bare, &items)
    }

    /// The video id in a YouTube link someone pasted, or nil. Takes watch, share, Shorts,
    /// embed and YouTube Music links, and a bare id.
    pub fn video_id_from_link(text: &str) -> Option<String> {
        let trimmed = text.trim();
        if is_video_id(trimmed) {
            return Some(trimmed.to_string());
        }
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        let url = Url::parse(&with_scheme).ok()?;
        let host = url.host_str()?.to_ascii_lowercase();
        if host.ends_with("youtu.be") {
            let id = url
                .path()
                .split('/')
                .filter(|part| !part.is_empty())
                .next()
                .unwrap_or("");
            return if is_video_id(id) { Some(id.to_string()) } else { None };
        }
        if !(host.ends_with("youtube.com") || host.ends_with("youtube-nocookie.com")) {
            return None;
        }
        for (key, value) in url.query_pairs() {
            if key == "v" && is_video_id(&value) {
                return Some(value.into_owned());
            }
        }
        let parts: Vec<&str> = url.path().split('/').filter(|part| !part.is_empty()).collect();
        if parts.len() >= 2 && ["shorts", "embed", "live", "v"].contains(&parts[0]) && is_video_id(parts[1]) {
            return Some(parts[1].to_string());
        }
        None
    }

    // MARK: - Plumbing

    pub fn url(&self, path: &str, query: &[(String, String)]) -> Option<Url> {
        self.sonic.url(path, query)
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        query: &[(String, String)],
        body: Option<Vec<u8>>,
        timeout: u64,
    ) -> Result<Vec<u8>, SonicError> {
        let url = self.sonic.url(path, query).ok_or(SonicError {
            kind: SonicErrorKind::BadURL,
        })?;
        let mut request = match method {
            "GET" => self.http.get(url),
            "PUT" => self.http.put(url),
            "DELETE" => self.http.delete(url),
            _ => self.http.get(url),
        };
        request = request.timeout(std::time::Duration::from_secs(timeout));
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        if let Some(token) = self
            .sonic
            .configuration
            .token
            .as_deref()
            .filter(|token| !token.is_empty())
        {
            request = request.header("X-Sonic-Token", token);
        }
        let answer = request.send().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        let status = answer.status().as_u16();
        if status == 404 {
            return Err(SonicError {
                kind: SonicErrorKind::NotFound,
            });
        }
        if !(200..300).contains(&status) {
            return Err(SonicError::status(status));
        }
        Ok(answer
            .bytes()
            .await
            .map_err(|e| SonicError {
                kind: SonicErrorKind::Transport(e.to_string()),
            })?
            .to_vec())
    }
}

pub fn is_video_id(text: &str) -> bool {
    text.len() == 11
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn unreadable(error: serde_json::Error) -> SonicError {
    SonicError {
        kind: SonicErrorKind::Transport(format!("unreadable: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_youtube_link_gives_its_video() {
        let id = "AbCdEfGhIj0";
        for link in [
            "https://www.youtube.com/watch?v=AbCdEfGhIj0",
            "https://www.youtube.com/watch?v=AbCdEfGhIj0&list=PLx&t=42s",
            "https://m.youtube.com/watch?feature=share&v=AbCdEfGhIj0",
            "https://music.youtube.com/watch?v=AbCdEfGhIj0",
            "https://youtu.be/AbCdEfGhIj0?si=abc",
            "youtu.be/AbCdEfGhIj0",
            "https://www.youtube.com/shorts/AbCdEfGhIj0",
            "https://www.youtube.com/embed/AbCdEfGhIj0",
            "https://www.youtube-nocookie.com/embed/AbCdEfGhIj0",
            "  AbCdEfGhIj0  ",
        ] {
            assert_eq!(VideoClient::video_id_from_link(link).as_deref(), Some(id), "{link}");
        }
    }

    #[test]
    fn words_and_other_sites_are_not_videos() {
        for text in [
            "glass harbor low tide",
            "https://example.com/watch?v=AbCdEfGhIj0",
            "AbCdEfGhIj",
            "AbCdEfGhIj0x",
            "https://youtu.be/",
            "https://www.youtube.com/channel/UCabcdefghij",
            "",
        ] {
            assert_eq!(VideoClient::video_id_from_link(text), None, "{text}");
        }
    }

    #[test]
    fn player_addresses_are_the_services_own() {
        let client = VideoClient::new(Configuration {
            base_url: Url::parse("http://sonic.local:8650").unwrap(),
            token: None,
        });
        assert_eq!(
            client.master_url("AbCdEfGhIj0", VideoQuality::Auto).unwrap().as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/master.m3u8"
        );
        assert_eq!(
            client.media_url("v1/video/AbCdEfGhIj0/137.mp4", &[]).unwrap().as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/137.mp4"
        );
    }

    #[test]
    fn the_token_rides_on_addresses_a_player_fetches() {
        let client = VideoClient::new(Configuration {
            base_url: Url::parse("http://sonic.local:8650").unwrap(),
            token: Some("s3cret".into()),
        });
        assert_eq!(
            client.master_url("AbCdEfGhIj0", VideoQuality::Auto).unwrap().as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/master.m3u8?token=s3cret"
        );
        // The service names its paths with the token already on; it is not doubled.
        assert_eq!(
            client
                .media_url("v1/video/AbCdEfGhIj0/251.webm?token=s3cret", &[])
                .unwrap()
                .as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/251.webm?token=s3cret"
        );
    }

    /// A chosen quality asks the service for that one height; Auto asks for every height.
    #[test]
    fn a_chosen_quality_rides_on_the_address() {
        let client = VideoClient::new(Configuration {
            base_url: Url::parse("http://sonic.local:8650").unwrap(),
            token: None,
        });
        assert_eq!(
            client.master_url("AbCdEfGhIj0", VideoQuality::P720).unwrap().as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/master.m3u8?height=720"
        );
        assert_eq!(
            client.master_url("AbCdEfGhIj0", VideoQuality::Auto).unwrap().as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/master.m3u8"
        );
        let guarded = VideoClient::new(Configuration {
            base_url: Url::parse("http://sonic.local:8650").unwrap(),
            token: Some("s3cret".into()),
        });
        assert_eq!(
            guarded.master_url("AbCdEfGhIj0", VideoQuality::P480).unwrap().as_str(),
            "http://sonic.local:8650/v1/video/AbCdEfGhIj0/master.m3u8?height=480&token=s3cret"
        );
        assert_eq!(
            VideoQuality::ALL
                .iter()
                .map(|quality| quality.label())
                .collect::<Vec<_>>(),
            ["Auto", "1080p", "720p", "480p", "360p"]
        );
    }

    #[test]
    fn a_video_says_its_own_time() {
        let video = Video {
            id: "x".into(),
            title: "t".into(),
            channel: String::new(),
            duration: Some(61.0),
            verified: None,
            views: None,
            artist: None,
            song: None,
        };
        assert_eq!(video.duration_text().as_deref(), Some("1:01"));
        assert_eq!(video.subtitle(), "1:01");
        let long = Video {
            duration: Some(3725.0),
            ..video
        };
        assert_eq!(long.duration_text().as_deref(), Some("1:02:05"));
        assert_eq!(long.subtitle(), "1:02:05");
    }

    #[test]
    fn decodes_the_services_answers() {
        let found: Match = serde_json::from_str(
            r#"{"video":{"id":"AbCdEfGhIj0","title":"Glass Harbor - Low Tide","channel":"Glass Harbor","duration":241.0},
                "manual":true,"offset":0.0}"#,
        )
        .unwrap();
        assert_eq!(found.video.as_ref().unwrap().channel, "Glass Harbor");
        assert!(found.manual);

        let none: Match = serde_json::from_str(r#"{"video":null,"manual":false,"offset":0.0}"#).unwrap();
        assert!(none.video.is_none());

        let streams: Streams = serde_json::from_str(
            r#"{"id":"AbCdEfGhIj0","title":"Low Tide","channel":"Glass Harbor","duration":241.0,"width":1920,"height":1080,
                "video":"v1/video/AbCdEfGhIj0/137.mp4","audio":"v1/video/AbCdEfGhIj0/251.webm","audioCodec":"opus"}"#,
        )
        .unwrap();
        assert_eq!(streams.height, 1080);
        assert_eq!(streams.audio_codec, "opus");
    }

    #[test]
    fn a_search_result_carries_the_services_guess() {
        let video: Video = serde_json::from_str(
            r#"{"id":"AbCdEfGhIj0","title":"Glass Harbor - Low Tide (Official Video)","channel":"GlassHarborVEVO",
                "duration":3725,"verified":true,"views":1200000,"artist":"Glass Harbor","song":"Low Tide"}"#,
        )
        .unwrap();
        assert_eq!(video.artist.as_deref(), Some("Glass Harbor"));
        assert_eq!(video.song.as_deref(), Some("Low Tide"));
        assert_eq!(video.duration_text().as_deref(), Some("1:02:05"));
        assert_eq!(video.subtitle(), "GlassHarborVEVO · 1:02:05");
    }
}
