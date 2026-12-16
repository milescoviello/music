//! Artist pictures, biographies, related artists and top tracks from Deezer, the one source of
//! artist information: its public API needs no key, and biographies come with an anonymous token.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const API: &str = "https://api.deezer.com";
const TOKEN: &str = "https://auth.deezer.com/login/anonymous?jo=p&rto=c";
const PIPE: &str = "https://pipe.deezer.com/api";
/// Deezer answers this error code when too many requests came too fast.
const QUOTA: i64 = 4;

/// An artist on Deezer: its id, name and pictures (56, 250, 500 and 1000 pixels).
#[derive(Debug, Clone, PartialEq)]
pub struct Artist {
    pub id: i64,
    pub name: String,
    pub fans: i64,
    pub pictures: [String; 4],
}

/// A top track: its title, album title and length in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub title: String,
    pub album: String,
    pub seconds: i64,
}

pub struct Deezer {
    agent: ureq::Agent,
    token: Mutex<Option<(String, Instant)>>,
}

#[derive(Debug)]
pub enum Failure {
    /// Too many requests: try again later.
    Quota,
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Quota => write!(f, "Deezer quota reached"),
            Failure::Other(message) => write!(f, "Deezer: {message}"),
        }
    }
}

impl Default for Deezer {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Deezer {
            agent,
            token: Mutex::new(None),
        }
    }
}

fn artist(value: &Value) -> Artist {
    let text = |key: &str| value[key].as_str().unwrap_or("").to_string();
    // A placeholder picture has no image id in its path.
    let picture = |key: &str| {
        Some(text(key))
            .filter(|p| !p.contains("/images/artist//"))
            .unwrap_or_default()
    };
    Artist {
        id: value["id"].as_i64().unwrap_or(0),
        name: text("name"),
        fans: value["nb_fan"].as_i64().unwrap_or(0),
        pictures: [
            picture("picture_small"),
            picture("picture_medium"),
            picture("picture_big"),
            picture("picture_xl"),
        ],
    }
}

/// The artist among the search results that is the one named: the same name, exactly before
/// whatever its case, then the one with most fans.
pub fn best(found: Vec<Artist>, name: &str) -> Option<Artist> {
    let rank = |a: &Artist| {
        if a.name == name {
            2
        } else {
            u8::from(a.name.to_lowercase() == name.to_lowercase())
        }
    };
    let mut found = found;
    found.sort_by(|a, b| rank(b).cmp(&rank(a)).then(b.fans.cmp(&a.fans)).then(a.id.cmp(&b.id)));
    found
        .into_iter()
        .next()
        .filter(|a| a.name.to_lowercase() == name.to_lowercase())
}

/// A biography as text: paragraphs on lines of their own, without markup.
pub fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for c in html.replace("</p>", "\n").chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => text.push(c),
            _ => {}
        }
    }
    text.trim().to_string()
}

impl Deezer {
    fn get(&self, url: &str) -> Result<Value, Failure> {
        let body = self
            .agent
            .get(url)
            .call()
            .map_err(|e| Failure::Other(e.to_string()))?
            .body_mut()
            .read_to_string()
            .map_err(|e| Failure::Other(e.to_string()))?;
        let value: Value = serde_json::from_str(&body).map_err(|e| Failure::Other(e.to_string()))?;
        match value["error"]["code"].as_i64() {
            Some(QUOTA) => Err(Failure::Quota),
            Some(_) => Err(Failure::Other(
                value["error"]["message"].as_str().unwrap_or("error").to_string(),
            )),
            None => Ok(value),
        }
    }

    /// A picture's bytes, from Deezer's image server.
    pub fn download(&self, url: &str) -> Result<Vec<u8>, Failure> {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut self
                .agent
                .get(url)
                .call()
                .map_err(|e| Failure::Other(e.to_string()))?
                .body_mut()
                .as_reader(),
            &mut bytes,
        )
        .map_err(|e| Failure::Other(e.to_string()))?;
        Ok(bytes)
    }

    /// The Deezer artist with this name, if there is one.
    pub fn find(&self, name: &str) -> Result<Option<Artist>, Failure> {
        let query: String = form_urlencoded::Serializer::new(String::new())
            .append_pair("q", name)
            .append_pair("order", "RANKING")
            .append_pair("limit", "50")
            .finish();
        let found = self.get(&format!("{API}/search/artist?{query}"))?;
        let artists = found["data"].as_array().into_iter().flatten().map(artist).collect();
        Ok(best(artists, name))
    }

    pub fn related(&self, id: i64) -> Result<Vec<String>, Failure> {
        let found = self.get(&format!("{API}/artist/{id}/related"))?;
        Ok(found["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["name"].as_str().map(String::from))
            .collect())
    }

    pub fn top(&self, id: i64, limit: usize) -> Result<Vec<Track>, Failure> {
        let found = self.get(&format!("{API}/artist/{id}/top?limit={limit}"))?;
        Ok(found["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| Track {
                title: t["title"].as_str().unwrap_or("").to_string(),
                album: t["album"]["title"].as_str().unwrap_or("").to_string(),
                seconds: t["duration"].as_i64().unwrap_or(0),
            })
            .collect())
    }

    fn token(&self) -> Result<String, Failure> {
        let mut kept = self.token.lock().map_err(|_| Failure::Other("token lock".into()))?;
        if let Some((token, until)) = kept.as_ref()
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let answer = self.get(TOKEN)?;
        let token = answer["jwt"]
            .as_str()
            .filter(|t| !t.is_empty())
            .ok_or(Failure::Other("no token".into()))?;
        // Anonymous tokens last hours; one is used for 30 minutes.
        *kept = Some((token.to_string(), Instant::now() + Duration::from_secs(30 * 60)));
        Ok(token.to_string())
    }

    /// The artist's biography in the language asked for, as text.
    pub fn biography(&self, id: i64, language: &str) -> Result<Option<String>, Failure> {
        let query = json!({
            "operationName": "ArtistBio",
            "variables": {"artistId": id.to_string()},
            "query": "query ArtistBio($artistId: String!) { artist(artistId: $artistId) { bio { full } } }",
        });
        let token = self.token()?;
        let body = self
            .agent
            .post(PIPE)
            .header("Accept-Language", language)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .send(query.to_string())
            .map_err(|e| Failure::Other(e.to_string()))?
            .body_mut()
            .read_to_string()
            .map_err(|e| Failure::Other(e.to_string()))?;
        let answer: Value = serde_json::from_str(&body).map_err(|e| Failure::Other(e.to_string()))?;
        if let Some(message) = answer["errors"][0]["message"].as_str() {
            return Err(Failure::Other(message.to_string()));
        }
        Ok(answer["data"]["artist"]["bio"]["full"]
            .as_str()
            .map(plain)
            .filter(|b| !b.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(id: i64, name: &str, fans: i64) -> Artist {
        Artist {
            id,
            name: name.into(),
            fans,
            pictures: Default::default(),
        }
    }

    #[test]
    fn the_artist_named_is_the_exact_name_first_then_the_one_with_most_fans() {
        let results = vec![
            found(1, "test artist", 900),
            found(2, "Test Artist", 10),
            found(3, "Test Artists", 5000),
        ];
        assert_eq!(best(results, "Test Artist").map(|a| a.id), Some(2));
        let results = vec![found(4, "test artist", 1), found(5, "TEST ARTIST", 50)];
        assert_eq!(best(results, "Test Artist").map(|a| a.id), Some(5));
        assert_eq!(best(vec![found(6, "Other Artist", 9)], "Test Artist"), None);
    }

    #[test]
    fn a_biography_loses_its_markup_and_keeps_its_paragraphs() {
        assert_eq!(plain("<p>First <b>part</b>.</p><p>Second.</p>"), "First part.\nSecond.");
    }
}
