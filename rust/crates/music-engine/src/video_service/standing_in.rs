use super::*;

impl VideoService {
    pub fn mode(&self, app: &App) -> bool {
        cfg!(target_os = "linux") && self.wants_video() && Self::is_available(app)
    }

    pub fn takes_over(&self, app: &App, song: &Song) -> bool {
        if !self.mode(app) {
            return false;
        }
        let inner = self.inner.lock().unwrap();
        inner.song_id.is_none()
            && inner.watching.is_none()
            && !matches!(inner.lookups.get(&song.id), Some(Lookup::Unavailable | Lookup::Failed))
    }

    pub fn follow(&self, app: &Arc<App>, song: Option<Song>, at: f64, playing: bool, changed: bool) {
        if !changed {
            if let Some(song) = song {
                self.show(app, song, at, true);
            }
            return;
        }
        if self.inner.lock().unwrap().watching.is_some() {
            self.clear_watch();
        }
        match song {
            Some(song) if self.mode(app) => self.show(app, song, at, playing),
            _ => self.let_go(app),
        }
    }

    pub(super) fn show(&self, app: &Arc<App>, song: Song, seconds: f64, playing: bool) {
        #[cfg(target_os = "linux")]
        {
            let duration = song.duration.unwrap_or(0) as f64;
            let generation = {
                let mut inner = self.inner.lock().unwrap();
                inner.generation += 1;
                inner.current = None;
                inner.showing = Showing::Loading;
                inner.song_id = Some(song.id.clone());
                inner.progress = Progress {
                    elapsed: seconds,
                    duration,
                    is_playing: playing,
                    is_waiting: true,
                };
                inner.generation
            };
            self.player.lock().unwrap().stop();
            // Taken over before the lookup, so the track is not heard while it runs. Whether it
            // plays is the player's once this runs: a tap that started the song has said so.
            let weak = Arc::downgrade(app);
            app.engine_send(move |e| {
                e.playback.begin_video(Box::new(PlayerStandIn(weak)), None);
                let playing = e.playback.is_playing;
                e.playback.mirror_video(seconds, duration, playing, true);
            });
            app.log(
                "video",
                &format!(
                    "\u{201c}{}\u{201d} ({}): its video in the track's place, from {seconds:.0} s",
                    song.title, song.id
                ),
            );
            app.emit(Event::Video);
            let app = app.clone();
            let runtime = app.runtime.handle().clone();
            runtime.spawn(async move {
                let lookup = app.video.find_answered(&app, &song).await;
                if !app.video.is_generation(generation, &song.id) {
                    return;
                }
                // Read now, not when asked: a pause while the video was being found counts.
                let playing_now = app.engine().map(|e| e.snapshot().is_playing).unwrap_or(playing);
                let found = match &lookup {
                    Lookup::Found(matched) => matched.video.clone().map(|video| (video, matched.offset)),
                    _ => None,
                };
                let Some((video, offset)) = found else {
                    app.log(
                        "video",
                        &format!(
                            "{}: {}, so the track plays",
                            song.id,
                            if lookup == Lookup::Failed {
                                "the video service didn't answer"
                            } else {
                                "no video"
                            }
                        ),
                    );
                    {
                        let mut inner = app.video.inner.lock().unwrap();
                        inner.showing = if lookup == Lookup::Failed {
                            Showing::Failed("Couldn't reach the video service.".into())
                        } else {
                            Showing::NoVideo
                        };
                        inner.song_id = None;
                        inner.current = None;
                        inner.progress = Progress::default();
                    }
                    app.emit(Event::Video);
                    app.engine_send(move |e| e.playback.end_video(Some(seconds), playing_now));
                    return;
                };
                {
                    let mut inner = app.video.inner.lock().unwrap();
                    inner.offset = offset;
                    inner.current = Some(video.clone());
                    inner.showing = Showing::Video;
                }
                app.emit(Event::Video);
                if let Err(message) = app
                    .video
                    .open(&app, &video, (seconds + offset).max(0.0), playing_now)
                    .await
                    && app.video.is_generation(generation, &song.id)
                {
                    app.video.failed(&app, &message);
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (app, song, seconds, playing);
    }

    pub(super) async fn find_answered(&self, app: &App, song: &Song) -> Lookup {
        for _ in 0..150 {
            let lookup = self.find(app, song, true).await;
            if lookup != Lookup::Looking {
                return lookup;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        Lookup::Failed
    }

    pub(super) fn is_generation(&self, generation: u64, song_id: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.generation == generation && inner.song_id.as_deref() == Some(song_id)
    }

    pub(super) fn song_position(&self, app: &App) -> f64 {
        let inner = self.inner.lock().unwrap();
        if inner.showing == Showing::Video {
            (inner.progress.elapsed - inner.offset).max(0.0)
        } else {
            app.engine().map(|e| e.snapshot().elapsed).unwrap_or(0.0)
        }
    }

    pub(super) fn back_to_song(&self, app: &Arc<App>, play: Option<bool>) {
        let standing_in = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            if inner.song_id.is_none() {
                inner.showing = Showing::Song;
                false
            } else {
                true
            }
        };
        if !standing_in {
            app.emit(Event::Video);
            return;
        }
        let was_playing = app.engine().map(|e| e.snapshot().is_playing).unwrap_or(false);
        let position = self.song_position(app);
        self.stop_player();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.song_id = None;
            inner.current = None;
            inner.progress = Progress::default();
            inner.showing = Showing::Song;
        }
        app.emit(Event::Video);
        let play = play.unwrap_or(was_playing);
        app.engine_send(move |e| e.playback.end_video(Some(position), play));
    }

    pub(super) fn let_go(&self, app: &App) {
        if self.inner.lock().unwrap().song_id.is_some() {
            app.log("video", "the track plays itself again");
        }
        let standing_in = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            let was = inner.song_id.take().is_some();
            inner.current = None;
            inner.progress = Progress::default();
            inner.showing = Showing::Song;
            was
        };
        if standing_in {
            self.stop_player();
        }
        app.emit(Event::Video);
    }

    pub fn player_went_remote(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.song_id = None;
            inner.watching = None;
            inner.is_watching_minimized = false;
            inner.after_watching = None;
            inner.current = None;
            inner.showing = Showing::Song;
            inner.progress = Progress::default();
        }
        self.stop_player();
    }

    pub fn reload_if_showing(&self, app: &Arc<App>, song: &Song) {
        let Some(snapshot) = app.engine().map(|e| e.snapshot()) else {
            return;
        };
        if snapshot.current.as_ref().map(|c| &c.id) != Some(&song.id)
            || !self.mode(app)
            || self.inner.lock().unwrap().watching.is_some()
        {
            return;
        }
        let standing = self.inner.lock().unwrap().song_id.as_deref() == Some(song.id.as_str());
        let seconds = if standing {
            self.song_position(app)
        } else {
            snapshot.elapsed
        };
        self.inner.lock().unwrap().song_id = None;
        self.show(app, song.clone(), seconds, snapshot.is_playing);
    }
}
