use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::America::New_York;
use chrono_tz::Tz;
use serde_json::Value;

pub const ZONE: Tz = New_York;

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

pub fn seconds(moment: NaiveDateTime) -> f64 {
    moment.and_utc().timestamp_micros() as f64 / 1e6
}

pub fn iso(text: &str) -> Option<f64> {
    let text = text.trim().replace('Z', "+00:00");
    let (date, time) = text.split_at_checked(10)?;
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    let mut rest = time.chars();
    if rest.next().is_none() {
        return Some(seconds(date.and_time(NaiveTime::MIN)));
    }
    let text = format!("{date}T{}", rest.as_str());
    let zoned = ["%Y-%m-%dT%H:%M:%S%.f%:z", "%Y-%m-%dT%H:%M%:z"]
        .iter()
        .find_map(|form| DateTime::parse_from_str(&text, form).ok())
        .map(|moment| seconds(moment.naive_utc()));
    zoned.or_else(|| {
        ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"]
            .iter()
            .find_map(|form| NaiveDateTime::parse_from_str(&text, form).ok())
            .map(seconds)
    })
}

pub fn when(value: &Value) -> Option<f64> {
    match value {
        Value::String(text) => iso(text),
        Value::Number(seconds) => seconds.as_f64().filter(|seconds| *seconds != 0.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_read_however_the_exports_write_it() {
        let moment = Some(1709324100.0);
        for text in [
            "2024-03-01T20:15:00.000Z",
            "2024-03-01T20:15:00Z",
            "2024-03-01 20:15",
            "2024-03-01T15:15:00-05:00",
            " 2024-03-01T20:15:00 ",
        ] {
            assert_eq!(iso(text), moment, "{text}");
        }
        assert_eq!(iso("2024-03-01T20:15:00.25Z"), Some(1709324100.25));
        assert_eq!(iso("2024-03-01"), Some(1709251200.0));
        assert_eq!((iso("yesterday"), iso(""), iso("2024-13-01")), (None, None, None));
    }
}
