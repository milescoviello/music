//! The pairing code as a link, for a QR code: what it carries and how it is written.

use super::*;

/// The pairing code as a link, for the desktop to show as a QR code and the iPhone's
/// camera to open: `music-remote://pair?id=…&n=…&p=47823&a=192.168.0.20,100.64.0.7&k=…`.
/// The key is a pairing code too long to guess, good for ten minutes, so scanning it is
/// the whole pairing: nothing to type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingLink {
    pub id: String,
    pub name: String,
    pub port: u16,
    pub addresses: Vec<String>,
    pub key: String,
}

pub const PAIRING_SCHEME: &str = "music-remote";

impl PairingLink {
    pub fn url(&self) -> String {
        format!(
            "{}://pair?id={}&n={}&p={}&a={}&k={}",
            PAIRING_SCHEME,
            encode(&self.id),
            encode(&self.name),
            self.port,
            encode(&self.addresses.join(",")),
            encode(&self.key),
        )
    }

    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        if !scheme.eq_ignore_ascii_case(PAIRING_SCHEME) {
            return None;
        }
        let (host, query) = rest.split_once('?')?;
        if !host.eq_ignore_ascii_case("pair") {
            return None;
        }
        let mut items: Vec<(String, String)> = Vec::new();
        for item in query.split('&') {
            if item.is_empty() {
                continue;
            }
            match item.split_once('=') {
                Some((name, value)) => items.push((decode(name), decode(value))),
                None => items.push((decode(item), String::new())),
            }
        }
        let value = |name: &str| {
            items
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v)
                .filter(|v| !v.is_empty())
        };
        let id = value("id")?;
        let key = value("k")?;
        let addresses: Vec<String> = value("a")?
            .split(',')
            .map(str::to_string)
            .filter(|a| !a.is_empty())
            .collect();
        if addresses.is_empty() {
            return None;
        }
        Some(Self {
            id: id.clone(),
            name: value("n").cloned().unwrap_or_else(|| "Computer".to_string()),
            port: value("p").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT),
            addresses,
            key: key.clone(),
        })
    }
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            // What `URLComponents` leaves as it is in a query value (`urlQueryAllowed`, less
            // the separators): the addresses' commas stay commas, so the QR code is the size
            // Swift's is.
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b','
            | b':'
            | b'@'
            | b'/'
            | b'?'
            | b'!'
            | b'$'
            | b'\''
            | b'('
            | b')'
            | b'*'
            | b';' => out.push(byte as char),
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
