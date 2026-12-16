//! The library server's APIs, as the apps use them: sign-in with `/auth/login`, whose Subsonic
//! token and salt sign every `/rest` call after (the password is not kept), and the addresses of
//! covers and streams.

use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestInit, Response};

const SESSION_KEY: &str = "music-web-session";
const CLIENT: &str = "music-web";

/// Who is signed in: the user and the Subsonic token and salt the server gave.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub username: String,
    pub token: String,
    pub salt: String,
}

impl Session {
    fn from_login(answer: &Value) -> Option<Session> {
        Some(Session {
            username: answer["username"].as_str()?.to_string(),
            token: answer["subsonicToken"].as_str()?.to_string(),
            salt: answer["subsonicSalt"].as_str()?.to_string(),
        })
    }

    /// The query that signs a Subsonic call.
    pub fn signature(&self) -> String {
        query(&[
            ("u", &self.username),
            ("t", &self.token),
            ("s", &self.salt),
            ("v", "1.16.1"),
            ("c", CLIENT),
            ("f", "json"),
        ])
    }
}

/// Name/value pairs as a URL query.
pub fn query(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A text as `encodeURIComponent` writes it: every byte but the unreserved ones as `%XX`.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `%XX` back to its byte; a text whose bytes are not UTF-8 then is kept as it came.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match text
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            Some(byte) => {
                decoded.push(byte);
                i += 3;
            }
            None => {
                decoded.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(decoded).unwrap_or_else(|_| text.to_string())
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

pub fn saved_session() -> Option<Session> {
    let text = storage()?.get_item(SESSION_KEY).ok()??;
    Session::from_login(&serde_json::from_str(&text).ok()?)
}

pub fn forget_session() {
    if let Some(storage) = storage() {
        let _ = storage.remove_item(SESSION_KEY);
    }
}

async fn fetch(request: Request) -> Result<Response, String> {
    let window = web_sys::window().ok_or("no window")?;
    let answer = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("the server did not answer: {e:?}"))?;
    answer.dyn_into::<Response>().map_err(|_| "not a response".to_string())
}

async fn json_of(response: Response) -> Result<Value, String> {
    let text = JsFuture::from(response.text().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("{e:?}"))?;
    serde_json::from_str(&text.as_string().unwrap_or_default()).map_err(|e| e.to_string())
}

/// Signs in and keeps the session; the password is sent once and not kept.
pub async fn sign_in(username: &str, password: &str) -> Result<Session, String> {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(&JsValue::from_str(
        &json!({"username": username, "password": password}).to_string(),
    ));
    let request = Request::new_with_str_and_init("/auth/login", &init).map_err(|e| format!("{e:?}"))?;
    let _ = request.headers().set("Content-Type", "application/json");
    let response = fetch(request).await?;
    if !response.ok() {
        return Err("The name or password is wrong.".into());
    }
    let answer = json_of(response).await?;
    let session = Session::from_login(&answer).ok_or("The server's answer has no session.")?;
    if let Some(storage) = storage() {
        let _ = storage.set_item(SESSION_KEY, &answer.to_string());
    }
    Ok(session)
}

/// A Subsonic call's answer, or the error the server gave.
pub async fn call(session: &Session, method: &str, params: &[(&str, &str)]) -> Result<Value, String> {
    let url = format!("/rest/{method}?{}&{}", session.signature(), query(params));
    let request = Request::new_with_str(&url).map_err(|e| format!("{e:?}"))?;
    let answer = json_of(fetch(request).await?).await?;
    let body = answer["subsonic-response"].clone();
    if body["status"] == "ok" {
        Ok(body)
    } else {
        Err(body["error"]["message"]
            .as_str()
            .unwrap_or("The server refused.")
            .to_string())
    }
}

/// A cover's address at a size, in pixels.
pub fn cover(session: &Session, id: &str, size: u32) -> String {
    format!(
        "/rest/getCoverArt?{}&{}",
        session.signature(),
        query(&[("id", id), ("size", &size.to_string())])
    )
}

/// A song's stream, as the file is.
pub fn stream(session: &Session, id: &str) -> String {
    format!("/rest/stream?{}&{}", session.signature(), query(&[("id", id)]))
}

/// A song converted to FLAC from `offset` seconds in, for a file the browser cannot decode
/// (ALAC in most browsers): lossless still, never a lossy format.
pub fn stream_flac(session: &Session, id: &str, offset: f64) -> String {
    let offset = (offset.max(0.0) as i64).to_string();
    format!(
        "/rest/stream?{}&{}",
        session.signature(),
        query(&[("id", id), ("format", "flac"), ("timeOffset", &offset)])
    )
}

/// The list under `key` in a Subsonic answer's object, empty when the server left it out.
pub fn list(value: &Value, key: &str) -> Vec<Value> {
    value[key].as_array().cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_answer_gives_the_session() {
        let answer = json!({"username": "test", "subsonicToken": "abc", "subsonicSalt": "x1", "token": "jwt"});
        assert_eq!(
            Session::from_login(&answer),
            Some(Session {
                username: "test".into(),
                token: "abc".into(),
                salt: "x1".into()
            })
        );
        assert_eq!(Session::from_login(&json!({"username": "test"})), None);
        assert_eq!(list(&json!({"song": [1, 2]}), "song").len(), 2);
        assert!(list(&json!({}), "song").is_empty());
    }

    #[test]
    fn texts_are_encoded_as_encode_uri_component_does_and_back() {
        assert_eq!(encode("Song A & B/C?é"), "Song%20A%20%26%20B%2FC%3F%C3%A9");
        assert_eq!(encode("a-b_c.d!e~f*g'h(i)"), "a-b_c.d!e~f*g'h(i)");
        assert_eq!(decode(&encode("Test Genre / Ünïcode")), "Test Genre / Ünïcode");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%FF"), "%FF", "bytes that are not UTF-8 are kept as they came");
    }

    #[test]
    fn a_file_the_browser_cannot_decode_is_asked_for_as_flac_from_a_whole_second() {
        let session = Session {
            username: "test".into(),
            token: "abc".into(),
            salt: "x1".into(),
        };
        let original = stream(&session, "song-a");
        assert!(
            original.contains("id=song-a") && !original.contains("format="),
            "{original}"
        );
        let converted = stream_flac(&session, "song-a", 63.7);
        assert!(
            converted.contains("format=flac") && converted.contains("timeOffset=63"),
            "{converted}"
        );
        assert!(
            !converted.contains("maxBitRate"),
            "nothing lossy is asked for: {converted}"
        );
    }
}
