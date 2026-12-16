//! The window, as the desktop's (`music-linux/src/shell.rs`): the sidebar with every section, the
//! header bar over the page, the player bar under both, and the full player sliding up over the
//! window. Also the sign-in, and the short notices.

use wasm_bindgen::JsCast;
use web_sys::{HtmlImageElement, HtmlInputElement};

use crate::app::{self, Route};
use crate::dom::{self, El, by_id, div, el, icon};
use crate::{api, now_playing, player};

/// The sidebar's groups, as the desktop's: the four places, the library, playlists, browsing,
/// and the charts.
const GROUPS: &[(Option<&str>, &[(&str, &str, &str)])] = &[
    (
        None,
        &[
            ("Search", "search", "#/search"),
            ("Home", "home", "#/home"),
            ("Settings", "settings", "#/settings"),
        ],
    ),
    (
        Some("Library"),
        &[
            ("Artists", "artist", "#/artists"),
            ("Albums", "album", "#/albums"),
            ("Compilations", "compilation", "#/compilations"),
            ("Soundtracks", "soundtrack", "#/soundtracks"),
            ("Tracks", "track", "#/tracks"),
            ("Favourites", "heart", "#/favourites"),
        ],
    ),
    (Some("Playlists"), &[("Playlists", "playlist", "#/playlists")]),
    (
        Some("Browse"),
        &[
            ("Genres", "grid", "#/genres"),
            ("Live", "live", "#/live"),
            ("Singles & EPs", "single", "#/singles"),
        ],
    ),
    (Some("Charts"), &[("Top Albums", "chart", "#/top-albums")]),
];

fn button(icon_name: &str, action: &str, label: &str) -> El {
    el("button")
        .class("icon-button")
        .attr("title", label)
        .attr("aria-label", label)
        .act(action, "")
        .child(icon(icon_name))
}

fn sidebar() -> El {
    let mut side = el("nav").class("sidebar").attr("id", "sidebar");
    for (heading, rows) in GROUPS {
        if let Some(heading) = heading {
            side = side.child(div("sidebar-heading").text(heading));
        }
        let mut list = div("navigation-sidebar");
        for (label, icon_name, hash) in rows.iter() {
            list = list.child(
                el("a")
                    .class("row")
                    .attr("href", hash)
                    .attr("data-hash", hash)
                    .act("go", hash)
                    .children([icon(icon_name), el("span").class("label").text(label)]),
            );
        }
        side = side.child(list);
    }
    side
}

fn player_bar() -> El {
    el("footer")
        .class("player-bar mini-player")
        .attr("id", "player-bar")
        .children([
            div("pb-song").act("open-player", "").children([
                el("img").class("artwork thumb").attr("id", "pb-cover").attr("alt", ""),
                div("pb-lines").children([
                    div("pb-title").attr("id", "pb-title"),
                    div("pb-artist dim").attr("id", "pb-artist"),
                ]),
            ]),
            div("pb-center").children([
                div("pb-transport").children([
                    button("shuffle", "shuffle-mode", "Shuffle").attr("id", "pb-shuffle"),
                    button("previous", "previous", "Previous"),
                    el("button")
                        .class("play-button")
                        .attr("id", "pb-play")
                        .attr("aria-label", "Play")
                        .act("toggle", "")
                        .child(icon("play")),
                    button("next", "next", "Next"),
                    button("repeat", "repeat-mode", "Repeat").attr("id", "pb-repeat"),
                ]),
                div("pb-seek").children([
                    el("span").class("numeric dim").attr("id", "pb-elapsed").text("0:00"),
                    el("input")
                        .class("seek-bar")
                        .attr("id", "pb-seek")
                        .attr("type", "range")
                        .attr("min", "0")
                        .attr("max", "1000")
                        .attr("value", "0")
                        .attr("data-input", "seek"),
                    el("span").class("numeric dim").attr("id", "pb-total").text("0:00"),
                ]),
            ]),
            div("pb-right").children([
                button("lyrics", "pane", "Lyrics").attr("data-arg", "lyrics"),
                button("queue", "pane", "Queue").attr("data-arg", "queue"),
                icon("volume").class("dim"),
                el("input")
                    .class("volume")
                    .attr("id", "pb-volume")
                    .attr("type", "range")
                    .attr("min", "0")
                    .attr("max", "100")
                    .attr("value", "100")
                    .attr("data-input", "volume"),
            ]),
        ])
}

/// The window, under a signed-in session.
pub fn build() {
    let body = dom::document().body().expect("a body");
    body.set_inner_html("");
    let window = div("window").attr("id", "window").children([
        div("backdrop").attr("id", "backdrop"),
        sidebar(),
        el("main").class("page").children([
            el("header").class("headerbar").children([
                button("back", "back", "Back"),
                button("forward", "forward", "Forward"),
                div("headerbar-title").attr("id", "page-title"),
            ]),
            div("content").attr("id", "content"),
        ]),
        player_bar(),
        now_playing::overlay(),
        div("notice").attr("id", "notice"),
    ]);
    let _ = body.append_child(&window.0);
    show_playing();
}

pub fn sign_in() {
    let body = dom::document().body().expect("a body");
    body.set_inner_html("");
    let form = div("sign-in").children([
        div("page-title").text("Music"),
        div("page-subtitle").text("Sign in with your library account."),
        el("input")
            .attr("id", "sign-in-name")
            .attr("placeholder", "Name")
            .attr("autocomplete", "username"),
        el("input")
            .attr("id", "sign-in-password")
            .attr("type", "password")
            .attr("placeholder", "Password")
            .attr("autocomplete", "current-password"),
        el("button")
            .class("suggested-action")
            .act("sign-in", "")
            .text("Sign In"),
        div("sign-in-error").attr("id", "sign-in-error"),
    ]);
    let _ = body.append_child(&div("window sign-in-window").child(form).0);
}

pub fn sign_in_failed(why: &str) {
    by_id("sign-in-error").set_text_content(Some(why));
}

/// Marks the sidebar's row for the page shown, and titles the header.
pub fn select(route: &Route) {
    let hash = route.hash();
    let rows = dom::document().query_selector_all(".navigation-sidebar .row");
    if let Ok(rows) = rows {
        for i in 0..rows.length() {
            if let Some(row) = rows.item(i).and_then(|n| n.dyn_into::<web_sys::Element>().ok()) {
                let selected = row.get_attribute("data-hash").is_some_and(|h| hash.starts_with(&h));
                let _ = row.class_list().toggle_with_force("selected", selected);
            }
        }
    }
}

pub fn title(text: &str) {
    by_id("page-title").set_text_content(Some(text));
}

/// A short notice at the bottom of the window.
pub fn notice(text: &str) {
    let notice = by_id("notice");
    notice.set_text_content(Some(text));
    let _ = notice.class_list().add_1("shown");
    let hide = wasm_bindgen::prelude::Closure::once_into_js(move || {
        let _ = by_id("notice").class_list().remove_1("shown");
    });
    let _ =
        web_sys::window().map(|w| w.set_timeout_with_callback_and_timeout_and_arguments_0(hide.unchecked_ref(), 3000));
}

fn set_text(id: &str, text: &str) {
    if let Some(element) = dom::document().get_element_by_id(id) {
        element.set_text_content(Some(text));
    }
}

fn set_icon(id: &str, name: &str) {
    if let Some(element) = dom::document().get_element_by_id(id) {
        element.set_inner_html(&format!("<span class=\"icon\">{}</span>", crate::icons::svg(name)));
    }
}

fn set_lit(id: &str, lit: bool) {
    if let Some(element) = dom::document().get_element_by_id(id) {
        let _ = element.class_list().toggle_with_force("lit", lit);
    }
}

fn set_cover(id: &str, src: &str) {
    if let Some(image) = dom::document()
        .get_element_by_id(id)
        .and_then(|e| e.dyn_into::<HtmlImageElement>().ok())
        && image.get_attribute("src").unwrap_or_default() != src
    {
        let _ = image.class_list().remove_1("failed");
        image.set_src(src);
    }
}

/// The player bar and the full player as the playing song and the player's modes are.
pub fn show_playing() {
    if dom::document().get_element_by_id("player-bar").is_none() {
        return;
    }
    let queue = player::queue();
    let song = queue.current().cloned();
    let playing = player::playing();
    let text = |key: &str| song.as_ref().and_then(|s| s[key].as_str()).unwrap_or("").to_string();
    set_text("pb-title", &text("title"));
    set_text("pb-artist", &text("artist"));
    let cover = match (app::session(), song.as_ref().and_then(|s| s["coverArt"].as_str())) {
        (Some(session), Some(id)) => api::cover(&session, id, 300),
        _ => String::new(),
    };
    set_cover("pb-cover", &cover);
    set_icon("pb-play", if playing { "pause" } else { "play" });
    set_lit("pb-shuffle", queue.shuffle);
    let repeat = queue.repeat.unwrap_or(player::Repeat::Off);
    set_lit("pb-repeat", repeat != player::Repeat::Off);
    set_icon(
        "pb-repeat",
        if repeat == player::Repeat::One {
            "repeat-one"
        } else {
            "repeat"
        },
    );
    let _ = by_id("player-bar")
        .class_list()
        .toggle_with_force("empty", song.is_none());
    now_playing::show(song.as_ref(), playing, &cover);
    if let Some(title) = song.as_ref().and_then(|s| s["title"].as_str()) {
        dom::document().set_title(&format!("{title} — {}", text("artist")));
    }
    show_time();
}

/// The seek bars and times as the song's position is.
pub fn show_time() {
    let (at, length) = player::position();
    let length = if length.is_finite() { length } else { 0.0 };
    set_text("pb-elapsed", &dom::clock(at));
    set_text("pb-total", &dom::clock(length));
    if let Some(seek) = dom::document()
        .get_element_by_id("pb-seek")
        .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
        && dom::document().active_element().is_none_or(|a| a.id() != "pb-seek")
    {
        let fraction = if length > 0.0 { at / length } else { 0.0 };
        seek.set_value(&format!("{}", (fraction * 1000.0) as u32));
    }
    now_playing::time(at, length);
}

pub fn show_queue() {
    now_playing::queue();
}

/// The full player, up over the window or back down.
pub fn open_player(open: bool) {
    let _ = by_id("window").class_list().toggle_with_force("player-open", open);
}

/// Opens the full player on its lyrics or its queue.
pub fn pane(name: &str) {
    open_player(true);
    now_playing::pane(name);
}

/// Shows a song, album or artist as starred, wherever it is listed.
pub fn starred(id: &str, on: bool) {
    let selector = format!("[data-star=\"{id}\"]");
    if let Ok(found) = dom::document().query_selector_all(&selector) {
        for i in 0..found.length() {
            if let Some(element) = found.item(i).and_then(|n| n.dyn_into::<web_sys::Element>().ok()) {
                let verb = if on { "unstar" } else { "star" };
                let _ = element.set_attribute("data-arg", &format!("{verb}:{id}"));
                element.set_inner_html(&format!(
                    "<span class=\"icon\">{}</span>",
                    crate::icons::svg(if on { "heart" } else { "heart-outline" })
                ));
                let _ = element.class_list().toggle_with_force("lit", on);
            }
        }
    }
}
