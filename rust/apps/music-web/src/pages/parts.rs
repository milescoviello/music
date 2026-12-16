//! The pieces pages are made of, as the desktop's (`music-linux/src/components.rs`,
//! `item_list.rs`): album and artist cards, shelves of them, grids, song rows, and the header
//! with a cover, a title, its lines and Play and Shuffle.

use serde_json::Value;

use crate::api::{self, Session};
use crate::app::Route;
use crate::dom::{El, clock, div, el, icon};

fn text(item: &Value, key: &str) -> String {
    match &item[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A cover over the first letters of its name, as the desktop's: the letters show where there
/// is no cover, or until it has loaded, or when it fails (`lib.rs` hides a failed image).
pub fn artwork(session: &Session, cover: &str, name: &str, size: u32, class: &str) -> El {
    let base = div(&format!("artwork {class}")).child(el("span").class("monogram").text(&monogram(name)));
    if cover.is_empty() {
        return base;
    }
    base.child(
        el("img")
            .attr("loading", "lazy")
            .attr("alt", "")
            .attr("src", &api::cover(session, cover, size)),
    )
}

/// "Mira Vale Quartet" -> "MV"
pub fn monogram(name: &str) -> String {
    name.split(' ')
        .filter(|w| !w.is_empty())
        .take(2)
        .filter_map(|w| w.chars().next())
        .collect::<String>()
        .to_uppercase()
}

/// An album's card: its cover, title and artist, opening the album.
pub fn album_card(session: &Session, album: &Value) -> El {
    let id = text(album, "id");
    let year = text(album, "year");
    let subtitle = if year.is_empty() || year == "0" {
        text(album, "artist")
    } else {
        format!("{} · {year}", text(album, "artist"))
    };
    el("a")
        .class("card-button")
        .attr("href", &Route::Album(id.clone()).hash())
        .act("go", &Route::Album(id).hash())
        .children([
            artwork(session, &text(album, "coverArt"), &text(album, "name"), 300, "card"),
            div("card-title").text(&text(album, "name")),
            div("card-subtitle").text(&subtitle),
        ])
}

/// An artist's card: the round picture and the name.
pub fn artist_card(session: &Session, artist: &Value) -> El {
    let id = text(artist, "id");
    let count = artist["albumCount"].as_u64().unwrap_or(0);
    el("a")
        .class("card-button artist-card")
        .attr("href", &Route::Artist(id.clone()).hash())
        .act("go", &Route::Artist(id).hash())
        .children([
            artwork(
                session,
                &text(artist, "coverArt"),
                &text(artist, "name"),
                300,
                "card round",
            ),
            div("card-title").text(&text(artist, "name")),
            div("card-subtitle").text(&match count {
                0 => String::new(),
                1 => "1 album".into(),
                n => format!("{n} albums"),
            }),
        ])
}

/// A playlist's card.
pub fn playlist_card(session: &Session, playlist: &Value) -> El {
    let id = text(playlist, "id");
    let count = playlist["songCount"].as_u64().unwrap_or(0);
    el("a")
        .class("card-button")
        .attr("href", &Route::Playlist(id.clone()).hash())
        .act("go", &Route::Playlist(id).hash())
        .children([
            artwork(
                session,
                &text(playlist, "coverArt"),
                &text(playlist, "name"),
                300,
                "card",
            ),
            div("card-title").text(&text(playlist, "name")),
            div("card-subtitle").text(&format!("{count} songs")),
        ])
}

pub fn grid(cards: impl IntoIterator<Item = El>) -> El {
    div("card-grid").children(cards)
}

/// A shelf: a title, "See All" when it leads somewhere, and a row of cards.
pub fn shelf(title: &str, all: Option<&Route>, cards: Vec<El>) -> El {
    let head = div("shelf-head")
        .child(div("shelf-title").text(title))
        .maybe(all.map(|route| {
            el("a")
                .class("see-all")
                .attr("href", &route.hash())
                .act("go", &route.hash())
                .text("See All")
        }));
    div("shelf").children([head, div("shelf-row").children(cards)])
}

/// A song's heart: filled when starred, a click away from the other.
pub fn heart(song: &Value) -> El {
    let id = text(song, "id");
    let starred = song.get("starred").is_some_and(|s| !s.is_null());
    let verb = if starred { "unstar" } else { "star" };
    el("button")
        .class(if starred {
            "icon-button heart lit"
        } else {
            "icon-button heart"
        })
        .attr("aria-label", "Favourite")
        .attr("data-star", &id)
        .act("star", &format!("{verb}:{id}"))
        .child(icon(if starred { "heart" } else { "heart-outline" }))
}

/// The songs as rows: the number (the track's, or the place in the list), the title and the
/// artist when it is not the page's, the length and the heart. A click plays from that row.
pub fn song_rows(songs: &[Value], numbered_by_track: bool, show_artist: bool) -> El {
    let rows = songs.iter().enumerate().map(|(i, song)| {
        let number = if numbered_by_track {
            song["track"].as_u64().map(|t| t.to_string()).unwrap_or_default()
        } else {
            (i + 1).to_string()
        };
        let lines = div("song-lines").child(div("title").text(&text(song, "title"))).maybe(
            show_artist.then(|| div("song-meta").text(&format!("{} · {}", text(song, "artist"), text(song, "album")))),
        );
        div("song-row").act("play-row", &i.to_string()).children([
            div("song-number").text(&number),
            lines,
            div("song-meta numeric").text(&clock(song["duration"].as_f64().unwrap_or(0.0))),
            heart(song),
        ])
    });
    div("song-list").children(rows)
}

/// A page's header: the cover, the kind, the title, its lines, and Play and Shuffle.
pub fn header(cover: El, kind: &str, title: &str, lines: &[String], play: (&str, &str)) -> El {
    let (action, argument) = play;
    let shuffle = if action == "play" { "shuffle" } else { "shuffle-listed" };
    div("page-header").children([
        cover,
        div("page-header-text").children([
            div("page-kind dim").text(kind),
            div("page-title").text(title),
            div("page-subtitle").text(
                &lines
                    .iter()
                    .filter(|l| !l.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
            div("page-actions").children([
                el("button")
                    .class("suggested-action pill")
                    .act(action, argument)
                    .children([icon("play"), el("span").text("Play")]),
                el("button")
                    .class("pill")
                    .act(shuffle, argument)
                    .children([icon("shuffle"), el("span").text("Shuffle")]),
            ]),
        ]),
    ])
}

/// A total length in hours and minutes.
pub fn length(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as u64;
    if minutes >= 60 {
        format!("{} h {} min", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

/// Words for an empty page.
pub fn empty(what: &str) -> El {
    div("empty-state dim").text(what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monogram_is_the_first_letters_of_two_words() {
        assert_eq!(monogram("Mira Vale Quartet"), "MV");
        assert_eq!(monogram("test artist"), "TA");
        assert_eq!(monogram(""), "");
    }

    #[test]
    fn lengths_read_in_hours_and_minutes() {
        assert_eq!(length(59.0), "1 min");
        assert_eq!(length(3725.0), "1 h 2 min");
    }
}
