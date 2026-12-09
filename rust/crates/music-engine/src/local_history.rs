//! Stats, Charts, one artist, album or song in the play log, one day, every play and
//! Wrapped, for the terminal: worked out from the play history with the same calls as the
//! window's pages. (Swift: `LocalHistoryPages`.)

use std::sync::Arc;

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use serde_json::{Value, json};

use crate::app::App;
use crate::charts::{self, ChartMeasure, ChartPeriod, ChartRow, ChartSpan, Hemisphere};
use crate::history::Play;
use crate::insights::{self, ListeningSubject, SubjectKind};
use crate::local::{Route, action, action_asked, done, failed};

const SPANS: [ChartSpan; 6] = [
    ChartSpan::Week,
    ChartSpan::Month,
    ChartSpan::Season,
    ChartSpan::Year,
    ChartSpan::Decade,
    ChartSpan::All,
];

fn page(route: &str, title: &str) -> Value {
    json!({ "route": route, "title": title, "actions": [], "sections": [] })
}

/// "1,234": a count as Foundation's `formatted()` writes it.
fn grouped(n: usize) -> String {
    crate::recap::grouped(n)
}

pub fn plays(count: usize) -> String {
    if count == 1 {
        "1 play".into()
    } else {
        format!("{} plays", grouped(count))
    }
}

pub fn percent(share: f64) -> String {
    if share > 0.0 && share < 0.01 {
        "<1%".into()
    } else {
        format!("{}%", (share * 100.0).round() as i64)
    }
}

fn local(unix: f64) -> chrono::DateTime<Local> {
    Local.timestamp_opt(unix as i64, 0).single().unwrap_or_else(Local::now)
}

/// "3 days ago", "in 0 seconds": Foundation's `RelativeDateTimeFormatter`, the largest
/// whole unit.
pub fn relative(seconds_ago: f64) -> String {
    let ago = seconds_ago.round() as i64;
    let units: [(i64, &str); 7] = [
        (365 * 86_400, "year"),
        (30 * 86_400, "month"),
        (7 * 86_400, "week"),
        (86_400, "day"),
        (3_600, "hour"),
        (60, "minute"),
        (1, "second"),
    ];
    if ago <= 0 {
        return "in 0 seconds".into();
    }
    for (size, name) in units {
        if ago >= size {
            let count = ago / size;
            return format!("{count} {name}{} ago", if count == 1 { "" } else { "s" });
        }
    }
    "in 0 seconds".into()
}

/// "7 Dec 2026", as the Swift app's abbreviated dates read here.
fn day_text(date: NaiveDate) -> String {
    date.format("%-d %b %Y").to_string()
}

fn month_short(date: NaiveDate) -> String {
    date.format("%b %y").to_string()
}

pub fn day_route(date: NaiveDate) -> String {
    Route::of(&["day", &date.format("%Y-%m-%d").to_string()], &[]).text()
}

fn kind_raw(kind: SubjectKind) -> &'static str {
    match kind {
        SubjectKind::Artist => "artist",
        SubjectKind::Album => "album",
        SubjectKind::Song => "song",
    }
}

/// One subject's route: "listening?kind=artist&title=...&artistID=...".
pub fn subject_route(subject: &ListeningSubject) -> String {
    let mut query: Vec<(&str, &str)> = vec![("kind", kind_raw(subject.kind)), ("title", &subject.title)];
    if let Some(v) = &subject.artist {
        query.push(("artist", v));
    }
    if let Some(v) = &subject.song_id {
        query.push(("songID", v));
    }
    if let Some(v) = &subject.album_id {
        query.push(("albumID", v));
    }
    if let Some(v) = &subject.artist_id {
        query.push(("artistID", v));
    }
    if let Some(v) = &subject.cover_art {
        query.push(("art", v));
    }
    Route::of(&["listening"], &query).text()
}

fn subject_of(row: &ChartRow, kind: SubjectKind, artist: Option<&str>) -> ListeningSubject {
    match kind {
        SubjectKind::Artist => ListeningSubject::artist(&row.title, row.artist_id.as_deref(), row.cover_art.as_deref()),
        SubjectKind::Album => ListeningSubject::album(
            &row.title,
            row.subtitle.as_deref(),
            row.album_id.as_deref(),
            row.artist_id.as_deref(),
            row.cover_art.as_deref(),
        ),
        SubjectKind::Song => ListeningSubject::song(
            &row.title,
            artist.or(row.subtitle.as_deref()).unwrap_or(""),
            row.song_id.as_deref(),
            row.album_id.as_deref(),
            row.artist_id.as_deref(),
            row.cover_art.as_deref(),
        ),
    }
}

fn chart_row(row: &ChartRow, rank: usize, kind: SubjectKind, artist: Option<&str>, detail: Option<String>) -> Value {
    json!({ "title": format!("{rank}  {}", row.title), "subtitle": row.subtitle, "detail": detail.unwrap_or_else(|| plays(row.plays)),
            "art": row.cover_art, "open": subject_route(&subject_of(row, kind, artist)) })
}

fn bars(values: &[usize], labels: &[String]) -> Vec<Value> {
    let most = values.iter().copied().max().unwrap_or(1).max(1) as f64;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| json!({ "title": labels.get(i).cloned().unwrap_or_default(), "detail": v.to_string(), "value": *v as f64 / most }))
        .collect()
}

async fn loaded(app: &Arc<App>) -> Vec<Play> {
    let history = app.history.clone();
    tokio::task::spawn_blocking(move || {
        history.wait_loaded();
        history.plays().clone()
    })
    .await
    .unwrap_or_default()
}

pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    let route = Route::new(route_text);
    match route.head() {
        "stats" => Some(stats(app).await),
        "charts" => Some(chart_page(app, &route).await),
        "listening" => Some(listening(app, &route).await),
        "day" => Some(day(app, &route).await),
        "recap" => {
            let year = route
                .part(1)
                .and_then(|y| y.parse().ok())
                .unwrap_or_else(|| Local::now().year());
            Some(recap(app, year).await)
        }
        "history" => Some(history(app, route.query("limit").and_then(|l| l.parse().ok()).unwrap_or(100)).await),
        _ => None,
    }
}

async fn stats(app: &Arc<App>) -> Value {
    let all = loaded(app).await;
    let mut p = page("stats", "Stats");
    let year = Local::now().year();
    let mut wrapped = vec![json!({ "title": format!("Your {year} in Music"),
        "subtitle": "Your year so far: top songs, artists and albums, and how you listened.", "open": format!("recap/{year}") })];
    for past in crate::recap::years(&insights::years(&all), year) {
        if past.year != year {
            wrapped.push(json!({ "title": format!("Your {} in Music", past.year), "subtitle": plays(past.plays), "open": format!("recap/{}", past.year) }));
        }
    }
    let mut sections = vec![json!({ "title": "Wrapped", "rows": wrapped })];

    let skips: Vec<crate::skip::Skip> = app.skips.lock().unwrap().skips().to_vec();
    let seconds: i64 = all.iter().map(|p| p.duration).sum();
    let mut numbers = vec![
        json!({ "title": "Plays", "detail": grouped(all.len()) }),
        json!({ "title": "Listened", "detail": charts::listened(seconds) }),
        json!({ "title": "Day streak", "detail": app.history.streak().to_string() }),
        json!({ "title": "Skipped", "detail": skips.len().to_string() }),
    ];
    let totals = insights::Numbers::of(&all);
    if totals.plays > 0 {
        numbers.push(json!({ "title": "Days with music", "subtitle": format!("{} of {}", totals.days_listened, totals.days), "detail": percent(totals.listened_share()) }));
        numbers.push(json!({ "title": "A day on average", "detail": format!("{} min", totals.minutes_per_day()) }));
        numbers.push(json!({ "title": "Longest streak", "detail": format!("{} days", totals.longest_streak) }));
        if let Some((date, s)) = totals.biggest_day {
            numbers.push(json!({ "title": "Your biggest day", "subtitle": day_text(date), "detail": format!("{} h {} min", s / 3600, s % 3600 / 60), "open": day_route(date) }));
        }
        if let Some(weekday) = totals.favourite_weekday {
            let names = [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ];
            numbers.push(json!({ "title": "Your day of the week", "subtitle": format!("{} of plays", percent(totals.weekday_share)),
                                 "detail": names[(weekday.clamp(1, 7) - 1) as usize] }));
        }
        numbers.push(json!({ "title": "After 10 PM", "detail": percent(totals.night_share) }));
        numbers.push(json!({ "title": "Different songs", "subtitle": format!("{} artists, {} albums", totals.artists, totals.albums), "detail": totals.songs.to_string() }));
        if let Some(top) = &totals.top_artist {
            numbers.push(
                json!({ "title": "Your top artist", "subtitle": top, "detail": percent(totals.top_artist_share) }),
            );
        }
        numbers.push(json!({ "title": "From your top 10 artists", "detail": percent(totals.top_ten_share) }));
        numbers.push(json!({ "title": "On repeat", "subtitle": "songs played 10 or more times", "detail": percent(totals.repeat_share) }));
    }
    let since = all
        .first()
        .map(|p| format!(" since {}", local(p.unix()).format("%B %Y")))
        .unwrap_or_default();
    sections.push(json!({ "title": "Your Listening, All Time", "style": "facts", "rows": numbers,
        "footer": if all.is_empty() { "Nothing yet.".to_string() } else { format!("Every play your server has logged{since}, from any player, with what this app recorded here and on your other devices.") } }));

    let on_repeat = insights::on_repeat(&all, 14, 2, 10);
    if !on_repeat.is_empty() {
        sections.push(json!({ "title": "On Repeat", "rows": on_repeat.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Song, None, None)).collect::<Vec<_>>(),
                              "footer": "What you've played most in the last two weeks." }));
    }
    let (rising, cooling) = insights::movers(&all, 30, 5, 5);
    if !rising.is_empty() {
        sections.push(json!({ "title": "On the Rise", "rows": rising.iter().map(|m| json!({
            "title": m.artist.title, "subtitle": format!("{} plays, up from {}", m.recent, m.before), "detail": format!("+{}", m.change()),
            "art": m.artist.cover_art, "open": subject_route(&subject_of(&m.artist, SubjectKind::Artist, None)),
        })).collect::<Vec<_>>(), "footer": "Played more in the last 30 days than in the 30 before." }));
    }
    if !cooling.is_empty() {
        sections.push(json!({ "title": "Cooling Off", "rows": cooling.iter().map(|m| json!({
            "title": m.artist.title, "subtitle": format!("{} plays, down from {}", m.recent, m.before), "detail": format!("\u{2212}{}", -m.change()),
            "art": m.artist.cover_art, "open": subject_route(&subject_of(&m.artist, SubjectKind::Artist, None)),
        })).collect::<Vec<_>>(), "footer": "Played less in the last 30 days than in the 30 before." }));
    }
    let (found, _) = insights::new_artists(&all, 30, 15);
    if !found.is_empty() {
        sections.push(json!({ "title": "New to You", "rows": found.iter().map(|d| json!({
            "title": d.artist, "subtitle": format!("First: {}", d.first_song), "detail": plays(d.plays), "art": d.cover_art,
            "open": subject_route(&ListeningSubject::artist(&d.artist, d.artist_id.as_deref(), d.cover_art.as_deref())),
        })).collect::<Vec<_>>(), "footer": "The artists you played for the first time in the last 30 days." }));
    }
    sections.push(json!({ "title": "Charts", "rows": SPANS.iter().map(|s| json!({
        "title": s.title(), "open": Route::of(&["charts"], &[("span", s.raw())]).text(),
    })).collect::<Vec<_>>() }));
    let genres = {
        let mut counts: std::collections::HashMap<String, usize> = Default::default();
        for p in all.iter().filter(|p| p.genre.as_deref().is_some_and(|g| !g.is_empty())) {
            *counts.entry(p.genre.clone().unwrap()).or_insert(0) += 1;
        }
        let mut v: Vec<(String, usize)> = counts.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(6);
        v
    };
    if !genres.is_empty() {
        sections.push(json!({ "title": "Top Genres", "rows": genres.iter().enumerate().map(|(i, (name, count))| json!({
            "title": format!("{}  {name}", i + 1), "detail": count.to_string(), "open": Route::of(&["genre", name], &[]).text(),
        })).collect::<Vec<_>>() }));
    }
    let mut by_hour = [0usize; 24];
    for p in &all {
        by_hour[chrono::Timelike::hour(&p.local()) as usize] += 1;
    }
    let hour_labels: Vec<String> = (0..24)
        .map(|h| {
            if h == 0 {
                "12a".into()
            } else if h < 12 {
                format!("{h}a")
            } else if h == 12 {
                "12p".into()
            } else {
                format!("{}p", h - 12)
            }
        })
        .collect();
    sections.push(json!({ "title": "When You Listen: Hour", "style": "bars", "rows": bars(&by_hour, &hour_labels) }));
    let weekday_labels: Vec<String> = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    sections.push(json!({ "title": "When You Listen: Day", "style": "bars", "rows": bars(&insights::by_weekday(&all), &weekday_labels) }));
    let months = insights::months(&all);
    let months: Vec<&insights::MonthPlays> = months
        .iter()
        .rev()
        .take(24)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    sections.push(json!({ "title": "When You Listen: Month", "style": "bars",
        "rows": bars(&months.iter().map(|m| m.plays).collect::<Vec<_>>(), &months.iter().map(|m| month_short(m.month)).collect::<Vec<_>>()) }));
    let identities: Vec<(String, String)> = all.iter().map(|p| (p.title.clone(), p.artist.clone())).collect();
    let skipped = crate::skip::stats::most_skipped(&skips, &identities, 10);
    if !skipped.is_empty() {
        sections.push(json!({ "title": "Most Skipped", "rows": skipped.iter().enumerate().map(|(i, s)| json!({
            "title": format!("{}  {}", i + 1, s.title), "subtitle": s.artist, "detail": format!("{} skipped · {} plays", s.skips, s.plays),
        })).collect::<Vec<_>>(), "footer": "Skipped by hand early in a song, from every device that shares the log." }));
    }
    sections.push(json!({ "title": "Your Scores", "rows": [
        { "title": "Your Scores", "subtitle": "Counts, spread, the top by picks", "open": "scores" },
        { "title": "Rank Songs", "subtitle": "Two songs side by side: pick the better one", "open": "rank" },
    ]}));
    let scope = app.library_scope();
    app.library_index.ensure_loaded(app, &scope).await;
    let albums = app.library_index.albums();
    if !albums.is_empty() {
        let (decades, _) = insights::decades(&all, &albums);
        if !decades.is_empty() {
            let most = decades.iter().map(|d| d.plays).max().unwrap_or(1).max(1) as f64;
            sections.push(json!({ "title": "By Release Decade", "style": "bars", "rows": decades.iter().map(|d| json!({
                "title": d.title(), "detail": plays(d.plays), "open": Route::of(&["albums"], &[("decade", &d.start.to_string())]).text(),
                "value": d.plays as f64 / most,
            })).collect::<Vec<_>>() }));
        }
        let explored = insights::explored(&all, &albums, 10, 20);
        let share = |heard: f64, of: f64| percent(heard / of.max(1.0));
        sections.push(json!({ "title": "Library Explored", "style": "facts", "rows": [
            { "title": "Songs", "subtitle": format!("{} of {}", grouped(explored.songs_heard.max(0) as usize), grouped(explored.songs.max(0) as usize)), "detail": share(explored.songs_heard as f64, explored.songs as f64) },
            { "title": "Albums", "subtitle": format!("{} of {}", grouped(explored.albums_heard), grouped(explored.albums)), "detail": share(explored.albums_heard as f64, explored.albums as f64) },
            { "title": "Artists", "subtitle": format!("{} of {}", grouped(explored.artists_heard), grouped(explored.artists)), "detail": share(explored.artists_heard as f64, explored.artists as f64) },
        ]}));
    }
    sections.push(json!({ "title": "Your Data", "rows": [{ "title": "Every Play", "subtitle": "The newest first", "open": "history" }],
        "footer": "Every play, one row each.",
        "actions": [action_asked("Export History…", "exportHistory", json!({ "text": "~/listening-history.csv" }), "path", "Save the history as CSV to")] }));
    p["sections"] = json!(sections);
    p
}

fn hemisphere(app: &App) -> Hemisphere {
    if app.settings.string("charts.hemisphere").as_deref() == Some("south") {
        Hemisphere::South
    } else {
        Hemisphere::North
    }
}

fn with(route: &Route, set: &[(&str, Option<String>)]) -> String {
    let mut query = route.query_pairs();
    for (key, value) in set {
        query.retain(|(k, _)| k != key);
        if let Some(value) = value {
            query.push((key.to_string(), value.clone()));
        }
    }
    let parts: Vec<&str> = route.parts().iter().map(String::as_str).collect();
    let pairs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Route::of(&parts, &pairs).text()
}

async fn chart_page(app: &Arc<App>, route: &Route) -> Value {
    let all = loaded(app).await;
    let span = SPANS
        .iter()
        .copied()
        .find(|s| Some(s.raw()) == route.query("span"))
        .unwrap_or(ChartSpan::Month);
    let offset: i32 = route.query("offset").and_then(|o| o.parse().ok()).unwrap_or(0);
    let limit: usize = route.query("limit").and_then(|l| l.parse().ok()).unwrap_or(25);
    let measure = if route.query("by") == Some("minutes") {
        ChartMeasure::Minutes
    } else {
        ChartMeasure::Plays
    };
    let period = ChartPeriod::now(span).offset(offset);
    let tracks = charts::top_tracks(&all, &period, limit, measure);
    let albums = charts::top_albums(&all, &period, limit, measure);
    let artists = charts::top_artists(&all, &period, limit, measure);
    let mut p = page(&route.text(), "Charts");
    p["subtitle"] = json!(period.title(hemisphere(app)));
    let detail = |row: &ChartRow| {
        if measure == ChartMeasure::Minutes {
            charts::listened(row.seconds)
        } else {
            plays(row.plays)
        }
    };
    let mut sections = Vec::new();
    let ids: Vec<String> = tracks.iter().filter_map(|t| t.song_id.clone()).collect();
    if !tracks.is_empty() {
        let mut section = json!({ "title": "Songs", "rows": tracks.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Song, None, Some(detail(r)))).collect::<Vec<_>>() });
        if !ids.is_empty() {
            section["actions"] = json!([action(
                "Play These",
                "playSongIDs",
                json!({ "songs": ids, "source": format!("Charts · {}", period.title(hemisphere(app))) })
            )]);
        }
        sections.push(section);
    }
    if !albums.is_empty() {
        sections.push(json!({ "title": "Albums", "rows": albums.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Album, None, Some(detail(r)))).collect::<Vec<_>>() }));
    }
    if !artists.is_empty() {
        sections.push(json!({ "title": "Artists", "rows": artists.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Artist, None, Some(detail(r)))).collect::<Vec<_>>() }));
    }
    if sections.is_empty() {
        p["empty"] = json!("Nothing played then.");
    }
    p["sections"] = json!(sections);
    let mut actions = vec![action(
        "Earlier",
        "open",
        json!({ "route": with(route, &[("offset", Some((offset - 1).to_string()))]) }),
    )];
    if period.has_next(crate::dates::now_unix()) {
        actions.push(action(
            "Later",
            "open",
            json!({ "route": with(route, &[("offset", Some((offset + 1).to_string()))]) }),
        ));
    }
    for option in SPANS {
        let mut a = action(
            option.title(),
            "open",
            json!({ "route": with(route, &[("span", Some(option.raw().to_string())), ("offset", None)]) }),
        );
        a["checked"] = json!(option == span);
        actions.push(a);
    }
    actions.push(action(
        if measure == ChartMeasure::Plays { "By Minutes" } else { "By Plays" },
        "open",
        json!({ "route": with(route, &[("by", if measure == ChartMeasure::Plays { Some("minutes".into()) } else { None })]) }),
    ));
    for value in charts::LIMITS {
        let mut a = action(
            &format!("Top {value}"),
            "open",
            json!({ "route": with(route, &[("limit", Some(value.to_string()))]) }),
        );
        a["checked"] = json!(value == limit);
        actions.push(a);
    }
    p["actions"] = json!(actions);
    p
}

async fn listening(app: &Arc<App>, route: &Route) -> Value {
    let kind = match route.query("kind") {
        Some("album") => SubjectKind::Album,
        Some("song") => SubjectKind::Song,
        _ => SubjectKind::Artist,
    };
    let q = |k: &str| route.query(k).map(str::to_string);
    let subject = ListeningSubject {
        kind,
        title: q("title").unwrap_or_default(),
        artist: q("artist"),
        song_id: q("songID"),
        album_id: q("albumID"),
        artist_id: q("artistID"),
        cover_art: q("art"),
    };
    let all = loaded(app).await;
    let focus = insights::focus(&subject, &all);
    let mut p = page(&route.text(), &subject.title);
    let subtitle = [Some(kind.title().to_string()), subject.artist.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    p["subtitle"] = json!(subtitle);
    p["art"] = json!(subject.cover_art);
    let mut actions = Vec::new();
    if kind == SubjectKind::Song {
        if let Some(id) = &subject.song_id {
            actions.push(action(
                "Play",
                "playSongIDs",
                json!({ "songs": [id], "source": subject.title }),
            ));
        }
    }
    if let Some(album_id) = subject.album_id.clone().or(focus.album_id.clone()) {
        actions.push(action(
            "Go to Album",
            "open",
            json!({ "route": Route::of(&["album", &album_id], &[]).text() }),
        ));
    }
    if let Some(artist_id) = &subject.artist_id {
        actions.push(action(
            "Go to Artist",
            "open",
            json!({ "route": Route::of(&["artist", artist_id], &[]).text() }),
        ));
    }
    p["actions"] = json!(actions);
    if focus.plays == 0 {
        p["empty"] = json!("Not in your play log yet.");
        return p;
    }
    let mut facts = vec![
        json!({ "title": "Plays", "detail": grouped(focus.plays) }),
        json!({ "title": "Listened", "detail": charts::listened(focus.seconds) }),
    ];
    if let Some(rank) = focus.rank {
        facts.push(
            json!({ "title": "Rank", "detail": format!("#{rank} of {} {}", grouped(focus.of_kind), kind.plural()) }),
        );
    }
    if let Some(first) = focus.first {
        facts.push(json!({ "title": "First heard", "subtitle": if kind == SubjectKind::Song { Value::Null } else { json!(focus.first_song) },
                           "detail": day_text(local(first).date_naive()) }));
    }
    if let Some(last) = focus.last {
        facts.push(json!({ "title": "Last played", "detail": relative(crate::dates::now_unix() - last) }));
    }
    facts.push(json!({ "title": "Days played", "detail": grouped(focus.days) }));
    facts.push(json!({ "title": "Share of your listening", "detail": percent(focus.share) }));
    if let Some((date, count)) = focus.biggest_day {
        facts.push(json!({ "title": "Most in one day", "subtitle": day_text(date), "detail": plays(count), "open": day_route(date) }));
    }
    let mut sections = vec![json!({ "style": "facts", "rows": facts })];
    let most = focus.by_month.iter().map(|m| m.plays).max().unwrap_or(1).max(1) as f64;
    sections.push(
        json!({ "title": "Over Time", "style": "bars", "rows": focus.by_month.iter().map(|m| json!({
        "title": month_short(m.month), "detail": m.plays.to_string(), "value": m.plays as f64 / most,
    })).collect::<Vec<_>>() }),
    );
    if !focus.top_songs.is_empty() {
        let artist = if kind == SubjectKind::Artist {
            Some(subject.title.clone())
        } else {
            subject.artist.clone()
        };
        sections.push(json!({ "title": "Most Played Songs",
            "rows": focus.top_songs.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Song, artist.as_deref(), None)).collect::<Vec<_>>(),
            "actions": [action("Play These", "playSongIDs", json!({ "songs": focus.top_songs.iter().filter_map(|r| r.song_id.clone()).collect::<Vec<_>>(), "source": subject.title }))] }));
    }
    if !focus.top_albums.is_empty() {
        sections.push(json!({ "title": "Most Played Albums",
            "rows": focus.top_albums.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Album, None, None)).collect::<Vec<_>>() }));
    }
    p["sections"] = json!(sections);
    p
}

async fn day(app: &Arc<App>, route: &Route) -> Value {
    let text = route.part(1).unwrap_or("");
    let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") else {
        let mut p = page(&route.text(), "A Day");
        p["empty"] = json!("Which day? day/2026-12-01");
        return p;
    };
    let all = loaded(app).await;
    let day = insights::day(date, &all);
    let title = date.format("%A, %-d %B %Y").to_string();
    let mut p = page(&route.text(), &title);
    let artists: std::collections::HashSet<String> = day
        .plays
        .iter()
        .map(|p| music_core::search::SearchRanking::normalised(&p.artist))
        .collect();
    let mut sections = vec![json!({ "style": "facts", "rows": [
        { "title": "Listened", "detail": charts::listened(day.seconds) },
        { "title": "Plays", "detail": grouped(day.plays.len()) },
        { "title": "Artists", "detail": grouped(artists.len()) },
    ]})];
    if day.plays.is_empty() {
        p["empty"] = json!("No music this day.");
        p["sections"] = json!(sections);
        return p;
    }
    sections.push(json!({ "title": "Top Artists", "rows": day.artists.iter().enumerate().map(|(i, r)| chart_row(r, i + 1, SubjectKind::Artist, None, None)).collect::<Vec<_>>() }));
    let ids: Vec<String> = day
        .plays
        .iter()
        .map(|p| p.song_id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    sections.push(json!({ "title": "Every Play", "rows": day.plays.iter().enumerate().map(|(index, play)| json!({
        "title": play.title, "subtitle": play.artist, "detail": play.local().format("%H:%M").to_string(), "art": play.cover_art,
        "do": action("Play from Here", "playSongIDs", json!({ "songs": ids.iter().skip(index.min(ids.len())).cloned().collect::<Vec<_>>(), "source": title })),
    })).collect::<Vec<_>>(), "footer": "Choose a song to play the day from there." }));
    p["sections"] = json!(sections);
    p
}

async fn history(app: &Arc<App>, limit: usize) -> Value {
    let all = loaded(app).await;
    let shown: Vec<&Play> = all.iter().rev().take(limit).collect();
    let mut p = page("history", "Every Play");
    p["sections"] = json!([{ "rows": shown.iter().map(|play| json!({
        "title": play.title, "subtitle": format!("{} · {}", play.artist, play.album),
        "detail": format!("{}, {}", day_text(play.local().date_naive()), play.local().format("%H:%M")),
        "art": play.cover_art,
        "do": if play.song_id.is_empty() { Value::Null } else { action("Play", "playSongIDs", json!({ "songs": [play.song_id], "source": "History" })) },
    })).collect::<Vec<_>>(), "more": Route::of(&["history"], &[("limit", &(limit * 4).to_string())]).text() }]);
    if shown.is_empty() {
        p["empty"] = json!("Nothing played yet.");
    }
    p
}

async fn recap(app: &Arc<App>, year: i32) -> Value {
    let all = loaded(app).await;
    let scope = app.library_scope();
    app.library_index.ensure_loaded(app, &scope).await;
    let albums = app.library_index.albums();
    let skips: Vec<crate::dates::Date> = app.skips.lock().unwrap().skips().iter().map(|s| s.at).collect();
    let recap = tokio::task::spawn_blocking(move || {
        let years = insights::AlbumYears::new(&albums);
        let release = |p: &Play| years.year_of(p).map(|y| y as i32);
        crate::recap::make(&all, year, 20, &skips, Some(&release))
    })
    .await
    .unwrap_or_else(|_| crate::recap::make(&[], year, 20, &[], None));
    let title = format!("Your {year} in Music");
    let mut p = page(&format!("recap/{year}"), &title);
    if recap.is_empty() {
        p["empty"] = json!("Nothing has been played this year.");
        return p;
    }
    p["subtitle"] = json!(format!(
        "{} minutes · {} plays · {} songs · {} artists",
        grouped(recap.minutes),
        grouped(recap.plays),
        grouped(recap.song_count),
        grouped(recap.artist_count)
    ));
    let mut sections = Vec::new();
    if let Some(first) = &recap.intro_track {
        sections.push(json!({ "title": "Your First Song", "rows": [{ "title": first.name, "subtitle": first.detail, "art": first.cover_art,
            "do": first.song_id.as_ref().map(|id| action("Play", "playSongIDs", json!({ "songs": [id], "source": title }))) }] }));
    }
    let entries = |section_title: &str,
                   list: &[crate::recap::Entry],
                   detail: &dyn Fn(&crate::recap::Entry) -> String|
     -> Option<Value> {
        if list.is_empty() {
            return None;
        }
        let ids: Vec<String> = list.iter().filter_map(|e| e.song_id.clone()).collect();
        let mut section = json!({ "title": section_title, "rows": list.iter().enumerate().map(|(i, e)| json!({
            "title": format!("{}  {}", i + 1, e.name), "subtitle": e.detail, "detail": detail(e), "art": e.cover_art,
            "open": e.album_id.as_ref().map(|id| Route::of(&["album", id], &[]).text()),
            "do": e.song_id.as_ref().map(|id| action("Play", "playSongIDs", json!({ "songs": [id], "source": title }))),
        })).collect::<Vec<_>>() });
        if !ids.is_empty() {
            section["actions"] = json!([action(
                "Play Your Top Songs",
                "playSongIDs",
                json!({ "songs": ids, "source": title })
            )]);
        }
        Some(section)
    };
    let song_detail = |e: &crate::recap::Entry| {
        format!("{} plays", grouped(e.plays))
            + &e.peak_month()
                .map(|m| format!(", most in {}", crate::recap::month_name(m)))
                .unwrap_or_default()
    };
    let minutes_detail = |e: &crate::recap::Entry| format!("{} minutes", grouped(e.minutes));
    let plays_detail = |e: &crate::recap::Entry| format!("{} plays", grouped(e.plays));
    for section in [
        entries("Top Songs", &recap.top_songs, &song_detail),
        entries("Top Artists", &recap.top_artists, &minutes_detail),
        entries("Top Albums", &recap.top_albums, &plays_detail),
        entries("Top Genres", &recap.top_genres, &minutes_detail),
    ]
    .into_iter()
    .flatten()
    {
        sections.push(section);
    }
    let mut facts = Vec::new();
    if let Some((date, minutes)) = recap.biggest_day {
        facts.push(json!({ "title": "Biggest day", "subtitle": day_text(date), "detail": format!("{} minutes", grouped(minutes)), "open": day_route(date) }));
    }
    facts.push(json!({ "title": "Longest streak", "detail": format!("{} days in a row", recap.longest_streak) }));
    if let Some(hour) = recap.favourite_hour {
        facts.push(json!({ "title": "Favourite hour", "detail": crate::recap::hour_name(hour) }));
    }
    if recap.skips > 0 {
        facts.push(json!({ "title": "Skipped early", "detail": format!("{} songs", grouped(recap.skips)) }));
    }
    if let Some(status) = &recap.sound_status {
        facts.push(json!({ "title": "Sound Status", "detail": status.kind.title() }));
    }
    if let Some(age) = &recap.listening_age {
        facts.push(json!({ "title": "Listening Age", "detail": age.age.to_string() }));
    }
    sections.push(json!({ "title": "How You Listened", "style": "facts", "rows": facts }));
    let most = recap.months.iter().map(|m| m.minutes).max().unwrap_or(1).max(1) as f64;
    sections.push(json!({ "title": "Month by Month", "style": "bars", "rows": recap.months.iter().map(|m| json!({
        "title": crate::recap::month_name(m.month), "subtitle": m.artist, "detail": format!("{} min", grouped(m.minutes)), "value": m.minutes as f64 / most,
    })).collect::<Vec<_>>() }));
    p["sections"] = json!(sections);
    p
}

/// The history as CSV: one row a play. (Swift: `StatsPage.csv`.)
pub fn csv(plays: &[Play]) -> String {
    let escaped = |f: &str| format!("\"{}\"", f.replace('"', "\"\""));
    let mut text = String::from("played_at,title,artist,album,genre,seconds");
    for p in plays {
        let at = chrono::DateTime::<chrono::Utc>::from_timestamp(p.unix() as i64, 0)
            .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default();
        text += &format!(
            "\n{at},{},{},{},{},{}",
            escaped(&p.title),
            escaped(&p.artist),
            escaped(&p.album),
            escaped(p.genre.as_deref().unwrap_or("")),
            p.duration
        );
    }
    text
}

pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    Some(match name {
        "exportHistory" => {
            let path = ask["text"].as_str().unwrap_or("").trim().to_string();
            if path.is_empty() {
                return Some(failed("Where to? A file path"));
            }
            let all = loaded(app).await;
            let expanded = if let Some(rest) = path.strip_prefix("~/") {
                std::env::var("HOME")
                    .map(|h| format!("{h}/{rest}"))
                    .unwrap_or(path.clone())
            } else {
                path.clone()
            };
            match std::fs::write(&expanded, csv(&all)) {
                Ok(()) => done(&format!("Saved {} plays to {expanded}", all.len())),
                Err(_) => failed(&format!("Couldn't write {expanded}")),
            }
        }
        "playSongIDs" => {
            let ids: Vec<String> = ask["songs"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let songs = crate::local_play::songs(app, &ids).await;
            if songs.is_empty() {
                return Some(failed("Couldn't find those songs"));
            }
            let source = ask["source"].as_str().unwrap_or("Stats").to_string();
            app.engine_send(move |e| e.playback.play_songs(songs, 0, &source, false, 0.0, None));
            json!({ "ok": true })
        }
        _ => return None,
    })
}
