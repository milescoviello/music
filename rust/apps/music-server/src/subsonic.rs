use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::keys::{Scope, hex, random_hex};
use crate::reply::Refused;

const CLIENT: &str = "sonic";
const API_VERSION: &str = "1.16.1";
const MOST_BYTES: u64 = 256 << 20;
const TOKEN_KEPT: Duration = Duration::from_secs(3600);

const READING: &str = "ping getLicense getOpenSubsonicExtensions getMusicFolders getIndexes getMusicDirectory \
    getGenres getArtists getArtist getAlbum getSong getVideos getVideoInfo getArtistInfo getArtistInfo2 getAlbumInfo \
    getAlbumInfo2 getSimilarSongs getSimilarSongs2 getTopSongs getAlbumList getAlbumList2 getRandomSongs \
    getSongsByGenre getNowPlaying getStarred getStarred2 search search2 search3 getPlaylists getPlaylist stream \
    download hls getCaptions getCoverArt getLyrics getLyricsBySongId getAvatar getPlayQueue getPlayQueueByIndex \
    getShares getPodcasts getNewestPodcasts getInternetRadioStations getUser getScanStatus getBookmarks tokenInfo";
const CHANGING: &str = "star unstar setRating scrobble createPlaylist updatePlaylist savePlayQueue \
    savePlayQueueByIndex createBookmark createShare updateShare";
const DELETING: &str = "deletePlaylist deleteShare deleteBookmark deleteInternetRadioStation deletePodcastChannel \
    deletePodcastEpisode deleteUser";
const BYTES: &str = "stream download hls getCoverArt getAvatar getCaptions";

fn is_among(methods: &str, method: &str) -> bool {
    methods.split_whitespace().any(|known| known == method)
}

/// A method not known here needs `admin`, so one the library server gains later is safe until it is
/// sorted.
pub fn scope_for(method: &str) -> Scope {
    if is_among(READING, method) {
        Scope::Read
    } else if method == "jukeboxControl" {
        Scope::Play
    } else if is_among(CHANGING, method) {
        Scope::Library
    } else {
        Scope::Admin
    }
}

pub fn is_deleting(method: &str, params: &Value) -> bool {
    let takes_songs_off = match &params["songIndexToRemove"] {
        Value::Null => false,
        Value::Array(places) => !places.is_empty(),
        Value::String(place) => !place.is_empty(),
        _ => true,
    };
    is_among(DELETING, method) || (method == "updatePlaylist" && takes_songs_off)
}

pub fn is_bytes(method: &str) -> bool {
    is_among(BYTES, method)
}

pub type Params = Vec<(String, String)>;

fn plain(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

pub fn params(values: &Map<String, Value>) -> Params {
    values
        .iter()
        .flat_map(|(name, value)| {
            let items = match value {
                Value::Array(items) => items.iter().collect(),
                other => vec![other],
            };
            items.into_iter().filter_map(|item| Some((name.clone(), plain(item)?)))
        })
        .collect()
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct SignIn {
    #[serde(rename = "u")]
    user: String,
    #[serde(rename = "p", skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(rename = "t", skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(rename = "s", skip_serializing_if = "Option::is_none")]
    salt: Option<String>,
}

impl SignIn {
    fn signed(&self) -> Option<[(&'static str, String); 3]> {
        let (token, salt) = match (&self.password, &self.token, &self.salt) {
            (Some(password), _, _) => {
                let salt = random_hex::<6>();
                (hex(&Md5::digest(format!("{password}{salt}"))), salt)
            }
            (None, Some(token), Some(salt)) => (token.clone(), salt.clone()),
            _ => return None,
        };
        (!self.user.is_empty()).then(|| [("u", self.user.clone()), ("t", token), ("s", salt)])
    }
}

pub type Upstream = ureq::http::Response<ureq::Body>;

pub struct Subsonic {
    pub address: String,
    path: PathBuf,
    agent: ureq::Agent,
    session: Mutex<Option<(Instant, String)>>,
}

fn unanswered(error: impl std::fmt::Display) -> Refused {
    Refused::new(503, format!("the music server is not answering: {error}"))
}

fn odd(status: u16) -> Refused {
    Refused::new(502, format!("the music server answered {status}"))
}

fn json_of(answer: &mut Upstream) -> Result<Value, Refused> {
    let body = answer.body_mut().with_config().limit(MOST_BYTES).read_to_vec();
    serde_json::from_slice(&body.map_err(unanswered)?).map_err(unanswered)
}

impl Subsonic {
    pub fn new(address: &str, data: &Path) -> Subsonic {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .http_status_as_error(false);
        Subsonic {
            address: address.trim_end_matches('/').into(),
            path: data.join("navidrome-auth.json"),
            agent: config.build().into(),
            session: Mutex::default(),
        }
    }

    fn sign_in(&self) -> SignIn {
        let text = std::fs::read(&self.path).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn keep(&self, sign_in: &SignIn) -> std::io::Result<()> {
        let partial = self.path.with_extension("part");
        std::fs::write(&partial, "")?;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o600))?;
        std::fs::write(&partial, serde_json::to_vec(sign_in)?)?;
        std::fs::rename(&partial, &self.path)
    }

    pub fn status(&self) -> Value {
        let sign_in = self.sign_in();
        json!({
            "url": self.address,
            "signedIn": sign_in.signed().is_some(),
            "user": (!sign_in.user.is_empty()).then_some(sign_in.user),
            "nativeApi": sign_in.password.is_some(),
        })
    }

    fn url(&self, method: &str, params: &Params, sign_in: &SignIn) -> Result<String, Refused> {
        let signed = sign_in.signed().ok_or_else(|| {
            let why = "no sign-in for the music server yet: open the Music app once so it links, or POST /v2/auth/app";
            Refused::new(503, why)
        })?;
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs([("c", CLIENT), ("v", API_VERSION), ("f", "json")])
            .extend_pairs(signed)
            .extend_pairs(params)
            .finish();
        Ok(format!("{}/rest/{method}?{query}", self.address))
    }

    fn call_as(&self, sign_in: &SignIn, method: &str, params: &Params) -> Result<Value, Refused> {
        let address = self.url(method, params, sign_in)?;
        let mut answer = self.agent.get(&address).call().map_err(unanswered)?;
        let status = answer.status().as_u16();
        if status != 200 {
            return Err(odd(status));
        }
        let answer = json_of(&mut answer)?["subsonic-response"].take();
        if answer["status"] == "ok" {
            return Ok(answer);
        }
        let status = match answer["error"]["code"].as_i64() {
            Some(40 | 41) => 401,
            Some(50) => 403,
            Some(70) => 404,
            _ => 400,
        };
        let why = answer["error"]["message"].as_str();
        Err(Refused::new(status, why.unwrap_or("the music server refused")))
    }

    pub fn call(&self, method: &str, params: &Params) -> Result<Value, Refused> {
        self.call_as(&self.sign_in(), method, params)
    }

    pub fn ask(&self, method: &str, params: &[(&str, &str)]) -> Result<Value, Refused> {
        let params: Params = params
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        self.call(method, &params)
    }

    /// The kept sign-in is an administrator's when there is one, and a password beats a token, which
    /// can only sign the calls it was made for.
    pub fn adopt(&self, asked: &Value) -> Result<Value, Refused> {
        let given = |name: &str| asked[name].as_str().filter(|text| !text.is_empty()).map(String::from);
        let password = given("p");
        let offered = SignIn {
            user: given("u").unwrap_or_default(),
            token: given("t").filter(|_| password.is_none()),
            salt: given("s").filter(|_| password.is_none()),
            password,
        };
        if offered.signed().is_none() {
            let why = "a sign-in needs the user and its password, or a token and salt";
            return Err(Refused::new(400, why));
        }
        let of_user = vec![("username".to_string(), offered.user.clone())];
        let user = self.call_as(&offered, "getUser", &of_user)?["user"].take();
        let kept = self.sign_in();
        let is_better = offered.password.is_some() || kept.password.is_none();
        if kept.user.is_empty() || (is_better && user["adminRole"] == true) {
            self.keep(&offered)
                .map_err(|e| Refused::new(500, format!("could not keep the sign-in: {e}")))?;
        }
        Ok(user)
    }

    pub fn open(&self, method: &str, params: &Params, range: Option<&str>) -> Result<Upstream, Refused> {
        let mut request = self.agent.get(self.url(method, params, &self.sign_in())?);
        if let Some(range) = range {
            request = request.header("Range", range);
        }
        let answer = request.call().map_err(unanswered)?;
        match answer.status().as_u16() {
            200..300 => Ok(answer),
            status @ (404 | 416) => Err(Refused::new(status, format!("the music server answered {status}"))),
            status => Err(odd(status)),
        }
    }

    fn session(&self, sign_in: &SignIn) -> Result<String, Refused> {
        let mut session = self.session.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, token)) = &*session
            && at.elapsed() < TOKEN_KEPT
        {
            return Ok(token.clone());
        }
        let asked = json!({"username": sign_in.user, "password": sign_in.password});
        let mut answer = self
            .agent
            .post(format!("{}/auth/login", self.address))
            .header("Content-Type", "application/json")
            .send(asked.to_string())
            .map_err(unanswered)?;
        if answer.status() != 200 {
            return Err(odd(answer.status().as_u16()));
        }
        let answer = json_of(&mut answer)?;
        let token = answer["token"]
            .as_str()
            .ok_or_else(|| unanswered("no token"))?
            .to_string();
        *session = Some((Instant::now(), token.clone()));
        Ok(token)
    }

    pub fn native(&self, method: &str, path: &str, query: &str, body: Option<&Value>) -> Result<(u16, Value), Refused> {
        let sign_in = self.sign_in();
        if sign_in.password.is_none() {
            let why = "Navidrome's own API needs the password: link an app that sends it";
            return Err(Refused::new(503, why));
        }
        let mark = if query.is_empty() { "" } else { "?" };
        let address = format!("{}/api/{}{mark}{query}", self.address, path.trim_start_matches('/'));
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(address)
            .header("X-ND-Authorization", format!("Bearer {}", self.session(&sign_in)?));
        let wrong = |e: ureq::http::Error| Refused::new(400, e.to_string());
        let answer = match body {
            Some(body) => {
                let request = request.header("Content-Type", "application/json");
                self.agent.run(request.body(body.to_string()).map_err(wrong)?)
            }
            None => self.agent.run(request.body(()).map_err(wrong)?),
        };
        let mut answer = answer.map_err(unanswered)?;
        let status = answer.status().as_u16();
        let text = answer.body_mut().read_to_vec().map_err(unanswered)?;
        let body = match serde_json::from_slice(&text) {
            Ok(body) => body,
            Err(_) if text.is_empty() && status < 400 => Value::Null,
            Err(_) => json!({"error": String::from_utf8_lossy(&text).chars().take(500).collect::<String>()}),
        };
        Ok((status, body))
    }
}

#[cfg(test)]
pub mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    use super::*;

    pub type Asked = Arc<Mutex<Vec<String>>>;

    pub fn library_server(answer: fn(&str) -> (u16, Value)) -> (String, Asked) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Asked::default();
        let seen = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = BufReader::new(stream.unwrap());
                let (mut first, mut length) = (String::new(), 0);
                stream.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    stream.read_line(&mut line).unwrap();
                    if let Some(given) = line.to_lowercase().strip_prefix("content-length:") {
                        length = given.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                stream.read_exact(&mut vec![0; length]).unwrap();
                let line = first.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                seen.lock().unwrap().push(line.clone());
                let (status, body) = answer(&line);
                let body = body.to_string();
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close",
                    body.len()
                );
                let _ = write!(stream.get_mut(), "{head}\r\n\r\n{body}");
            }
        });
        (address, asked)
    }

    fn answer(line: &str) -> (u16, Value) {
        let body = match line {
            _ if line.contains("getUser") => json!({"status": "ok", "user": {"adminRole": line.contains("u=boss")}}),
            _ if line.contains("getSong") => {
                json!({"status": "failed", "error": {"code": 70, "message": "Song not found"}})
            }
            _ if line.contains("/auth/login") => return (200, json!({"token": "t0"})),
            _ if line.contains("/api/") => return (418, json!({"line": line})),
            _ if line.contains("getCoverArt") => return (404, json!({})),
            _ => json!({"status": "ok", "line": line}),
        };
        (200, json!({"subsonic-response": body}))
    }

    fn signed_in(asked: Value) -> (tempfile::TempDir, Subsonic) {
        let folder = tempfile::tempdir().unwrap();
        let subsonic = Subsonic::new(&library_server(answer).0, folder.path());
        subsonic.adopt(&asked).unwrap();
        (folder, subsonic)
    }

    #[test]
    fn nothing_is_asked_without_a_sign_in() {
        let folder = tempfile::tempdir().unwrap();
        let subsonic = Subsonic::new("http://127.0.0.1:1", folder.path());
        assert_eq!(subsonic.ask("ping", &[]).unwrap_err().status, 503);
        assert_eq!(subsonic.status()["signedIn"], false);
        assert_eq!(subsonic.adopt(&json!({"u": "a"})).unwrap_err().status, 400);
    }

    #[test]
    fn a_call_is_signed_afresh_and_its_values_are_passed_on() {
        let (_folder, subsonic) = signed_in(json!({"u": "boss", "p": "pw"}));
        let values = json!({"id": ["a b", "c"], "public": true, "count": 2, "name": null});
        let answer = subsonic.call("star", &params(values.as_object().unwrap())).unwrap();
        let line = answer["line"].as_str().unwrap();
        assert!(line.contains("/rest/star?c=sonic&v=1.16.1&f=json&u=boss&t="));
        assert!(line.ends_with("&count=2&id=a+b&id=c&public=true"), "{line}");
        let salt = line.split("&s=").nth(1).unwrap().split('&').next().unwrap();
        assert!(line.contains(&format!("&t={}&", hex(&Md5::digest(format!("pw{salt}"))))));
        let missing = subsonic.ask("getSong", &[("id", "x")]).unwrap_err();
        assert_eq!((missing.status, missing.message.as_str()), (404, "Song not found"));
        assert_eq!(
            subsonic.open("getCoverArt", &Params::new(), None).unwrap_err().status,
            404
        );
    }

    #[test]
    fn an_administrators_password_is_the_sign_in_kept() {
        let (folder, subsonic) = signed_in(json!({"u": "guest", "t": "tok", "s": "salt"}));
        assert_eq!(subsonic.status()["user"], "guest");
        assert_eq!(subsonic.native("GET", "user", "", None).unwrap_err().status, 503);
        subsonic.adopt(&json!({"u": "boss", "p": "pw"})).unwrap();
        subsonic.adopt(&json!({"u": "guest", "p": "pw"})).unwrap();
        subsonic.adopt(&json!({"u": "boss", "t": "tok", "s": "salt"})).unwrap();
        let path = folder.path().join("navidrome-auth.json");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(path).unwrap(), r#"{"u":"boss","p":"pw"}"#);
        assert_eq!(subsonic.status()["nativeApi"], true);
        let body = json!({"name": "x"});
        let (status, answer) = subsonic.native("PUT", "/user/1", "a=b", Some(&body)).unwrap();
        assert_eq!((status, &answer["line"]), (418, &json!("PUT /api/user/1?a=b")));
    }

    #[test]
    fn a_method_needs_the_scope_of_what_it_does() {
        assert_eq!(scope_for("getAlbum"), Scope::Read);
        assert_eq!(scope_for("star"), Scope::Library);
        assert_eq!(scope_for("jukeboxControl"), Scope::Play);
        assert_eq!(scope_for("startScan"), Scope::Admin);
        assert_eq!(scope_for("somethingNew"), Scope::Admin);
        assert!(is_deleting("deletePlaylist", &json!({})));
        assert!(is_deleting("updatePlaylist", &json!({"songIndexToRemove": [0]})));
        assert!(!is_deleting(
            "updatePlaylist",
            &json!({"songIndexToRemove": [], "name": "x"})
        ));
        assert!(is_bytes("stream") && !is_bytes("getSong"));
    }
}
