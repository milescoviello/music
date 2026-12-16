//! Lyrics in a song's tags as the copied rows keep them: timed lines with the lines and blank
//! lines that follow joined to them, untimed lyrics line by line, and the artist, title, language
//! and offset an LRC header gives.

use serde_json::{Map, Value, json};

/// A `[mm:ss.xx]` or `[hh:mm:ss.xx]` stamp at the start of `text`: its time in milliseconds and
/// its length.
fn stamp(text: &str) -> Option<(i64, usize)> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let number = |at: &mut usize, most: usize| -> Option<i64> {
        let start = *at;
        while *at < bytes.len() && *at - start < most && bytes[*at].is_ascii_digit() {
            *at += 1;
        }
        (*at > start).then(|| text[start..*at].parse().ok()).flatten()
    };
    if bytes.first() != Some(&b'[') {
        return None;
    }
    at += 1;
    let first = number(&mut at, 2)?;
    (bytes.get(at) == Some(&b':')).then_some(())?;
    at += 1;
    let second = number(&mut at, 2)?;
    let (hours, minutes, seconds) = if bytes.get(at) == Some(&b':') {
        at += 1;
        (first, second, number(&mut at, 2)?)
    } else {
        (0, first, second)
    };
    let mut millis = 0;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        let start = at;
        millis = number(&mut at, 3)?;
        millis *= match at - start {
            1 => 100,
            2 => 10,
            _ => 1,
        };
    }
    (bytes.get(at) == Some(&b']')).then_some(())?;
    Some((((hours * 60 + minutes) * 60 + seconds) * 1000 + millis, at + 1))
}

/// Every stamp in the line: where it starts, its time, where it ends.
fn stamps(line: &str) -> Vec<(usize, i64, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(open) = line[at..].find('[').map(|i| i + at) {
        match stamp(&line[open..]) {
            Some((time, length)) => {
                found.push((open, time, open + length));
                at = open + length;
            }
            None => at = open + 1,
        }
    }
    found
}

/// An `[ar:...]`, `[ti:...]`, `[offset:...]` or `[lang:...]` header anywhere in the line.
fn header(line: &str) -> Option<(&str, &str)> {
    for name in ["ar", "ti", "offset", "lang"] {
        let marker = format!("[{name}:");
        if let Some(start) = line.find(&marker) {
            let rest = &line[start + marker.len()..];
            if let Some(end) = rest.find(']').filter(|e| *e > 0) {
                return Some((name, &rest[..end]));
            }
        }
    }
    None
}

/// A `[name:value]` line of a header not kept, such as `[al:...]` or `[by:...]`.
fn other_header(line: &str) -> bool {
    let bytes = line.as_bytes();
    if bytes.first() != Some(&b'[') || !bytes.get(1).is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    let Some(colon) = line.find(':') else { return false };
    !line[..colon].contains(']') && line[colon..].contains(']')
}

/// The text without the word timings of enhanced LRC (`<mm:ss.xx>`).
fn without_word_times(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        plain.push_str(&rest[..open]);
        let tail = &rest[open..];
        match stamp(&format!("[{}", &tail[1..])).filter(|(_, n)| tail.as_bytes().get(n - 1) == Some(&b'>')) {
            Some((_, length)) => rest = &tail[length..],
            None => {
                plain.push('<');
                rest = &tail[1..];
            }
        }
    }
    plain.push_str(rest);
    plain.trim().to_string()
}

/// One lyrics entry, or nothing when the text has no lines.
pub fn parse(text: &str, language: &str) -> Option<Value> {
    let text = text.trim_start_matches('\u{feff}');
    let synced = text.split('\n').any(|l| stamp(l.trim_start()).is_some());
    let mut shape = Map::new();
    let mut language = language.to_string();
    let mut lines: Vec<Value> = Vec::new();
    let (mut prior, mut times, mut valid, mut repeated) = (String::new(), Vec::<i64>::new(), false, false);
    let flush = |prior: &str, times: &mut Vec<i64>, lines: &mut Vec<Value>| {
        let value = without_word_times(prior);
        for start in times.drain(..) {
            lines.push(json!({"start": start, "value": value}));
        }
    };
    for line in text.split('\n').map(str::trim) {
        if line.is_empty() {
            if valid {
                prior.push('\n');
            }
            continue;
        }
        if !synced {
            lines.push(json!({"value": line}));
            continue;
        }
        if let Some((name, value)) = header(line) {
            let value = value.trim();
            match name {
                "ar" => {
                    shape.insert("displayArtist".into(), json!(value));
                }
                "ti" => {
                    shape.insert("displayTitle".into(), json!(value));
                }
                "lang" => language = value.to_string(),
                _ => {
                    if let Ok(offset) = value.parse::<i64>() {
                        shape.insert("offset".into(), json!(offset));
                    }
                }
            }
            continue;
        }
        if (line.starts_with("[bg:") && line.ends_with(']')) || other_header(line) {
            continue;
        }
        let found = stamps(line);
        repeated |= found.len() > 1;
        if found.first().is_none_or(|(start, _, _)| *start != 0) {
            if valid {
                prior.push('\n');
                prior.push_str(line);
            }
            continue;
        }
        if valid {
            flush(&prior, &mut times, &mut lines);
        }
        let mut end = 0;
        for (start, time, stop) in found {
            if end != 0 && !line[end..start].trim().is_empty() {
                break;
            }
            times.push(time);
            end = stop;
        }
        prior = line[end..].trim().to_string();
        valid = true;
    }
    if valid {
        flush(&prior, &mut times, &mut lines);
    }
    if lines.is_empty() {
        return None;
    }
    if repeated {
        lines.sort_by_key(|l| l["start"].as_i64().unwrap_or(0));
    }
    shape.insert("lang".into(), json!(language));
    shape.insert("line".into(), Value::Array(lines));
    shape.insert("synced".into(), json!(synced));
    Some(Value::Object(shape))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_lines_keep_what_follows_them_and_empty_ones_stay() {
        let text = "[ar:Test Artist]\n[al:Album A]\n[00:01.50]Line A\n[00:02.00]\n[00:03.5]Line B\ncontinued\n\n[00:04.25]\n\nSource: test";
        let lyrics = parse(text, "xxx").unwrap();
        assert_eq!(lyrics["displayArtist"], "Test Artist");
        assert_eq!(
            lyrics["line"],
            json!([
                {"start": 1500, "value": "Line A"},
                {"start": 2000, "value": ""},
                {"start": 3500, "value": "Line B\ncontinued"},
                {"start": 4250, "value": "Source: test"},
            ])
        );
        assert_eq!(lyrics["synced"], true);
        let repeated = parse("[00:05.00][00:01.00]Chorus\n[00:03.00]Verse", "xxx").unwrap();
        let starts: Vec<i64> = repeated["line"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["start"].as_i64().unwrap())
            .collect();
        assert_eq!(starts, [1000, 3000, 5000]);
        let plain = parse("Line A\n\n[ar:kept]", "xxx").unwrap();
        assert_eq!(plain["line"], json!([{"value": "Line A"}, {"value": "[ar:kept]"}]));
        assert!(parse("\n \n", "xxx").is_none());
    }
}
