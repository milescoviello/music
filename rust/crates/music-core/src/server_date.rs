//! Parses the timestamps Navidrome returns.
//!
//! A shared static formatter would be simpler, but building one per call is cheap next to
//! the network request that produced the string.
//!
//! Swift's `ServerDate.parse` tries a hand-written RFC 3339 reader first, then
//! `ISO8601DateFormatter`, then the fractional variant of that formatter on
//! [`milliseconds`]. The same order holds here.

use chrono::{DateTime, Utc};

/// A per-track resume position's timestamps and every other server date.
pub struct ServerDate;

impl ServerDate {
    /// `value` with its fractional seconds cut or padded to three digits.
    ///
    /// Navidrome writes Go's RFC 3339, which drops trailing zeros: anything from one digit
    /// (`.7Z`) to nine (`.123456789Z`). One date the parser turns down fails a whole page
    /// of songs, so it is only given three.
    pub fn milliseconds(value: &str) -> String {
        let Some(dot) = value.find('.') else {
            return value.to_string();
        };
        if !value[..dot].contains('T') {
            return value.to_string();
        }
        let start = dot + 1;
        let digits_end = value[start..]
            .find(|c: char| !(c.is_ascii() && c.is_numeric()))
            .map(|i| start + i)
            .unwrap_or(value.len());
        let digits = &value[start..digits_end];
        if digits.is_empty() {
            return value.to_string();
        }
        let mut padded = digits.chars().take(3).collect::<String>();
        while padded.len() < 3 {
            padded.push('0');
        }
        format!("{}{}{}", &value[..=dot], padded, &value[digits_end..])
    }

    /// Parse a timestamp: the direct RFC 3339 reading, else the formatters (with the
    /// fractional-seconds normalization Navidrome's Go dates need).
    pub fn parse(value: Option<&str>) -> Option<DateTime<Utc>> {
        let value = value?;
        if let Some(date) = Self::rfc3339(value) {
            return Some(date);
        }
        // The plain reading, then the fractional one on the normalized string.
        if let Ok(date) = DateTime::parse_from_rfc3339(value) {
            return Some(date.with_timezone(&Utc));
        }
        let normalized = Self::milliseconds(value);
        if let Ok(date) = DateTime::parse_from_rfc3339(&normalized) {
            return Some(date.with_timezone(&Utc));
        }
        None
    }

    /// Navidrome's dates read without a formatter: `2026-10-31T19:02:17.123456789-07:00`,
    /// any length of fraction (kept to the millisecond), `Z` or an offset. Nil for anything
    /// else, which the formatters then try.
    ///
    /// The formatters were made afresh for every date, and a song's dates are read each
    /// time a list is sorted or filtered by them: thousands a launch, a measurable part of
    /// one on a slow machine. This is that reading, in Rust.
    pub fn rfc3339(value: &str) -> Option<DateTime<Utc>> {
        let text = value.as_bytes();
        let count = text.len();
        if count < 20 {
            return None;
        }
        let number = |start: usize, length: usize| -> Option<i64> {
            let mut result: i64 = 0;
            for index in start..start + length {
                let byte = text[index];
                if !byte.is_ascii_digit() {
                    return None;
                }
                result = result * 10 + (byte - b'0') as i64;
            }
            Some(result)
        };
        if text[4] != b'-'
            || text[7] != b'-'
            || (text[10] != b'T' && text[10] != b't')
            || text[13] != b':'
            || text[16] != b':'
        {
            return None;
        }
        let year = number(0, 4)?;
        let month = number(5, 2)?;
        let day = number(8, 2)?;
        let hour = number(11, 2)?;
        let minute = number(14, 2)?;
        let second = number(17, 2)?;
        if !(1..=12).contains(&month)
            || day < 1
            || day > Self::days_in(month as u32, year)
            || hour >= 24
            || minute >= 60
            || second >= 60
        {
            return None;
        }

        let mut index = 19usize;
        let mut milliseconds = 0i64;
        if index < count && text[index] == b'.' {
            index += 1;
            let mut digits = 0usize;
            while index < count && text[index].is_ascii_digit() {
                if digits < 3 {
                    milliseconds = milliseconds * 10 + (text[index] - b'0') as i64;
                    digits += 1;
                }
                index += 1;
            }
            if digits == 0 {
                return None;
            }
            // Short fractions are padded on the right, as the formatter's would
            // (`.7` is `.700`, `.123456789` keeps only its first three digits).
            while digits < 3 {
                milliseconds *= 10;
                digits += 1;
            }
        }

        let mut offset = 0i64;
        if index >= count {
            return None;
        }
        match text[index] {
            b'Z' | b'z' => index += 1,
            b'+' | b'-' => {
                if index + 6 != count || text[index + 3] != b':' {
                    return None;
                }
                let hours = number(index + 1, 2)?;
                let minutes = number(index + 4, 2)?;
                if hours >= 24 || minutes >= 60 {
                    return None;
                }
                offset = (hours * 3_600 + minutes * 60) * if text[index] == b'-' { -1 } else { 1 };
                index += 6;
            }
            _ => return None,
        }
        if index != count {
            return None;
        }

        // Days since 1970 from the civil date (Howard Hinnant's algorithm).
        let y = if month <= 2 { year - 1 } else { year };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let year_of_era = y - era * 400;
        let day_of_year = (153 * (((month + 9) % 12) as i64) + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * 146_097 + day_of_era - 719_468;
        let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offset;
        // Seconds and milliseconds since the epoch, via chrono's constructor.
        chrono::DateTime::from_timestamp(seconds, (milliseconds * 1_000_000) as u32)
    }

    fn days_in(month: u32, year: i64) -> i64 {
        match month {
            2 => {
                if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                    29
                } else {
                    28
                }
            }
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ServerDate;

    /// 2026-10-31 19:02:17 UTC.
    const BASE: f64 = 1_793_473_337.0;

    fn seconds(text: &str) -> Option<f64> {
        ServerDate::parse(Some(text)).map(|d| d.timestamp() as f64 + d.timestamp_subsec_millis() as f64 / 1000.0)
    }

    /// Navidrome's dates are Go's RFC 3339, which drops trailing zeros, so a fraction of a
    /// second can be any length from one digit to nine.
    #[test]
    fn every_length_of_fraction_parses() {
        let cases = [
            ("2026-10-31T19:02:17Z", 0.0),
            ("2026-10-31T19:02:17.7Z", 0.7),
            ("2026-10-31T19:02:17.15Z", 0.15),
            ("2026-10-31T19:02:17.123Z", 0.123),
            ("2026-10-31T19:02:17.1234Z", 0.123),
            ("2026-10-31T19:02:17.123456Z", 0.123),
            ("2026-10-31T19:02:17.123456789Z", 0.123),
            ("2026-10-31T12:02:17.5-07:00", 0.5),
            ("2026-10-31T12:02:17-07:00", 0.0),
        ];
        for (text, fraction) in cases {
            let parsed = seconds(text);
            assert!(parsed.is_some(), "{text}");
            assert!((parsed.unwrap() - (BASE + fraction)).abs() < 0.001, "{text}");
        }
    }

    /// The direct reading is the formatter's, to the millisecond: offsets either way, leap
    /// days, the turn of a year, and the first moments of 1970.
    #[test]
    fn the_direct_reading_agrees_with_the_formatter() {
        for text in [
            "2024-02-29T23:59:59.999Z",
            "2025-12-31T23:30:00-01:00",
            "2026-01-01T00:00:00+05:30",
            "1970-01-01T00:00:00.001Z",
            "2000-03-01T12:00:00.5+14:00",
            "2026-10-31T19:02:17.123456789-07:00",
        ] {
            let direct = ServerDate::rfc3339(text);
            assert!(direct.is_some(), "{text}");
            // chrono's own RFC 3339 reader is the stand-in for the formatter.
            let expected = chrono::DateTime::parse_from_rfc3339(text)
                .or_else(|_| chrono::DateTime::parse_from_rfc3339(&ServerDate::milliseconds(text)))
                .map(|d| d.timestamp() as f64 + d.timestamp_subsec_millis() as f64 / 1000.0);
            let direct = direct.map(|d| d.timestamp() as f64 + d.timestamp_subsec_millis() as f64 / 1000.0);
            assert!(direct.is_some(), "{text}");
            assert!((direct.unwrap() - expected.unwrap()).abs() < 0.0005, "{text}");
        }
    }

    #[test]
    fn the_direct_reading_turns_down_what_is_not_rfc3339() {
        for text in [
            "2026-02-30T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-10-31 19:02:17",
            "2026-10-31T19:02:17",
            "2026-10-31T19:02:17.Z",
            "2026-10-31T25:02:17Z",
            "2026-10-31T19:02:17+0700",
        ] {
            assert!(ServerDate::rfc3339(text).is_none(), "{text}");
        }
    }

    #[test]
    fn something_else_is_no_date() {
        assert!(ServerDate::parse(Some("yesterday")).is_none());
        assert!(ServerDate::parse(None).is_none());
    }

    #[test]
    fn only_the_fraction_is_touched() {
        assert_eq!(
            ServerDate::milliseconds("2026-10-31T19:02:17.7Z"),
            "2026-10-31T19:02:17.700Z"
        );
        assert_eq!(
            ServerDate::milliseconds("2026-10-31T19:02:17.123456789-07:00"),
            "2026-10-31T19:02:17.123-07:00"
        );
        assert_eq!(ServerDate::milliseconds("2026-10-31T19:02:17Z"), "2026-10-31T19:02:17Z");
    }
}
