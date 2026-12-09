//! What a song, album or artist is about, from the sonic service: a few sentences written
//! ahead of time, background quoted from Genius and Wikipedia, Genius's notes on the lines,
//! and links. Each answer is kept, and shown when the service can't be reached. "Flag for a
//! fix" tells the writer a summary is wrong. (Swift: `SongAbout`, `SonicService.about`.)

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::app::App;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub text: String,
    /// "sources", "lyrics" (nothing to go on but the words) or "songs" (an album summed up
    /// from its songs).
    pub basis: String,
}

impl Summary {
    pub fn is_reading_of_lyrics(&self) -> bool {
        self.basis == "lyrics"
    }
    pub fn is_reading_of_songs(&self) -> bool {
        self.basis == "songs"
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub source: String,
    pub heading: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub fragment: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flag {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongAbout {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
    #[serde(default)]
    pub writers: Vec<String>,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "tolerant_flag")]
    pub flagged: Option<Flag>,
}

fn tolerant_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Flag>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

impl SongAbout {
    pub fn is_empty(&self) -> bool {
        self.summary.is_none() && self.sections.is_empty() && self.notes.is_empty()
    }

    /// "1999 · Written by Ada Marsh, Ben Tully": when it came out and who wrote it.
    pub fn facts(&self) -> Option<String> {
        let year = self.released.as_deref().and_then(|d| {
            let digits: Vec<char> = d.chars().collect();
            digits
                .windows(4)
                .find(|w| w.iter().all(char::is_ascii_digit))
                .map(|w| w.iter().collect::<String>())
        });
        let writers = (!self.writers.is_empty()).then(|| {
            let mut text = format!(
                "Written by {}",
                self.writers.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
            );
            if self.writers.len() > 4 {
                text += &format!(" and {} more", self.writers.len() - 4);
            }
            text
        });
        let parts: Vec<String> = [year, writers].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// An album's or an artist's page. (Swift: `RecordKind`.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    Album,
    Artist,
}

impl RecordKind {
    pub fn about_kind(self) -> AboutKind {
        match self {
            RecordKind::Album => AboutKind::Album,
            RecordKind::Artist => AboutKind::Artist,
        }
    }
}

/// The About section of an album or artist page: Claude's summary, else the first passage
/// quoted from its Genius or Wikipedia page; `credit` says whose words they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub text: String,
    pub credit: String,
}

impl SongAbout {
    pub fn preview(&self, kind: RecordKind) -> Option<Preview> {
        if let Some(summary) = &self.summary {
            let credit = if summary.is_reading_of_songs() && kind == RecordKind::Album {
                "Claude's reading of its songs: nothing has been written about this album."
            } else {
                "Written by Claude from the sources."
            };
            return Some(Preview {
                text: summary.text.clone(),
                credit: credit.into(),
            });
        }
        let first = self.sections.first()?;
        Some(Preview {
            text: first.text.clone(),
            credit: format!("From {}.", first.source),
        })
    }

    /// Anything behind "Sources": a quoted passage or a page to open.
    pub fn has_sources(&self) -> bool {
        !self.sections.is_empty() || self.links.iter().any(|l| l.url.is_some())
    }

    /// "Released July 17, 2015", for under an album's title in the sheet.
    pub fn released_line(&self) -> Option<String> {
        self.released.as_ref().map(|r| format!("Released {r}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutKind {
    Song,
    Album,
    Artist,
}

impl AboutKind {
    pub fn raw(self) -> &'static str {
        match self {
            AboutKind::Song => "song",
            AboutKind::Album => "album",
            AboutKind::Artist => "artist",
        }
    }
}

// One answer per song asked about: boxing the large variant buys nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum AboutAnswer {
    About(SongAbout),
    /// The service doesn't know it.
    Unknown,
    /// The service isn't reachable.
    Unreachable,
}

/// Flags sent or taken back here since the answers were fetched, by "kind/id".
#[derive(Default)]
pub struct AboutFlags(Mutex<HashMap<String, Option<Flag>>>);

fn cache_key(kind: AboutKind, id: &str) -> String {
    format!("about-{}-{id}", kind.raw())
}

async fn answer(app: &App, kept_as: Option<String>, path: String, query: Vec<(String, String)>) -> AboutAnswer {
    let client = app.sonic.client(app);
    match client
        .get_if_present::<SongAbout>(&path, &query, Duration::from_secs(30))
        .await
    {
        Ok(Some(about)) => {
            if let Some(key) = &kept_as {
                app.cache.store(&about, key);
            }
            AboutAnswer::About(about)
        }
        Ok(None) => AboutAnswer::Unknown,
        Err(_) => match kept_as.and_then(|k| app.cache.load::<SongAbout>(&k)) {
            Some(kept) => AboutAnswer::About(kept),
            None => AboutAnswer::Unreachable,
        },
    }
}

pub async fn song(app: &App, song_id: &str, refresh: bool) -> AboutAnswer {
    let query = if refresh {
        vec![("refresh".to_string(), "1".to_string())]
    } else {
        Vec::new()
    };
    answer(
        app,
        Some(cache_key(AboutKind::Song, song_id)),
        format!("v1/tracks/{song_id}/about"),
        query,
    )
    .await
}

pub async fn album(app: &App, id: &str, name: &str, artist: Option<&str>) -> AboutAnswer {
    let mut query = vec![("name".to_string(), name.to_string())];
    if let Some(artist) = artist.filter(|a| !a.is_empty()) {
        query.push(("artist".into(), artist.into()));
    }
    answer(
        app,
        Some(cache_key(AboutKind::Album, id)),
        format!("v1/albums/{id}/about"),
        query,
    )
    .await
}

pub async fn artist(app: &App, id: &str, name: &str) -> AboutAnswer {
    answer(
        app,
        None,
        format!("v1/artists/{id}/about"),
        vec![("name".into(), name.into())],
    )
    .await
}

/// What the service looked up before, or nil, with nothing looked up now -- for keeping
/// an About with every download, which would otherwise send hundreds of lookups to Genius
/// in a row (`SonicClient.about(storedOnly:)`).
pub async fn stored_song(app: &App, song_id: &str) -> Result<Option<SongAbout>, music_core::sonic::SonicError> {
    let query = vec![("stored".to_string(), "1".to_string())];
    app.sonic
        .client(app)
        .get_if_present::<SongAbout>(&format!("v1/tracks/{song_id}/about"), &query, Duration::from_secs(15))
        .await
}

pub async fn stored_album(
    app: &App,
    id: &str,
    name: &str,
    artist: Option<&str>,
) -> Result<Option<SongAbout>, music_core::sonic::SonicError> {
    let mut query = vec![("name".to_string(), name.to_string())];
    if let Some(artist) = artist.filter(|a| !a.is_empty()) {
        query.push(("artist".to_string(), artist.to_string()));
    }
    query.push(("stored".to_string(), "1".to_string()));
    app.sonic
        .client(app)
        .get_if_present::<SongAbout>(&format!("v1/albums/{id}/about"), &query, Duration::from_secs(30))
        .await
}

impl AboutFlags {
    /// The flag on an answer as it stands: one sent or taken back here, else the answer's.
    pub fn flag(&self, about: &SongAbout, kind: AboutKind) -> Option<Flag> {
        match self.0.lock().unwrap().get(&format!("{}/{}", kind.raw(), about.id)) {
            Some(sent) => sent.clone(),
            None => about.flagged.clone(),
        }
    }

    /// "Flag for a fix" (`note` may be empty), or taken back with `clear`. False when the
    /// service didn't take it.
    pub async fn send(
        &self,
        app: &App,
        about: &SongAbout,
        kind: AboutKind,
        title: &str,
        artist: Option<&str>,
        note: &str,
        clear: bool,
    ) -> bool {
        #[derive(Serialize)]
        struct Body<'a> {
            kind: &'a str,
            id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            note: Option<&'a str>,
            title: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            artist: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            clear: Option<bool>,
        }
        if app.is_test_copy() {
            return false;
        }
        let note = note.trim();
        let body = Body {
            kind: kind.raw(),
            id: &about.id,
            note: (!note.is_empty()).then_some(note),
            title,
            artist,
            clear: clear.then_some(true),
        };
        match app
            .sonic
            .client(app)
            .post("v1/about/flag", &body, Duration::from_secs(20))
            .await
        {
            Ok((_, 200)) => {}
            _ => return false,
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .ok();
        self.0.lock().unwrap().insert(
            format!("{}/{}", kind.raw(), about.id),
            if clear {
                None
            } else {
                Some(Flag {
                    at,
                    note: note.to_string(),
                })
            },
        );
        true
    }
}
