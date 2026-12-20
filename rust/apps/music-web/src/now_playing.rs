//! The full player, as the desktop's (`music-linux/src/now_playing.rs`): the cover large, the
//! song's lines, the seek bar and the transport, and beside them the lyrics, following the song,
//! or the queue. Its backdrop is the cover's colours as pools of light, the accent the cover's
//! brightest colour, as the desktop paints its window.

use std::cell::RefCell;

use serde_json::Value;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlImageElement};

use crate::dom::{self, El, by_id, div, el, icon};
use crate::{api, app, colours, player, signal, spectrum};

/// The lyrics of the song showing: its id, and each line with its start in seconds when timed.
#[derive(Default)]
struct Lyrics {
    song: String,
    lines: Vec<(Option<f64>, String)>,
    shown: Option<usize>,
}

thread_local! {
    static LYRICS: RefCell<Lyrics> = RefCell::new(Lyrics::default());
    static PANE: RefCell<String> = RefCell::new("lyrics".into());
}

fn transport() -> El {
    let button = |name: &str, action: &str, label: &str| {
        el("button")
            .class("icon-button")
            .attr("aria-label", label)
            .attr("title", label)
            .act(action, "")
            .child(icon(name))
    };
    div("np-transport").children([
        button("shuffle", "shuffle-mode", "Shuffle").attr("id", "np-shuffle"),
        button("previous", "previous", "Previous"),
        el("button")
            .class("play-button large")
            .attr("id", "np-play")
            .attr("aria-label", "Play")
            .act("toggle", "")
            .child(icon("play")),
        button("next", "next", "Next"),
        button("repeat", "repeat-mode", "Repeat").attr("id", "np-repeat"),
    ])
}

/// The full player, hidden until it is opened.
pub fn overlay() -> El {
    let tab = |name: &str, label: &str| {
        el("button")
            .class("pane-tab")
            .attr("data-pane", name)
            .act("pane", name)
            .text(label)
    };
    let cover = el("img")
        .class("artwork large-cover")
        .attr("id", "np-cover")
        .attr("alt", "")
        .attr("crossorigin", "anonymous");
    paint_on_load(&cover);
    div("player").attr("id", "player").children([
        div("player-top").children([
            el("button")
                .class("icon-button")
                .attr("aria-label", "Close")
                .act("close-player", "")
                .child(icon("down")),
            div("pane-tabs").children([tab("lyrics", "Lyrics"), tab("queue", "Queue")]),
        ]),
        div("player-body").children([
            div("player-main").children([
                cover,
                div("np-lines").children([
                    div("np-artist dim").attr("id", "np-artist"),
                    div("np-title").attr("id", "np-title"),
                    div("np-album dim").attr("id", "np-album"),
                    div("np-codec").children([
                        el("button")
                            .class("signal-light")
                            .attr("id", "np-signal")
                            .attr("aria-label", "Signal path")
                            .act("signal", ""),
                        el("span").class("dim").attr("id", "np-format"),
                    ]),
                    div("signal-panel").attr("id", "np-signal-path"),
                ]),
                div("np-seek").children([
                    el("span").class("numeric dim").attr("id", "np-elapsed").text("0:00"),
                    el("input")
                        .class("seek-bar")
                        .attr("id", "np-seek")
                        .attr("type", "range")
                        .attr("min", "0")
                        .attr("max", "1000")
                        .attr("value", "0")
                        .attr("data-input", "seek"),
                    el("span").class("numeric dim").attr("id", "np-total").text("0:00"),
                ]),
                transport(),
            ]),
            div("player-pane").attr("id", "np-pane"),
        ]),
    ])
}

/// The light's colour and the format beside it, and the steps when the panel is open.
fn show_signal(song: Option<&Value>) {
    let (converted, volume) = player::signal_inputs();
    let id = song.and_then(|s| s["id"].as_str());
    if let Some(id) = id {
        spectrum::ask(id, refresh_signal);
    }
    let inputs = signal::Inputs {
        converted,
        volume,
        output_rate: spectrum::output_rate(),
        reach: id.and_then(spectrum::known),
    };
    let path = signal::path(song, inputs);
    let document = dom::document();
    if let Some(light) = document.get_element_by_id("np-signal") {
        let classes = light.class_list();
        let _ = classes.toggle_with_force("lossless", path.verdict == signal::Verdict::Lossless);
        let _ = classes.toggle_with_force("lossy-source", path.verdict == signal::Verdict::LossySource);
        let _ = classes.toggle_with_force("lossy", path.verdict == signal::Verdict::Lossy);
        let _ = light.set_attribute("title", &path.summary);
    }
    set("np-format", path.steps.first().map(|s| s.detail.as_str()).unwrap_or(""));
    let Some(panel) = document.get_element_by_id("np-signal-path") else {
        return;
    };
    if !panel.class_list().contains("open") {
        return;
    }
    let verdict = match path.verdict {
        signal::Verdict::Lossless => "signal-summary lossless",
        signal::Verdict::LossySource => "signal-summary lossy-source",
        signal::Verdict::Lossy => "signal-summary lossy",
        signal::Verdict::NotPlaying => "signal-summary",
    };
    let steps = path.steps.iter().map(|step| {
        div(match step.effect {
            signal::Effect::Keeps => "signal-step",
            signal::Effect::Changes => "signal-step changes",
            signal::Effect::Lossy => "signal-step loses",
        })
        .children([div("signal-step-title").text(step.title), div("dim").text(&step.detail)])
    });
    dom::replace(
        &panel,
        [
            div("signal-heading").text("Signal path"),
            div(verdict).text(&path.summary),
        ]
        .into_iter()
        .chain(steps),
    );
}

/// Opens or closes the signal path's panel under the codec line.
pub fn toggle_signal() {
    let Some(panel) = dom::document().get_element_by_id("np-signal-path") else {
        return;
    };
    let _ = panel.class_list().toggle("open");
    refresh_signal();
}

fn refresh_signal() {
    let song = player::queue().current().cloned();
    show_signal(song.as_ref());
}

fn set(id: &str, text: &str) {
    if let Some(element) = dom::document().get_element_by_id(id) {
        element.set_text_content(Some(text));
    }
}

/// The full player as the playing song is.
pub fn show(song: Option<&Value>, playing: bool, cover: &str) {
    let text = |key: &str| song.and_then(|s| s[key].as_str()).unwrap_or("").to_string();
    set("np-title", &text("title"));
    set("np-artist", &text("artist"));
    set("np-album", &text("album"));
    show_signal(song);
    if let Some(image) = dom::document()
        .get_element_by_id("np-cover")
        .and_then(|e| e.dyn_into::<HtmlImageElement>().ok())
        && image.get_attribute("src").unwrap_or_default() != cover
    {
        let _ = image.class_list().remove_1("failed");
        image.set_src(cover);
    }
    if let Some(play) = dom::document().get_element_by_id("np-play") {
        play.set_inner_html(&format!(
            "<span class=\"icon\">{}</span>",
            crate::icons::svg(if playing { "pause" } else { "play" })
        ));
    }
    let queue = player::queue();
    let lit = |id: &str, on: bool| {
        if let Some(element) = dom::document().get_element_by_id(id) {
            let _ = element.class_list().toggle_with_force("lit", on);
        }
    };
    lit("np-shuffle", queue.shuffle);
    lit("np-repeat", queue.repeat.is_some_and(|r| r != player::Repeat::Off));
    let id = text("id");
    let fresh = LYRICS.with(|l| l.borrow().song != id);
    if fresh {
        LYRICS.with(|l| {
            *l.borrow_mut() = Lyrics {
                song: id.clone(),
                ..Lyrics::default()
            }
        });
        fetch_lyrics(id);
    }
}

fn fetch_lyrics(id: String) {
    let Some(session) = app::session() else { return };
    if id.is_empty() {
        draw_pane();
        return;
    }
    spawn_local(async move {
        let answer = api::call(&session, "getLyricsBySongId", &[("id", &id)]).await;
        let lines = answer
            .ok()
            .map(|a| api::list(&a["lyricsList"], "structuredLyrics"))
            .and_then(|all| {
                // The timed lyrics when there are, else the first.
                all.iter().find(|l| l["synced"] == true).or(all.first()).cloned()
            })
            .map(|lyrics| {
                api::list(&lyrics, "line")
                    .iter()
                    .map(|line| {
                        (
                            line["start"].as_f64().map(|ms| ms / 1000.0),
                            line["value"].as_str().unwrap_or("").to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let still = LYRICS.with(|l| {
            let mut lyrics = l.borrow_mut();
            let still = lyrics.song == id;
            if still {
                lyrics.lines = lines;
            }
            still
        });
        if still {
            draw_pane();
        }
    });
}

/// The line playing at this time: the last that started.
pub fn line_at(lines: &[(Option<f64>, String)], at: f64) -> Option<usize> {
    lines.iter().rposition(|(start, _)| start.is_some_and(|s| s <= at))
}

/// The seek bar and times, and the lyrics' line, as the position is.
pub fn time(at: f64, length: f64) {
    set("np-elapsed", &dom::clock(at));
    set("np-total", &dom::clock(length));
    if let Some(seek) = dom::document()
        .get_element_by_id("np-seek")
        .and_then(|e| e.dyn_into::<web_sys::HtmlInputElement>().ok())
        && dom::document().active_element().is_none_or(|a| a.id() != "np-seek")
    {
        seek.set_value(&format!(
            "{}",
            if length > 0.0 { (at / length * 1000.0) as u32 } else { 0 }
        ));
    }
    let moved = LYRICS.with(|l| {
        let mut lyrics = l.borrow_mut();
        let now = line_at(&lyrics.lines, at);
        let moved = now != lyrics.shown;
        lyrics.shown = now;
        moved.then_some(now)
    });
    if let Some(now) = moved {
        highlight(now);
    }
}

fn highlight(line: Option<usize>) {
    let Ok(rows) = dom::document().query_selector_all("#np-pane .lyric") else {
        return;
    };
    for i in 0..rows.length() {
        if let Some(row) = rows.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok()) {
            let on = Some(i as usize) == line;
            let _ = row.class_list().toggle_with_force("current", on);
            if on {
                row.scroll_into_view_with_bool(false);
            }
        }
    }
}

/// Shows the lyrics or the queue beside the player.
pub fn pane(name: &str) {
    PANE.with(|p| *p.borrow_mut() = name.to_string());
    draw_pane();
}

pub fn queue() {
    if PANE.with(|p| p.borrow().as_str() == "queue") {
        draw_pane();
    }
}

fn draw_pane() {
    let Some(target) = dom::document().get_element_by_id("np-pane") else {
        return;
    };
    let name = PANE.with(|p| p.borrow().clone());
    if let Ok(tabs) = dom::document().query_selector_all(".pane-tab") {
        for i in 0..tabs.length() {
            if let Some(tab) = tabs.item(i).and_then(|n| n.dyn_into::<web_sys::Element>().ok()) {
                let _ = tab
                    .class_list()
                    .toggle_with_force("selected", tab.get_attribute("data-pane").as_deref() == Some(&name));
            }
        }
    }
    if name == "queue" {
        let queue = player::queue();
        let rows = queue.songs.iter().enumerate().map(|(i, song)| {
            let text = |key: &str| song[key].as_str().unwrap_or("").to_string();
            div(if i == queue.index {
                "queue-row current"
            } else {
                "queue-row"
            })
            .act("queue-jump", &i.to_string())
            .children([
                div("title").text(&text("title")),
                div("song-meta").text(&text("artist")),
            ])
        });
        dom::replace(&target, [div("pane-heading").text("Up Next")].into_iter().chain(rows));
        return;
    }
    let lines = LYRICS.with(|l| l.borrow().lines.clone());
    if lines.is_empty() {
        dom::replace(&target, [div("pane-empty dim").text("No lyrics for this song.")]);
        return;
    }
    let timed = lines.iter().any(|(start, _)| start.is_some());
    dom::replace(
        &target,
        lines.iter().map(|(_, text)| {
            div(if timed { "lyric timed" } else { "lyric" }).text(if text.is_empty() { "♪" } else { text })
        }),
    );
    let shown = LYRICS.with(|l| l.borrow().shown);
    highlight(shown);
}

/// The window painted from the cover each time one has loaded: three colours for the backdrop's
/// pools of light, and the brightest as the accent. Set once, on the full player's cover.
fn paint_on_load(cover: &El) {
    let Some(image) = cover.0.dyn_ref::<HtmlImageElement>() else {
        return;
    };
    let target = image.clone();
    let callback = Closure::<dyn FnMut()>::new(move || paint(&target));
    image.set_onload(Some(callback.as_ref().unchecked_ref()));
    callback.forget();
}

fn paint(image: &HtmlImageElement) {
    let Some(canvas) = dom::document()
        .create_element("canvas")
        .ok()
        .and_then(|c| c.dyn_into::<web_sys::HtmlCanvasElement>().ok())
    else {
        return;
    };
    canvas.set_width(8);
    canvas.set_height(8);
    let Some(context) = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
    else {
        return;
    };
    if context
        .draw_image_with_html_image_element_and_dw_and_dh(image, 0.0, 0.0, 8.0, 8.0)
        .is_err()
    {
        return;
    }
    let Ok(data) = context.get_image_data(0.0, 0.0, 8.0, 8.0) else {
        return;
    };
    let pixels = data.data();
    // The cover as sixteen colours, each the mean of a 2 by 2 block, from the top left.
    let blocks: Vec<colours::Rgb> = (0..16)
        .map(|block| {
            let (bx, by) = (block % 4 * 2, block / 4 * 2);
            let mut sum = (0.0, 0.0, 0.0);
            for (x, y) in [(bx, by), (bx + 1, by), (bx, by + 1), (bx + 1, by + 1)] {
                let i = (y * 8 + x) * 4;
                sum = (
                    sum.0 + pixels[i] as f64,
                    sum.1 + pixels[i + 1] as f64,
                    sum.2 + pixels[i + 2] as f64,
                );
            }
            (sum.0 / 4.0, sum.1 / 4.0, sum.2 / 4.0)
        })
        .collect();
    let pools = colours::pick(&blocks);
    let mut style: Vec<String> = pools
        .iter()
        .enumerate()
        .map(|(i, c)| format!("--pool-{}: {}", i + 1, colours::css(*c)))
        .collect();
    if let Some((text, fill)) = colours::accent(&pools) {
        style.push(format!("--accent-color: {}", colours::css(text)));
        style.push(format!("--accent-bg-color: {}", colours::css(fill)));
    }
    let _ = by_id("window").set_attribute("style", &style.join("; "));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_playing_is_the_last_that_started() {
        let lines = vec![
            (Some(1.0), "A".to_string()),
            (Some(5.0), "B".into()),
            (Some(9.0), "C".into()),
        ];
        assert_eq!(line_at(&lines, 0.5), None);
        assert_eq!(line_at(&lines, 5.0), Some(1));
        assert_eq!(line_at(&lines, 20.0), Some(2));
        assert_eq!(line_at(&[(None, "untimed".into())], 3.0), None);
    }
}
