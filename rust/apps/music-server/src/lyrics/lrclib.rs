use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::beside::read_text;
use super::saving::replace_text;
use super::{Line, lines_of};
use crate::fetch::Fetch;
use crate::names::pattern;
use crate::reply::Refused;

const BASE: &str = "https://lrclib.net/api";
/// The album cut, the radio edit and the live take share a name, and timed lyrics for the wrong one
/// drift out of step within a verse, so a recording has to be this close to the file's length.
pub const TOLERANCE_SECONDS: f64 = 3.0;

static NOT_THE_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?ix)
        \s*[(\[][^)\]]*
            \b(remaster(ed)?|live|version|edit|mix|mono|stereo|feat\.?|ft\.?|explicit|bonus|deluxe|demo|acoustic)\b
            [^)\]]*[)\]]
        |\s+-\s+.*\b(remaster(ed)?|version|edit|mix|live)\b.*$",
    )
});

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Recording {
    pub duration: Option<f64>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
    instrumental: Option<bool>,
    pub has_word_sync: Option<bool>,
    pub lyricsfile: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Lyrics { text: String, is_timed: bool },
    Instrumental,
}

#[derive(Debug, Clone, Copy)]
pub struct Named<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub seconds: f64,
}

fn ask<T: DeserializeOwned>(fetch: &Fetch, call: &str, query: &[(&str, &str)]) -> Result<Option<T>, Refused> {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(query)
        .finish();
    match fetch(&format!("{BASE}/{call}?{query}")) {
        Ok(answer) => Ok(serde_json::from_value(answer).ok()),
        Err(failed) => match failed.status {
            Some(404) => Ok(None),
            Some(status) => Err(Refused::new(502, format!("LRCLIB answered {status}."))),
            None => Err(Refused::new(502, format!("Couldn't reach LRCLIB: {}", failed.message))),
        },
    }
}

pub fn searched(fetch: &Fetch, title: &str, artist: &str) -> Result<Vec<Recording>, Refused> {
    let found = ask(fetch, "search", &[("track_name", title), ("artist_name", artist)])?;
    Ok(found.unwrap_or_default())
}

pub fn plain_title(title: &str) -> String {
    let plain = NOT_THE_TITLE.replace_all(title, "").trim().to_string();
    if plain.is_empty() { title.to_string() } else { plain }
}

pub fn spellings(title: &str) -> Vec<String> {
    let mut spellings = vec![title.to_string(), plain_title(title)];
    spellings.dedup();
    spellings
}

impl Recording {
    pub fn apart(&self, seconds: f64) -> f64 {
        (self.duration.filter(|own| *own != 0.0).unwrap_or(seconds) - seconds).abs()
    }

    fn has_words(&self) -> bool {
        let is_some = |text: &Option<String>| text.as_ref().is_some_and(|text| !text.is_empty());
        is_some(&self.synced_lyrics) || is_some(&self.plain_lyrics) || self.instrumental == Some(true)
    }
}

fn best(recordings: Vec<Recording>, seconds: f64) -> Option<Recording> {
    let is_same = |recording: &Recording| {
        let own = recording.duration;
        seconds == 0.0 || own.is_none_or(|own| (own - seconds).abs() <= TOLERANCE_SECONDS)
    };
    recordings
        .into_iter()
        .filter(|recording| is_same(recording) && recording.has_words())
        .min_by(|a, b| {
            let is_untimed = |recording: &Recording| recording.synced_lyrics.as_deref().unwrap_or("").is_empty();
            is_untimed(a)
                .cmp(&is_untimed(b))
                .then(a.apart(seconds).total_cmp(&b.apart(seconds)))
        })
}

pub fn find(fetch: &Fetch, song: Named) -> Result<Option<Found>, Refused> {
    let length = song.seconds.round_ties_even().to_string();
    let exact: Option<Recording> = ask(
        fetch,
        "get",
        &[
            ("track_name", song.title),
            ("artist_name", song.artist),
            ("album_name", song.album),
            ("duration", &length),
        ],
    )?;
    let mut choice = best(exact.into_iter().collect(), song.seconds);
    for title in spellings(song.title) {
        if choice.is_none() {
            choice = best(searched(fetch, &title, song.artist)?, song.seconds);
        }
    }
    let written = |text: Option<String>| text.filter(|text| !text.is_empty());
    Ok(choice.map(|choice| {
        let plain = written(choice.plain_lyrics);
        match (written(choice.synced_lyrics), plain) {
            (Some(text), _) => Found::Lyrics { text, is_timed: true },
            (None, Some(text)) => Found::Lyrics { text, is_timed: false },
            (None, None) => Found::Instrumental,
        }
    }))
}

fn file_text(text: &str, song: Named) -> String {
    let (minutes, seconds) = ((song.seconds / 60.0).floor(), song.seconds.rem_euclid(60.0));
    let rows: Vec<&str> = text.split('\n').map(str::trim_end).collect();
    format!(
        "[ti:{}]\n[ar:{}]\n[al:{}]\n[length:{minutes:02}:{seconds:05.2}]\n[by:LRCLIB via sonic]\n{}\n",
        song.title,
        song.artist,
        song.album,
        rows.join("\n").trim_matches('\n')
    )
}

pub fn has_file(song: &Path) -> std::io::Result<bool> {
    let beside = song.with_extension("lrc");
    Ok(beside.is_file() && !lines_of(&read_text(&beside)?).is_empty())
}

pub fn write_beside(path: &Path, text: &str, song: Named) -> std::io::Result<Vec<Line>> {
    let text = file_text(text, song);
    let lines = lines_of(&text);
    if !lines.is_empty() {
        replace_text(&path.with_extension("lrc"), &text)?;
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::*;
    use crate::fetch::Failed;

    const TIMED: &str = "[00:01.00]First light\n[00:04.50]Over the harbor";

    fn song(title: &str) -> Named<'_> {
        Named {
            title,
            artist: "The Lanterns",
            album: "Low Tide",
            seconds: 240.4,
        }
    }

    fn record(seconds: f64, timed: Option<&str>, plain: Option<&str>) -> Value {
        json!({"trackName": "Glass Harbor", "duration": seconds, "instrumental": timed.is_none() && plain.is_none(),
            "syncedLyrics": timed, "plainLyrics": plain})
    }

    fn server(exact: Option<Value>, searches: Vec<Value>) -> (Fetch, Arc<Mutex<Vec<String>>>) {
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        let searches = Mutex::new(searches.into_iter());
        let fetch: Fetch = Arc::new(move |url| {
            log.lock().unwrap().push(url.to_string());
            if url.contains("/api/get?") {
                return exact.clone().ok_or(Failed {
                    status: Some(404),
                    message: "not found".into(),
                });
            }
            Ok(searches.lock().unwrap().next().unwrap_or(json!([])))
        });
        (fetch, asked)
    }

    fn timed(text: &str) -> Option<Found> {
        Some(Found::Lyrics {
            text: text.into(),
            is_timed: true,
        })
    }

    #[test]
    fn the_length_decides_then_timed_lyrics_come_before_plain() {
        let search = json!([
            record(180.0, Some("[00:01.00]Radio edit"), None),
            record(240.0, None, Some("Plain")),
            record(242.0, Some(TIMED), None)
        ]);
        let (fetch, asked) = server(None, vec![search]);
        assert_eq!(find(&fetch, song("Glass Harbor")).unwrap(), timed(TIMED));
        assert_eq!(asked.lock().unwrap().len(), 2);
        let (fetch, _) = server(Some(record(180.0, Some(TIMED), None)), vec![]);
        assert_eq!(find(&fetch, song("Glass Harbor")).unwrap(), None);
    }

    #[test]
    fn the_exact_match_needs_no_search_and_a_miss_is_searched_by_the_plain_title() {
        let (fetch, asked) = server(Some(record(240.0, Some(TIMED), None)), vec![]);
        assert_eq!(find(&fetch, song("Glass Harbor")).unwrap(), timed(TIMED));
        assert!(asked.lock().unwrap()[0].contains("duration=240"));
        assert_eq!(asked.lock().unwrap().len(), 1);
        let (fetch, asked) = server(None, vec![json!([]), json!([record(240.0, Some(TIMED), None)])]);
        assert_eq!(
            find(&fetch, song("Glass Harbor (Remastered 2024)")).unwrap(),
            timed(TIMED)
        );
        assert!(asked.lock().unwrap()[2].contains("track_name=Glass+Harbor&"));
    }

    #[test]
    fn an_instrumental_is_said_and_no_answer_is_an_error() {
        let (fetch, _) = server(Some(record(240.0, None, None)), vec![]);
        assert_eq!(find(&fetch, song("Glass Harbor")).unwrap(), Some(Found::Instrumental));
        let fetch: Fetch = Arc::new(|_| {
            Err(Failed {
                status: None,
                message: "no route".into(),
            })
        });
        assert_eq!(find(&fetch, song("Glass Harbor")).unwrap_err().status, 502);
    }

    #[test]
    fn titles_lose_what_lrclib_leaves_out() {
        for title in [
            "Glass Harbor (Remastered 2024)",
            "Glass Harbor - 2011 Remaster",
            "Glass Harbor (feat. Mira Vale)",
            "Glass Harbor [Live]",
        ] {
            assert_eq!(spellings(title), [title, "Glass Harbor"]);
        }
        assert_eq!(spellings("Pale Orchid"), ["Pale Orchid"]);
        assert_eq!(spellings("(Live)"), ["(Live)"]);
    }

    #[test]
    fn a_file_is_written_beside_the_song() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("01 Glass Harbor.flac");
        assert!(!has_file(&path).unwrap());
        let lines = write_beside(&path, &TIMED.replace('\n', "  \r\n"), song("Glass Harbor")).unwrap();
        assert_eq!(lines[1].start, Some(4500));
        assert_eq!(
            std::fs::read_to_string(folder.path().join("01 Glass Harbor.lrc")).unwrap(),
            format!(
                "[ti:Glass Harbor]\n[ar:The Lanterns]\n[al:Low Tide]\n[length:04:00.40]\n[by:LRCLIB via sonic]\n{TIMED}\n"
            )
        );
        assert!(has_file(&path).unwrap());
        assert!(
            write_beside(&folder.path().join("b.flac"), "[ar:x]", song("B"))
                .unwrap()
                .is_empty()
        );
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
