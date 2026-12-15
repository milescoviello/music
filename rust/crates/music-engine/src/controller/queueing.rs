//! The queue's bookkeeping, caching the tracks ahead, and starting a track.

use super::*;

impl PlaybackController {
    // MARK: - Queue bookkeeping

    pub(super) fn set_queue(&mut self, queue: PlaybackQueue) {
        self.queue = queue;
        self.queue_did_change();
    }

    pub(super) fn queue_did_change(&mut self) {
        self.queue_version += 1;
        let current = self.queue.current().cloned();
        let song_changed = current.as_ref().map(|s| &s.id) != self.current_song.as_ref().map(|s| &s.id);
        if let Some(c) = &current
            && song_changed
            && !self.is_following_move
        {
            self.announce(c);
        }
        if current != self.current_song {
            self.current_song = current;
        }
        // Before the output is rebuilt for it, so the new track is never heard before its
        // own video takes over.
        if song_changed && self.remote.is_none() && !self.is_following_move {
            self.follow_video();
        }
        self.has_queue = !self.queue.is_empty();
        self.can_add_to_up_next = self.queue.can_add_to_up_next();
    }

    /// The song changed: with Video chosen it waits silent for its video; otherwise a video
    /// that stood in for the last song lets go, and this track plays itself. A video being
    /// watched by itself ends: what was put on wins. (Swift: `VideoService.trackChanged`.)
    pub(super) fn follow_video(&mut self) {
        let current = self.queue.current().cloned();
        if self.video_song.is_some() {
            self.video = None;
            self.video_song = None;
            self.video_waiting = false;
        }
        if current.is_some() && self.app.video_mode() {
            self.hold_for_video();
        } else if self.video.is_some() {
            self.video = None;
            self.video_waiting = false;
            self.cancel_timer("video-wait");
        }
        // Told once this press or step is done, so whether it plays is its answer.
        let id = current.map(|s| s.id);
        let _ = self.jobs.send(Box::new(move |c: &mut PlaybackController| {
            let now = c.queue.current().cloned();
            if now.as_ref().map(|s| &s.id) != id.as_ref() {
                return;
            }
            c.app.video_follow(now, 0.0, c.is_playing, true);
        }));
    }

    /// Nothing heard until the video service says: its video, or the track after all.
    pub(super) fn hold_for_video(&mut self) {
        if self.video.is_some() {
            return;
        }
        self.cancel_timer("retry");
        if self.is_playing {
            self.output.pause();
        }
        self.tracker.interrupted(self.elapsed);
        self.video = Some(Box::new(WaitingForVideo));
        self.video_waiting = true;
        self.schedule(
            VIDEO_PATIENCE,
            "video-wait",
            Box::new(|c: &mut PlaybackController| c.video_wait_over()),
        );
    }

    /// No answer from the video service in time: the track plays.
    pub(super) fn video_wait_over(&mut self) {
        if !self.video_waiting {
            return;
        }
        self.log("video", "no video came in time: playing the track");
        self.video = None;
        self.video_waiting = false;
        if self.is_playing {
            self.start_output();
        } else {
            self.publish_now_playing();
        }
    }

    pub(super) fn current_window(&self) -> Vec<Song> {
        let Some(current) = self.queue.current().cloned() else {
            return Vec::new();
        };
        if self.queue.repeat_mode == RepeatMode::One {
            return vec![current];
        }
        std::iter::once(current)
            .chain(self.queue.upcoming(WINDOW_SIZE - 1))
            .collect()
    }

    // MARK: - Cache ahead

    /// Tells the stream cache what will be needed: the next tracks, as far ahead as the
    /// network's setting allows. The song just put on has the connection to itself until it
    /// is heard.
    pub(super) fn plan_cache(&self) {
        if self.remote.is_some() {
            return;
        }
        let window = self.current_window();
        let hold = window
            .first()
            .is_some_and(|c| self.opening_song_id.as_deref() == Some(c.id.as_str()) && self.video.is_none());
        let ahead_count = if self.left_wifi_list_id.as_deref() == Some(self.queue.list_id().as_str()) {
            LEAVING_WIFI_AHEAD
        } else {
            0
        };
        let upcoming = if self.queue.repeat_mode == RepeatMode::One {
            Vec::new()
        } else {
            self.queue.upcoming(ahead_count.max(15))
        };
        self.app.plan_cache(&window, &upcoming, hold);
    }

    /// The network changed, so does what to cache and at what quality.
    pub fn network_changed(&mut self) {
        let network = self.app.network();
        if self.last_network == Some(Network::Wifi) && network == Network::Cellular {
            self.left_wifi_list_id = Some(self.queue.list_id());
        }
        self.last_network = Some(network);
        self.plan_cache();
        if self.retrying && network != Network::Offline {
            self.play(false);
        }
    }

    pub fn streaming_settings_changed(&self) {
        self.plan_cache();
    }

    /// Sweet Fades or Beat-Matched Fades was switched: every planned transition re-asked.
    pub fn transition_settings_changed(&mut self) {
        if self.remote.is_none() {
            self.output.refresh_transitions();
        }
    }

    /// A cached file landed: it replaces the stream for any item that has not started.
    pub fn source_changed(&mut self, song_id: &str) {
        self.output.source_changed(song_id);
    }

    /// A track was measured (or its beats arrived): transitions near it re-asked.
    pub fn measured(&mut self, song_id: &str) {
        if self.current_window().iter().any(|s| s.id == song_id) {
            self.output.refresh_transitions();
        }
    }

    // MARK: - Starting playback

    /// Another device's queue, loaded here paused at `position_seconds` into the track at
    /// `index`. Not `uploading` when it came from that device or the server.
    pub fn adopt(
        &mut self,
        songs: Vec<Song>,
        index: usize,
        position_seconds: f64,
        source: &str,
        station: Option<Station>,
        uploading: bool,
    ) {
        if songs.is_empty() {
            return;
        }
        self.play_generation += 1;
        let index = if index < songs.len() { index } else { 0 };
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::PlaySongs);
            command.songs = Some(songs);
            command.index = Some(index);
            command.seconds = Some(position_seconds);
            command.source = Some(source.to_string());
            command.station = station;
            command.paused = Some(true);
            remote.send(command);
            return;
        }
        let repeat = self.queue.repeat_mode;
        self.set_queue(PlaybackQueue::make(songs, index, false, source, repeat, station, None));
        self.app.queue_replaced();
        self.rebuild_output(false, position_seconds);
        self.persist_now(uploading);
    }

    /// `start_at` is seconds into the first track: for "play from this lyric", and resuming.
    pub fn play_songs(
        &mut self,
        songs: Vec<Song>,
        index: usize,
        source: &str,
        shuffled: bool,
        start_at: f64,
        station: Option<Station>,
    ) {
        let mut line = format!("play {} songs from {source}, from number {}", songs.len(), index + 1);
        if shuffled {
            line.push_str(", shuffled");
        }
        if start_at > 0.0 {
            line.push_str(&format!(", at {}", clock(start_at)));
        }
        self.log_command(&line);
        if songs.is_empty() {
            return;
        }
        // One copy of each recording, whatever list this came from.
        let (songs, index) = PlaybackQueue::one_copy_each(&songs, index);
        self.play_generation += 1;
        self.last_move_by_hand = Some(Instant::now());
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::PlaySongs);
            command.songs = Some(songs.clone());
            command.index = Some(index);
            command.source = Some(source.to_string());
            command.shuffled = Some(shuffled);
            command.seconds = Some(start_at);
            remote.send(command);
            self.app.record_start(&songs, source, station.as_ref());
            self.show_player_if_asked();
            return;
        }
        self.pressed("tap");
        let repeat = self.queue.repeat_mode;
        let ordering = self.app.shuffle_ordering();
        let ordering_ref: Option<&Ordering> = ordering.as_ref().map(|f| f.as_ref() as &Ordering);
        let queue = PlaybackQueue::make(
            songs.clone(),
            index,
            shuffled,
            source,
            repeat,
            station.clone(),
            ordering_ref,
        );
        self.set_queue(queue);
        if shuffled {
            self.smoothen();
        }
        self.app.queue_replaced();
        self.app.record_start(&songs, source, station.as_ref());
        self.clear_trouble();
        // A saved position only applies when the caller did not ask for one.
        let mut start = start_at;
        let resume = if start_at == 0.0 {
            self.queue
                .current()
                .and_then(|c| self.resume.resume_point(c).map(|p| (c.id.clone(), p)))
        } else {
            None
        };
        if let Some((id, point)) = resume {
            start = point;
            self.resume_notice = Some(ResumeNotice {
                song_id: id,
                seconds: point,
            });
        } else {
            self.resume_notice = None;
        }
        self.rebuild_output(true, start);
        self.show_player_if_asked();
    }

    pub(super) fn show_player_if_asked(&self) {
        if self.app.opens_player_on_play() {
            self.app.show_player();
        }
    }

    /// Discards the resume position and starts the current track again.
    pub fn start_over(&mut self) {
        self.log_command("start over");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::StartOver));
            return;
        }
        if let Some(song) = self.queue.current().cloned()
            && let Some(write) = self.resume.clear(&song.id)
        {
            self.app.bookmark(write);
        }
        self.resume_notice = None;
        self.seek(0.0);
    }

    pub(super) fn songs_command(&self, action: Action, songs: &[Song]) -> RemoteCommand {
        let mut command = RemoteCommand::new(action);
        command.songs = Some(songs.to_vec());
        command
    }

    pub fn play_next(&mut self, songs: Vec<Song>) {
        self.log_command(&format!("play next: {} songs", songs.len()));
        if songs.is_empty() {
            return;
        }
        let command = self.songs_command(Action::PlayNext, &songs);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        if self.queue.is_empty() {
            self.play_songs(songs, 0, "Queue", false, 0.0, None);
            return;
        }
        self.queue.insert_next(songs);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Plexamp's Add to Queue: the very end.
    pub fn append(&mut self, songs: Vec<Song>) {
        self.log_command(&format!("add to the queue: {} songs", songs.len()));
        if songs.is_empty() {
            return;
        }
        let command = self.songs_command(Action::Append, &songs);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        if self.queue.is_empty() {
            self.play_songs(songs, 0, "Queue", false, 0.0, None);
            return;
        }
        self.queue.append(songs);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Plexamp's Add to Up Next: after whatever was added last.
    pub fn add_to_up_next(&mut self, songs: Vec<Song>) {
        self.log_command(&format!("add to up next: {} songs", songs.len()));
        if songs.is_empty() {
            return;
        }
        let command = self.songs_command(Action::AddToUpNext, &songs);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        if self.queue.is_empty() {
            self.play_songs(songs, 0, "Queue", false, 0.0, None);
            return;
        }
        self.queue.add_to_up_next(songs);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Plexamp's Clear Play Queue: everything but the track playing, which plays on.
    pub fn clear_queue(&mut self) {
        self.log_command("clear the queue");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::ClearQueue));
            return;
        }
        self.queue.clear_all_but_current();
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }
}
