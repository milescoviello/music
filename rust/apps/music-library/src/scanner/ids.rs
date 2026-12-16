//! Ids as the library database makes them, so a new file of a known album or by a known
//! artist lands on its existing rows: an MD5 of the parts, each followed by a zero-width
//! space, as 22 base-62 digits. A song's own id is random; its album's is the hash of the
//! library and the album's identity (its MusicBrainz id, else its album artist, name,
//! version and release date); an artist's is the hash of the hash of its name.

use md5::{Digest, Md5};
use rand::Rng;

const DIGITS: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// 16 bytes as 22 base-62 digits, zero-padded.
pub fn encode(bytes: [u8; 16]) -> String {
    let mut value = u128::from_be_bytes(bytes);
    let mut digits = Vec::with_capacity(22);
    while value > 0 {
        digits.push(DIGITS[(value % 62) as usize]);
        value /= 62;
    }
    while digits.len() < 22 {
        digits.push(b'0');
    }
    digits.reverse();
    String::from_utf8(digits).expect("base-62 digits are ASCII")
}

pub fn hash(parts: &[&str]) -> String {
    let mut md5 = Md5::new();
    for part in parts {
        md5.update(part.as_bytes());
        md5.update("\u{200b}".as_bytes());
    }
    encode(md5.finalize().into())
}

pub fn random() -> String {
    encode(rand::rng().random())
}

/// Typographic quotes and dashes as their ASCII forms.
pub fn clear(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '‘' | '’' | '‛' | '′' => '\'',
            '＂' | '〃' | 'ˮ' | 'ײ' | '᳓' | '″' | '‶' | '˶' | 'ʺ' | '“' | '”' | '˝' | '‟' => '"',
            '‐' | '–' | '—' | '−' | '―' => '-',
            other => other,
        })
        .collect()
}

pub fn tag(name: &str, value: &str) -> String {
    hash(&[&name.to_lowercase(), &value.to_lowercase()])
}

pub fn artist(name: &str) -> String {
    hash(&[&hash(&[&clear(&name.to_lowercase())])])
}

/// A persistent id from a spec (`a,b|c`: the first group with a value), the library first.
pub fn persistent(library: i64, spec: &str, value: &dyn Fn(&str) -> String) -> String {
    let mut chosen = String::new();
    for group in spec.split('|') {
        let values: Vec<String> = group.split(',').map(|attribute| value(attribute.trim())).collect();
        if values.iter().any(|v| !v.is_empty()) {
            chosen = values.join("\\");
            break;
        }
    }
    hash(&[&format!("{library}\\{chosen}")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_22_base62_digits_of_the_parts_md5() {
        assert_eq!(encode([0; 16]), "0000000000000000000000");
        assert_eq!(encode([0xff; 16]), "7N42dgm5tFLK9N8MT7fHC7");
        let id = hash(&["1\\Song A"]);
        assert_eq!(id.len(), 22);
        assert_eq!(id, hash(&["1\\Song A"]));
        assert_ne!(id, hash(&["2\\Song A"]));
        assert_eq!(tag("Genre", "Rock"), tag("genre", "rock"));
        assert_eq!(artist("Test Artist"), artist("TEST ARTIST"));
        assert_eq!(clear("Don’t — “Stop”"), "Don't - \"Stop\"");
    }

    #[test]
    fn a_persistent_id_takes_the_first_group_with_a_value() {
        let with_id = |a: &str| {
            if a == "musicbrainz_albumid" {
                "mbid-1".to_string()
            } else {
                "x".to_string()
            }
        };
        let without_id = |a: &str| {
            if a == "musicbrainz_albumid" {
                String::new()
            } else {
                a.to_string()
            }
        };
        let spec = "musicbrainz_albumid|albumartistid,album";
        assert_eq!(persistent(1, spec, &with_id), hash(&["1\\mbid-1"]));
        assert_eq!(persistent(1, spec, &without_id), hash(&["1\\albumartistid\\album"]));
    }
}
