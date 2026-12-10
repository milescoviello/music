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

mod overview;
mod subject;
mod top_charts;

pub use overview::*;
pub use subject::*;
pub use top_charts::*;

const TINT: (f64, f64, f64) = (0.98, 0.28, 0.36);

// MARK: Little pieces (Swift: `ListeningUI`)

pub fn grouped(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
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
