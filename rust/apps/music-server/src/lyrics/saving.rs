use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Deserialize;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use super::beside::{SUFFIXES, read_text};
use super::{HEADER, Line, Milliseconds, lines_of, rows, single_spaced, tags};
use crate::fetch::Fetch;
use crate::reply::Refused;

const MOST_LINES: usize = 5000;
const MOST_ID: usize = 64;
const NOT_WRITABLE: &str = "The NAS won't let this folder be written to. Its owner there needs to be the music \
                            share's user.";
const OTHER_WORDS: &str = "The lyrics in the file aren't the ones shown. Open them again and redo the fix.";

/// Two saves to one file at once would race, and they are rare and by hand, so they take turns.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Deserialize)]
pub struct SignIn {
    u: String,
    t: String,
    s: String,
}

pub struct Fixed {
    pub id: String,
    pub original: Vec<String>,
    pub was_timed: bool,
    pub lines: Vec<Line>,
    pub sign_in: SignIn,
}

impl From<std::io::Error> for Refused {
    /// The share makes its permissions up on this side, so a folder that belongs to someone else on
    /// the NAS says so only when it is written to.
    fn from(error: std::io::Error) -> Refused {
        match error.kind() {
            std::io::ErrorKind::PermissionDenied => Refused::new(403, NOT_WRITABLE),
            _ => Refused::new(500, error.to_string()),
        }
    }
}

pub fn song_id(body: &Value) -> Result<String, Refused> {
    body["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.chars().count() <= MOST_ID)
        .map(String::from)
        .ok_or_else(|| Refused::new(400, "id must be a song id"))
}

pub fn sign_in(body: &Value, to: &str) -> Result<SignIn, Refused> {
    serde_json::from_value(body["auth"].clone())
        .ok()
        .filter(|sign_in: &SignIn| [&sign_in.u, &sign_in.t, &sign_in.s].iter().all(|part| !part.is_empty()))
        .ok_or_else(|| Refused::new(401, format!("Sign in to the server to {to}.")))
}

fn line(item: &Value) -> Result<Line, Refused> {
    let start = item["start"].as_i64().filter(|start| *start >= 0);
    match item["value"].as_str() {
        Some(words) if start.is_some() || item["start"].is_null() => Ok(Line {
            start,
            words: words.into(),
        }),
        _ => Err(Refused::new(
            400,
            "every line needs its words, and a start in milliseconds or none",
        )),
    }
}

impl Fixed {
    pub fn read(body: &Value) -> Result<Fixed, Refused> {
        let id = song_id(body)?;
        let original: Vec<String> = serde_json::from_value(body["original"].clone())
            .ok()
            .filter(|lines: &Vec<String>| lines.len() <= MOST_LINES)
            .ok_or_else(|| Refused::new(400, "original must be the lines as they were"))?;
        let was_timed = body["synced"]
            .as_bool()
            .ok_or_else(|| Refused::new(400, "synced must be true or false"))?;
        let lines = body["lines"]
            .as_array()
            .filter(|lines| !lines.is_empty() && lines.len() <= MOST_LINES)
            .ok_or_else(|| Refused::new(400, "lines must be between 1 and 5000 lines"))?;
        let lines: Vec<Line> = lines.iter().map(line).collect::<Result<_, _>>()?;
        if lines
            .iter()
            .any(|line| line.start.is_some() != lines[0].start.is_some())
        {
            return Err(Refused::new(400, "every line needs a start, or none of them"));
        }
        if !lines.is_sorted_by_key(|line| line.start) {
            return Err(Refused::new(400, "lines must be in time order"));
        }
        Ok(Fixed {
            id,
            original,
            was_timed,
            lines,
            sign_in: sign_in(body, "save lyrics")?,
        })
    }

    pub fn is_timed(&self) -> bool {
        self.lines.iter().all(|line| line.start.is_some())
    }
}

fn asked(library: &str, call: &str, sign_in: &SignIn) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs([("u", &sign_in.u), ("t", &sign_in.t), ("s", &sign_in.s)])
        .extend_pairs([("v", "1.16.1"), ("c", "sonic"), ("f", "json"), ("username", &sign_in.u)])
        .finish();
    format!("{}/rest/{call}.view?{query}", library.trim_end_matches('/'))
}

/// Writing into the library's files is for the library server's admins; this server has no accounts.
pub fn only_an_admin(library: &str, sign_in: &SignIn, fetch: &Fetch) -> Result<(), Refused> {
    let answer = fetch(&asked(library, "getUser", sign_in)).map_err(|failed| {
        let why = failed.message;
        Refused::new(502, format!("Couldn't ask the music server who you are: {why}"))
    })?;
    let answer = &answer["subsonic-response"];
    if answer["status"] != "ok" {
        return Err(Refused::new(401, "The music server didn't accept the sign-in."));
    }
    if answer["user"]["adminRole"] != true {
        return Err(Refused::new(
            403,
            "Only an admin of the music server can change its files.",
        ));
    }
    Ok(())
}

/// The library server keeps the lyrics from a song's tags in its database. A failure is only logged:
/// its next scheduled scan finds the change anyway.
pub fn ask_for_a_scan(library: &str, sign_in: &SignIn, fetch: &Fetch) {
    if let Err(failed) = fetch(&asked(library, "startScan", sign_in)) {
        eprintln!("music-server: could not ask for a scan: {}", failed.message);
    }
}

fn stamp(start: Milliseconds) -> String {
    let hundredths = (start as f64 / 10.0).round_ties_even() as i64;
    let (minutes, rest) = (hundredths / 6000, hundredths % 6000);
    format!("[{minutes:02}:{:02}.{:02}]", rest / 100, rest % 100)
}

pub fn lrc(lines: &[Line]) -> String {
    let rows: Vec<String> = lines
        .iter()
        .map(|line| line.start.map(stamp).unwrap_or_default() + &single_spaced(&line.words))
        .collect();
    rows.join("\n")
}

fn comparable(words: &str) -> String {
    single_spaced(&words.nfc().collect::<String>())
}

struct Change<'a> {
    original: Vec<String>,
    was_timed: bool,
    lines: &'a [Line],
}

impl Change<'_> {
    fn is_of(&self, text: &str) -> bool {
        let found = lines_of(text);
        let is_timed = found.first().is_some_and(|line| line.start.is_some());
        let words = found.iter().map(|line| comparable(&line.words));
        is_timed == self.was_timed && words.eq(self.original.iter().cloned())
    }

    fn applied(&self, old: &str) -> String {
        let headers: Vec<&str> = rows(old)
            .filter(|row| {
                HEADER
                    .captures(row)
                    .is_some_and(|header| !header[1].eq_ignore_ascii_case("offset"))
            })
            .collect();
        let ends_a_row = !headers.is_empty() || old.ends_with('\n');
        let mut text = headers.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text + &lrc(self.lines) + if ends_a_row { "\n" } else { "" }
    }
}

/// On the file's own share, so that taking its place is a rename, and hidden from the library's scans.
pub struct Copy(PathBuf);

impl Copy {
    pub fn beside(path: &Path) -> Copy {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Copy(path.with_file_name(format!(".{name}.sonic-lyrics")))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn takes_the_place_of(self, path: &Path) -> std::io::Result<()> {
        std::fs::rename(&self.0, path)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        _ = std::fs::remove_file(&self.0);
    }
}

pub fn replace_text(path: &Path, text: &str) -> std::io::Result<()> {
    let copy = Copy::beside(path);
    std::fs::write(copy.path(), text)?;
    copy.takes_the_place_of(path)
}

/// The lyrics go back where the library server found them. Only the ones that were on screen are
/// changed: a song can hold a timed and an untimed copy, or a translation.
pub fn write(
    song: &Path,
    fixed: &Fixed,
    checksum: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<Vec<String>, Refused> {
    if !song.is_file() {
        return Err(Refused::new(404, "The song's file isn't there."));
    }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let original = fixed.original.iter().map(|words| comparable(words));
    let change = Change {
        original: original.filter(|words| !words.is_empty()).collect(),
        was_timed: fixed.was_timed,
        lines: &fixed.lines,
    };
    for suffix in SUFFIXES {
        let beside = song.with_extension(suffix);
        if !beside.is_file() {
            continue;
        }
        let text = read_text(&beside)?;
        if lines_of(&text).is_empty() {
            continue;
        }
        if !change.is_of(&text) {
            return Err(Refused::new(409, OTHER_WORDS));
        }
        replace_text(&beside, &change.applied(&text))?;
        return Ok(vec![format!(".{suffix} beside the song")]);
    }
    in_the_song(song, &change, checksum)
}

fn in_the_song(
    song: &Path,
    change: &Change,
    checksum: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<Vec<String>, Refused> {
    let copy = Copy::beside(song);
    let changed = tags::rewrite(song, copy.path(), &|text| {
        change.is_of(text).then(|| change.applied(text))
    })?;
    if changed.is_empty() {
        return Err(Refused::new(409, OTHER_WORDS));
    }
    if checksum(song)? != checksum(copy.path())? {
        return Err(Refused::new(
            500,
            "Saving would have changed the audio, so nothing was saved.",
        ));
    }
    copy.takes_the_place_of(song)?;
    Ok(changed.into_iter().collect())
}

#[cfg(test)]
mod tests;
