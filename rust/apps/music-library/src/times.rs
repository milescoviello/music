//! Times as the library database keeps them (`2026-11-21 04:08:35.000+00:00`) and as the APIs
//! send them (RFC 3339 in UTC, the fraction without trailing zeros, as Go writes it).

use chrono::{DateTime, NaiveDateTime, Utc};

/// A time in seconds since 1970 as the database keeps it, with `digits` of fraction.
pub fn stored(seconds: f64, digits: usize) -> String {
    let whole = seconds.floor();
    let time = DateTime::<Utc>::from_timestamp(whole as i64, 0).unwrap_or_default();
    let mut text = time.format("%Y-%m-%d %H:%M:%S").to_string();
    if digits > 0 {
        let nanos = (((seconds - whole) * 1e9).round() as u64).min(999_999_999);
        text.push('.');
        text.push_str(&format!("{nanos:09}")[..digits.min(9)]);
    }
    text.push_str("+00:00");
    text
}

/// A stored time as RFC 3339 in UTC: `2026-08-16 17:14:37.069039929+00:00` is
/// `2026-08-16T17:14:37.069039929Z`. Text that is not a time is passed on as it is.
pub fn api(stored: &str) -> String {
    let text = stored.trim();
    if text.len() < 19 || !text.is_char_boundary(19) {
        return text.to_string();
    }
    let (day, clock) = (&text[..10], &text[11..19]);
    let rest = &text[19..];
    let (fraction, zone) = match rest.strip_prefix('.') {
        Some(after) => {
            let digits = after.chars().take_while(|c| c.is_ascii_digit()).count();
            (&after[..digits], &after[digits..])
        }
        None => ("", rest),
    };
    let fraction = fraction.trim_end_matches('0');
    let zone = match zone {
        "" | "Z" | "+00:00" | "+0000" | "-00:00" => "Z",
        other => other,
    };
    let dot = if fraction.is_empty() { "" } else { "." };
    format!("{day}T{clock}{dot}{fraction}{zone}")
}

/// A stored time in seconds since 1970, its fraction kept.
pub fn seconds(stored: &str) -> Option<f64> {
    let text = stored.trim();
    let whole = NaiveDateTime::parse_from_str(text.get(..19)?, "%Y-%m-%d %H:%M:%S").ok()?;
    let fraction = text
        .get(19..)
        .and_then(|rest| rest.strip_prefix('.'))
        .map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
        .filter(|digits| !digits.is_empty())
        .and_then(|digits| format!("0.{digits}").parse::<f64>().ok())
        .unwrap_or(0.0);
    Some(whole.and_utc().timestamp() as f64 + fraction)
}

/// A stored time in nanoseconds since 1970, exact.
pub fn nanoseconds(stored: &str) -> Option<i128> {
    let text = stored.trim();
    let whole = NaiveDateTime::parse_from_str(text.get(..19)?, "%Y-%m-%d %H:%M:%S").ok()?;
    let digits: String = text
        .get(19..)
        .and_then(|rest| rest.strip_prefix('.'))
        .map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).take(9).collect())
        .unwrap_or_default();
    let fraction: i128 = format!("{digits:0<9}").parse().ok()?;
    Some(whole.and_utc().timestamp() as i128 * 1_000_000_000 + fraction)
}

/// A file's time, exact to the nanosecond, as the database keeps it: the fraction without
/// trailing zeros, none for a whole second.
pub fn stored_exact(time: std::time::SystemTime) -> String {
    let since = time.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let whole = DateTime::<Utc>::from_timestamp(since.as_secs() as i64, 0).unwrap_or_default();
    let fraction = format!("{:09}", since.subsec_nanos());
    let fraction = fraction.trim_end_matches('0');
    let dot = if fraction.is_empty() { "" } else { "." };
    format!("{}{dot}{fraction}+00:00", whole.format("%Y-%m-%d %H:%M:%S"))
}

pub fn now() -> f64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    elapsed.as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_times_read_as_go_writes_them() {
        assert_eq!(
            api("2026-08-16 17:14:37.069039929+00:00"),
            "2026-08-16T17:14:37.069039929Z"
        );
        assert_eq!(api("2026-11-21 04:08:35.000+00:00"), "2026-11-21T04:08:35Z");
        assert_eq!(api("2026-11-30 01:09:35.112+00:00"), "2026-11-30T01:09:35.112Z");
        assert_eq!(api("2026-10-18 05:28:12"), "2026-10-18T05:28:12Z");
        assert_eq!(stored(1_797_366_983.25, 3), "2026-12-15 20:36:23.250+00:00");
        assert_eq!(seconds("2026-12-15 20:36:23.250+00:00"), Some(1_797_366_983.25));
    }
}
