//! Time going by, the transitions between tracks, Now Playing, and saving the queue.

use super::*;

impl PlaybackController {
    // MARK: - Time and transitions

    pub(super) fn set_elapsed(&mut self, seconds: f64) {
        self.elapsed = seconds;
        self.elapsed_changed_at = Instant::now();
    }

    pub(super) fn tick(&mut self, new_elapsed: f64, is_moving: bool) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        self.set_elapsed(new_elapsed);
        if is_moving && self.is_playing && self.press.is_some() {
            self.press_heard();
        }
        // Heard: the cache can have the connection back.
        if is_moving
            && self.opening_song_id.is_some()
            && self.opening_song_id.as_deref() == self.queue.current().map(|s| s.id.as_str())
        {
            self.opening_song_id = None;
            self.plan_cache();
        }
        if is_moving
            && self
                .last_position_save
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.save_position();
        }
        if self.is_buffering != self.output.is_buffering() {
            self.is_buffering = self.output.is_buffering();
            self.buffering_changed();
        }
        // The server's duration can be absent or wrong; the output knows the real one.
        let output_duration = self.output.duration();
        if output_duration > 0.0 && (output_duration - self.duration).abs() > 0.5 {
            self.duration = output_duration;
            let current = self.queue.current().cloned();
            self.tracker.track_changed(current.as_ref(), self.duration, false);
        } else if self.elapsed > self.duration && self.elapsed > 0.0 {
            // The file is longer than anything claiming to know its length.
            self.duration = self.elapsed;
            let current = self.queue.current().cloned();
            self.tracker.track_changed(current.as_ref(), self.duration, false);
        } else if self.duration <= 0.0
            && let Some(known) = self.queue.current().and_then(|s| s.duration).filter(|d| *d > 0)
        {
            self.duration = known as f64;
            let current = self.queue.current().cloned();
            self.tracker.track_changed(current.as_ref(), self.duration, false);
        }
        // Autoplay goes on half a minute before the end, so its first track is there in time.
        if !self.autoplay_requested
            && self.is_playing
            && !self.queue.has_up_next()
            && self.duration > 0.0
            && self.duration - self.elapsed < 30.0
            && self.autoplay_active()
        {
            self.autoplay_requested = true;
            let app = self.app.clone();
            let generation = self.play_generation;
            self.ask(
                move || app.autoplay_extend(generation),
                move |c, songs| {
                    if !songs.is_empty()
                        && c.play_generation == generation
                        && c.remote.is_none()
                        && !c.queue.has_up_next()
                    {
                        c.append(songs);
                    }
                },
            );
        }
        if self.is_playing && is_moving && self.unreachable_song_id.is_some() {
            self.unreachable_song_id = None;
            self.retry_attempt = 0;
        }
        if self.is_playing && is_moving && (self.unplayable_in_a_row > 0 || self.retried_open.is_some()) {
            self.unplayable_in_a_row = 0;
            self.retried_open = None;
            if self
                .play_trouble
                .as_ref()
                .is_some_and(|t| t.step == TroubleStep::Retrying)
            {
                self.play_trouble = None;
            }
        }
        // A stalled stream still ticks: listening time only while the audio moves.
        if self.is_playing && is_moving {
            let reports = self.tracker.advanced(self.elapsed);
            self.report(reports);
        } else {
            self.tracker.interrupted(self.elapsed);
        }
    }

    pub(super) fn handle_advanced(&mut self, song_id: Option<String>) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        let order_index = song_id.as_deref().and_then(|id| self.queue.order_index_following(id));
        let (Some(song_id), Some(order_index)) = (song_id, order_index) else {
            // Nothing playing and nothing loaded: a paused load (the queue restored at launch,
            // before the sign-in reached the engine) found nothing to play the track from. The
            // track stays where it is; a press of play loads it again. Without this the
            // restored queue was run through, and whatever came next started on its own.
            if !self.is_playing && !self.output.holds_current() {
                self.log(
                    "playback",
                    "nothing to play this track from yet: it stays, and play loads it again",
                );
                return;
            }
            // Ran off the end of the window: the queue decides, and the output is rebuilt
            // from it -- loaded but not played if the sleep timer was waiting for this end.
            if self.queue.advance() {
                self.queue_did_change();
                let stops = self.app.track_did_finish(self.queue.current());
                self.rebuild_output(!stops, 0.0);
            } else if self.autoplay_active() {
                // The end came before Autoplay's tracks did: wait for them rather than stop,
                // unless something else is put on meanwhile.
                let generation = self.play_generation;
                let app = self.app.clone();
                self.ask(
                    move || app.autoplay_extend(generation),
                    move |c, songs| {
                        if c.play_generation != generation || c.remote.is_some() {
                            return;
                        }
                        if !songs.is_empty() && !c.queue.has_up_next() {
                            c.append(songs);
                        }
                        if c.queue.advance() {
                            c.queue_did_change();
                            let stops = c.app.track_did_finish(c.queue.current());
                            c.rebuild_output(!stops, 0.0);
                        } else {
                            c.app.track_did_finish(None);
                            c.pause();
                        }
                    },
                );
            } else {
                self.app.track_did_finish(None);
                self.pause();
            }
            return;
        };
        let next = self.queue.tracks[self.queue.order[order_index]].clone();
        let stops = self.app.track_did_finish(Some(&next));
        self.top_up_mix_queue();
        // Played to the end: nothing to come back to.
        if let Some(finished) = self.queue.current().cloned()
            && let Some(write) = self.resume.clear(&finished.id)
        {
            self.app.bookmark(write);
        }
        self.resume_notice = None;
        self.queue.position = order_index;
        self.queue_did_change();
        self.duration = if self.output.duration() > 0.0 {
            self.output.duration()
        } else {
            next.duration.unwrap_or(0) as f64
        };
        self.set_elapsed(0.0);
        let current = self.queue.current().cloned();
        self.tracker.track_changed(current.as_ref(), self.duration, true);
        self.refill_window();
        self.publish_now_playing();
        self.persist();
        // It would not open while it waited, and is what plays now: seen to now.
        if self.failed_ahead.remove(&song_id) && !self.output.holds_current() {
            self.handle_could_not_open(&song_id, false, false);
        }
        // End of track or end of album: stop at the very start of the next.
        if stops {
            self.pause();
            self.seek(0.0);
        }
    }

    pub(super) fn handle_unreachable(&mut self, song_id: &str) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if current.id != song_id {
            return;
        }
        if self.unreachable_song_id.as_deref() != Some(song_id) {
            self.retry_attempt = 0;
        }
        self.unreachable_song_id = Some(song_id.to_string());
        if !self.is_playing {
            self.log(
                "playback",
                &format!("{}: server unreachable, holding it", current.title),
            );
            return;
        }
        // With no server, a song on this device further down the queue plays where this
        // one can't. The music goes on.
        if self.app.is_server_unreachable() && self.move_to_playable_here(song_id) {
            return;
        }
        self.log(
            "playback",
            &format!("{}: server unreachable, holding it", current.title),
        );
        if !self.app.is_server_unreachable() {
            let generation = self.play_generation;
            let app = self.app.clone();
            let id = song_id.to_string();
            self.ask(
                move || app.server_answers_quickly(),
                move |c, answers| {
                    if !answers
                        && c.play_generation == generation
                        && c.unreachable_song_id.as_deref() == Some(id.as_str())
                        && c.queue.current().map(|s| s.id.as_str()) == Some(id.as_str())
                    {
                        c.move_to_playable_here(&id);
                    }
                },
            );
        }
        self.output.pause();
        self.is_playing = false;
        self.tracker.interrupted(self.elapsed);
        self.publish_now_playing();
        self.persist();
        if self.retry_attempt >= RETRY_DELAYS.len() {
            return;
        }
        let delay = RETRY_DELAYS[self.retry_attempt];
        self.retry_attempt += 1;
        self.retrying = true;
        let id = song_id.to_string();
        self.schedule(
            Duration::from_secs_f64(delay),
            "retry",
            Box::new(move |c: &mut PlaybackController| {
                c.retrying = false;
                if c.remote.is_none()
                    && c.unreachable_song_id.as_deref() == Some(id.as_str())
                    && c.queue.current().map(|s| s.id.as_str()) == Some(id.as_str())
                {
                    c.play(false);
                }
            }),
        );
    }

    /// The server stopped answering while a stream was opening: on to a song here.
    pub fn server_went_silent(&mut self) {
        if self.remote.is_some() || self.video.is_some() || !self.is_playing {
            return;
        }
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if self.opening_song_id.as_deref() != Some(current.id.as_str()) || self.app.is_playable_here(&current) {
            return;
        }
        self.unreachable_song_id = Some(current.id.clone());
        self.move_to_playable_here(&current.id);
    }

    pub(super) fn next_playable_here(&self) -> Option<usize> {
        ((self.queue.position + 1)..self.queue.order.len())
            .find(|&i| self.app.is_playable_here(&self.queue.tracks[self.queue.order[i]]))
    }

    pub(super) fn play_here_at(&mut self, index: usize, song_id: &str) {
        let from = self
            .queue
            .current()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| song_id.to_string());
        let next = self.queue.tracks[self.queue.order[index]].title.clone();
        let passed = index - self.queue.position - 1;
        let mut line =
            format!("\u{201c}{from}\u{201d} can't be reached: on to \u{201c}{next}\u{201d}, which is on this device");
        if passed > 0 {
            line.push_str(&format!(", past {passed} that aren't"));
        }
        self.log("playback", &line);
        self.unreachable_song_id = None;
        self.cancel_timer("retry");
        self.queue.jump(index);
        self.queue_did_change();
        self.rebuild_output(true, 0.0);
    }

    pub(super) fn move_to_playable_here(&mut self, song_id: &str) -> bool {
        if let Some(index) = self.next_playable_here() {
            self.play_here_at(index, song_id);
            return true;
        }
        if !self.autoplay_active() {
            return false;
        }
        let generation = self.play_generation;
        let app = self.app.clone();
        let id = song_id.to_string();
        self.ask(
            move || app.autoplay_extend(generation),
            move |c, songs| {
                if songs.is_empty()
                    || c.play_generation != generation
                    || c.queue.current().map(|s| s.id.as_str()) != Some(id.as_str())
                    || c.unreachable_song_id.as_deref() != Some(id.as_str())
                {
                    return;
                }
                if !c.queue.has_up_next() {
                    c.append(songs);
                }
                if let Some(index) = c.next_playable_here() {
                    c.play_here_at(index, &id);
                }
            },
        );
        false
    }

    pub(super) fn handle_failed_mid_track(&mut self, song_id: &str, position: f64) {
        if self.remote.is_some() || self.video.is_some() || !self.is_playing {
            return;
        }
        let Some(wanted) = self.queue.tracks.iter().find(|s| s.id == song_id).cloned() else {
            return;
        };
        let length = wanted.duration.unwrap_or(0) as f64;
        // At its very end there is nothing left to hear: moving on was right.
        if length > 0.0 && position >= length - 3.0 {
            return;
        }
        let index = if self.queue.current().map(|s| s.id.as_str()) == Some(song_id) {
            self.queue.position
        } else if self.queue.position > 0
            && self.queue.tracks[self.queue.order[self.queue.position - 1]].id == song_id
            && self.elapsed < 10.0
        {
            self.queue.position - 1
        } else {
            return;
        };
        self.mid_track_retries
            .retain(|t| t.elapsed() <= Duration::from_secs(120));
        if self.mid_track_retries.len() >= 2 {
            self.log(
                "playback",
                &format!("\u{201c}{}\u{201d} gave out again, letting it go", wanted.title),
            );
            return;
        }
        self.mid_track_retries.push(Instant::now());
        self.log(
            "playback",
            &format!(
                "\u{201c}{}\u{201d} gave out at {position:.1} s, playing it again from there",
                wanted.title
            ),
        );
        self.queue.position = index;
        self.queue_did_change();
        let window = self.current_window();
        self.output.load(&window, position);
        self.queue_changed();
        self.duration = length;
        self.set_elapsed(position);
        self.tracker.track_changed(Some(&wanted), self.duration, false);
        self.tracker.interrupted(position);
        self.start_output();
        self.persist();
    }

    pub(super) fn handle_could_not_open(&mut self, song_id: &str, moved_on: bool, retried: bool) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        if moved_on {
            let title = self
                .queue
                .tracks
                .iter()
                .find(|s| s.id == song_id)
                .map(|s| s.title.clone())
                .unwrap_or_else(|| "A song".into());
            self.went_past(song_id, &title, true);
            return;
        }
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if current.id != song_id {
            self.failed_ahead.insert(song_id.to_string());
            return;
        }
        // Loaded paused, at launch: play loads it again.
        if !self.is_playing {
            return;
        }
        let generation = self.play_generation;
        let app = self.app.clone();
        let unreachable = app.is_server_unreachable();
        let id = song_id.to_string();
        self.ask(
            move || {
                if unreachable {
                    false
                } else {
                    app.server_answers_quickly()
                }
            },
            move |c, answers| {
                if c.remote.is_some()
                    || c.play_generation != generation
                    || !c.is_playing
                    || c.queue.current().map(|s| s.id.as_str()) != Some(id.as_str())
                {
                    return;
                }
                if answers {
                    c.could_not_play_current(retried);
                } else {
                    c.handle_unreachable(&id);
                }
            },
        );
    }

    pub(super) fn could_not_play_current(&mut self, retried: bool) {
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if !retried && self.retried_open.as_deref() != Some(current.id.as_str()) {
            self.retried_open = Some(current.id.clone());
            self.log(
                "playback",
                &format!(
                    "\u{201c}{}\u{201d} ({}) would not open: asking for it once more",
                    current.title, current.id
                ),
            );
            self.play_trouble = Some(PlayTrouble {
                song_id: current.id.clone(),
                title: current.title.clone(),
                step: TroubleStep::Retrying,
            });
            self.reload_current();
            self.start_output();
            return;
        }
        self.went_past(&current.id, &current.title, false);
    }

    pub(super) fn went_past(&mut self, song_id: &str, title: &str, moved_on: bool) {
        self.unplayable_in_a_row += 1;
        self.retried_open = None;
        if self.unplayable_in_a_row >= UNPLAYABLE_LIMIT {
            let count = self.unplayable_in_a_row;
            self.log(
                "playback",
                &format!("\u{201c}{title}\u{201d} ({song_id}) would not play either: {count} in a row, stopping"),
            );
            let (id, name) = self
                .queue
                .current()
                .map(|s| (s.id.clone(), s.title.clone()))
                .unwrap_or_else(|| (song_id.to_string(), title.to_string()));
            self.play_trouble = Some(PlayTrouble {
                song_id: id,
                title: name,
                step: TroubleStep::Stopped,
            });
            self.unplayable_in_a_row = 0;
            self.output.pause();
            self.is_playing = false;
            self.tracker.interrupted(self.elapsed);
            self.publish_now_playing();
            self.persist();
            return;
        }
        self.log(
            "playback",
            &format!("\u{201c}{title}\u{201d} ({song_id}) would not play: on to the next"),
        );
        self.play_trouble = Some(PlayTrouble {
            song_id: song_id.to_string(),
            title: title.to_string(),
            step: TroubleStep::Skipped,
        });
        // The output has joined the next one on already.
        if moved_on {
            return;
        }
        if self.queue.advance() {
            self.queue_did_change();
            self.rebuild_output(true, 0.0);
        } else {
            self.continue_into_autoplay();
        }
    }

    pub(super) fn clear_trouble(&mut self) {
        self.play_trouble = None;
        self.retried_open = None;
        self.unplayable_in_a_row = 0;
        self.failed_ahead.clear();
    }

    /// The system's notice that its media services restarted (the phone's audio session).
    pub fn system_media_reset(&mut self) {
        self.media_services_were_reset(true);
    }

    /// New players, the track loaded again. A failing track can report it once per item in
    /// the window: those within five seconds are one restart; the system's own notice always
    /// counts.
    pub(super) fn media_services_were_reset(&mut self, by_system: bool) {
        if !by_system
            && self
                .last_media_reset
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.last_media_reset = Some(Instant::now());
        let playing = self.is_playing;
        let title = self
            .queue
            .current()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "nothing".into());
        self.log(
            "audio",
            &format!(
                "the system's media services restarted: \u{201c}{title}\u{201d} loaded again{}",
                if playing { ", playing" } else { "" }
            ),
        );
        if self.remote.is_some() {
            return;
        }
        self.reload_current();
        if playing {
            self.start_output();
        }
    }

    // MARK: - Now Playing

    pub(super) fn publish_now_playing(&self) {
        let Some(song) = self.video_song.clone().or_else(|| self.queue.current().cloned()) else {
            self.app.now_playing(None);
            return;
        };
        let duration = if self.duration > 0.0 {
            self.duration
        } else {
            song.duration.unwrap_or(0) as f64
        };
        self.app.now_playing(Some(crate::context::NowPlaying {
            song,
            elapsed: self.elapsed,
            duration,
            is_playing: self.is_playing,
            speed: self.speed,
            queue_index: self.queue.position,
            queue_count: self.queue.order.len(),
            can_go_next: self.can_go_next(),
        }));
    }

    // MARK: - Persistence

    pub(super) fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            queue: self.queue.clone(),
            position_seconds: self.elapsed,
            saved_at: Date::now(),
        }
    }

    /// Saved two seconds after the last change; the server's copy is debounced in QueueSync.
    pub(super) fn persist(&mut self) {
        if self.remote.is_some() || self.video_song.is_some() {
            return;
        }
        self.last_saved_at = Some(Date::now());
        self.schedule(
            Duration::from_secs(2),
            "save",
            Box::new(|c: &mut PlaybackController| {
                let snapshot = c.snapshot();
                c.store.save(&snapshot);
            }),
        );
        self.app.push_queue(&self.queue, self.elapsed);
    }

    pub(super) fn save_position(&mut self) {
        self.last_position_save = Some(Instant::now());
        self.cancel_timer("save");
        let snapshot = self.snapshot();
        self.last_saved_at = Some(snapshot.saved_at);
        self.store.save(&snapshot);
        if self.video_song.is_none() {
            self.app.push_place(&self.queue, self.elapsed);
        }
    }

    pub fn persist_now(&mut self, uploading: bool) {
        if self.remote.is_some() {
            return;
        }
        self.cancel_timer("save");
        let snapshot = self.snapshot();
        self.last_saved_at = Some(snapshot.saved_at);
        self.store.save(&snapshot);
        if uploading {
            self.app.push_queue_now(&self.queue, self.elapsed);
        }
    }

    /// Whether a save is waiting on its timer.
    pub fn has_pending_save(&self) -> bool {
        self.has_timer("save")
    }

    /// The queue from the last session, loaded paused.
    pub fn restore(&mut self) {
        let Some(snapshot) = self.store.load_or_legacy() else {
            return;
        };
        if snapshot.queue.is_empty() {
            return;
        }
        self.last_saved_at = Some(snapshot.saved_at);
        self.set_queue(snapshot.queue);
        let title = self
            .queue
            .current()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "?".into());
        self.log(
            "playback",
            &format!(
                "restored the queue: #{} of {}, \u{201c}{title}\u{201d} at {}",
                self.queue.position + 1,
                self.queue.order.len(),
                clock(snapshot.position_seconds)
            ),
        );
        self.rebuild_output(false, snapshot.position_seconds);
    }
}
