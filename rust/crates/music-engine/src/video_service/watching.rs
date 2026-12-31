use super::*;

impl VideoService {
    #[cfg(target_os = "linux")]
    pub async fn watch(&self, app: &Arc<App>, video: &Video) {
        let snapshot = app.engine().map(|e| e.snapshot());
        if self.inner.lock().unwrap().watching.is_some() {
            self.finish_watching(app, false);
        }
        let song_video = self.inner.lock().unwrap().song_id.is_some();
        let playing = snapshot.as_ref().is_some_and(|s| s.is_playing);
        let position = if song_video {
            self.song_position(app)
        } else {
            snapshot.map(|s| s.elapsed).unwrap_or(0.0)
        };
        if song_video {
            {
                let mut inner = self.inner.lock().unwrap();
                inner.generation += 1;
                inner.song_id = None;
                inner.current = None;
                inner.showing = Showing::Song;
            }
            self.stop_player();
            app.engine_send(move |e| e.playback.end_video(Some(position), false));
        } else if playing {
            app.engine_send(|e| e.playback.pause());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.after_watching = Some((song_video, playing, position));
            inner.generation += 1;
            inner.watching = Some(video.clone());
            inner.is_watching_minimized = false;
            inner.current = Some(video.clone());
            inner.watch_error = None;
            inner.offset = 0.0;
            inner.progress = Progress {
                elapsed: 0.0,
                duration: video.duration.unwrap_or(0.0),
                is_playing: true,
                is_waiting: true,
            };
        }
        // A stand-in too, so the media keys and the desktop's controls drive the video, not
        // the paused music underneath -- shown there as the video, never counted as a play.
        let shown = Song {
            id: format!("youtube:{}", video.id),
            title: video.title.clone(),
            artist: Some(video.channel.clone()),
            duration: video.duration.map(|d| d.round() as i64),
            ..Default::default()
        };
        let weak = Arc::downgrade(app);
        app.engine_send(move |e| e.playback.begin_video(Box::new(PlayerStandIn(weak)), Some(shown)));
        app.emit(Event::Video);
        if let Err(message) = self.open(app, video, 0.0, true).await {
            let mut inner = self.inner.lock().unwrap();
            if inner.watching.as_ref().is_some_and(|watching| watching.id == video.id) {
                inner.watch_error = Some(message);
                inner.progress.is_playing = false;
                inner.progress.is_waiting = false;
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn stop_watching(&self, app: &Arc<App>) {
        self.finish_watching(app, true);
    }

    #[cfg(target_os = "linux")]
    pub(super) fn finish_watching(&self, app: &Arc<App>, resume: bool) {
        if self.inner.lock().unwrap().watching.is_none() {
            return;
        }
        let back = self.clear_watch();
        app.engine_send(move |e| e.playback.end_video(back.map(|b| b.2), false));
        let Some((song_video, playing, position)) = back else {
            return;
        };
        if !resume {
            return;
        }
        let current = app.engine().and_then(|e| e.snapshot().current);
        match current {
            Some(song) if song_video && self.mode(app) => self.show(app, song, position, playing),
            _ if playing => app.engine_send(|e| e.playback.play(false)),
            _ => {}
        }
    }

    pub(super) fn clear_watch(&self) -> Option<(bool, bool, f64)> {
        let back = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.watching = None;
            inner.is_watching_minimized = false;
            inner.current = None;
            inner.watch_error = None;
            inner.progress = Progress::default();
            inner.after_watching.take()
        };
        self.stop_player();
        back
    }
}
