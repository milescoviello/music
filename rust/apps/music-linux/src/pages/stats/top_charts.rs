//! The charts of most played, by span and period. (Swift: `ChartsPage.section`.)

use super::*;
use crate::row_actions::RowActions;

#[derive(Clone, Copy, PartialEq)]
pub enum ChartKind {
    Tracks,
    Albums,
    Artists,
}

/// One kind of chart as a page of its own: Top Tracks, Top Albums, Top Artists.
pub fn charts_page(env: &Env, kind: ChartKind) -> Page {
    let title = match kind {
        ChartKind::Tracks => "Top Tracks",
        ChartKind::Albums => "Top Albums",
        ChartKind::Artists => "Top Artists",
    };
    let section = charts_section(env, Some(kind));
    section.set_margin_start(12);
    section.set_margin_end(12);
    section.set_margin_bottom(24);
    page::make(
        title,
        &section,
        PageOptions {
            clamp: Some(900),
            ..PageOptions::default()
        },
    )
}

/// The charts, all three kinds to switch between, or only `only`.
pub fn charts_section(env: &Env, only: Option<ChartKind>) -> gtk::Box {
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
    let kind = Rc::new(Cell::new(only.unwrap_or(ChartKind::Tracks)));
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
    kinds.set_visible(only.is_none());
    let measures = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    measures.add_css_class("linked");
    measures.set_halign(gtk::Align::Center);
    let list = gtk::ListBox::new();
    let actions = RowActions::on(&list);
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
        let (env, span, limit, hemisphere, measure, kind, generation, title, forward, period_row, list, shown, actions) = (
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
            actions.clone(),
        );
        Rc::new(move || {
            let current = shown();
            period_row.set_visible(span.get() != ChartSpan::All);
            title.set_text(&current.title(hemisphere.get()));
            forward.set_sensitive(current.has_next(Local::now().timestamp() as f64));
            generation.set(generation.get() + 1);
            let mine = generation.get();
            let (k, l, m, sp) = (kind.get(), limit.get(), measure.get(), span.get());
            let (env2, list, actions, generation, hemisphere) = (
                env.clone(),
                list.clone(),
                actions.clone(),
                generation.clone(),
                hemisphere.clone(),
            );
            let show = move |rows: Vec<ChartRow>| {
                if generation.get() != mine {
                    return;
                }
                show_chart(&env2, &list, &actions, rows, k, m, sp, current.title(hemisphere.get()));
            };
            // All time too from the whole play log: the server's album counts were one copy's,
            // and only what was scrobbled to it.
            with_plays(
                &env,
                move |plays| match k {
                    ChartKind::Tracks => charts::top_tracks(plays, &current, l, m),
                    ChartKind::Albums => charts::top_albums(plays, &current, l, m),
                    ChartKind::Artists => charts::top_artists(plays, &current, l, m),
                },
                show,
            );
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
    let heading = label(if only.is_none() { "Charts" } else { "" }, &["heading"]);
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
    actions: &RowActions,
    rows: Vec<ChartRow>,
    kind: ChartKind,
    measure: ChartMeasure,
    span: ChartSpan,
    period_title: String,
) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    actions.clear();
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
        actions.add(&item, move || {
            e.open(Destination::Listening(Box::new(match kind {
                ChartKind::Tracks => song_subject(&r, None),
                ChartKind::Albums => album_subject(&r),
                ChartKind::Artists => artist_subject(&r),
            })))
        });
        list.append(&item);
    }
}
