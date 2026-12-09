//! Dates and ids as Swift's `Codable` writes them, so the Rust apps open what the Swift
//! apps left behind (AGENTS.md: the apps read what earlier versions wrote).
//!
//! Foundation's `Date` codes as a `Double` of seconds since 2001-01-01T00:00:00Z;
//! `UUID` as an uppercased hyphenated string. Both are transparent here.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

/// Seconds between 1970-01-01 and 2001-01-01 (Foundation's reference date).
pub const REF_EPOCH: f64 = 978_307_200.0;

/// A moment in time, held as seconds since 2001-01-01 -- exactly what a Swift `Date`
/// reads and writes as.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Date(pub f64);

// Dates are never NaN in practice; the bits make Hash total.
impl Eq for Date {}
impl std::hash::Hash for Date {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl Date {
    pub fn now() -> Self {
        Self(now_unix() - REF_EPOCH)
    }

    pub fn from_unix(unix: f64) -> Self {
        Self(unix - REF_EPOCH)
    }

    pub fn unix(self) -> f64 {
        self.0 + REF_EPOCH
    }

    pub fn adding(self, seconds: f64) -> Self {
        Self(self.0 + seconds)
    }

    pub fn time_interval_since(self, other: Self) -> f64 {
        self.0 - other.0
    }

    /// Swift's `Date.distantPast`, to the second.
    pub fn distant_past() -> Self {
        Self(-63_113_904_000.0)
    }

    pub fn distant_future() -> Self {
        Self(63_113_904_000.0)
    }
}

pub fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(f64::deserialize(deserializer)?))
    }
}

/// A UUID as Swift's `Codable` writes it: uppercased, hyphenated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SwiftUuid(pub Uuid);

impl SwiftUuid {
    pub fn new_v4() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn parse_str(text: &str) -> Result<Self, uuid::Error> {
        Uuid::parse_str(text).map(Self)
    }
}

impl std::fmt::Display for SwiftUuid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.to_string().to_ascii_uppercase())
    }
}

impl Serialize for SwiftUuid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string().to_ascii_uppercase())
    }
}

impl<'de> Deserialize<'de> for SwiftUuid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Uuid::parse_str(&text).map(Self).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_round_trips_as_reference_seconds() {
        let date = Date::from_unix(1_793_700_000.0);
        let text = serde_json::to_string(&date).unwrap();
        // Rust writes 815392800.0 where Swift writes 815392800; both are the same JSON
        // number and either reads back as the other.
        let back: Date = serde_json::from_str(&text).unwrap();
        assert_eq!(back.unix(), 1_793_700_000.0);
        let from_swift: Date = serde_json::from_str("815392800").unwrap();
        assert_eq!(from_swift.unix(), 1_793_700_000.0);
    }

    #[test]
    fn uuid_is_uppercase_like_swift() {
        let id = SwiftUuid::new_v4();
        let text = serde_json::to_string(&id).unwrap();
        let inner = text.trim_matches('"');
        assert!(inner.contains('-'));
        assert!(inner.chars().all(|c| c.is_ascii_digit() || "ABCDEF-".contains(c)));
        let back: SwiftUuid = serde_json::from_str(&text).unwrap();
        assert_eq!(back.0, id.0);
    }
}
