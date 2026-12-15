//! Working out the options Autoplay offers for the end of the queue, and the songs the
//! selected one would add, shown under the carousel.

use super::*;
use crate::voices::VoicesService;

impl AutoplayService {
    pub(super) async fn compute(app: &Arc<App>, ticket: u64) {
        // Every option asks the server; with none, the one option is the songs on this device.
        if app.is_server_unreachable() {
            Self::offline_preview(app);
            return;
        }
        let me = &app.autoplay;
        let queue = me.state.lock().unwrap().queue.clone();
        let Some(last) = queue.order.last().and_then(|i| queue.tracks.get(*i)).cloned() else {
            return;
        };
        let client = app.tasks_client();
        let album_ending = rules::ends_with_album(&queue);

        // The two lookups most options need, made once.
        let mut artist: Option<ArtistDetail> = None;
        let mut similar: Vec<Artist> = Vec::new();
        if let Some(artist_id) = last.primary_artist_id() {
            let (detail, info) = tokio::join!(client.artist_detail(artist_id), client.artist_info(artist_id, 10));
            if let Ok(detail) = detail {
                artist = Some(crate::station_service::artist_in_scope(app, detail, &app.library_scope()).await);
            }
            similar = info.ok().and_then(|i| i.similar_artist).unwrap_or_default();
        }

        let mut built = Vec::new();
        for choice in rules::choices(album_ending, me.album_direction()) {
            if me.compute_ticket.load(Ordering::SeqCst) != ticket {
                return;
            }
            if let Some(option) = Self::option(app, choice, &queue, &last, artist.as_ref(), &similar).await {
                built.push(option);
            }
        }
        if me.compute_ticket.load(Ordering::SeqCst) != ticket {
            return;
        }
        let available: Vec<AutoplayChoice> = built.iter().map(|o| o.choice).collect();
        let selected = rules::selection(me.preferred(album_ending), &available);
        app.log(
            "autoplay",
            &format!(
                "after “{}”: {}; chose {}",
                last.title,
                available.iter().map(|c| c.title()).collect::<Vec<_>>().join(", "),
                selected.map(|c| c.title()).unwrap_or("nothing")
            ),
        );
        {
            let mut state = me.state.lock().unwrap();
            state.ended_with_album = album_ending;
            state.options = built;
            state.selected = selected;
        }
        app.emit(Event::Autoplay);
        Self::preview(app);
    }

    pub(super) async fn option(
        app: &Arc<App>,
        choice: AutoplayChoice,
        queue: &PlaybackQueue,
        last: &Song,
        artist: Option<&ArtistDetail>,
        similar: &[Artist],
    ) -> Option<AutoplayOption> {
        use AutoplayChoice::*;
        let artist_name = artist
            .map(|a| a.name.clone())
            .or_else(|| last.artist.clone())
            .unwrap_or_else(|| "Artist".into());
        match choice {
            Silence => Some(AutoplayOption::new(
                choice,
                "Silence",
                "The party is over.",
                None,
                Plan::Nothing,
            )),
            NextAlbum | PreviousAlbum => {
                let album_id = last.album_id.as_deref()?;
                let album = rules::neighbour(album_id, &artist?.albums(), choice)?;
                Some(AutoplayOption::new(
                    choice,
                    album.name.clone(),
                    choice.title(),
                    album.cover_art.clone(),
                    Plan::Album { id: album.id },
                ))
            }
            SimilarAlbum => {
                // The sonically nearest album by someone else, when the analysis has it.
                if let Some(album_id) = &last.album_id
                    && let Some(near) = app.sonic.similar_albums_with_singles(app, album_id, 5).await
                    && let Some(album) = crate::station_service::keeping_albums(
                        app,
                        near.into_iter().map(|(album, _)| album).collect(),
                        &app.library_scope(),
                    )
                    .await
                    .into_iter()
                    .next()
                {
                    let subtitle = format!("Similar Album · {}", album.artist.clone().unwrap_or_default());
                    return Some(AutoplayOption::new(
                        choice,
                        album.name.clone(),
                        subtitle,
                        album.cover_art.clone(),
                        Plan::Album { id: album.id },
                    ));
                }
                let client = app.tasks_client();
                for candidate in similar.iter().take(3) {
                    let Ok(detail) = client.artist_detail(&candidate.id).await else {
                        continue;
                    };
                    let detail = crate::station_service::artist_in_scope(app, detail, &app.library_scope()).await;
                    let Some(album) = detail.albums().into_iter().max_by_key(crate::play_counts::album) else {
                        continue;
                    };
                    let subtitle = format!("Similar Album · {}", detail.name);
                    return Some(AutoplayOption::new(
                        choice,
                        album.name.clone(),
                        subtitle,
                        album.cover_art.clone(),
                        Plan::Album { id: album.id },
                    ));
                }
                None
            }
            ArtistMix => {
                let id = last.primary_artist_id()?.to_string();
                Some(AutoplayOption::new(
                    choice,
                    format!("{artist_name} Mix"),
                    choice.title(),
                    last.cover_art.clone(),
                    Plan::ArtistMix { id, name: artist_name },
                ))
            }
            ArtistRadio => {
                let id = last.primary_artist_id()?.to_string();
                Some(AutoplayOption::new(
                    choice,
                    format!("{artist_name} Radio"),
                    choice.title(),
                    last.cover_art.clone(),
                    Plan::ArtistRadio {
                        artist_id: id,
                        seed: last.clone(),
                    },
                ))
            }
            TrackRadio => Some(AutoplayOption::new(
                choice,
                format!("{} Radio", last.title),
                choice.title(),
                last.cover_art.clone(),
                Plan::TrackRadio(last.clone()),
            )),
            PlaylistRadio => {
                let pool = playlist_radio::pool(queue)?;
                let source = &queue.source_description;
                // Not the last song's cover, which Track Radio's card has.
                let cover = pool
                    .iter()
                    .find(|s| s.cover_art.is_some() && s.cover_art != last.cover_art)
                    .and_then(|s| s.cover_art.clone())
                    .or_else(|| pool.first().and_then(|s| s.cover_art.clone()));
                let (title, subtitle) = if source.is_empty() {
                    (choice.title().to_string(), "From the whole queue".to_string())
                } else {
                    (format!("{source} Radio"), choice.title().to_string())
                };
                Some(AutoplayOption::new(
                    choice,
                    title,
                    subtitle,
                    cover,
                    Plan::PlaylistRadio { pool },
                ))
            }
            SimilarArtists => {
                let names: Vec<&str> = similar.iter().take(3).map(|a| a.name.as_str()).collect();
                let subtitle = if names.is_empty() {
                    format!("Like {artist_name}")
                } else {
                    names.join(", ")
                };
                Some(AutoplayOption::new(
                    choice,
                    choice.title(),
                    subtitle,
                    similar.first().and_then(|a| a.cover_art.clone()),
                    Plan::SimilarArtists { seed: last.clone() },
                ))
            }
            Decade => {
                let year = last.year.filter(|y| *y > 0)?;
                let start = rules::decade_start(year);
                Some(AutoplayOption::new(
                    choice,
                    format!("The {start}s"),
                    choice.title(),
                    None,
                    Plan::Decade { start },
                ))
            }
            LibraryRadio => Some(AutoplayOption::library()),
        }
    }

    // MARK: What comes next

    pub(super) fn offline_preview(app: &Arc<App>) {
        let me = &app.autoplay;
        let songs = Self::offline_songs(app);
        {
            let mut state = me.state.lock().unwrap();
            state.options = vec![AutoplayOption::offline()];
            state.selected = Some(AutoplayChoice::LibraryRadio);
            state.upcoming_option = (!songs.is_empty()).then(AutoplayOption::offline);
            state.upcoming = songs;
            state.upcoming_key = state.queue_key.clone();
        }
        app.emit(Event::Autoplay);
    }

    pub(super) fn offline_songs(app: &Arc<App>) -> Vec<Song> {
        let here: Vec<Song> = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .entries
            .values()
            .map(|e| e.song.clone())
            .collect();
        let queue = app.autoplay.state.lock().unwrap().queue.clone();
        let queued: HashSet<String> = queue.tracks.iter().map(|s| s.id.clone()).collect();
        let recent = app.autoplay.memory.lock().unwrap().recent(now());
        offline_picks(&here, queue.tracks.last(), &queued, &recent, 10, &mut rand::rng())
    }

    /// Works out `upcoming` for the selection, replacing whatever it was.
    pub(super) fn preview(app: &Arc<App>) {
        if app.is_server_unreachable() {
            Self::offline_preview(app);
            return;
        }
        let me = &app.autoplay;
        let mut state = me.state.lock().unwrap();
        me.clear_upcoming(&mut state);
        if !me.active_for(&state) || state.options.is_empty() {
            drop(state);
            app.emit(Event::Autoplay);
            return;
        }
        let ticket = me.preview_ticket.load(Ordering::SeqCst);
        let key = state.queue_key.clone();
        let task = {
            let app = app.clone();
            app.runtime.handle().clone().spawn(async move {
                let picked = Self::pick(&app).await;
                let me = &app.autoplay;
                let mut state = me.state.lock().unwrap();
                if me.preview_ticket.load(Ordering::SeqCst) != ticket || state.queue_key != key {
                    return;
                }
                if let Some((option, songs)) = picked {
                    state.upcoming = songs;
                    state.upcoming_option = Some(option);
                    state.upcoming_key = key;
                }
                drop(state);
                app.emit(Event::Autoplay);
            })
        };
        state.previewing = Some(task.map(|_| ()).boxed().shared());
        drop(state);
        app.emit(Event::Autoplay);
    }

    /// The selection's songs, or -- when it has nothing new to give -- the next option's,
    /// down to Library Radio. None with Silence chosen, or when nothing has anything.
    pub(super) async fn pick(app: &Arc<App>) -> Option<(AutoplayOption, Vec<Song>)> {
        let me = &app.autoplay;
        let (selected, options) = {
            let state = me.state.lock().unwrap();
            (state.selected, state.options.clone())
        };
        let ticket = me.preview_ticket.load(Ordering::SeqCst);
        let available: Vec<AutoplayChoice> = options.iter().map(|o| o.choice).collect();
        for choice in rules::attempts(selected, &available) {
            // The server stopped answering part-way: each option left would wait out its
            // own timeout, one after another.
            if app.is_server_unreachable() {
                return None;
            }
            let option = options
                .iter()
                .find(|o| o.choice == choice)
                .cloned()
                .unwrap_or_else(AutoplayOption::library);
            let songs = Self::songs_for(app, &option).await;
            // A pick kept to the instrumental filter; an album is kept whole.
            let songs = if option.choice.is_album() {
                songs
            } else {
                VoicesService::keep(app, songs).await
            };
            let queue = me.state.lock().unwrap().queue.clone();
            let queued: HashSet<String> = queue.tracks.iter().map(|s| s.id.clone()).collect();
            // Songs skipped early lately stay out of radio; an album is kept whole.
            let album = option.choice.is_album();
            let avoided = if album { HashSet::new() } else { app.skips_avoided() };
            let recent = if album {
                HashSet::new()
            } else {
                me.memory.lock().unwrap().recent(now())
            };
            let recordings: Option<HashSet<String>> =
                (!album).then(|| queue.tracks.iter().map(song_identity).collect());
            let fresh = rules::fresh(
                &songs,
                &queued,
                &avoided,
                &recent,
                recordings.as_ref(),
                option.choice.track_count(),
            );
            if !fresh.is_empty() {
                return Some((option, fresh));
            }
            app.log(
                "autoplay",
                &format!("{} had nothing new ({} found)", option.choice.title(), songs.len()),
            );
            let _ = ticket;
        }
        None
    }
}
