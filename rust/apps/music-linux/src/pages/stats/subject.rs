//! One subject's listening, and one day's plays. (Swift: `ListeningPage`, `ListeningDayPage`.)

use super::*;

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
    if let (SubjectKind::Song, Some(id)) = (subject.kind, subject.song_id.clone()) {
        body.append(&song_energy(env, id));
    }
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
            if s2.kind == SubjectKind::Song
                && let (Some(id), Some(name)) = (focus.album_id.clone(), focus.album.clone())
            {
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

/// A song's loudness over its length, from its analysis: where it builds and where it rests.
fn song_energy(env: &Env, song_id: String) -> gtk::Widget {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 6);
    section.append(&label("Energy Over the Song", &["heading"]));
    let caption = label("Estimated from the audio", &["caption", "dim"]);
    section.append(&caption);
    let energy: std::rc::Rc<std::cell::RefCell<Option<music_core::analysis::Curve>>> = Default::default();
    let area = {
        let energy = energy.clone();
        crate::analysis_pane::charts::area(70, move |cr, w, h| {
            if let Some(curve) = energy.borrow().as_ref() {
                let floor = curve.values.iter().cloned().fold(f32::MAX, f32::min).max(-60.0);
                let top = curve.values.iter().cloned().fold(f32::MIN, f32::max);
                crate::analysis_pane::charts::curve(cr, w, h, curve, floor, top);
            }
        })
    };
    section.append(&area);
    let app = env.app.clone();
    env.load(
        async move { app.sonic.analysis(&app, &song_id).await.ok() },
        move |found| match found.as_ref().and_then(|f| f.analysis()) {
            Some(analysis) => {
                *energy.borrow_mut() = Some(analysis.energy.clone());
                area.queue_draw();
            }
            None => caption.set_text("No analysis of this song yet"),
        },
    );
    section.upcast()
}
