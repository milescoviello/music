//! Stats and the listening pages: everything the play log says, an artist's, album's or
//! song's own listening, one day's plays, and the charts. (Swift: `StatsPage`, `ChartsPage`,
//! `ListeningPage`, `ListeningDayPage`, `ListeningPanel`, `ListeningUI`,
//! `StatsInsightSections`.)

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::models::Song;
use music_engine::charts::{self, ChartMeasure, ChartPeriod, ChartRow, ChartSpan, Hemisphere};
use music_engine::history::Play;
use music_engine::insights::{self, ListeningSubject, SubjectKind};

use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, label};
use crate::env::{Destination, Env};
use crate::menus;
use crate::page::{self, Page, PageOptions};
use crate::pages::album::pill;

const TINT: (f64, f64, f64) = (0.98, 0.28, 0.36);

// MARK: Little pieces (Swift: `ListeningUI`)

pub fn grouped(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn plays_text(count: usize) -> String {
    if count == 1 {
        "1 play".into()
    } else {
        format!("{} plays", grouped(count as i64))
    }
}

pub fn percent(share: f64) -> String {
    let value = share * 100.0;
    if value > 0.0 && value < 0.1 {
        return "<0.1%".into();
    }
    if value < 10.0 {
        return format!("{value:.1}%");
    }
    format!("{}%", value.round() as i64)
}

pub fn local(unix: f64) -> chrono::DateTime<Local> {
    Local.timestamp_opt(unix as i64, 0).single().unwrap_or_else(Local::now)
}

/// "Dec 7, 2026", as Foundation's abbreviated date.
pub fn day_text(date: NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

fn month_year(date: NaiveDate) -> String {
    date.format("%b %Y").to_string()
}

/// "3 days ago", as Foundation's relative formatter says it.
pub fn relative(unix: f64) -> String {
    crate::pages::home::last_played_text(Some(unix))
}

pub fn action_row(title: &str, subtitle: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(title));
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        row.set_subtitle(&glib::markup_escape_text(s));
    }
    row
}

pub fn suffix(row: &adw::ActionRow, text: &str, classes: &[&str]) {
    row.add_suffix(&label(text, classes));
}

pub fn activate(row: &adw::ActionRow, action: impl Fn() + 'static) {
    row.set_activatable(true);
    row.add_suffix(&crate::components::chevron());
    row.connect_activated(move |_| action());
}

pub fn artwork_row(
    env: &Env,
    title: &str,
    subtitle: Option<&str>,
    cover: Option<&str>,
    round: bool,
    rank: Option<usize>,
    trailing: &str,
    action: Option<Box<dyn Fn()>>,
) -> adw::ActionRow {
    let artwork = ArtworkView::new(Some(40), if round { Shape::Round } else { Shape::Thumb });
    artwork.show(env, cover, Size::Thumb, title);
    let row = action_row(title, subtitle);
    if let Some(r) = rank {
        row.add_prefix(&label(&r.to_string(), &["song-number"]));
    }
    row.add_prefix(&artwork.root);
    suffix(&row, trailing, &["dim", "numeric"]);
    if let Some(action) = action {
        activate(&row, action);
    }
    row
}

pub fn artist_subject(row: &ChartRow) -> ListeningSubject {
    ListeningSubject::artist(&row.title, row.artist_id.as_deref(), row.cover_art.as_deref())
}

pub fn song_subject(row: &ChartRow, artist: Option<&str>) -> ListeningSubject {
    ListeningSubject::song(
        &row.title,
        row.subtitle.as_deref().or(artist).unwrap_or(""),
        row.song_id.as_deref(),
        row.album_id.as_deref(),
        row.artist_id.as_deref(),
        row.cover_art.as_deref(),
    )
}

pub fn album_subject(row: &ChartRow) -> ListeningSubject {
    ListeningSubject::album(
        &row.title,
        row.subtitle.as_deref(),
        row.album_id.as_deref(),
        row.artist_id.as_deref(),
        row.cover_art.as_deref(),
    )
}

pub fn figures(pairs: &[(String, String)]) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.set_homogeneous(true);
    for (value, caption) in pairs {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let v = label(value, &["title-2", "accent", "numeric"]);
        v.set_xalign(0.5);
        let c = label(caption, &["caption", "dim"]);
        c.set_xalign(0.5);
        column.append(&v);
        column.append(&c);
        row.append(&column);
    }
    row.upcast()
}

pub fn section(title: &str, footer: Option<&str>, content: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    column.append(&label(title, &["shelf-title"]));
    column.append(content);
    if let Some(f) = footer {
        let l = label(f, &["caption", "dim"]);
        l.set_wrap(true);
        column.append(&l);
    }
    column.upcast()
}

/// Plays songs by id, in order, once each is fetched.
pub fn play_ids(env: &Env, ids: Vec<String>, source: &str) {
    let client = env.client();
    let (e, source) = (env.clone(), source.to_string());
    env.load(
        async move {
            let found = futures::future::join_all(ids.iter().map(|id| {
                let client = client.clone_for_tasks();
                let id = id.clone();
                async move { client.song(&id).await.ok() }
            }))
            .await;
            found.into_iter().flatten().collect::<Vec<Song>>()
        },
        move |songs| {
            if !songs.is_empty() {
                e.play(songs, 0, &source, false);
            }
        },
    );
}

/// Bars for values, tallest the tallest, with labels under. (Swift: `StatsPage.bars`.)
pub fn bars(values: Vec<f64>, height: i32, labels: &[String], centered: bool) -> gtk::Widget {
    let peak = values.iter().cloned().fold(1.0, f64::max).max(1.0);
    let chart = gtk::DrawingArea::new();
    chart.set_content_height(height);
    chart.set_hexpand(true);
    chart.set_draw_func(move |_, cairo, width, chart_height| {
        if values.is_empty() {
            return;
        }
        let (width, chart_height) = (width as f64, chart_height as f64);
        let slot = width / values.len() as f64;
        for (i, v) in values.iter().enumerate() {
            let bar = (v / peak * chart_height).max(2.0);
            cairo.set_source_rgba(TINT.0, TINT.1, TINT.2, if *v == 0.0 { 0.15 } else { 0.9 });
            rounded(
                cairo,
                i as f64 * slot + 1.0,
                chart_height - bar,
                (slot - 2.0).max(1.0),
                bar,
                1.5,
            );
            let _ = cairo.fill();
        }
    });
    let legend = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    for (i, text) in labels.iter().enumerate() {
        let l = label(text, &["caption", "dimmer"]);
        if centered {
            l.set_hexpand(true);
            l.set_xalign(0.5);
        } else if i > 0 {
            let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            legend.append(&spacer);
        }
        legend.append(&l);
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    column.append(&chart);
    column.append(&legend);
    column.upcast()
}

fn rounded(cairo: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    let r = r.min(w / 2.0).min(h / 2.0);
    cairo.new_sub_path();
    cairo.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cairo.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cairo.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cairo.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cairo.close_path();
}

/// A year as squares of days, darker the longer. (Swift: `StatsPage.yearGrid`.)
fn year_grid(year: insights::CalendarYear, on_tap: impl Fn(NaiveDate) + 'static) -> gtk::Widget {
    let (side, step) = (11.0, 13.0);
    let grid = gtk::DrawingArea::new();
    grid.set_content_width((year.columns as f64 * step) as i32);
    grid.set_content_height((7.0 * step) as i32);
    let cells = Rc::new(year.cells);
    let c = cells.clone();
    grid.set_draw_func(move |_, cairo, _, _| {
        for cell in c.iter() {
            let shade = cell.shade();
            if shade == 0 {
                cairo.set_source_rgba(0.5, 0.5, 0.5, 0.15);
            } else {
                cairo.set_source_rgba(TINT.0, TINT.1, TINT.2, [0.35, 0.6, 0.8, 1.0][shade - 1]);
            }
            rounded(
                cairo,
                cell.column as f64 * step,
                cell.row as f64 * step,
                side,
                side,
                2.5,
            );
            let _ = cairo.fill();
        }
    });
    let click = gtk::GestureClick::new();
    click.set_button(1);
    click.connect_released(move |_, _, x, y| {
        let (column, row) = ((x / step) as usize, (y / step) as usize);
        if let Some(cell) = cells.iter().find(|c| c.column == column && c.row == row) {
            on_tap(cell.date);
        }
    });
    grid.add_controller(click);
    grid.set_tooltip_text(Some("Click a day to see what you played"));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&grid));
    scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
    scroller.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let y = label(&year.year.to_string(), &["caption", "dim"]);
    y.set_width_chars(4);
    y.set_valign(gtk::Align::Center);
    row.append(&y);
    row.append(&scroller);
    row.upcast()
}

pub fn margins(w: &impl IsA<gtk::Widget>, h: i32, v: i32) {
    w.set_margin_start(h);
    w.set_margin_end(h);
    w.set_margin_top(v);
    w.set_margin_bottom(v);
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// Runs `work` on the history once loaded, off the main thread, then `then` with its answer.
pub fn with_plays<T: Send + 'static>(
    env: &Env,
    work: impl FnOnce(&[Play]) -> T + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    let history = env.app.history.clone();
    env.load(
        async move {
            tokio::task::spawn_blocking(move || {
                history.wait_loaded();
                let plays = history.plays();
                work(&plays)
            })
            .await
            .ok()
        },
        move |value| {
            if let Some(v) = value {
                then(v);
            }
        },
    );
}

// MARK: The panel (Swift: `ListeningPanel`)

pub fn panel(env: &Env, subject: ListeningSubject) -> gtk::Widget {
    let summary = label("", &["side-fact"]);
    summary.set_wrap(true);
    summary.set_max_width_chars(30);
    let (e, s) = (env.clone(), subject.clone());
    let open = pill("Your Listening", "view-list-bullet-symbolic", &["flat"], move || {
        e.open(Destination::Listening(Box::new(s.clone())))
    });
    open.set_halign(gtk::Align::Start);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&label("Your Listening", &["side-heading"]));
    column.append(&summary);
    column.append(&open);
    column.add_css_class("glass");
    column.add_css_class("side-panel");
    column.set_visible(false);
    let (e, c) = (env.clone(), column.clone());
    let s = subject.clone();
    with_plays(
        env,
        move |plays| insights::focus(&s, plays),
        move |focus| {
            c.set_visible(focus.plays > 0);
            let mut parts = vec![plays_text(focus.plays), charts::listened(focus.seconds)];
            if let Some(rank) = focus.rank {
                parts.push(format!("#{rank} of your {}", subject.kind.plural()));
            }
            if let Some(first) = focus.first {
                parts.push(format!("since {}", local(first).format("%b %Y")));
            }
            summary.set_text(&parts.join(" · "));
            // As Swift's label setter does: the text alone, the icon gone.
            open.set_label("See All");
            let _ = &e;
        },
    );
    column.upcast()
}

// MARK: One subject's listening (Swift: `ListeningPage`)

pub fn listening_page(env: &Env, subject: ListeningSubject) -> Page {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let artwork = ArtworkView::new(
        Some(96),
        if subject.kind == SubjectKind::Artist {
            Shape::Round
        } else {
            Shape::Card
        },
    );
    artwork.show(env, subject.cover_art.as_deref(), Size::Card, &subject.title);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 4);
    names.append(&label(
        &format!("Your Listening · {}", subject.kind.title()),
        &["caption", "dim"],
    ));
    let t = label(&subject.title, &["title-2"]);
    t.set_wrap(true);
    names.append(&t);
    if let Some(a) = &subject.artist {
        names.append(&label(a, &["dim"]));
    }
    names.set_valign(gtk::Align::Center);
    names.set_hexpand(true);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    header.append(&artwork.root);
    header.append(&names);
    body.append(&header);
    let links = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let go_artist = |links: &gtk::Box| {
        if let (Some(id), Some(name)) = (
            subject.artist_id.clone(),
            if subject.kind == SubjectKind::Artist {
                Some(subject.title.clone())
            } else {
                subject.artist.clone()
            },
        ) {
            let (e, cover) = (
                env.clone(),
                if subject.kind == SubjectKind::Artist {
                    subject.cover_art.clone()
                } else {
                    None
                },
            );
            links.append(&pill("Go to Artist", "avatar-default-symbolic", &["pill"], move || {
                e.open(Destination::Artist {
                    id: id.clone(),
                    name: name.clone(),
                    cover_art: cover.clone(),
                })
            }));
        }
    };
    match subject.kind {
        SubjectKind::Song => {
            if let Some(id) = subject.song_id.clone() {
                let (e, t) = (env.clone(), subject.title.clone());
                links.append(&pill(
                    "Play",
                    "media-playback-start-symbolic",
                    &["suggested-action", "pill"],
                    move || play_ids(&e, vec![id.clone()], &t),
                ));
            }
            go_artist(&links);
        }
        SubjectKind::Album => {
            if let Some(id) = subject.album_id.clone() {
                let (e, s) = (env.clone(), subject.clone());
                links.append(&pill("Go to Album", "media-optical-symbolic", &["pill"], move || {
                    e.open(Destination::Album {
                        id: id.clone(),
                        name: s.title.clone(),
                        artist: s.artist.clone(),
                        cover_art: s.cover_art.clone(),
                    })
                }));
            }
            go_artist(&links);
        }
        SubjectKind::Artist => go_artist(&links),
    }
    body.append(&links);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let s = components::spinner(32);
    margins(&s, 24, 24);
    content.append(&s);
    body.append(&content);
    let (e, c, l, s2) = (env.clone(), content.clone(), links.clone(), subject.clone());
    let s3 = subject.clone();
    with_plays(
        env,
        move |plays| insights::focus(&s3, plays),
        move |focus| {
            clear(&c);
            if s2.kind == SubjectKind::Song {
                if let (Some(id), Some(name)) = (focus.album_id.clone(), focus.album.clone()) {
                    let (e2, a, cover) = (e.clone(), s2.artist.clone(), s2.cover_art.clone());
                    l.append(&pill("Go to Album", "media-optical-symbolic", &["pill"], move || {
                        e2.open(Destination::Album {
                            id: id.clone(),
                            name: name.clone(),
                            artist: a.clone(),
                            cover_art: cover.clone(),
                        })
                    }));
                }
            }
            if focus.plays == 0 {
                c.append(&label("Not in your play log yet.", &["dim"]));
                return;
            }
            let mut pairs = vec![
                (
                    grouped(focus.plays as i64),
                    if focus.plays == 1 {
                        "play".into()
                    } else {
                        "plays".into()
                    },
                ),
                (charts::listened(focus.seconds), "listened".into()),
            ];
            if let Some(rank) = focus.rank {
                pairs.push((
                    format!("#{rank}"),
                    format!("of {} {}", grouped(focus.of_kind as i64), s2.kind.plural()),
                ));
            }
            c.append(&figures(&pairs));
            let facts = adw::PreferencesGroup::new();
            if let Some(first) = focus.first {
                let row = action_row(
                    "First heard",
                    if s2.kind == SubjectKind::Song {
                        None
                    } else {
                        focus.first_song.as_deref()
                    },
                );
                suffix(&row, &day_text(local(first).date_naive()), &["dim"]);
                facts.add(&row);
            }
            if let Some(last) = focus.last {
                let row = action_row("Last played", None);
                suffix(&row, &relative(last), &["dim"]);
                facts.add(&row);
            }
            let row = action_row("Days played", None);
            suffix(&row, &grouped(focus.days as i64), &["dim"]);
            facts.add(&row);
            let row = action_row("Share of your listening", None);
            suffix(&row, &percent(focus.share), &["dim"]);
            facts.add(&row);
            if let Some((date, count)) = focus.biggest_day {
                let row = action_row("Most in one day", Some(&day_text(date)));
                suffix(&row, &plays_text(count), &["dim"]);
                let e2 = e.clone();
                activate(&row, move || {
                    e2.open(Destination::ListeningDay(
                        date.and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp(),
                    ))
                });
                facts.add(&row);
            }
            c.append(&facts);
            let months = &focus.by_month;
            let labels: Vec<String> = [months.first(), if months.len() > 1 { months.last() } else { None }]
                .into_iter()
                .flatten()
                .map(|m| month_year(m.month))
                .collect();
            c.append(&section(
                "Over Time",
                None,
                &bars(months.iter().map(|m| m.plays as f64).collect(), 70, &labels, false),
            ));
            if !focus.top_songs.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Most Played Songs");
                let songs = Rc::new(focus.top_songs.clone());
                for (index, row) in songs.iter().enumerate() {
                    let (e2, r, artist) = (
                        e.clone(),
                        row.clone(),
                        if s2.kind == SubjectKind::Artist {
                            Some(s2.title.clone())
                        } else {
                            s2.artist.clone()
                        },
                    );
                    let line = artwork_row(
                        &e,
                        &row.title,
                        None,
                        row.cover_art.as_deref(),
                        false,
                        Some(index + 1),
                        &plays_text(row.plays),
                        Some(Box::new(move || {
                            e2.open(Destination::Listening(Box::new(song_subject(&r, artist.as_deref()))))
                        })),
                    );
                    let (e2, list, t) = (e.clone(), songs.clone(), s2.title.clone());
                    let play = components::icon_button(
                        "media-playback-start-symbolic",
                        &["flat", "circular"],
                        "Play from Here",
                        move || {
                            play_ids(
                                &e2,
                                list[index..].iter().filter_map(|r| r.song_id.clone()).collect(),
                                &t,
                            )
                        },
                    );
                    play.set_valign(gtk::Align::Center);
                    line.add_suffix(&play);
                    group.add(&line);
                }
                c.append(&group);
            }
            if !focus.top_albums.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Most Played Albums");
                for (index, row) in focus.top_albums.iter().enumerate() {
                    let (e2, r) = (e.clone(), row.clone());
                    group.add(&artwork_row(
                        &e,
                        &row.title,
                        None,
                        row.cover_art.as_deref(),
                        false,
                        Some(index + 1),
                        &plays_text(row.plays),
                        Some(Box::new(move || {
                            e2.open(Destination::Listening(Box::new(album_subject(&r))))
                        })),
                    ));
                }
                c.append(&group);
            }
        },
    );
    margins(&body, 12, 24);
    page::make(
        &subject.title,
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    )
}

// MARK: One day (Swift: `ListeningDayPage`)

pub fn day_page(env: &Env, date: NaiveDate) -> Page {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let top = gtk::Box::new(gtk::Orientation::Vertical, 2);
    top.append(&label(&date.format("%A").to_string(), &["dim"]));
    top.append(&label(&date.format("%B %-d, %Y").to_string(), &["title-2"]));
    body.append(&top);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    content.append(&components::spinner(32));
    body.append(&content);
    let (e, c) = (env.clone(), content.clone());
    with_plays(
        env,
        move |plays| insights::day(date, plays),
        move |day| {
            clear(&c);
            let artists: std::collections::HashSet<String> = day
                .plays
                .iter()
                .map(|p| music_core::search::SearchRanking::normalised(&p.artist))
                .collect();
            c.append(&figures(&[
                (charts::listened(day.seconds), "listened".into()),
                (
                    grouped(day.plays.len() as i64),
                    if day.plays.len() == 1 {
                        "play".into()
                    } else {
                        "plays".into()
                    },
                ),
                (grouped(artists.len() as i64), "artists".into()),
            ]));
            if day.plays.is_empty() {
                c.append(&label("No music this day.", &["dim"]));
                return;
            }
            let top = adw::PreferencesGroup::new();
            top.set_title("Top Artists");
            for (index, row) in day.artists.iter().enumerate() {
                let (e2, r) = (e.clone(), row.clone());
                top.add(&artwork_row(
                    &e,
                    &row.title,
                    None,
                    row.cover_art.as_deref(),
                    true,
                    Some(index + 1),
                    &plays_text(row.plays),
                    Some(Box::new(move || {
                        e2.open(Destination::Listening(Box::new(artist_subject(&r))))
                    })),
                ));
            }
            c.append(&top);
            let every = adw::PreferencesGroup::new();
            every.set_title("Every Play");
            every.set_description(Some("Click a song to play the day from there."));
            let plays = Rc::new(day.plays.clone());
            for (index, play) in plays.iter().enumerate() {
                let artwork = ArtworkView::new(Some(36), Shape::Thumb);
                artwork.show(&e, play.cover_art.as_deref(), Size::Thumb, &play.title);
                let row = action_row(&play.title, Some(&play.artist));
                row.add_prefix(&artwork.root);
                let time = label(
                    &play.local().format("%-I:%M %p").to_string(),
                    &["caption", "dim", "numeric"],
                );
                time.set_width_chars(8);
                row.add_prefix(&time);
                row.set_activatable(true);
                let (e2, list) = (e.clone(), plays.clone());
                row.connect_activated(move |_| {
                    play_ids(
                        &e2,
                        list[index..].iter().take(50).map(|p| p.song_id.clone()).collect(),
                        &day_text(date),
                    )
                });
                every.add(&row);
            }
            c.append(&every);
        },
    );
    margins(&body, 12, 24);
    page::make(
        &day_text(date),
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    )
}

// MARK: Stats (Swift: `StatsPage`)

pub fn stats_page(env: &Env) -> Page {
    let app = env.app.clone();
    let wrapped = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let local_box = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let patterns = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let library_box = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let server = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let data = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    for w in [
        wrapped.upcast_ref::<gtk::Widget>(),
        local_box.upcast_ref(),
        charts_section(env).upcast_ref(),
        patterns.upcast_ref(),
        crate::pages::opinions::stats_box(env).upcast_ref(),
        library_box.upcast_ref(),
        server.upcast_ref(),
        data.upcast_ref(),
    ] {
        body.append(w);
    }
    margins(&body, 12, 24);
    // The wrapped year first: Recap.
    let year = Local::now().year();
    let group = adw::PreferencesGroup::new();
    group.set_description(Some(
        "Your year so far: top songs, artists and albums, and how you listened.",
    ));
    let button = adw::ButtonRow::new();
    button.set_title(&format!("Your {year} in Music"));
    button.set_start_icon_name(Some("starred-symbolic"));
    button.add_css_class("suggested-action");
    let e = env.clone();
    button.connect_activated(move |_| e.open(Destination::Recap(year as i64)));
    group.add(&button);
    wrapped.append(&group);

    let (e, lb, pt, dt, wr, lib) = (
        env.clone(),
        local_box.clone(),
        patterns.clone(),
        data.clone(),
        group.clone(),
        library_box.clone(),
    );
    let skips: Vec<music_engine::skip::Skip> = app.skips.lock().unwrap().skips().to_vec();
    with_plays(
        env,
        move |plays| {
            let numbers = insights::Numbers::of(plays);
            let recent = (
                insights::on_repeat(plays, 14, 2, 10),
                insights::movers(plays, 30, 5, 5),
                insights::new_artists(plays, 30, 15),
            );
            let genres = {
                let mut counts: std::collections::HashMap<String, usize> = Default::default();
                for p in plays
                    .iter()
                    .filter(|p| p.genre.as_deref().is_some_and(|g| !g.is_empty()))
                {
                    *counts.entry(p.genre.clone().unwrap()).or_insert(0) += 1;
                }
                let mut v: Vec<(String, usize)> = counts.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                v.truncate(6);
                v
            };
            let by_hour = {
                let mut b = [0usize; 24];
                for p in plays {
                    b[chrono::Timelike::hour(&p.local()) as usize] += 1;
                }
                b
            };
            let by_weekday = insights::by_weekday(plays);
            let by_month = {
                let ms = insights::months(plays);
                ms.into_iter().map(|m| (m.month, m.plays)).collect::<Vec<_>>()
            };
            let seconds = insights::seconds_by_day(plays);
            let years = insights::years(plays);
            let identities: Vec<(String, String)> = plays.iter().map(|p| (p.title.clone(), p.artist.clone())).collect();
            let skipped = music_engine::skip::stats::most_skipped(&skips, &identities, 10);
            let total: i64 = plays.iter().map(|p| p.duration).sum();
            let skips_count = skips.len();
            let first = plays.first().map(|p| p.unix());
            let count = plays.len();
            (
                numbers,
                recent,
                genres,
                by_hour,
                by_weekday,
                by_month,
                seconds,
                years,
                skipped,
                total,
                skips_count,
                first,
                count,
            )
        },
        move |(
            numbers,
            (on_repeat, (rising, cooling), (found, found_count)),
            genres,
            by_hour,
            by_weekday,
            by_month,
            seconds,
            years,
            skipped,
            total,
            skips_count,
            first,
            count,
        )| {
            // Earlier years' recaps, as `Recap.years` lists them, minus this year.
            let this_year = Local::now().year();
            let earlier: Vec<insights::Year> = music_engine::recap::years(&years, this_year)
                .into_iter()
                .filter(|y| y.year != this_year)
                .collect();
            if !earlier.is_empty() {
                let expander = adw::ExpanderRow::new();
                expander.set_title("Earlier Years");
                expander.set_subtitle("Every year in your play log");
                for past in &earlier {
                    let row = action_row(
                        &format!("Your {} in Music", past.year),
                        Some(&format!("{} plays", grouped(past.plays as i64))),
                    );
                    let (e2, y) = (e.clone(), past.year);
                    activate(&row, move || e2.open(Destination::Recap(y as i64)));
                    expander.add_row(&row);
                }
                wr.add(&expander);
            }
            let hours = if total < 3600 {
                format!("{}m", total / 60)
            } else if (total as f64) / 3600.0 < 10.0 {
                format!("{:.1}h", total as f64 / 3600.0)
            } else {
                format!("{}h", total / 3600)
            };
            let streak = e.app.history.streak();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
            column.append(&figures(&[
                (count.to_string(), "plays".into()),
                (hours, "listened".into()),
                (streak.to_string(), "day streak".into()),
                (skips_count.to_string(), "skipped".into()),
            ]));
            if numbers.plays > 0 {
                let rows = gtk::ListBox::new();
                rows.add_css_class("boxed-list");
                rows.set_selection_mode(gtk::SelectionMode::None);
                let row = |t: &str, v: &str, d: Option<&str>| {
                    let line = action_row(t, d);
                    suffix(&line, v, &["accent"]);
                    rows.append(&line);
                };
                let p = |share: f64| {
                    if share > 0.0 && share < 0.01 {
                        "<1%".to_string()
                    } else {
                        format!("{}%", (share * 100.0).round() as i64)
                    }
                };
                row(
                    "Days with music",
                    &p(numbers.listened_share()),
                    Some(&format!("{} of {}", numbers.days_listened, numbers.days)),
                );
                row("A day on average", &format!("{} min", numbers.minutes_per_day()), None);
                row("Longest streak", &format!("{} days", numbers.longest_streak), None);
                if let Some((date, s)) = numbers.biggest_day {
                    row(
                        "Your biggest day",
                        &format!("{} h {} min", s / 3600, s % 3600 / 60),
                        Some(&day_text(date)),
                    );
                }
                if let Some(weekday) = numbers.favourite_weekday {
                    let names = [
                        "Sunday",
                        "Monday",
                        "Tuesday",
                        "Wednesday",
                        "Thursday",
                        "Friday",
                        "Saturday",
                    ];
                    row(
                        "Your day of the week",
                        names[(weekday - 1) as usize],
                        Some(&format!("{} of plays", p(numbers.weekday_share))),
                    );
                }
                row("After 10 PM", &p(numbers.night_share), None);
                row(
                    "Different songs",
                    &numbers.songs.to_string(),
                    Some(&format!("{} artists, {} albums", numbers.artists, numbers.albums)),
                );
                if let Some(top) = &numbers.top_artist {
                    row("Your top artist", &p(numbers.top_artist_share), Some(top));
                }
                row("From your top 10 artists", &p(numbers.top_ten_share), None);
                row(
                    "On repeat",
                    &p(numbers.repeat_share),
                    Some("songs played 10 or more times"),
                );
                column.append(&rows);
            }
            let since = first
                .map(|f| format!(" since {}", local(f).format("%B %Y")))
                .unwrap_or_default();
            let footer = if count == 0 {
                "Nothing yet. The server's play log comes in when the app next reaches it.".to_string()
            } else {
                format!(
                    "Every play your server has logged{since}, from any player, with what this app recorded here and on your other devices."
                )
            };
            lb.append(&section("Your Listening, All Time", Some(&footer), &column));
            // Recent: on repeat, movers, new artists.
            if !on_repeat.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("On Repeat");
                group.set_description(Some(
                    "What you've played most in the last two weeks. Click a song to play the list from there.",
                ));
                let rows = Rc::new(on_repeat.clone());
                for (index, row) in rows.iter().enumerate() {
                    let (e2, list) = (e.clone(), rows.clone());
                    group.add(&artwork_row(
                        &e,
                        &row.title,
                        row.subtitle.as_deref(),
                        row.cover_art.as_deref(),
                        false,
                        Some(index + 1),
                        &plays_text(row.plays),
                        Some(Box::new(move || {
                            play_ids(
                                &e2,
                                list[index..].iter().filter_map(|r| r.song_id.clone()).collect(),
                                "On Repeat",
                            )
                        })),
                    ));
                }
                lb.append(&group);
            }
            for (title, movers, footer) in [
                (
                    "On the Rise",
                    rising,
                    "Played more in the last 30 days than in the 30 before.",
                ),
                (
                    "Cooling Off",
                    cooling,
                    "Played less in the last 30 days than in the 30 before.",
                ),
            ] {
                if movers.is_empty() {
                    continue;
                }
                let group = adw::PreferencesGroup::new();
                group.set_title(title);
                group.set_description(Some(footer));
                for m in movers {
                    let change = if m.change() > 0 {
                        format!("+{}", m.change())
                    } else {
                        format!("\u{2212}{}", -m.change())
                    };
                    let (e2, r) = (e.clone(), m.artist.clone());
                    group.add(&artwork_row(
                        &e,
                        &m.artist.title,
                        Some(&format!(
                            "{} plays, {} from {}",
                            m.recent,
                            if m.change() > 0 { "up" } else { "down" },
                            m.before
                        )),
                        m.artist.cover_art.as_deref(),
                        true,
                        None,
                        &change,
                        Some(Box::new(move || {
                            e2.open(Destination::Listening(Box::new(artist_subject(&r))))
                        })),
                    ));
                }
                lb.append(&group);
            }
            if !found.is_empty() {
                let description = if found_count == 1 {
                    "The artist you played for the first time in the last 30 days.".to_string()
                } else {
                    format!(
                        "Artists you played for the first time in the last 30 days: {found_count} in all{}.",
                        if found_count > found.len() {
                            ", the most played shown"
                        } else {
                            ""
                        }
                    )
                };
                let group = adw::PreferencesGroup::new();
                group.set_title("New to You");
                group.set_description(Some(&description));
                for d in found {
                    let (e2, a, id, cover) = (e.clone(), d.artist.clone(), d.artist_id.clone(), d.cover_art.clone());
                    group.add(&artwork_row(
                        &e,
                        &d.artist,
                        Some(&format!(
                            "Found {} with {}",
                            local(d.first_heard).format("%b %-d"),
                            d.first_song
                        )),
                        d.cover_art.as_deref(),
                        true,
                        None,
                        &plays_text(d.plays),
                        Some(Box::new(move || {
                            e2.open(Destination::Listening(Box::new(ListeningSubject::artist(
                                &a,
                                id.as_deref(),
                                cover.as_deref(),
                            ))))
                        })),
                    ));
                }
                lb.append(&group);
            }
            if !genres.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Top Genres");
                for (index, (name, n)) in genres.iter().enumerate() {
                    let row = action_row(name, None);
                    row.add_prefix(&label(&(index + 1).to_string(), &["song-number"]));
                    suffix(&row, &n.to_string(), &["accent"]);
                    group.add(&row);
                }
                pt.append(&group);
            }
            let when = gtk::Box::new(gtk::Orientation::Vertical, 12);
            when.append(&bars(
                by_hour.iter().map(|v| *v as f64).collect(),
                70,
                &["12a".into(), "12p".into(), "11p".into()],
                false,
            ));
            when.append(&bars(
                by_weekday.iter().map(|v| *v as f64).collect(),
                50,
                &["S", "M", "T", "W", "T", "F", "S"].map(String::from),
                true,
            ));
            let month_label = by_month
                .first()
                .map(|(m, _)| vec![format!("By month, since {}", month_year(*m))])
                .unwrap_or_default();
            when.append(&bars(
                by_month.iter().map(|(_, n)| *n as f64).collect(),
                50,
                &month_label,
                false,
            ));
            pt.append(&section("When You Listen", None, &when));
            let grids: Vec<gtk::Widget> = years
                .iter()
                .filter_map(|y| insights::calendar_year(y.year, &seconds))
                .map(|c| {
                    let e2 = e.clone();
                    year_grid(c, move |day| {
                        e2.open(Destination::ListeningDay(
                            day.and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp(),
                        ))
                    })
                })
                .collect();
            if !grids.is_empty() {
                let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
                for g in &grids {
                    column.append(g);
                }
                pt.append(&section("Every Day", Some("Each square is a day, darker the longer you listened: half an hour, an hour, two hours. The newest weeks are at the right. Click a day to see what you played."), &column));
            }
            if !skipped.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Most Skipped");
                group.set_description(Some("Skipped by hand early in a song, from every device that shares the log. A song's plays are counted beside its skips."));
                for (index, song) in skipped.iter().enumerate() {
                    let row = action_row(&song.title, Some(&song.artist));
                    row.add_prefix(&label(&(index + 1).to_string(), &["song-number"]));
                    suffix(
                        &row,
                        &format!("{} skipped · {} plays", song.skips, song.plays),
                        &["accent"],
                    );
                    group.add(&row);
                }
                pt.append(&group);
            }
            if count > 0 {
                let group = adw::PreferencesGroup::new();
                group.set_title("Your Data");
                group.set_description(Some("Every play, one row each."));
                let export = adw::ButtonRow::new();
                export.set_title("Export History…");
                export.set_start_icon_name(Some("document-save-symbolic"));
                let e2 = e.clone();
                export.connect_activated(move |_| export_history(&e2));
                group.add(&export);
                dt.append(&group);
            }
            fill_library(&e, &lib);
        },
    );
    // From the server: what plays now on any device, the library's size, this computer's.
    let (e, sv) = (env.clone(), server.clone());
    let client = env.client();
    env.load(
        async move {
            let (scan, starred, playing) = tokio::join!(
                client.scan_status(),
                client.starred(&music_core::cache::LibraryScope::All),
                client.now_playing()
            );
            (scan.ok(), starred.ok(), playing.unwrap_or_default())
        },
        move |(scan, starred, playing)| {
            if !playing.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Playing Now");
                group.set_description(Some("Anything your account is playing, on any device."));
                for entry in playing {
                    let artwork = ArtworkView::new(Some(40), Shape::Thumb);
                    artwork.show(
                        &e,
                        entry.cover_art.as_deref(),
                        Size::Thumb,
                        entry.title.as_deref().unwrap_or(""),
                    );
                    let detail: Vec<String> = [entry.artist.clone(), entry.player_name.clone()]
                        .into_iter()
                        .flatten()
                        .collect();
                    let row = action_row(entry.title.as_deref().unwrap_or("Unknown"), Some(&detail.join(" · ")));
                    row.add_prefix(&artwork.root);
                    group.add(&row);
                }
                sv.append(&group);
            }
            let library = adw::PreferencesGroup::new();
            library.set_title("Library");
            library.set_description(Some("From the server, so this counts every play however you made it."));
            let value = |t: &str, v: &str| {
                let row = action_row(t, None);
                suffix(&row, v, &["dim"]);
                library.add(&row);
            };
            if let Some(n) = scan.as_ref().and_then(|s| s.count) {
                value("Tracks", &n.to_string());
            }
            if let Some(s) = &starred {
                value(
                    "Favourite songs",
                    &s.song.as_ref().map(|v| v.len()).unwrap_or(0).to_string(),
                );
                value(
                    "Favourite albums",
                    &s.album.as_ref().map(|v| v.len()).unwrap_or(0).to_string(),
                );
            }
            if let Some(last) = scan.as_ref().and_then(|s| s.last_scan.clone()) {
                if let Some(d) = music_core::server_date::ServerDate::parse(Some(&last)) {
                    value(
                        "Last scan",
                        &d.with_timezone(&Local).format("%b %-d, %Y at %-I:%M %p").to_string(),
                    );
                }
            }
            sv.append(&library);
            let storage = adw::PreferencesGroup::new();
            storage.set_title("On This Computer");
            let (count, bytes) = {
                let mut d = e.app.downloads.lock().unwrap();
                let c = d.catalog();
                (c.entries.len(), c.total_bytes())
            };
            for (t, v) in [
                ("Downloaded", format!("{count} tracks")),
                ("Audio", crate::components::file_size(bytes)),
                ("Artwork", crate::components::file_size(dir_size(&e.app.paths.artwork))),
            ] {
                let row = action_row(t, None);
                suffix(&row, &v, &["dim"]);
                storage.add(&row);
            }
            sv.append(&storage);
        },
    );
    page::make(
        "Stats",
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    )
}

fn fill_library(env: &Env, container: &gtk::Box) {
    let (e, c) = (env.clone(), container.clone());
    let app = env.app.clone();
    let scope = app.library_scope();
    let a = app.clone();
    env.load(async move { a.library_index.ensure_loaded(&a, &scope).await }, move |_| {
        let albums = app.library_index.albums();
        if albums.is_empty() {
            return;
        }
        let (e2, c2) = (e.clone(), c.clone());
        with_plays(&e, move |plays| (insights::decades(plays, &albums), insights::explored(plays, &albums, 10, 20)), move |((decades, undated), explored)| {
            clear(&c2);
            if !decades.is_empty() {
                let total = decades.iter().map(|d| d.plays).sum::<usize>().max(1);
                let peak = decades.iter().map(|d| d.plays).max().unwrap_or(1).max(1) as f64;
                let mut description = "When the music you play came out, from each album's original release year. Click a decade for its albums.".to_string();
                if undated > 0 {
                    description += &format!(" {} plays are of albums with no year, or not in the library.", grouped(undated as i64));
                }
                let group = adw::PreferencesGroup::new();
                group.set_title("By Release Decade");
                group.set_description(Some(&description));
                for d in &decades {
                    let bar = gtk::LevelBar::for_interval(0.0, 1.0);
                    bar.set_value(d.plays as f64 / peak);
                    bar.set_size_request(220, -1);
                    bar.set_valign(gtk::Align::Center);
                    let row = action_row(&d.title(), None);
                    row.add_suffix(&bar);
                    let n = label(&format!("{} · {}", grouped(d.plays as i64), percent(d.plays as f64 / total as f64)), &["dim", "numeric"]);
                    n.set_width_chars(14);
                    n.set_xalign(1.0);
                    row.add_suffix(&n);
                    let (e3, start) = (e2.clone(), d.start);
                    activate(&row, move || e3.open(Destination::Decade(start)));
                    group.add(&row);
                }
                c2.append(&group);
            }
            if explored.albums > 0 {
                let group = adw::PreferencesGroup::new();
                group.set_title("Library Explored");
                group.set_description(Some("How much of your library you have played at least once, each record counted once even when both library folders hold it."));
                for (title, heard, total, share) in [
                    ("Songs", explored.songs_heard, explored.songs, explored.song_share()),
                    ("Albums", explored.albums_heard as i64, explored.albums as i64, explored.album_share()),
                    ("Artists", explored.artists_heard as i64, explored.artists as i64, explored.artist_share()),
                ] {
                    let bar = gtk::LevelBar::for_interval(0.0, 1.0);
                    bar.set_value(share);
                    bar.set_size_request(220, -1);
                    bar.set_valign(gtk::Align::Center);
                    let row = action_row(title, Some(&format!("{} of {}", grouped(heard), grouped(total))));
                    row.add_suffix(&bar);
                    let n = label(&percent(share), &["accent", "numeric"]);
                    n.set_width_chars(6);
                    n.set_xalign(1.0);
                    row.add_suffix(&n);
                    group.add(&row);
                }
                c2.append(&group);
            }
        });
    });
}

fn dir_size(path: &std::path::Path) -> i64 {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => dir_size(&e.path()),
                    Ok(m) => m.len() as i64,
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

fn export_history(env: &Env) {
    let plays = env.app.history.plays().clone();
    let escaped = |f: &str| format!("\"{}\"", f.replace('"', "\"\""));
    let mut csv = String::from("played_at,title,artist,album,genre,seconds");
    for p in &plays {
        let at = chrono::DateTime::<chrono::Utc>::from_timestamp(p.unix() as i64, 0)
            .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default();
        csv += &format!(
            "\n{at},{},{},{},{},{}",
            escaped(&p.title),
            escaped(&p.artist),
            escaped(&p.album),
            escaped(p.genre.as_deref().unwrap_or("")),
            p.duration
        );
    }
    let dialog = gtk::FileDialog::new();
    dialog.set_title("Export Listening History");
    dialog.set_initial_name(Some("listening-history.csv"));
    dialog.save(
        crate::dialogs::window().as_ref(),
        gtk::gio::Cancellable::NONE,
        move |result| {
            if let Ok(file) = result {
                if let Some(path) = file.path() {
                    let _ = std::fs::write(path, &csv);
                }
            }
        },
    );
}

// MARK: Charts (Swift: `ChartsPage.section`)

#[derive(Clone, Copy, PartialEq)]
enum ChartKind {
    Tracks,
    Albums,
    Artists,
}

pub fn charts_section(env: &Env) -> gtk::Box {
    let app = env.app.clone();
    let settings = app.settings.clone();
    let span = Rc::new(Cell::new(
        settings
            .string("charts.span")
            .and_then(|s| ChartSpan::ALL.into_iter().find(|x| x.raw() == s))
            .unwrap_or(ChartSpan::All),
    ));
    let limit = Rc::new(Cell::new(settings.int("charts.limit").unwrap_or(25) as usize));
    let hemisphere = Rc::new(Cell::new(
        if settings.string("charts.hemisphere").as_deref() == Some("south") {
            Hemisphere::South
        } else {
            Hemisphere::North
        },
    ));
    let measure = Rc::new(Cell::new(
        if settings.string("charts.measure").as_deref() == Some("minutes") {
            ChartMeasure::Minutes
        } else {
            ChartMeasure::Plays
        },
    ));
    let period: Rc<Cell<Option<ChartPeriod>>> = Rc::new(Cell::new(None));
    let kind = Rc::new(Cell::new(ChartKind::Tracks));
    let generation = Rc::new(Cell::new(0u64));
    let title = label("", &["heading"]);
    title.set_xalign(0.5);
    title.set_hexpand(true);
    let back = components::icon_button("go-previous-symbolic", &["flat", "circular"], "", || {});
    let forward = components::icon_button("go-next-symbolic", &["flat", "circular"], "", || {});
    let period_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    period_row.append(&back);
    period_row.append(&title);
    period_row.append(&forward);
    let spans = gtk::StringList::new(&ChartSpan::ALL.map(|s| s.title()));
    let span_combo = adw::ComboRow::new();
    span_combo.set_title("Span");
    span_combo.set_model(Some(&spans));
    span_combo.set_selected(ChartSpan::ALL.iter().position(|s| *s == span.get()).unwrap_or(1) as u32);
    let kinds = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    kinds.add_css_class("linked");
    kinds.set_halign(gtk::Align::Center);
    let measures = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    measures.add_css_class("linked");
    measures.set_halign(gtk::Align::Center);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let combo_group = adw::PreferencesGroup::new();
    combo_group.add(&span_combo);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&combo_group);
    body.append(&period_row);
    body.append(&kinds);
    body.append(&measures);
    body.append(&list);
    let shown = {
        let (period, span) = (period.clone(), span.clone());
        move || period.get().unwrap_or_else(|| ChartPeriod::now(span.get()))
    };
    let refresh: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let f: Rc<dyn Fn()> = {
        let (env, span, limit, hemisphere, measure, kind, generation, title, forward, period_row, list, shown) = (
            env.clone(),
            span.clone(),
            limit.clone(),
            hemisphere.clone(),
            measure.clone(),
            kind.clone(),
            generation.clone(),
            title.clone(),
            forward.clone(),
            period_row.clone(),
            list.clone(),
            shown.clone(),
        );
        Rc::new(move || {
            let current = shown();
            period_row.set_visible(span.get() != ChartSpan::All);
            title.set_text(&current.title(hemisphere.get()));
            forward.set_sensitive(current.has_next(Local::now().timestamp() as f64));
            generation.set(generation.get() + 1);
            let mine = generation.get();
            let (k, l, m, sp) = (kind.get(), limit.get(), measure.get(), span.get());
            let (env2, list, generation, hemisphere) =
                (env.clone(), list.clone(), generation.clone(), hemisphere.clone());
            let show = move |rows: Vec<ChartRow>| {
                if generation.get() != mine {
                    return;
                }
                show_chart(&env2, &list, rows, k, m, sp, current.title(hemisphere.get()));
            };
            if sp == ChartSpan::All && k == ChartKind::Albums && m == ChartMeasure::Plays {
                let (client, scope) = (env.client(), env.app.library_scope());
                env.load(
                    async move {
                        let frequent = client
                            .albums_in("frequent", ((l * 3) as i64).min(500), 0, &scope, None)
                            .await
                            .unwrap_or_default();
                        charts::merging_copies(&frequent)
                            .into_iter()
                            .take(l)
                            .map(|a| ChartRow {
                                id: a.id.clone(),
                                title: a.name.clone(),
                                subtitle: a.artist.clone(),
                                plays: a.play_count.unwrap_or(0) as usize,
                                song_id: None,
                                album_id: Some(a.id.clone()),
                                artist_id: a.artist_id.clone(),
                                cover_art: a.cover_art.clone(),
                                seconds: 0,
                            })
                            .collect::<Vec<_>>()
                    },
                    show,
                );
            } else {
                with_plays(
                    &env,
                    move |plays| match k {
                        ChartKind::Tracks => charts::top_tracks(plays, &current, l, m),
                        ChartKind::Albums => charts::top_albums(plays, &current, l, m),
                        ChartKind::Artists => charts::top_artists(plays, &current, l, m),
                    },
                    show,
                );
            }
        })
    };
    *refresh.borrow_mut() = Some(f.clone());
    for (option, name) in [
        (ChartKind::Tracks, "Tracks"),
        (ChartKind::Albums, "Albums"),
        (ChartKind::Artists, "Artists"),
    ] {
        let toggle = gtk::ToggleButton::with_label(name);
        if let Some(first) = kinds.first_child().and_then(|c| c.downcast::<gtk::ToggleButton>().ok()) {
            toggle.set_group(Some(&first));
        }
        toggle.set_active(option == kind.get());
        let (k, r) = (kind.clone(), f.clone());
        toggle.connect_toggled(move |t| {
            if t.is_active() {
                k.set(option);
                r();
            }
        });
        kinds.append(&toggle);
    }
    for (option, name, raw) in [
        (ChartMeasure::Plays, "Plays", "plays"),
        (ChartMeasure::Minutes, "Minutes", "minutes"),
    ] {
        let toggle = gtk::ToggleButton::with_label(name);
        if let Some(first) = measures
            .first_child()
            .and_then(|c| c.downcast::<gtk::ToggleButton>().ok())
        {
            toggle.set_group(Some(&first));
        }
        toggle.set_active(option == measure.get());
        let (m, r, s) = (measure.clone(), f.clone(), settings.clone());
        toggle.connect_toggled(move |t| {
            if t.is_active() {
                m.set(option);
                s.set("charts.measure", raw.to_string());
                r();
            }
        });
        measures.append(&toggle);
    }
    let (p, s, r) = (period.clone(), shown.clone(), f.clone());
    back.connect_clicked(move |_| {
        p.set(Some(s().offset(-1)));
        r();
    });
    let (p, s, r) = (period.clone(), shown.clone(), f.clone());
    forward.connect_clicked(move |_| {
        p.set(Some(s().offset(1)));
        r();
    });
    let (sp, p, r, st) = (span.clone(), period.clone(), f.clone(), settings.clone());
    span_combo.connect_selected_notify(move |c| {
        let chosen = ChartSpan::ALL[(c.selected() as usize).min(5)];
        sp.set(chosen);
        st.set("charts.span", chosen.raw().to_string());
        p.set(None);
        r();
    });
    let r = f.clone();
    let last = Rc::new(Cell::new(usize::MAX));
    let a = app.clone();
    env.hub.watch(&body, move |_, _| {
        let n = a.history.count();
        if last.replace(n) != n {
            r();
        }
    });
    let (l, h, r, st) = (limit.clone(), hemisphere.clone(), f.clone(), settings.clone());
    let options = menus::menu_button("emblem-system-symbolic", &["flat"], "", move || {
        let (l1, r1, s1) = (l.clone(), r.clone(), st.clone());
        let (h2, r2, s2) = (h.clone(), r.clone(), st.clone());
        vec![vec![
            menus::choice(
                "Length",
                charts::LIMITS
                    .iter()
                    .map(|n| (n.to_string(), format!("Top {n}")))
                    .collect(),
                &l.get().to_string(),
                move |v| {
                    let n: usize = v.parse().unwrap_or(25);
                    l1.set(n);
                    s1.set("charts.limit", n as i64);
                    r1();
                },
            ),
            menus::choice(
                "Hemisphere",
                vec![
                    ("north".into(), "Northern Hemisphere".into()),
                    ("south".into(), "Southern Hemisphere".into()),
                ],
                if h.get() == Hemisphere::South { "south" } else { "north" },
                move |v| {
                    h2.set(if v == "south" {
                        Hemisphere::South
                    } else {
                        Hemisphere::North
                    });
                    s2.set("charts.hemisphere", v);
                    r2();
                },
            ),
        ]]
    });
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let heading = label("Charts", &["heading"]);
    heading.set_hexpand(true);
    header.append(&heading);
    header.append(&options);
    let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
    section.append(&header);
    section.append(&body);
    f();
    section
}

fn show_chart(
    env: &Env,
    list: &gtk::ListBox,
    rows: Vec<ChartRow>,
    kind: ChartKind,
    measure: ChartMeasure,
    span: ChartSpan,
    period_title: String,
) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    if rows.is_empty() {
        let l = label(
            &if span == ChartSpan::All {
                "Nothing played yet.".to_string()
            } else {
                format!("Nothing played in this {}.", span.title().to_lowercase())
            },
            &["dim"],
        );
        margins(&l, 24, 24);
        list.set_placeholder(Some(&l));
        return;
    }
    let rows = Rc::new(rows);
    for (index, row) in rows.iter().enumerate() {
        let artwork = ArtworkView::new(
            Some(40),
            if kind == ChartKind::Artists {
                Shape::Round
            } else {
                Shape::Thumb
            },
        );
        artwork.show(env, row.cover_art.as_deref(), Size::Thumb, &row.title);
        let number = label(&(index + 1).to_string(), &["heading", "dim"]);
        number.set_width_chars(3);
        number.set_xalign(1.0);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 2);
        names.append(&components::ellipsized(&row.title, &[]));
        if let Some(s) = &row.subtitle {
            names.append(&components::ellipsized(s, &["caption", "dim"]));
        }
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.append(&number);
        line.append(&artwork.root);
        line.append(&names);
        line.append(&label(
            &if measure == ChartMeasure::Minutes {
                charts::listened(row.seconds)
            } else {
                plays_text(row.plays)
            },
            &["song-meta"],
        ));
        margins(&line, 12, 6);
        if kind == ChartKind::Tracks {
            let (e, list_rows, t) = (env.clone(), rows.clone(), format!("Charts · {period_title}"));
            let play = components::icon_button(
                "media-playback-start-symbolic",
                &["flat", "circular"],
                "Play from Here",
                move || {
                    play_ids(
                        &e,
                        list_rows[index..].iter().filter_map(|r| r.song_id.clone()).collect(),
                        &t,
                    )
                },
            );
            play.set_valign(gtk::Align::Center);
            line.append(&play);
        }
        let item = gtk::ListBoxRow::new();
        item.set_child(Some(&line));
        let (e, r) = (env.clone(), row.clone());
        item.connect_activate(move |_| {
            e.open(Destination::Listening(Box::new(match kind {
                ChartKind::Tracks => song_subject(&r, None),
                ChartKind::Albums => album_subject(&r),
                ChartKind::Artists => artist_subject(&r),
            })))
        });
        list.append(&item);
    }
    list.connect_row_activated(|_, row| row.emit_activate());
}
