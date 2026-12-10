//! The Stats page. (Swift: `StatsPage`.)

use super::*;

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
        charts_section(env, None).upcast_ref(),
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
            if let Some(last) = scan.as_ref().and_then(|s| s.last_scan.clone())
                && let Some(d) = music_core::server_date::ServerDate::parse(Some(&last))
            {
                value(
                    "Last scan",
                    &d.with_timezone(&Local).format("%b %-d, %Y at %-I:%M %p").to_string(),
                );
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
            if let Ok(file) = result
                && let Some(path) = file.path()
            {
                let _ = std::fs::write(path, &csv);
            }
        },
    );
}
