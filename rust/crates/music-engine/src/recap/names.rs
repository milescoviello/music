use chrono::{DateTime, Local, NaiveDate, TimeZone};

use crate::charts::UNKNOWN_ALBUM;
use crate::history::Play;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const SHORT_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub(super) type ReleaseYear<'a> = dyn Fn(&Play) -> Option<i32> + 'a;

pub fn grouped(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(super) fn percent_text(share: f64) -> String {
    format!("{}%", (share * 100.0).round() as i64)
}

pub fn month_name(month: u32) -> &'static str {
    MONTHS[(month.saturating_sub(1)).min(11) as usize]
}

pub fn short_month_name(month: u32) -> &'static str {
    SHORT_MONTHS[(month.saturating_sub(1)).min(11) as usize]
}

pub fn hour_name(hour: u32) -> String {
    let suffix = if hour < 12 { "AM" } else { "PM" };
    let twelve = if hour.is_multiple_of(12) { 12 } else { hour % 12 };
    format!("{twelve} {suffix}")
}

pub fn list(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        _ => format!(
            "{}, and {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        ),
    }
}

pub(super) fn local_day(unix: f64) -> NaiveDate {
    Local
        .timestamp_opt(unix as i64, 0)
        .single()
        .map(|d| d.date_naive())
        .unwrap_or(NaiveDate::MIN)
}

pub(super) fn local(unix: f64) -> DateTime<Local> {
    Local.timestamp_opt(unix as i64, 0).single().unwrap_or_else(Local::now)
}

pub fn song_key(play: &Play) -> Option<String> {
    Some(format!("{}|{}", play.artist.to_lowercase(), play.title.to_lowercase()))
}

pub fn artist_key(play: &Play) -> Option<String> {
    if play.artist.is_empty() {
        None
    } else {
        Some(play.artist.to_lowercase())
    }
}

pub fn album_key(play: &Play) -> Option<String> {
    if play.album == UNKNOWN_ALBUM {
        None
    } else {
        Some(format!("{}|{}", play.artist.to_lowercase(), play.album.to_lowercase()))
    }
}
