//! A tag's value as the copied rows keep it: cut to the tag's length, dates in the forms the
//! rows hold, MusicBrainz ids in their lowercase hyphenated form.

const DATES: &[&str] = &["originaldate", "date", "releasedate"];

/// `YYYY-MM-DD`, `YYYY-MM` or the year in a date tag, as the copied rows keep dates.
fn checked_date(value: &str) -> String {
    let bytes = value.as_bytes();
    let year = (0..bytes.len().saturating_sub(3))
        .find(|&i| matches!(bytes[i], b'1' | b'2') && bytes[i + 1..i + 4].iter().all(u8::is_ascii_digit))
        .map(|i| value[i..i + 4].to_string());
    let Some(year) = year.filter(|_| bytes.len() >= 4) else {
        return String::new();
    };
    if bytes.len() < 5 {
        return year;
    }
    let cut = &bytes[..bytes.len().min(10)];
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let digits = cut.get(range)?;
        digits
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| std::str::from_utf8(digits).ok()?.parse().ok())
            .flatten()
    };
    let (y, m) = (number(0..4), number(5..7));
    let shape = |at: usize| cut.get(at) == Some(&b'-');
    if let (Some(y), Some(m)) = (y, m)
        && shape(4)
        && (1..=12).contains(&m)
    {
        if cut.len() == 7 {
            return String::from_utf8_lossy(cut).into_owned();
        }
        let days = match m {
            2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if cut.len() == 10
            && shape(7)
            && let Some(d) = number(8..10)
            && (1..=days).contains(&d)
        {
            return String::from_utf8_lossy(cut).into_owned();
        }
    }
    year
}

/// A MusicBrainz id in its lowercase hyphenated form, or nothing when it is not one.
fn checked_uuid(value: &str) -> String {
    let lower = value.to_lowercase();
    let inner = match lower.len() {
        36 => lower.as_str(),
        38 => lower.get(1..37).unwrap_or(""),
        45 => lower.strip_prefix("urn:uuid:").unwrap_or(""),
        32 => lower.as_str(),
        _ => "",
    };
    let hex: String = if inner.len() == 36 {
        let dashes = [8, 13, 18, 23].iter().all(|&i| inner.as_bytes()[i] == b'-');
        if !dashes {
            return String::new();
        }
        inner.chars().filter(|c| *c != '-').collect()
    } else {
        inner.to_string()
    };
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// A tag's value as the copied rows keep it: cut to the tag's length, dates and ids checked.
pub fn checked(name: &str, value: &str) -> String {
    let limit = match name {
        "lyrics" => 1 << 20,
        "comment" => 4096,
        _ => 1024,
    };
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let value = &value[..end];
    if DATES.contains(&name) {
        checked_date(value)
    } else if name.starts_with("musicbrainz_") && name.ends_with("id") && name != "musicbrainz_performerid" {
        checked_uuid(value)
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_ids_and_lengths_are_kept_as_the_copied_rows_keep_them() {
        assert_eq!(checked_date("2022-01-26T10:00"), "2022-01-26");
        assert_eq!(checked_date("2022-1-26"), "2022");
        assert_eq!(checked_date("2021-02-29"), "2021");
        assert_eq!(checked_date("2020-02-29"), "2020-02-29");
        assert_eq!(checked_date("2019-07"), "2019-07");
        assert_eq!(checked_date("c. 1998"), "1998");
        assert_eq!(checked_date("199"), "");
        assert_eq!(
            checked_uuid("{0000000A-0000-0000-0000-00000000000B}"),
            "0000000a-0000-0000-0000-00000000000b"
        );
        assert_eq!(checked_uuid("not an id"), "");
        assert_eq!(checked("comment", &"é".repeat(3000)).len(), 4096);
        assert_eq!(checked("title", &"a".repeat(2000)).len(), 1024);
    }
}
