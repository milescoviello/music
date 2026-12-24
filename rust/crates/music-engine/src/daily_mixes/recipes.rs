use super::*;

pub(super) async fn samples(app: &App) -> Vec<Sample> {
    let history = app.history.clone();
    let mut samples = tokio::task::spawn_blocking(move || {
        history.wait_loaded();
        history
            .plays()
            .iter()
            .map(|p| Sample {
                song_id: p.song_id.clone(),
                artist: p.artist.clone(),
                genre: p.genre.clone(),
                at: Date(p.at.0),
                weight: 1.0,
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    if samples.len() >= 40 {
        return samples;
    }
    for song in app.native.most_played(200).await.unwrap_or_default() {
        let (Some(artist), Some(count)) = (song.artist.clone(), song.play_count) else {
            continue;
        };
        if count <= 0 {
            continue;
        }
        let at = song
            .play_date
            .map(|d| Date(d.timestamp() as f64 - REFERENCE_OFFSET))
            .unwrap_or_else(Date::now);
        samples.push(Sample {
            song_id: song.id.clone(),
            artist,
            genre: None,
            at,
            weight: count as f64,
        });
    }
    samples
}

pub async fn rank_plays(app: &App) -> Vec<Played> {
    let (most, recent) = tokio::join!(app.native.most_played(500), app.native.recently_played(500));
    let counted: Vec<_> = most
        .unwrap_or_default()
        .into_iter()
        .chain(recent.unwrap_or_default())
        .collect();
    if counted.is_empty() {
        return Vec::new();
    }
    let history = app.history.clone();
    let skipped = app.skip_penalties();
    let total = counted.len();
    let ranked = tokio::task::spawn_blocking(move || {
        history.wait_loaded();
        let local: Vec<Sample> = history
            .plays()
            .iter()
            .map(|p| Sample {
                song_id: p.song_id.clone(),
                artist: p.artist.clone(),
                genre: p.genre.clone(),
                at: Date(p.at.0),
                weight: 1.0,
            })
            .collect();
        let counted: Vec<Counted> = counted
            .iter()
            .map(|s| Counted {
                id: s.id.clone(),
                title: s.title.clone(),
                artist: s.artist.clone(),
                plays: crate::play_counts::song_named(&s.title, s.artist.as_deref(), s.play_count) as i64,
                last_played: s.play_date.map(|d| Date(d.timestamp() as f64 - REFERENCE_OFFSET)),
            })
            .collect();
        mix::heavy_rotation(&counted, &local, &skipped, Date::now())
    })
    .await
    .unwrap_or_default();
    app.log(
        "mixes",
        &format!("played: {total} counted copies, {} songs ranked", ranked.len()),
    );
    ranked
}

pub(super) async fn artist_candidates(app: &App, artists: &[String], scope: &LibraryScope) -> Vec<Song> {
    let client = api(app);
    let lists = futures::future::join_all(artists.iter().map(|artist| {
        let client = client.clone_for_tasks();
        let artist = artist.clone();
        let scope = scope.clone();
        async move {
            let mut songs = keeping(app, client.top_songs(&artist, 8).await.unwrap_or_default(), &scope).await;
            if songs.len() < 3 {
                let extra = client
                    .search_in(&artist, 8, 12, 12, &scope)
                    .await
                    .ok()
                    .and_then(|r| r.song)
                    .unwrap_or_default();
                songs.extend(
                    extra
                        .into_iter()
                        .filter(|s| s.artist.as_deref() == Some(artist.as_str())),
                );
            }
            songs
        }
    }))
    .await;
    lists.into_iter().flatten().collect()
}

pub(super) async fn top_genres(
    app: &App,
    samples: &[Sample],
    candidates: &[Song],
    scope: &LibraryScope,
    limit: usize,
) -> Vec<String> {
    let scored = mix::ranked(&mix::genre_scores(samples, Date::now()), limit);
    if !scored.is_empty() {
        return scored;
    }
    let mut counts: HashMap<String, i64> = HashMap::new();
    for genre in candidates
        .iter()
        .filter_map(music_core::genre::song_main_genre)
        .filter(|g| !g.is_empty())
    {
        *counts.entry(genre).or_insert(0) += 1;
    }
    let mut from_candidates: Vec<(String, i64)> = counts.into_iter().collect();
    from_candidates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if !from_candidates.is_empty() {
        return from_candidates.into_iter().take(limit).map(|(g, _)| g).collect();
    }
    let mut genres = api(app).genres(scope).await.unwrap_or_default();
    genres.sort_by_key(|item| std::cmp::Reverse(item.song_count.unwrap_or(0)));
    genres.into_iter().take(limit).map(|g| g.value).collect()
}

pub(super) async fn heavy_rotation(
    app: &App,
    played: &[Played],
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let mut generator = DayRandom::new(day, 1);
    let picked = mix::pick_played(played, 30, 60, 3, used, identities, &mut generator);
    let chosen: Vec<Song> = songs_for(app, &picked, scope).await.into_iter().take(25).collect();
    app.log(
        "mixes",
        &format!(
            "heavy: {} played songs ranked, {} picked, {} chosen",
            played.len(),
            picked.len(),
            chosen.len()
        ),
    );
    if !(chosen.len() >= MINIMUM_TRACKS || (!used.is_empty() && !chosen.is_empty())) {
        return None;
    }
    Some(Mix::new("heavy", "Heavy Rotation", &first_artists(&chosen), chosen))
}

pub(super) fn first_artists(songs: &[Song]) -> String {
    let mut artists: Vec<&str> = Vec::new();
    for a in songs.iter().filter_map(|s| s.artist.as_deref()) {
        if !artists.contains(&a) {
            artists.push(a);
        }
    }
    artists.into_iter().take(3).collect::<Vec<_>>().join(", ")
}

pub(super) async fn songs_for(app: &App, picked: &[Played], scope: &LibraryScope) -> Vec<Song> {
    let mut copies: Vec<Option<String>> = picked.iter().map(|p| p.ids.first().cloned()).collect();
    if let Some(library_id) = scope.folder_id() {
        let all: Vec<String> = picked.iter().flat_map(|p| p.ids.clone()).collect();
        let inside = app
            .native
            .song_ids_in_library(&all, library_id)
            .await
            .unwrap_or_default();
        copies = picked
            .iter()
            .map(|p| p.ids.iter().find(|id| inside.contains(*id)).cloned())
            .collect();
    }
    let client = api(app);
    let ids: Vec<String> = copies.iter().flatten().cloned().collect();
    let by_id: HashMap<String, Song> = client
        .songs(&ids)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|song| (song.id.clone(), song))
        .collect();
    let found = futures::future::join_all(picked.iter().zip(copies).map(|(entry, id)| {
        let client = client.clone_for_tasks();
        let scope = scope.clone();
        let entry = entry.clone();
        let known = id.map(|id| by_id.get(&id).cloned());
        async move {
            if let Some(known) = known {
                return known;
            }
            let query = format!("{} {}", entry.title, entry.artist.clone().unwrap_or_default());
            let results = client.search_in(&query, 0, 0, 8, &scope).await.ok()?;
            results
                .song
                .unwrap_or_default()
                .into_iter()
                .find(|s| mix::song_identity(s) == entry.identity())
        }
    }))
    .await;
    found.into_iter().flatten().collect()
}

pub(super) fn chart_rotation(
    app: &App,
    artists: &[String],
    recent: &HashSet<String>,
    candidates: &[Song],
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    if artists.is_empty() || candidates.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 1);
    let ordered: Vec<Song> = candidates
        .iter()
        .filter(|s| !recent.contains(&s.id))
        .chain(candidates.iter().filter(|s| recent.contains(&s.id)))
        .cloned()
        .collect();
    let chosen = mix::choose(&ordered, 25, 3, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!(
            "heavy: {} artists, {} candidates, {} chosen",
            artists.len(),
            candidates.len(),
            chosen.len()
        ),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    let subtitle = artists.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    Some(Mix::new("heavy", "Heavy Rotation", &subtitle, chosen))
}

pub(super) async fn deep_cuts(
    app: &App,
    artists: &[String],
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let client = api(app);
    let lists = futures::future::join_all(artists.iter().take(4).map(|artist| {
        let client = client.clone_for_tasks();
        let scope = scope.clone();
        let artist = artist.clone();
        async move {
            let found = client
                .search_in(&artist, 0, 0, 60, &scope)
                .await
                .ok()
                .and_then(|r| r.song)
                .unwrap_or_default();
            let needle = artist.to_lowercase();
            found
                .into_iter()
                .filter(|s| {
                    crate::play_counts::song(s) == 0
                        && s.artist.as_deref().is_some_and(|a| a.to_lowercase().contains(&needle))
                })
                .collect::<Vec<_>>()
        }
    }))
    .await;
    let pool: Vec<Song> = lists.into_iter().flatten().collect();
    if pool.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 4);
    let chosen = mix::choose(&pool, 25, 4, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("deep cuts: {} candidates, {} chosen", pool.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new("deep", "Deep Cuts", "Unplayed, by artists you know", chosen))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn artist_radio(
    app: &Arc<App>,
    artist: &str,
    index: i64,
    context: &Context,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let key = mix::artist_key(Some(artist));
    let seeds: Vec<String> = context
        .played
        .iter()
        .filter(|p| mix::artist_key(p.artist.as_deref()) == key)
        .take(3)
        .filter_map(|p| p.ids.first().cloned())
        .collect();
    if !seeds.is_empty()
        && let Some(sonic) = app.sonic.radio(app, &seeds, &[], 150, false).await
    {
        let pool = keeping(app, sonic, scope).await;
        let mut generator = DayRandom::new(day, 400 + index as u64);
        let chosen = mix::pick_radio(
            &pool,
            &context.affinity,
            25,
            3,
            1.0 / 3.0,
            used,
            identities,
            &mut generator,
        );
        app.log(
            "mixes",
            &format!(
                "radio “{artist}”: sonic, {} candidates, {} chosen",
                pool.len(),
                chosen.len()
            ),
        );
        if chosen.len() >= MINIMUM_TRACKS {
            return Some(Mix::new(
                &format!("radio-{index}"),
                &format!("{artist} Radio"),
                "Sounds like them, from what you play",
                chosen,
            ));
        }
    }
    let client = api(app);
    let top = client.top_songs(artist, 4).await.unwrap_or_default();
    let seed = top.first()?.clone();
    let mut pool = top;
    pool.extend(client.similar_songs(&seed.id, 60).await.unwrap_or_default());
    let pool = keeping(app, pool, scope).await;
    if pool.len() <= 4 {
        return None;
    }
    let mut generator = DayRandom::new(day, 400 + index as u64);
    let chosen = mix::choose(&pool, 25, 3, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("radio “{artist}”: {} candidates, {} chosen", pool.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        &format!("radio-{index}"),
        &format!("{artist} Radio"),
        "And artists like them",
        chosen,
    ))
}

pub(super) async fn decade_mix(
    app: &App,
    decade: i64,
    index: i64,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let client = api(app);
    let albums = client
        .albums_by_year(decade, decade + 9, 40, 0, scope)
        .await
        .unwrap_or_default();
    if albums.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 600 + index as u64);
    let mut ids: Vec<String> = albums.iter().map(|a| a.id.clone()).collect();
    generator.shuffle(&mut ids);
    ids.truncate(8);
    let pool: Vec<Song> = songs_of_albums(&client, ids).await.into_iter().flatten().collect();
    if pool.is_empty() {
        return None;
    }
    let chosen = mix::choose(&pool, 25, 2, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("decade {decade}s: {} albums, {} chosen", albums.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        &format!("decade-{index}"),
        &format!("{decade}s Mix"),
        &format!("From your {decade}s records"),
        chosen,
    ))
}

pub(super) async fn fresh_additions(
    app: &App,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let client = api(app);
    let albums = client.albums_in("newest", 10, 0, scope, None).await.unwrap_or_default();
    let ids: Vec<String> = albums.iter().take(6).map(|a| a.id.clone()).collect();
    let pool: Vec<Song> = songs_of_albums(&client, ids)
        .await
        .into_iter()
        .flatten()
        .filter(|s| crate::play_counts::song(s) == 0)
        .collect();
    if pool.is_empty() {
        return None;
    }
    let mut generator = DayRandom::new(day, 5);
    let chosen = mix::choose(&pool, 25, 6, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!(
            "fresh: {} new albums, {} unplayed, {} chosen",
            albums.len(),
            pool.len(),
            chosen.len()
        ),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        "fresh",
        "Fresh Additions",
        "Recently added, not yet played",
        chosen,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn genre_mix(
    app: &App,
    genre: &str,
    index: i64,
    unplayed_only: bool,
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let mut pool = api(app).songs_by_genre(genre, 300, 0, scope).await.unwrap_or_default();
    if pool.is_empty() {
        app.log("mixes", &format!("genre: “{genre}” returned nothing"));
        return None;
    }
    if unplayed_only {
        pool.retain(|s| crate::play_counts::song(s) == 0);
    }
    let mut generator = DayRandom::new(day, 200 + index as u64);
    let chosen = mix::choose(&pool, 25, 2, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!(
            "genre “{genre}”{}: {} candidates, {} chosen",
            if unplayed_only { " (unheard)" } else { "" },
            pool.len(),
            chosen.len()
        ),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        &format!("genre-{index}"),
        &format!("{genre} Mix"),
        &format!("From your {} corner", genre.to_lowercase()),
        chosen,
    ))
}

pub(super) async fn new_to_you(
    app: &App,
    samples: &[Sample],
    scope: &LibraryScope,
    day: Date,
    used: &HashSet<String>,
    identities: &HashSet<String>,
) -> Option<Mix> {
    let mut weights: HashMap<String, f64> = HashMap::new();
    for s in samples.iter().filter(|s| !s.song_id.is_empty()) {
        *weights.entry(s.song_id.clone()).or_insert(0.0) += s.weight;
    }
    let seeds = mix::ranked(&weights, 3);
    let client = api(app);
    // The three asked at once (Swift asked one after another: about 16 of the 20 seconds
    // the first page took). The pool keeps the seeds' order, so the mix is the same.
    let lists = futures::future::join_all(seeds.iter().map(|seed| {
        let client = client.clone_for_tasks();
        let seed = seed.clone();
        async move { client.similar_songs(&seed, 50).await.unwrap_or_default() }
    }))
    .await;
    let pool: Vec<Song> = lists.into_iter().flatten().collect();
    let mut pool = keeping(
        app,
        pool.into_iter().filter(|s| crate::play_counts::song(s) == 0).collect(),
        scope,
    )
    .await;
    if pool.len() < 25 {
        pool.extend(
            client
                .random_songs(200, None, None, None, scope)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|s| crate::play_counts::song(s) == 0),
        );
    }
    if pool.is_empty() {
        app.log("mixes", "new: no never-played candidates came back");
        return None;
    }
    let mut generator = DayRandom::new(day, 3);
    let chosen = mix::choose(&pool, 25, 2, used, identities, &mut generator);
    app.log(
        "mixes",
        &format!("new: {} unplayed candidates, {} chosen", pool.len(), chosen.len()),
    );
    if chosen.len() < MINIMUM_TRACKS {
        return None;
    }
    Some(Mix::new(
        "new",
        "New to You",
        "Never played, from your own library",
        chosen,
    ))
}
