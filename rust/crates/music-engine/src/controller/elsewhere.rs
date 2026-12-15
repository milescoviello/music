//! Playing elsewhere and around the track: a remote player, a music video in its place,
//! scrobbles, and the output.

use super::*;

impl PlaybackController {
    // MARK: - Remote player

    /// Plays to another device from here on: this device's own queue waits on disk.
    pub fn control(&mut self, link: Box<dyn RemoteLink>) {
        self.log_command("control another device");
        if self.video.is_some() {
            self.video = None;
            self.video_song = None;
            self.video_waiting = false;
            self.cancel_timer("video-wait");
            self.app.video_went_remote();
        }
        if self.remote.is_none() {
            if self.is_playing {
                self.pause();
            }
            self.persist_now(true);
            self.output.stop();
            self.app.now_playing(None);
        }
        self.remote = Some(link);
        self.resume_notice = None;
        self.set_queue(PlaybackQueue::default());
        self.is_playing = false;
        self.is_buffering = false;
        self.set_elapsed(0.0);
        self.duration = 0.0;
    }

    /// Back to this device: its own queue from disk, paused.
    pub fn control_locally(&mut self) {
        self.log_command("control this device again");
        if self.remote.is_none() {
            return;
        }
        self.remote = None;
        self.set_queue(PlaybackQueue::default());
        self.is_playing = false;
        self.is_buffering = false;
        self.set_elapsed(0.0);
        self.duration = 0.0;
        self.restore();
    }

    /// What the device being controlled says it is doing.
    pub fn mirror(
        &mut self,
        queue: PlaybackQueue,
        is_playing: bool,
        is_buffering: bool,
        can_add_to_up_next: bool,
        duration: f64,
        speed: f32,
        elapsed: f64,
    ) {
        if self.remote.is_none() {
            return;
        }
        if self.queue.list_id() != queue.list_id()
            || self.queue.position != queue.position
            || self.queue.repeat_mode != queue.repeat_mode
        {
            self.set_queue(queue);
        }
        self.can_add_to_up_next = can_add_to_up_next;
        self.is_playing = is_playing;
        self.is_buffering = is_buffering;
        self.duration = duration;
        self.speed = speed;
        if self.elapsed != elapsed {
            self.set_elapsed(elapsed);
        }
    }

    // MARK: - A music video in the track's place

    pub fn begin_video(&mut self, stand_in: Box<dyn VideoStandIn>, showing: Option<Song>) {
        if self.remote.is_some() {
            return;
        }
        if self.video.is_none() {
            self.cancel_timer("retry");
            self.cancel_timer("open-watch");
            if self.is_playing {
                self.output.pause();
            }
            self.tracker.interrupted(self.elapsed);
        }
        self.video = Some(stand_in);
        self.video_waiting = false;
        self.cancel_timer("video-wait");
        let publish = showing.is_some();
        self.video_song = showing;
        if publish {
            self.publish_now_playing();
        }
    }

    pub fn mirror_video(&mut self, elapsed: f64, duration: f64, playing: bool, buffering: bool) {
        if self.video.is_none() {
            return;
        }
        let state_changed = playing != self.is_playing || (duration > 0.0 && (duration - self.duration).abs() > 0.5);
        self.is_playing = playing;
        self.is_buffering = buffering;
        if duration > 0.0 {
            self.duration = duration;
        }
        self.set_elapsed(elapsed);
        if self.video_song.is_some() {
            if state_changed {
                self.publish_now_playing();
            }
            return;
        }
        if playing && !buffering {
            let reports = self.tracker.advanced(elapsed);
            self.report(reports);
        } else {
            self.tracker.interrupted(elapsed);
        }
        if state_changed {
            self.publish_now_playing();
            self.persist();
        }
    }

    pub fn end_video(&mut self, resuming_at: Option<f64>, play: bool) {
        if self.video.is_none() {
            return;
        }
        self.video = None;
        self.video_song = None;
        self.video_waiting = false;
        self.cancel_timer("video-wait");
        self.is_playing = false;
        self.is_buffering = false;
        self.duration = if self.output.duration() > 0.0 {
            self.output.duration()
        } else {
            self.queue.current().and_then(|s| s.duration).unwrap_or(0) as f64
        };
        if let Some(seconds) = resuming_at {
            let target = if self.duration > 1.0 {
                seconds.clamp(0.0, self.duration - 1.0)
            } else {
                seconds.max(0.0)
            };
            self.output.seek(target);
            self.set_elapsed(target);
        }
        self.tracker.interrupted(self.elapsed);
        if play {
            // The track's own play: the service has just handed it back.
            self.video_may_take_over = false;
            self.play(false);
            self.video_may_take_over = true;
        } else {
            self.publish_now_playing();
            self.persist();
        }
    }

    /// The queue repeats the one song.
    pub fn repeats_one(&self) -> bool {
        self.queue.repeat_mode == RepeatMode::One
    }

    pub fn video_finished(&mut self) {
        if self.video.is_none() || self.video_song.is_some() {
            return;
        }
        if let Some(finished) = self.queue.current().cloned()
            && let Some(write) = self.resume.clear(&finished.id)
        {
            self.app.bookmark(write);
        }
        self.resume_notice = None;
        self.top_up_mix_queue();
        if self.queue.advance() {
            self.queue_did_change();
            let stops = self.app.track_did_finish(self.queue.current());
            self.rebuild_output(!stops, 0.0);
            if stops {
                self.pause();
            }
        } else {
            self.app.track_did_finish(None);
            self.continue_into_autoplay();
        }
    }

    // MARK: - Scrobbling

    pub(super) fn report(&mut self, reports: Vec<Report>) {
        for report in reports {
            match report {
                Report::NowPlaying(event) => {
                    // Ephemeral on the server: lost rather than queued when it is away.
                    if !self.app.is_server_silent() {
                        self.app.scrobble(&event.song_id, false, event.listened_at);
                    }
                }
                Report::PlayCounted(event) => {
                    self.app.top_up_mixes_while_listening();
                    if let Some(song) = self.queue.current().filter(|s| s.id == event.song_id) {
                        // The local history and the server's count, from the same decision.
                        self.app.record_play(song, event.listened_at);
                    }
                    self.app.scrobble(&event.song_id, true, event.listened_at);
                }
            }
        }
    }

    // MARK: - Output

    pub(super) fn rebuild_output(&mut self, start_playing: bool, seconds: f64) {
        let window = self.current_window();
        let Some(current) = window.first().cloned() else {
            self.output.stop();
            self.is_playing = false;
            self.app.plan_cache(&[], &[], false);
            return;
        };
        // With no server, a song that would have to be streamed cannot start: on to the next
        // one on this device rather than a stream that never comes.
        if start_playing
            && self.app.is_server_unreachable()
            && self.streams(&current)
            && !self.app.is_playable_here(&current)
        {
            self.unreachable_song_id = Some(current.id.clone());
            if self.move_to_playable_here(&current.id) {
                return;
            }
        }
        self.opening_song_id = (start_playing && self.streams(&current)).then(|| current.id.clone());
        self.output.load(&window, seconds);
        self.queue_changed();
        self.duration = current.duration.unwrap_or(0) as f64;
        self.set_elapsed(seconds);
        self.tracker.track_changed(Some(&current), self.duration, true);
        self.tracker.interrupted(seconds);
        // A new track or a new start: any try pending for the old one is moot.
        self.cancel_timer("retry");
        self.retrying = false;
        if start_playing {
            self.start_output();
        } else {
            self.publish_now_playing();
        }
    }

    /// Whether `locate` would stream this song: no download it may use, no good cached copy.
    pub(super) fn streams(&self, song: &Song) -> bool {
        let network = self.app.network();
        if network == Network::Offline {
            return false;
        }
        if self.app.download_path(song).is_some() && self.app.uses_download(network) {
            return false;
        }
        self.app
            .cached_file(&song.id, self.app.variant(song, network))
            .is_none()
    }

    pub(super) fn reload_current(&mut self) {
        let window = self.current_window();
        if window.is_empty() {
            return;
        }
        let start = if self.elapsed > 0.0 && (self.duration <= 0.0 || self.elapsed < self.duration - 1.0) {
            self.elapsed
        } else {
            0.0
        };
        self.output.replace_players();
        self.output.load(&window, start);
        self.set_elapsed(start);
    }

    pub(super) fn top_up_mix_queue(&mut self) {
        let remaining = self.queue.order.len().saturating_sub(self.queue.position + 1);
        if remaining <= 5 && self.app.mix_extends(&self.queue.source_description) {
            self.app.extend_mix(&self.queue.source_description);
        }
    }

    pub(super) fn refill_window(&mut self) {
        let window = self.current_window();
        self.output.update_upcoming(&window[window.len().min(1)..]);
        self.queue_changed();
    }

    pub(super) fn queue_changed(&mut self) {
        self.queue_version += 1;
        self.plan_cache();
        self.autoplay_requested = false;
        let about = crate::autoplay::QueueAbout {
            remote: self.remote.is_some(),
            self_extending: self.is_self_extending(),
            generation: self.play_generation,
        };
        self.app.queue_changed(&self.queue, about);
    }
}
