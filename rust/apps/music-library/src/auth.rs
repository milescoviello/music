//! Signing in.
//!
//! Passwords are kept as Navidrome kept them, so the copied users sign in unchanged:
//! AES-256-GCM under the SHA-256 of a key, the nonce first and the tag last, in base64.
//! Subsonic's token sign-in (`t` = MD5 of the password and the salt `s`) needs the password
//! itself, so it is kept recoverable, not hashed.
//!
//! Subsonic's ways: a token and salt, or the password plain or hex-encoded (`enc:`).
//! OpenSubsonic's API key is answered as unknown: no user here has one. The web API signs in
//! with `/auth/login` and a JWT (HS256) the apps send as `x-nd-authorization: Bearer ...`,
//! signed with the database's own `JWTSecret`, so a token issued before the copy still works.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use md5::Md5;
use rand::Rng;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::database::{Library, Record, records};
use crate::envelope::SubsonicError;

pub const DEFAULT_KEY: &str = "just for obfuscation";
pub const SESSION_SECONDS: i64 = 72 * 3600;

fn cipher(passphrase: &str) -> Aes256Gcm {
    let key = Sha256::digest(passphrase.as_bytes());
    Aes256Gcm::new_from_slice(&key).expect("a SHA-256 digest is 32 bytes")
}

pub fn decrypt(stored: &str, passphrase: &str) -> Option<String> {
    let raw = STANDARD.decode(stored.trim()).ok()?;
    if raw.len() < 12 + 16 {
        return None;
    }
    let plain = cipher(passphrase)
        .decrypt(Nonce::from_slice(&raw[..12]), &raw[12..])
        .ok()?;
    String::from_utf8(plain).ok()
}

fn md5_hex(text: &str) -> String {
    format!("{:x}", Md5::digest(text.as_bytes()))
}

fn equal(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub struct Users<'a> {
    pub library: &'a Library,
    pub now: i64,
}

impl Users<'_> {
    pub fn named(&self, username: &str) -> Result<Option<Record>, SubsonicError> {
        let connection = self.library.read()?;
        Ok(records(
            &connection,
            "select * from user where user_name = ?1 collate nocase",
            [username],
        )?
        .into_iter()
        .next())
    }

    fn password(user: &Record) -> Result<String, SubsonicError> {
        decrypt(&user.text("password"), DEFAULT_KEY)
            .ok_or_else(|| SubsonicError::new(0, "The user's password could not be read"))
    }

    /// The user a Subsonic request is from.
    pub fn check(&self, query: &crate::catalogue::Query) -> Result<Record, SubsonicError> {
        if query.get("apiKey").is_some() {
            if query.get("u").is_some() {
                return Err(SubsonicError::new(
                    43,
                    "Multiple conflicting authentication mechanisms provided",
                ));
            }
            return Err(SubsonicError::new(44, "Invalid API key"));
        }
        let username = query
            .get("u")
            .filter(|name| !name.is_empty())
            .ok_or_else(|| SubsonicError::missing("u"))?;
        let user = self.named(username)?;
        let right = match (query.get("t"), query.get("s"), query.get("p")) {
            (Some(token), Some(salt), _) if !token.is_empty() && !salt.is_empty() => match &user {
                Some(user) => equal(
                    &md5_hex(&format!("{}{salt}", Self::password(user)?)),
                    &token.to_lowercase(),
                ),
                None => false,
            },
            (Some(_), _, _) | (_, Some(_), _) => return Err(SubsonicError::missing("t and s, together")),
            (None, None, Some(given)) => {
                let given = match given.strip_prefix("enc:") {
                    Some(hex) => decode_hex(hex).ok_or_else(|| SubsonicError::new(40, "Wrong username or password"))?,
                    None => given.to_string(),
                };
                match &user {
                    Some(user) => equal(&Self::password(user)?, &given),
                    None => false,
                }
            }
            (None, None, None) => return Err(SubsonicError::missing("a token and salt, or a password")),
        };
        match user {
            Some(user) if right => Ok(user),
            _ => Err(SubsonicError::new(40, "Wrong username or password")),
        }
    }

    fn secret(&self) -> Result<Vec<u8>, SubsonicError> {
        let connection = self.library.read()?;
        let found: Option<String> = connection
            .query_row("select value from property where id = 'JWTSecret'", [], |row| {
                row.get(0)
            })
            .ok();
        if let Some(secret) = found.filter(|s| !s.is_empty()) {
            return Ok(secret.into_bytes());
        }
        let fresh: String = URL_SAFE_NO_PAD.encode(rand::rng().random::<[u8; 32]>());
        self.library.write(|t| {
            t.execute(
                "insert or replace into property (id, value) values ('JWTSecret', ?1)",
                [&fresh],
            )
        })?;
        Ok(fresh.into_bytes())
    }

    fn sign(&self, message: &str) -> Result<String, SubsonicError> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.secret()?).expect("HMAC takes a key of any length");
        mac.update(message.as_bytes());
        Ok(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
    }

    pub fn issue(&self, user: &Record) -> Result<String, SubsonicError> {
        let claims = json!({
            "adm": user.flag("is_admin"), "exp": self.now + SESSION_SECONDS, "iat": self.now, "iss": "ND",
            "sub": user.text("user_name"), "uid": user.text("id"),
        });
        let head = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let body = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signature = self.sign(&format!("{head}.{body}"))?;
        Ok(format!("{head}.{body}.{signature}"))
    }

    /// The user a `Bearer` token is for; None when it is missing, forged or expired.
    pub fn bearer(&self, header: Option<&str>) -> Result<Option<Record>, SubsonicError> {
        let Some(token) = header.and_then(|h| h.strip_prefix("Bearer ")) else {
            return Ok(None);
        };
        let parts: Vec<&str> = token.trim().split('.').collect();
        if parts.len() != 3 || !equal(&self.sign(&format!("{}.{}", parts[0], parts[1]))?, parts[2]) {
            return Ok(None);
        }
        let Some(claims) = URL_SAFE_NO_PAD
            .decode(parts[1])
            .ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        else {
            return Ok(None);
        };
        if claims["exp"].as_i64().unwrap_or(0) < self.now {
            return Ok(None);
        }
        let user = self.named(claims["sub"].as_str().unwrap_or(""))?;
        Ok(user.filter(|user| Some(user.text("id").as_str()) == claims["uid"].as_str()))
    }

    /// The web API's sign-in, or None for a wrong username or password.
    pub fn login(&self, username: &str, password: &str) -> Result<Option<Value>, SubsonicError> {
        let Some(user) = self.named(username)? else {
            return Ok(None);
        };
        let kept = Self::password(&user)?;
        if !equal(&kept, password) {
            return Ok(None);
        }
        let stamp = crate::times::stored(self.now as f64, 9);
        self.library.write(|t| {
            t.execute(
                "update user set last_login_at = ?1 where id = ?2",
                [&stamp, &user.text("id")],
            )
        })?;
        let salt = format!("{:06x}", rand::rng().random::<u32>() & 0xff_ffff);
        Ok(Some(json!({
            "id": user.text("id"), "isAdmin": user.flag("is_admin"), "name": user.text("name"),
            "username": user.text("user_name"), "subsonicSalt": salt,
            "subsonicToken": md5_hex(&format!("{kept}{salt}")), "token": self.issue(&user)?,
        })))
    }
}

fn decode_hex(hex: &str) -> Option<String> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encrypt(password: &str, passphrase: &str) -> String {
        let nonce: [u8; 12] = rand::rng().random();
        let sealed = cipher(passphrase)
            .encrypt(Nonce::from_slice(&nonce), password.as_bytes())
            .expect("encrypting in memory does not fail");
        STANDARD.encode([nonce.as_slice(), &sealed].concat())
    }
    use crate::catalogue::Query;

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("library.db")).unwrap();
        let sealed = encrypt("secret word", DEFAULT_KEY);
        library
            .write(|t| {
                t.execute_batch(
                    "create table user (id text, user_name text, name text, password text, is_admin integer,
                                        last_login_at text, last_access_at text);
                     create table property (id text primary key, value text);",
                )?;
                t.execute(
                    "insert into user values ('u1', 'tester', 'Test User', ?1, 1, null, null)",
                    [&sealed],
                )
            })
            .unwrap();
        (dir, library)
    }

    fn query(pairs: &[(&str, &str)]) -> Query {
        Query::new(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn a_password_sealed_as_navidrome_seals_it_opens_and_a_wrong_key_does_not() {
        let sealed = encrypt("pass", DEFAULT_KEY);
        assert_eq!(decrypt(&sealed, DEFAULT_KEY).as_deref(), Some("pass"));
        assert_eq!(decrypt(&sealed, "another key"), None);
    }

    #[test]
    fn every_subsonic_sign_in_is_checked() {
        let (_dir, library) = library();
        let users = Users {
            library: &library,
            now: 1_000,
        };
        let token = md5_hex("secret wordabc");
        assert!(
            users
                .check(&query(&[("u", "tester"), ("t", &token), ("s", "abc")]))
                .is_ok()
        );
        assert!(users.check(&query(&[("u", "TESTER"), ("p", "secret word")])).is_ok());
        assert!(
            users
                .check(&query(&[("u", "tester"), ("p", "enc:73656372657420776f7264")]))
                .is_ok()
        );
        let wrong = users.check(&query(&[("u", "tester"), ("t", &md5_hex("nopeabc")), ("s", "abc")]));
        assert_eq!(wrong.unwrap_err().code, 40);
        assert_eq!(
            users.check(&query(&[("u", "nobody"), ("p", "x")])).unwrap_err().code,
            40
        );
        assert_eq!(users.check(&query(&[("p", "x")])).unwrap_err().code, 10);
        assert_eq!(users.check(&query(&[("apiKey", "k")])).unwrap_err().code, 44);
    }

    #[test]
    fn a_web_sign_in_gives_a_token_that_works_until_it_expires() {
        let (_dir, library) = library();
        let users = Users {
            library: &library,
            now: 1_000,
        };
        assert!(users.login("tester", "wrong").unwrap().is_none());
        let signed = users.login("tester", "secret word").unwrap().unwrap();
        let header = format!("Bearer {}", signed["token"].as_str().unwrap());
        assert!(users.bearer(Some(&header)).unwrap().is_some());
        let later = Users {
            library: &library,
            now: 1_000 + SESSION_SECONDS + 1,
        };
        assert!(later.bearer(Some(&header)).unwrap().is_none());
        let forged = format!("{}x", header);
        assert!(users.bearer(Some(&forged)).unwrap().is_none());
    }
}
