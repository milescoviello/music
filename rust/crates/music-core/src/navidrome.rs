//! Navidrome's own API, beside Subsonic: what Subsonic cannot ask -- starred songs by when
//! they were last played, most played songs, a song's library -- and the one write it lacks,
//! moving a track inside a playlist. (Swift: `NavidromeClient`.)
//!
//! A JWT from `auth/login`, sent as `x-nd-authorization: Bearer <token>`; every answer
//! carries a fresh one (bare, checked 12-07), adopted so a long session slides forward. One
//! retry after a new login on 401.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer};

use crate::models::NamedItem;
use crate::server_route::ServerRoute;
use crate::subsonic::{ClientError, Credentials};

fn server_date<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    let text: Option<String> = Option::deserialize(d)?;
    Ok(crate::server_date::ServerDate::parse(text.as_deref()))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSong {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub album_artist_id: Option<String>,
    #[serde(default)]
    pub play_count: Option<i64>,
    #[serde(default, deserialize_with = "server_date")]
    pub play_date: Option<DateTime<Utc>>,
    #[serde(default)]
    pub starred: Option<bool>,
    #[serde(default)]
    pub rating: Option<i64>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub missing: Option<bool>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub genres: Option<Vec<NamedItem>>,
}

impl NativeSong {
    pub fn main_genre(&self) -> Option<String> {
        crate::genre::MainGenre::pick(&crate::genre::MainGenre::names(
            self.genres.as_deref(),
            self.genre.as_deref(),
        ))
    }
}

pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
}

#[derive(Clone)]
pub struct NavidromeClient {
    http: reqwest::Client,
    credentials: Arc<Mutex<Option<Credentials>>>,
    token: Arc<Mutex<Option<String>>>,
    route: Option<Arc<ServerRoute>>,
}

pub const PAGE_SIZE: usize = 1000;

impl NavidromeClient {
    pub fn new(route: Option<Arc<ServerRoute>>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            http,
            credentials: Arc::new(Mutex::new(None)),
            token: Arc::new(Mutex::new(None)),
            route,
        }
    }

    pub fn configure(&self, credentials: Option<Credentials>) {
        *self.credentials.lock().unwrap() = credentials;
        *self.token.lock().unwrap() = None;
    }

    fn base(&self) -> Result<(url::Url, Credentials), ClientError> {
        let credentials = self
            .credentials
            .lock()
            .unwrap()
            .clone()
            .ok_or(ClientError::NotConfigured)?;
        let base = match &self.route {
            Some(route) => route.resolve(&credentials.base_url),
            None => credentials.base_url.clone(),
        };
        Ok((base, credentials))
    }

    fn join(base: &url::Url, path: &str) -> Result<url::Url, ClientError> {
        let mut text = base.as_str().trim_end_matches('/').to_string();
        text.push('/');
        text.push_str(path);
        url::Url::parse(&text).map_err(|_| ClientError::NotConfigured)
    }

    async fn login(&self) -> Result<String, ClientError> {
        let (base, credentials) = self.base()?;
        let answer = self
            .http
            .post(Self::join(&base, "auth/login")?)
            .json(&serde_json::json!({ "username": credentials.username, "password": credentials.password }))
            .send()
            .await
            .map_err(|e| ClientError::from_request_error(&e))?;
        if answer.status().as_u16() != 200 {
            return Err(ClientError::Server("The server rejected the login.".into()));
        }
        let body: serde_json::Value = answer
            .json()
            .await
            .map_err(|_| ClientError::Server("The server rejected the login.".into()))?;
        let token = body
            .get("token")
            .and_then(|t| t.as_str())
            .ok_or_else(|| ClientError::Server("The server rejected the login.".into()))?
            .to_string();
        *self.token.lock().unwrap() = Some(token.clone());
        Ok(token)
    }

    async fn bearer(&self) -> Result<String, ClientError> {
        let existing = self.token.lock().unwrap().clone();
        match existing {
            Some(t) => Ok(t),
            None => self.login().await,
        }
    }

    async fn request<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
    ) -> Result<(T, Option<usize>), ClientError> {
        for attempt in 0..2 {
            let bearer = self.bearer().await?;
            let (base, _) = self.base()?;
            let mut url = Self::join(&base, path)?;
            {
                let mut pairs = url.query_pairs_mut();
                for (k, v) in query {
                    pairs.append_pair(k, v);
                }
            }
            let started = std::time::Instant::now();
            let answer = self
                .http
                .get(url)
                .header("x-nd-authorization", format!("Bearer {bearer}"))
                .send()
                .await
                .map_err(|e| ClientError::from_request_error(&e))?;
            let status = answer.status().as_u16();
            if status == 401 && attempt == 0 {
                *self.token.lock().unwrap() = None;
                continue;
            }
            if status != 200 {
                return Err(ClientError::Server(format!("The server replied {status}.")));
            }
            if let Some(refreshed) = answer.headers().get("x-nd-authorization").and_then(|h| h.to_str().ok())
                && !refreshed.is_empty()
            {
                *self.token.lock().unwrap() = Some(refreshed.to_string());
            }
            let total = answer
                .headers()
                .get("x-total-count")
                .and_then(|h| h.to_str().ok())
                .and_then(|t| t.parse().ok());
            let bytes = answer.bytes().await.map_err(|e| ClientError::from_request_error(&e))?;
            crate::subsonic::record_if_slow(path, bytes.len(), started);
            let decoded =
                serde_json::from_slice(&bytes).map_err(|e| ClientError::Server(format!("unreadable answer: {e}")))?;
            return Ok((decoded, total));
        }
        Err(ClientError::Server("The server would not authenticate.".into()))
    }

    pub async fn songs(
        &self,
        filters: &[(&str, &str)],
        sorted_by: &str,
        ascending: bool,
        start: usize,
        limit: usize,
    ) -> Result<Page<NativeSong>, ClientError> {
        let mut query: Vec<(String, String)> = filters.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        query.push(("_sort".into(), sorted_by.into()));
        query.push(("_order".into(), if ascending { "ASC" } else { "DESC" }.into()));
        query.push(("_start".into(), start.to_string()));
        query.push(("_end".into(), (start + limit).to_string()));
        let (items, total): (Vec<NativeSong>, Option<usize>) = self.request("api/song", &query).await?;
        let total = total.unwrap_or(items.len());
        Ok(Page { items, total })
    }

    /// The songs with these ids, a hundred per request; ones the server no longer has are
    /// simply not in the answer. (Swift: `NavidromeClient.songs(ids:)`.)
    pub async fn songs_by_ids(&self, ids: &[String]) -> Result<Vec<NativeSong>, ClientError> {
        let mut unique: Vec<&String> = ids.iter().collect();
        unique.sort();
        unique.dedup();
        let mut found = Vec::new();
        for chunk in unique.chunks(100) {
            let mut query: Vec<(String, String)> = chunk.iter().map(|id| ("id".to_string(), id.to_string())).collect();
            query.push(("_start".into(), "0".into()));
            query.push(("_end".into(), chunk.len().to_string()));
            let (rows, _): (Vec<NativeSong>, Option<usize>) = self.request("api/song", &query).await?;
            found.extend(rows);
        }
        Ok(found)
    }

    /// Starred songs, least recently played first.
    pub async fn forgotten_favourites(&self, limit: usize) -> Result<Vec<NativeSong>, ClientError> {
        Ok(self
            .songs(&[("starred", "true")], "playDate", true, 0, limit)
            .await?
            .items)
    }

    pub async fn recently_played(&self, limit: usize) -> Result<Vec<NativeSong>, ClientError> {
        Ok(self
            .songs(&[], "playDate", false, 0, limit)
            .await?
            .items
            .into_iter()
            .filter(|s| s.play_date.is_some() && s.play_count.unwrap_or(0) > 0)
            .collect())
    }

    pub async fn most_played(&self, limit: usize) -> Result<Vec<NativeSong>, ClientError> {
        Ok(self
            .songs(&[], "playCount", false, 0, limit)
            .await?
            .items
            .into_iter()
            .filter(|s| s.play_count.unwrap_or(0) > 0)
            .collect())
    }

    /// Most played, copies of one recording (same title and artist) counted together.
    pub async fn most_played_recordings(&self, limit: usize) -> Result<Vec<NativeSong>, ClientError> {
        let counted = self.most_played(limit * 4).await?;
        let key = |s: &NativeSong| {
            format!(
                "{}\u{1F}{}",
                crate::search::SearchRanking::normalised(&s.title),
                crate::search::SearchRanking::normalised(s.artist.as_deref().unwrap_or(""))
            )
        };
        let mut order: Vec<String> = Vec::new();
        let mut first: std::collections::HashMap<String, NativeSong> = Default::default();
        let mut totals: std::collections::HashMap<String, i64> = Default::default();
        for s in counted {
            let k = key(&s);
            *totals.entry(k.clone()).or_insert(0) += s.play_count.unwrap_or(0);
            first.entry(k.clone()).or_insert_with(|| {
                order.push(k.clone());
                s
            });
        }
        let mut merged: Vec<(usize, i64, NativeSong)> = order
            .iter()
            .enumerate()
            .filter_map(|(i, k)| {
                let mut s = first.remove(k)?;
                s.play_count = Some(totals[k]);
                Some((i, totals[k], s))
            })
            .collect();
        merged.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        Ok(merged.into_iter().take(limit).map(|m| m.2).collect())
    }

    /// Songs by id, a hundred to a request.
    pub async fn songs_by_id(&self, ids: &[String]) -> Result<Vec<NativeSong>, ClientError> {
        let unique: Vec<String> = ids.iter().cloned().collect::<HashSet<_>>().into_iter().collect();
        let mut found = Vec::new();
        for chunk in unique.chunks(100) {
            let mut query: Vec<(String, String)> = chunk.iter().map(|id| ("id".to_string(), id.clone())).collect();
            query.push(("_start".into(), "0".into()));
            query.push(("_end".into(), chunk.len().to_string()));
            let (rows, _): (Vec<NativeSong>, _) = self.request("api/song", &query).await?;
            found.extend(rows);
        }
        Ok(found)
    }

    /// Which of `ids` are in library `library_id`.
    pub async fn song_ids_in_library(&self, ids: &[String], library_id: i64) -> Result<HashSet<String>, ClientError> {
        #[derive(Deserialize)]
        struct Row {
            id: String,
        }
        let unique: Vec<String> = ids.iter().cloned().collect::<HashSet<_>>().into_iter().collect();
        let mut found = HashSet::new();
        for chunk in unique.chunks(100) {
            let mut query: Vec<(String, String)> = chunk.iter().map(|id| ("id".to_string(), id.clone())).collect();
            query.push(("library_id".into(), library_id.to_string()));
            query.push(("_start".into(), "0".into()));
            query.push(("_end".into(), chunk.len().to_string()));
            let (rows, _): (Vec<Row>, _) = self.request("api/song", &query).await?;
            found.extend(rows.into_iter().map(|r| r.id));
        }
        Ok(found)
    }

    /// Which of the albums `ids` are in library `library_id`.
    pub async fn album_ids_in_library(&self, ids: &[String], library_id: i64) -> Result<HashSet<String>, ClientError> {
        #[derive(Deserialize)]
        struct Row {
            id: String,
        }
        let unique: Vec<String> = ids.iter().cloned().collect::<HashSet<_>>().into_iter().collect();
        let mut found = HashSet::new();
        for chunk in unique.chunks(100) {
            let mut query: Vec<(String, String)> = chunk.iter().map(|id| ("id".to_string(), id.clone())).collect();
            query.push(("library_id".into(), library_id.to_string()));
            query.push(("_start".into(), "0".into()));
            query.push(("_end".into(), chunk.len().to_string()));
            let (rows, _): (Vec<Row>, _) = self.request("api/album", &query).await?;
            found.extend(rows.into_iter().map(|r| r.id));
        }
        Ok(found)
    }

    /// Moves the track at `position` to just before `insert_before`, in place on the server.
    pub async fn move_playlist_track(
        &self,
        playlist_id: &str,
        position: usize,
        insert_before: usize,
    ) -> Result<(), ClientError> {
        if crate::models::test_copy::is_on() {
            return Err(ClientError::Server("A test copy does not write to the server.".into()));
        }
        for attempt in 0..2 {
            let bearer = self.bearer().await?;
            let (base, _) = self.base()?;
            let url = Self::join(&base, &format!("api/playlist/{playlist_id}/tracks/{position}"))?;
            let answer = self
                .http
                .put(url)
                .header("x-nd-authorization", format!("Bearer {bearer}"))
                .json(&serde_json::json!({ "insert_before": insert_before.to_string() }))
                .send()
                .await
                .map_err(|e| ClientError::from_request_error(&e))?;
            let status = answer.status().as_u16();
            if status == 401 && attempt == 0 {
                *self.token.lock().unwrap() = None;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(ClientError::Server(format!("The server replied {status}.")));
            }
            return Ok(());
        }
        Err(ClientError::Server("The server would not authenticate.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_native_song() {
        let text = r#"[{"id":"s1","title":"T","albumId":"a","playCount":3,"playDate":"2026-11-02T10:11:12.123456789Z","starred":true,"duration":201.5,"genres":[{"id":"g","name":"Rock"},{"id":"h","name":"Hard Rock"}]}]"#;
        let songs: Vec<NativeSong> = serde_json::from_str(text).unwrap();
        assert_eq!(songs[0].play_count, Some(3));
        assert!(songs[0].play_date.is_some());
        assert_eq!(songs[0].main_genre().as_deref(), Some("Hard Rock"));
    }
}
