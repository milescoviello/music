//! A lyrics file (`.lrc` or `.txt`) as OpenSubsonic's structured lyrics: each line with when it
//! starts if timed, without blanks; a line stamped twice is two lines; timed lines in time
//! order; `[ti:]`, `[ar:]`, `[la:]` and `[offset:]` for the title, artist, language and offset.

use serde_json::{Map, Value, json};

/// `[mm:ss]`, `[mm:ss.x]`, `[mm:ss.xx]`, `[mm:ss.xxx]` (or `:` before the fraction) at the
/// start of `text`: the time in milliseconds and the rest.
fn stamp(text: &str) -> Option<(i64, &str)> {
    let inner = text.strip_prefix('[')?;
    let close = inner.find(']')?;
    let (body, rest) = (&inner[..close], &inner[close + 1..]);
    let (minutes, after) = body.split_once(':')?;
    let (seconds, fraction) = match after.find(['.', ':']) {
        Some(at) => (&after[..at], Some(&after[at + 1..])),
        None => (after, None),
    };
    let digits = |s: &str, most: usize| !s.is_empty() && s.len() <= most && s.chars().all(|c| c.is_ascii_digit());
    if minutes.is_empty() || !minutes.chars().all(|c| c.is_ascii_digit()) || !digits(seconds, 2) {
        return None;
    }
    let mut total = (minutes.parse::<i64>().ok()? * 60 + seconds.parse::<i64>().ok()?) * 1000;
    if let Some(fraction) = fraction {
        if !digits(fraction, 3) {
            return None;
        }
        total += format!("{fraction:0<3}").parse::<i64>().ok()?;
    }
    Some((total, rest))
}

fn header(line: &str) -> Option<(String, String)> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let (name, value) = inner.split_once(':')?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic() || c == '#'))
        .then(|| (name.to_lowercase(), value.trim().to_string()))
}

/// The lines, each with its start in milliseconds if timed, and whether they are timed.
pub fn timed_lines(text: &str) -> (Vec<(Option<i64>, String)>, bool) {
    let mut timed: Vec<(i64, usize, String)> = Vec::new();
    let mut plain = Vec::new();
    for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let mut line = raw.trim();
        let mut stamps = Vec::new();
        while let Some((at, rest)) = stamp(line) {
            stamps.push(at);
            line = rest.trim_start();
        }
        if stamps.is_empty() && header(line).is_some() {
            continue;
        }
        let value = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if value.is_empty() {
            continue;
        }
        if stamps.is_empty() {
            plain.push(value);
        } else {
            for at in stamps {
                let order = timed.len();
                timed.push((at, order, value.clone()));
            }
        }
    }
    if timed.is_empty() {
        return (plain.into_iter().map(|v| (None, v)).collect(), false);
    }
    timed.sort();
    (timed.into_iter().map(|(at, _, v)| (Some(at), v)).collect(), true)
}

pub fn structured(text: &str, artist: &str, title: &str) -> Value {
    let headers: Vec<(String, String)> = text.lines().filter_map(|l| header(l.trim())).collect();
    let find = |names: &[&str]| {
        headers
            .iter()
            .find(|(n, _)| names.contains(&n.as_str()))
            .map(|(_, v)| v.clone())
    };
    let (lines, synced) = timed_lines(text);
    let mut shape = Map::new();
    shape.insert(
        "displayArtist".into(),
        json!(find(&["ar"]).filter(|v| !v.is_empty()).unwrap_or_else(|| artist.into())),
    );
    shape.insert(
        "displayTitle".into(),
        json!(find(&["ti"]).filter(|v| !v.is_empty()).unwrap_or_else(|| title.into())),
    );
    shape.insert(
        "lang".into(),
        json!(
            find(&["la", "lang"])
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "xxx".into())
        ),
    );
    shape.insert(
        "line".into(),
        json!(
            lines
                .into_iter()
                .map(|(at, value)| match at {
                    Some(at) => json!({"start": at, "value": value}),
                    None => json!({"value": value}),
                })
                .collect::<Vec<_>>()
        ),
    );
    shape.insert("synced".into(), json!(synced));
    if let Some(offset) = find(&["offset"]).and_then(|v| v.trim_start_matches('+').parse::<i64>().ok()) {
        shape.insert("offset".into(), json!(offset));
    }
    Value::Object(shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_lrc_reads_as_timed_lines_in_order_with_its_headers() {
        let text = "[ti:Song A]\n[ar:Test Artist]\n[offset:+120]\n[00:12.5]Second  line\n[00:01.00][00:20]Chorus\n\n";
        let shaped = structured(text, "Fallback", "Fallback");
        assert_eq!(shaped["displayTitle"], "Song A");
        assert_eq!(shaped["displayArtist"], "Test Artist");
        assert_eq!(shaped["offset"], 120);
        assert_eq!(shaped["synced"], true);
        let starts: Vec<i64> = shaped["line"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["start"].as_i64().unwrap())
            .collect();
        assert_eq!(starts, vec![1000, 12500, 20000]);
        assert_eq!(shaped["line"][1]["value"], "Second line");
        let (lines, synced) = timed_lines("One\nTwo\n");
        assert!(!synced);
        assert_eq!(lines, vec![(None, "One".to_string()), (None, "Two".to_string())]);
    }
}
