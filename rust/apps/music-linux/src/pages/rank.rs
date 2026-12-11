//! Rank Songs: two songs side by side, the better one picked, and the ranking the picks
//! make. (Swift: `CompareView`.)

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use music_core::models::Song;
use music_engine::opinion_store::OpinionStore;
use music_engine::opinions::{self, Item, Outcome, PLACED_AT, Source};

use super::opinions::{RankScope, action_row, hear, wins};
use crate::artwork::{ArtworkView, Shape, Size};
use crate::components::{self, ellipsized, label};
use crate::env::Env;
use crate::page::{self, Page, PageOptions};

struct CompareState {
    source: Cell<Source>,
    songs: RefCell<Vec<Song>>,
    pair: RefCell<Option<(Item, Item)>>,
    made: RefCell<Vec<(String, (Item, Item))>>,
}

pub fn compare_page(env: &Env, scope: RankScope) -> Page {
    let app = env.app.clone();
    let (source, sources, title) = match &scope {
        RankScope::All => (
            Source::Close,
            vec![Source::Close, Source::Played, Source::Queue],
            "Rank Songs".to_string(),
        ),
        RankScope::Album { name, .. } => (
            Source::Album,
            vec![Source::Album, Source::Close, Source::Played, Source::Queue],
            name.clone(),
        ),
        RankScope::Artist { name, .. } => (
            Source::Artist,
            vec![Source::Artist, Source::Close, Source::Played, Source::Queue],
            name.clone(),
        ),
        RankScope::Queue => (
            Source::Queue,
            vec![Source::Close, Source::Played, Source::Queue],
            "Rank Against the Queue".to_string(),
        ),
    };
    let state = Rc::new(CompareState {
        source: Cell::new(source),
        songs: RefCell::new(Vec::new()),
        pair: RefCell::new(None),
        made: RefCell::new(Vec::new()),
    });
    let picking = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let ranking = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let stack = gtk::Stack::new();
    stack.add_named(&picking, Some("pick"));
    stack.add_named(&ranking, Some("ranking"));
    let undo = components::icon_button("edit-undo-symbolic", &["flat"], "Undo the last pick", || {});
    undo.set_sensitive(false);
    let source_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    source_row.add_css_class("linked");
    source_row.set_halign(gtk::Align::Center);

    let show_pair: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let next: Rc<dyn Fn()> = {
        let (env, state, show_pair) = (env.clone(), state.clone(), show_pair.clone());
        Rc::new(move || {
            let app = &env.app;
            let (queue_songs, current): (Vec<Song>, Option<Song>) = app
                .engine()
                .and_then(|e| {
                    e.ask(|e| {
                        let q = e.playback.queue();
                        (
                            q.up_next().into_iter().chain(q.earlier()).take(500).collect(),
                            q.current().cloned(),
                        )
                    })
                })
                .unwrap_or_default();
            let first = (state.source.get() == Source::Queue)
                .then(|| current.map(|c| Item::song(&c)))
                .flatten();
            let pool = match state.source.get() {
                Source::Album | Source::Artist => app.opinions.pool(app, state.source.get(), &state.songs.borrow()),
                Source::Queue => app.opinions.pool(app, Source::Queue, &queue_songs),
                s => app.opinions.pool(app, s, &[]),
            };
            *state.pair.borrow_mut() = app.opinions.next_pair(app, &pool, first.as_ref());
            if let Some(f) = show_pair.borrow().clone() {
                f();
            }
        })
    };
    let choose: Rc<dyn Fn(Outcome)> = {
        let (app, state, undo, next) = (app.clone(), state.clone(), undo.clone(), next.clone());
        Rc::new(move |result: Outcome| {
            let Some(pair) = state.pair.borrow().clone() else {
                return;
            };
            let id = OpinionStore::pick(&app, &pair.0, &pair.1, result, state.source.get());
            state.made.borrow_mut().push((id, pair));
            undo.set_sensitive(true);
            next();
        })
    };
    let card = {
        let (env, choose) = (env.clone(), choose.clone());
        move |item: &Item, result: Outcome| -> gtk::Widget {
            let artwork = ArtworkView::new(Some(220), Shape::Card);
            artwork.show(
                &env,
                item.cover_art.as_deref(),
                Size::Card,
                item.album.as_deref().unwrap_or(&item.title),
            );
            let (e, song) = (env.clone(), item.as_song());
            let play = components::icon_button("media-playback-start-symbolic", &["circular", "osd"], "", move || {
                hear(&e, song.clone())
            });
            let e = env.clone();
            let ahead = components::button("+30s", &["flat"], move || e.command(|p| p.skip_by(30.0)));
            ahead.set_tooltip_text(Some("Thirty seconds on"));
            let (id, t) = (item.id.clone(), item.title.clone());
            env.playback.watch(&play, move |b, s| {
                let playing = s.current.as_ref().is_some_and(|c| c.id == id);
                b.set_icon_name(if playing && s.is_playing {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                });
                b.set_tooltip_text(Some(&if playing && s.is_playing {
                    "Pause".to_string()
                } else {
                    format!("Play “{t}”")
                }));
                ahead.set_visible(playing);
            });
            let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            controls.append(&play);
            controls.set_halign(gtk::Align::Center);
            let title = label(&item.title, &["heading"]);
            title.set_wrap(true);
            title.set_justify(gtk::Justification::Center);
            title.set_lines(2);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_xalign(0.5);
            let artist = ellipsized(item.artist.as_deref().unwrap_or(""), &["dim-label"]);
            artist.set_xalign(0.5);
            let c = choose.clone();
            let this = components::button("This One", &["suggested-action", "pill"], move || c(result));
            this.set_halign(gtk::Align::Center);
            let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
            artwork.root.set_halign(gtk::Align::Center);
            column.append(&artwork.root);
            column.append(&controls);
            column.append(&title);
            column.append(&artist);
            column.append(&this);
            column.set_hexpand(true);
            column.upcast()
        }
    };
    let show: Rc<dyn Fn()> = {
        let (app, state, picking, choose) = (app.clone(), state.clone(), picking.clone(), choose.clone());
        Rc::new(move || {
            while let Some(c) = picking.first_child() {
                picking.remove(&c);
            }
            let Some((a, b)) = state.pair.borrow().clone() else {
                let why = match state.source.get() {
                    Source::Queue => "Put some songs in the queue first.",
                    Source::Played => "Songs show up here once you have played them a few times.",
                    Source::Close => "Songs with a score show up here: rate a few, or pick from the most played.",
                    Source::Album | Source::Artist => "Not enough songs here to compare.",
                };
                picking.append(&page::status(
                    "view-sort-descending-symbolic",
                    "Nothing to Compare",
                    Some(why),
                ));
                return;
            };
            let built = app.opinions.built();
            let picks = built.ledger.picks.iter().filter(|p| p.result != Outcome::Skip).count();
            let placed = built.ranking.order.len();
            let question = label("Which is better?", &["title-3"]);
            question.set_halign(gtk::Align::Center);
            picking.append(&question);
            let cards = gtk::Box::new(gtk::Orientation::Horizontal, 24);
            cards.set_homogeneous(true);
            cards.append(&card(&a, Outcome::A));
            cards.append(&card(&b, Outcome::B));
            picking.append(&cards);
            let more = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let (c1, c2) = (choose.clone(), choose.clone());
            more.append(&components::button("About the Same", &[], move || c1(Outcome::Tie)));
            more.append(&components::button("Can't Say", &[], move || c2(Outcome::Skip)));
            more.set_halign(gtk::Align::Center);
            picking.append(&more);
            let counts = label(
                &format!(
                    "{picks} pick{} · {placed} song{} placed · from {}",
                    if picks == 1 { "" } else { "s" },
                    if placed == 1 { "" } else { "s" },
                    state.source.get().title().to_lowercase()
                ),
                &["dim-label", "caption"],
            );
            counts.set_halign(gtk::Align::Center);
            picking.append(&counts);
        })
    };
    *show_pair.borrow_mut() = Some(show.clone());
    let mut first_toggle: Option<gtk::ToggleButton> = None;
    for option in sources {
        let toggle = gtk::ToggleButton::with_label(option.title());
        if let Some(f) = &first_toggle {
            toggle.set_group(Some(f));
        } else {
            first_toggle = Some(toggle.clone());
        }
        toggle.set_active(option == state.source.get());
        let (st, n) = (state.clone(), next.clone());
        toggle.connect_toggled(move |t| {
            if t.is_active() && st.source.get() != option {
                st.source.set(option);
                n();
            }
        });
        source_row.append(&toggle);
    }
    let (app2, st, sh) = (app.clone(), state.clone(), show.clone());
    let u = undo.clone();
    undo.connect_clicked(move |_| {
        let Some((id, pair)) = st.made.borrow_mut().pop() else {
            return;
        };
        OpinionStore::unpick(&app2, &id);
        u.set_sensitive(!st.made.borrow().is_empty());
        *st.pair.borrow_mut() = Some(pair);
        sh();
    });
    let show_ranking: Rc<dyn Fn()> = {
        let (env, state, ranking) = (env.clone(), state.clone(), ranking.clone());
        Rc::new(move || {
            while let Some(c) = ranking.first_child() {
                ranking.remove(&c);
            }
            let app = &env.app;
            let all = app.opinions.ranked();
            let here: Option<HashSet<opinions::Subject>> = (!state.songs.borrow().is_empty())
                .then(|| state.songs.borrow().iter().map(|s| Item::song(s).subject()).collect());
            let shown: Vec<_> = match &here {
                Some(subjects) => all
                    .into_iter()
                    .filter(|(i, _)| subjects.contains(&i.subject()))
                    .collect(),
                None => all,
            };
            let built = app.opinions.built();
            let waiting: Vec<Item> = match &here {
                Some(subjects) => state
                    .songs
                    .borrow()
                    .iter()
                    .map(Item::song)
                    .filter(|i| subjects.contains(&i.subject()) && built.ranking.score(&i.subject()).is_none())
                    .collect(),
                None => Vec::new(),
            };
            if shown.is_empty() && waiting.is_empty() {
                ranking.append(&page::status(
                    "view-sort-descending-symbolic",
                    "No Ranking Yet",
                    Some(&format!(
                        "Pick between songs to rank them: a song is placed after {PLACED_AT} picks."
                    )),
                ));
                return;
            }
            let line = |item: &Item, place: Option<usize>| -> adw::ActionRow {
                let entry = built.ranking.entry(&item.subject()).cloned();
                let row = action_row(&item.title, item.artist.as_deref());
                let artwork = ArtworkView::new(Some(37), Shape::Thumb);
                artwork.show(
                    &env,
                    item.cover_art.as_deref(),
                    Size::Thumb,
                    item.album.as_deref().unwrap_or(&item.title),
                );
                row.add_prefix(&label(
                    &place.map(|p| p.to_string()).unwrap_or_else(|| "–".into()),
                    &["song-number"],
                ));
                row.add_prefix(&artwork.root);
                let mut text = entry
                    .as_ref()
                    .and_then(|e| e.score)
                    .map(opinions::text)
                    .or_else(|| app.opinions.score_of(app, item, 0).map(|s| s.text()))
                    .unwrap_or_default();
                if let Some(e) = entry.as_ref().filter(|e| e.games > 0) {
                    text += &format!("  {} of {}", wins(e.wins), e.games);
                }
                row.add_suffix(&label(&text, &["dim-label", "numeric"]));
                let (e, song) = (env.clone(), item.as_song());
                let menu = crate::menus::menu_button("view-more-symbolic", &["flat"], "", move || {
                    crate::actions::song(&e, &song, true, true, true)
                });
                menu.set_valign(gtk::Align::Center);
                row.add_suffix(&menu);
                row.set_activatable(true);
                let (e, song) = (env.clone(), item.as_song());
                row.connect_activated(move |_| hear(&e, song.clone()));
                row
            };
            if !shown.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_description(Some(&format!("A song is placed after {PLACED_AT} picks. Its score here is where its picks put it; one you gave it yourself comes first everywhere else.")));
                for (index, (item, entry)) in shown.iter().take(1000).enumerate() {
                    group.add(&line(
                        item,
                        Some(if here.is_none() {
                            entry.rank.unwrap_or(index + 1)
                        } else {
                            index + 1
                        }),
                    ));
                }
                ranking.append(&group);
            }
            if !waiting.is_empty() {
                let group = adw::PreferencesGroup::new();
                group.set_title("Not Placed Yet");
                for item in &waiting {
                    group.add(&line(item, None));
                }
                ranking.append(&group);
            }
        })
    };
    let pick = gtk::ToggleButton::with_label("Pick");
    let ranked = gtk::ToggleButton::with_label("Ranking");
    ranked.set_group(Some(&pick));
    pick.set_active(true);
    let (sk, u, sr, shr) = (stack.clone(), undo.clone(), source_row.clone(), show_ranking.clone());
    ranked.connect_toggled(move |r| {
        sk.set_visible_child_name(if r.is_active() { "ranking" } else { "pick" });
        u.set_visible(!r.is_active());
        sr.set_visible(!r.is_active());
        if r.is_active() {
            shr();
        }
    });
    let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    switcher.add_css_class("linked");
    switcher.set_halign(gtk::Align::Center);
    switcher.append(&pick);
    switcher.append(&ranked);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.append(&switcher);
    body.append(&source_row);
    body.append(&stack);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    let page = page::make(
        &title,
        &body,
        PageOptions {
            scrolls: true,
            clamp: Some(900),
            heading: true,
            tag: None,
        },
    );
    page.header.pack_end(&undo);
    // While this is open, a song played to judge it does not count as a play's skip.
    let e = env.clone();
    body.connect_map(move |_| e.command(|p| p.is_comparing = true));
    let e = env.clone();
    body.connect_unmap(move |_| e.command(|p| p.is_comparing = false));
    env.command(|p| p.is_comparing = true);
    let (e, st, n, sh) = (env.clone(), state.clone(), next.clone(), show.clone());
    let client = env.client();
    let app = env.app.clone();
    let scope2 = scope.clone();
    env.load(
        async move {
            match scope2 {
                RankScope::Album { id, .. } => client
                    .album_detail(&id)
                    .await
                    .ok()
                    .and_then(|d| d.song)
                    .unwrap_or_default(),
                RankScope::Artist { id, .. } => {
                    let theirs = client.artist_songs(&id).await.unwrap_or_default();
                    music_engine::station_service::keeping(&app, theirs, &app.library_scope()).await
                }
                _ => Vec::new(),
            }
        },
        move |songs| {
            *st.songs.borrow_mut() = songs;
            n();
            let a = e.app.clone();
            e.app.runtime.spawn(async move { OpinionStore::sync(&a, false).await });
        },
    );
    sh();
    page
}
