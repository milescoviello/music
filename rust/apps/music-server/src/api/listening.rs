use chrono::Utc;
use serde_json::{Value, json};

use super::Kind::{Integer, Number, Text};
use super::{Answer, Call, Endpoint, answer, defaulting, optional, reading};
use crate::listening::{About, about, period, plain, stats};
use crate::reply::Refused;
use crate::times::ZONE;

pub fn endpoints() -> Vec<Endpoint> {
    let totals = "Totals and top artists, albums and songs: period=today|yesterday|week|month|year|last-year|all, \
                  or start/end";
    vec![
        reading("/history", history, "Plays, newest first, from every device and import").with([
            defaulting("since", Number, "0"),
            optional("until", Number),
            defaulting("limit", Integer, "100"),
            optional("artist", Text),
        ]),
        reading("/stats", totals_of, totals).with([
            defaulting("period", Text, "week"),
            optional("start", Text),
            optional("end", Text),
            defaulting("top", Integer, "10"),
        ]),
        reading(
            "/stats/about",
            about_one,
            "One artist, album or song across the whole history",
        )
        .with([
            optional("artist", Text),
            optional("album", Text),
            optional("song", Text),
        ]),
    ]
}

fn history(call: &Call) -> Answer {
    let plays = call.api.listening.plays()?;
    let since: f64 = call.number("since").unwrap_or(0.0);
    let until: f64 = call.number("until").unwrap_or(f64::INFINITY);
    let artist = call.given("artist").map(plain);
    let chosen: Vec<_> = plays
        .iter()
        .filter(|play| play.at > since && play.at < until)
        .filter(|play| artist.as_ref().is_none_or(|artist| plain(&play.artist) == *artist))
        .collect();
    let newest = chosen.iter().rev().take(call.count("limit", 5000));
    let items: Vec<Value> = newest.map(|play| play.json()).collect();
    answer(json!({"items": items, "total": chosen.len()}))
}

fn totals_of(call: &Call) -> Answer {
    let now = Utc::now().with_timezone(&ZONE);
    let span = period(call.text("period"), call.given("start"), call.given("end"), now)?;
    let plays = call.api.listening.plays()?;
    let aliases = &call.api.service.aliases;
    let mut stats = stats(aliases, &plays, span.from, span.to, call.count("top", 100));
    stats["period"] = json!(span.label);
    answer(stats)
}

fn about_one(call: &Call) -> Answer {
    let wanted = call
        .given("artist")
        .map(About::Artist)
        .or_else(|| call.given("album").map(About::Album))
        .or_else(|| call.given("song").map(About::Song))
        .ok_or_else(|| Refused::new(400, "name an artist, album or song"))?;
    let plays = call.api.listening.plays()?;
    answer(about(&call.api.service.aliases, &plays, &wanted)?)
}
