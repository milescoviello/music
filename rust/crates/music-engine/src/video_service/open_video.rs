use super::*;

impl VideoService {
    #[cfg(target_os = "linux")]
    pub(super) async fn open(&self, app: &Arc<App>, video: &Video, at: f64, playing: bool) -> Result<(), String> {
        let quality = self.player.lock().unwrap().quality();
        let client = Self::client(app);
        let resolved = music_player::video_player::VideoPlayer::resolve(&video.id, quality, &client).await?;
        let pictures = {
            let mut inner = self.inner.lock().unwrap();
            inner.ended_reported = false;
            inner.surfaces > 0
        };
        self.player
            .lock()
            .unwrap()
            .open(&video.id, resolved, at, playing, pictures);
        self.start_ticking(app);
        Ok(())
    }

    pub(super) fn stop_player(&self) {
        #[cfg(target_os = "linux")]
        self.player.lock().unwrap().stop();
    }

    #[cfg(target_os = "linux")]
    pub(super) fn start_ticking(&self, app: &Arc<App>) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.ticking {
                return;
            }
            inner.ticking = true;
        }
        let weak = Arc::downgrade(app);
        let _ = std::thread::Builder::new().name("Music video".into()).spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let Some(app) = weak.upgrade() else { return };
                if !app.video.tick_once(&app) {
                    app.video.inner.lock().unwrap().ticking = false;
                    return;
                }
            }
        });
    }

    #[cfg(target_os = "linux")]
    pub(super) fn tick_once(&self, app: &Arc<App>) -> bool {
        let (song_video, watching) = {
            let inner = self.inner.lock().unwrap();
            (inner.song_id.is_some(), inner.watching.is_some())
        };
        if !song_video && !watching {
            return false;
        }
        let Ok(mut player) = self.player.try_lock() else {
            return true;
        };
        if !player.is_open() {
            return true;
        }
        let tick = player.tick();
        let progress = player.progress();
        if self.inner.lock().unwrap().surfaces == 0 {
            player.drop_due();
        }
        drop(player);
        let ended = {
            let mut inner = self.inner.lock().unwrap();
            inner.progress = Progress {
                elapsed: progress.elapsed,
                duration: progress.duration,
                is_playing: progress.is_playing,
                is_waiting: progress.is_waiting,
            };
            let first = tick.ended && !inner.ended_reported;
            if tick.ended {
                inner.ended_reported = true;
            }
            first
        };
        if let Some(failure) = tick.failure {
            if watching {
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.watch_error = Some(failure);
                    inner.progress.is_playing = false;
                    inner.progress.is_waiting = false;
                }
                let p = self.progress();
                app.engine_send(move |e| e.playback.mirror_video(p.elapsed, p.duration, false, false));
            } else {
                self.failed(app, &failure);
            }
            return true;
        }
        if ended {
            if watching {
                self.inner.lock().unwrap().progress.is_playing = false;
                let p = self.progress();
                app.engine_send(move |e| e.playback.mirror_video(p.elapsed, p.duration, false, false));
            } else {
                self.ended(app);
            }
            return true;
        }
        // An ended video says nothing more: the player has moved on from it.
        if self.inner.lock().unwrap().ended_reported {
            return true;
        }
        let p = self.progress();
        app.engine_send(move |e| {
            e.playback
                .mirror_video(p.elapsed, p.duration, p.is_playing, p.is_waiting)
        });
        true
    }

    #[cfg(target_os = "linux")]
    pub(super) fn ended(&self, app: &Arc<App>) {
        app.log("video", "the song's video played to its end");
        let a = app.clone();
        app.engine_send(move |e| {
            let before = e.playback.current_song.as_ref().map(|s| s.id.clone());
            e.playback.video_finished();
            let after = e.playback.current_song.as_ref().map(|s| s.id.clone());
            let standing = a.video.inner.lock().unwrap().song_id.clone();
            // Only repeat one: an ending that goes on to Autoplay keeps the same song a
            // moment while the next ones are chosen.
            if before == after && standing == before && e.playback.is_playing && e.playback.repeats_one() {
                let offset = a.video.inner.lock().unwrap().offset;
                a.video.inner.lock().unwrap().ended_reported = false;
                let b = a.clone();
                a.runtime.spawn(async move {
                    b.video.seek(&b, offset).await;
                });
            }
        });
    }

    #[cfg(target_os = "linux")]
    pub(super) fn failed(&self, app: &Arc<App>, message: &str) {
        app.log("video", &format!("playback failed: {message}"));
        let position = self.song_position(app);
        let playing = app.engine().map(|e| e.snapshot().is_playing).unwrap_or(false);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            if let Some(id) = inner.song_id.take() {
                inner.lookups.insert(id, Lookup::Failed);
            }
            inner.current = None;
            inner.progress = Progress::default();
            inner.showing = Showing::Failed(message.to_string());
        }
        self.stop_player();
        app.emit(Event::Video);
        app.engine_send(move |e| e.playback.end_video(Some(position), playing));
    }

    #[cfg(target_os = "linux")]
    pub fn take_frame(&self) -> Option<music_player::video::Frame> {
        self.player.try_lock().ok()?.take_frame()
    }

    #[cfg(target_os = "linux")]
    pub fn play(&self) {
        self.player.lock().unwrap().play();
    }

    #[cfg(target_os = "linux")]
    pub fn pause(&self) {
        self.player.lock().unwrap().pause();
    }

    /// Reopens at the new time: the two streams come from the service on the same
    /// network, so this is quick, and it keeps the two decoders exactly together.
    #[cfg(target_os = "linux")]
    pub async fn seek(&self, app: &Arc<App>, seconds: f64) {
        let (video, at) = {
            let inner = self.inner.lock().unwrap();
            let Some(video) = inner.watching.clone().or_else(|| inner.current.clone()) else {
                return;
            };
            let progress = inner.progress;
            let cap = if progress.duration > 0.0 {
                progress.duration - 0.5
            } else {
                seconds
            };
            (video, seconds.max(0.0).min(cap.max(0.0)))
        };
        let playing = self.inner.lock().unwrap().progress.is_playing;
        if let Err(message) = self.open(app, &video, at, playing).await
            && self.inner.lock().unwrap().song_id.is_some()
        {
            self.failed(app, &message);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn attach_surface(&self) {
        self.inner.lock().unwrap().surfaces += 1;
        self.player.lock().unwrap().set_wants_pictures(true);
    }

    #[cfg(target_os = "linux")]
    pub fn detach_surface(&self) {
        let pictures = {
            let mut inner = self.inner.lock().unwrap();
            inner.surfaces = inner.surfaces.saturating_sub(1);
            inner.surfaces > 0
        };
        self.player.lock().unwrap().set_wants_pictures(pictures);
    }
}
