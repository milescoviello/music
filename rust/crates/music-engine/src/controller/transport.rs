//! Play, pause, skip and seek, and the commands that change the queue.

use super::*;

impl PlaybackController {
    // MARK: - Transport

    /// A press of play. `handing_off`, for one made here by a person, first asks the paired
    /// devices whether the music plays on one of them, to carry on from it.
    pub fn play(&mut self, handing_off: bool) {
        self.log_command(if handing_off {
            "play"
        } else {
            "play, without handing off"
        });
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Play));
            return;
        }
        if let Some(video) = self.video.as_mut() {
            video.play();
            return;
        }
        if handing_off && !self.is_playing {
            self.pressed("play");
            if self.app.handoff_claim_play() {
                return;
            }
        }
        if !self.has_queue {
            return;
        }
        // Video left on from last time, or from a song before this one that had none:
        // pressing play plays this song's video.
        if self.video_may_take_over
            && let Some(song) = self.queue.current().cloned()
            && self.app.video_takes_over(&song)
        {
            self.hold_for_video();
            self.is_playing = true;
            self.publish_now_playing();
            self.app.video_follow(Some(song), self.elapsed, true, false);
            return;
        }
        self.cancel_timer("retry");
        self.retrying = false;
        if self
            .play_trouble
            .as_ref()
            .is_some_and(|t| t.step == TroubleStep::Stopped)
        {
            self.clear_trouble();
        }
        // A track that failed to load leaves nothing to resume: pressing play loads it again.
        if !self.output.holds_current() {
            self.reload_current();
        } else if let Some(stuck) = self.output.unopened() {
            let waited = stuck.since.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0);
            if Some(&stuck.song_id) == self.queue.current().map(|s| &s.id) && waited > OPEN_PATIENCE.as_secs_f64() {
                self.note_reopen(waited);
                self.reload_current();
            }
        }
        self.start_output();
    }

    /// Plays whatever the output holds.
    pub(super) fn start_output(&mut self) {
        if self.video.is_some() {
            self.is_playing = true;
            self.publish_now_playing();
            return;
        }
        self.output.play();
        if let Some(press) = self.press.as_mut()
            && press.told_to_play.is_none()
        {
            press.told_to_play = Some(press.at.elapsed().as_secs_f64());
        }
        self.is_playing = true;
        self.publish_now_playing();
        self.persist();
        self.watch_opening();
    }

    /// A track that has not opened a while after it was asked for is asked for again, twice
    /// at most: its request can die without the item ever failing.
    pub(super) fn watch_opening(&mut self) {
        self.cancel_timer("open-watch");
        if self.output.unopened().is_none() {
            return;
        }
        self.schedule(
            OPEN_PATIENCE,
            "open-watch",
            Box::new(|c: &mut PlaybackController| {
                if !c.is_playing || c.remote.is_some() {
                    return;
                }
                let (Some(stuck), Some(current)) = (c.output.unopened(), c.queue.current().cloned()) else {
                    return;
                };
                if stuck.song_id != current.id {
                    return;
                }
                let tries = match &c.reopened {
                    Some((id, n)) if *id == current.id => *n,
                    _ => 0,
                };
                if tries >= 2 {
                    c.handle_could_not_open(&current.id, false, true);
                    return;
                }
                let waited = stuck.since.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0);
                c.note_reopen(waited);
                c.reload_current();
                c.start_output();
            }),
        );
    }

    pub(super) fn note_reopen(&mut self, waited: f64) {
        let Some(song) = self.queue.current().cloned() else {
            return;
        };
        let tries = match &self.reopened {
            Some((id, n)) if *id == song.id => *n,
            _ => 0,
        };
        self.reopened = Some((song.id.clone(), tries + 1));
        self.log(
            "playback",
            &format!(
                "\u{201c}{}\u{201d} ({}) had not opened after {waited:.1} s: asking for it again",
                song.title, song.id
            ),
        );
    }

    pub fn pause(&mut self) {
        self.log_command("pause");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Pause));
            return;
        }
        if let Some(video) = self.video.as_mut() {
            video.pause();
            return;
        }
        if let Some(press) = self.press.take() {
            self.log(
                "latency",
                &format!(
                    "{}: paused after {:.2}s, before it was heard",
                    press.what,
                    press.at.elapsed().as_secs_f64()
                ),
            );
        }
        self.cancel_timer("retry");
        self.retrying = false;
        self.output.pause();
        self.is_playing = false;
        if self.opening_song_id.take().is_some() {
            self.plan_cache();
        }
        self.tracker.interrupted(self.elapsed);
        // Pausing is when someone walks away: what a resume position is for.
        if let Some(write) = self.resume.note(self.queue.current(), self.elapsed) {
            self.app.bookmark(write);
        }
        self.publish_now_playing();
        self.persist();
        self.app.push_queue_now(&self.queue, self.elapsed);
    }

    /// The queue as it is now, which waited while the server said nothing (Swift's
    /// `catchUp`): it answers again, so the place goes up once.
    pub fn catch_up(&mut self) {
        self.app.push_queue_now(&self.queue, self.elapsed);
    }

    /// Another device has taken the music over: pause here, and leave the server's queue to it.
    pub fn release(&mut self, device: Option<&str>) {
        self.log_command(&format!("let go of the music, to {}", device.unwrap_or("nobody")));
        if self.remote.is_some() {
            return;
        }
        self.app.hold_uploads(30.0);
        if self.is_playing {
            self.pause();
        }
        self.log(
            "handoff",
            &format!(
                "handed over to {} at {}",
                device.unwrap_or("another device"),
                clock(self.elapsed)
            ),
        );
    }

    /// Following another device on to another place in the queue both hold: shown there,
    /// paused. The track is fetched only if play is pressed.
    pub fn follow(&mut self, index: usize, seconds: f64) {
        if self.remote.is_some() || self.video.is_some() || self.is_playing || index >= self.queue.order.len() {
            return;
        }
        self.output.stop();
        self.is_following_move = true;
        self.queue.position = index;
        self.queue_did_change();
        self.is_following_move = false;
        self.duration = self.queue.current().and_then(|s| s.duration).unwrap_or(0) as f64;
        self.set_elapsed(seconds.max(0.0));
        self.publish_now_playing();
    }

    pub fn show_followed(&mut self, seconds: f64, playing: bool) {
        if self.remote.is_some() || self.video.is_some() || self.is_playing {
            self.shows_followed_playing = false;
            return;
        }
        self.shows_followed_playing = playing;
        let place = if self.duration > 0.0 {
            seconds.clamp(0.0, self.duration)
        } else {
            seconds.max(0.0)
        };
        if (self.elapsed - place).abs() >= 0.05 {
            self.set_elapsed(place);
        }
    }

    pub fn end_following(&mut self) {
        self.shows_followed_playing = false;
    }

    /// Nothing playing here, and nothing played to another device or as a video: what the
    /// handoff's watching and asking wait for. (Swift: `Handoff.isIdle`.)
    pub fn is_idle_here(&self) -> bool {
        !self.is_playing && self.remote.is_none() && self.video.is_none()
    }

    pub fn toggle_play_pause(&mut self) {
        if self.is_playing {
            self.pause();
        } else {
            self.play(true);
        }
    }

    /// The sleep timer's fade, then a pause, the volume put back after so the next play is
    /// not silent.
    pub fn fade_out_and_pause(&mut self, over: f64) {
        self.log_command(&format!("fade out and pause over {} s", over as i64));
        if !self.is_playing {
            return;
        }
        if self.remote.is_some() {
            self.pause();
            return;
        }
        self.fade_step(1, 30, over);
    }

    pub(super) fn fade_step(&mut self, step: u32, steps: u32, over: f64) {
        if !self.is_playing {
            // Paused by hand part way down: the volume goes back up.
            self.output.set_volume(1.0);
            return;
        }
        if step > steps {
            self.pause();
            self.output.set_volume(1.0);
            return;
        }
        self.output.set_volume(1.0 - step as f32 / steps as f32);
        self.schedule(
            Duration::from_secs_f64(over / steps as f64),
            "fade",
            Box::new(move |c: &mut PlaybackController| c.fade_step(step + 1, steps, over)),
        );
    }

    pub fn next(&mut self) {
        self.log_command("next");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Next));
            return;
        }
        if self.is_playing {
            self.pressed("next");
        }
        self.log_skip("skipped", None);
        self.note_skip();
        self.last_move_by_hand = Some(Instant::now());
        if !self.queue.advance() {
            self.continue_into_autoplay();
            return;
        }
        self.queue_did_change();
        let playing = self.is_playing;
        self.rebuild_output(playing, 0.0);
    }

    /// Next on the last track goes on into what Autoplay has lined up, as the end of the
    /// track would. Without Autoplay it pauses, as it always did.
    pub(super) fn continue_into_autoplay(&mut self) {
        if !self.autoplay_active() {
            self.pause();
            return;
        }
        let generation = self.play_generation;
        let from = self.queue.current().map(|s| s.id.clone());
        let was_playing = self.is_playing;
        let app = self.app.clone();
        self.ask(
            move || app.autoplay_extend(generation),
            move |c, songs| {
                if c.play_generation != generation
                    || c.remote.is_some()
                    || c.queue.current().map(|s| s.id.clone()) != from
                {
                    return;
                }
                if !songs.is_empty() && !c.queue.has_up_next() {
                    c.append(songs);
                }
                if c.queue.advance() {
                    c.queue_did_change();
                    c.rebuild_output(was_playing, 0.0);
                } else {
                    c.pause();
                }
            },
        );
    }

    /// Rewinds first, the way every native player does, and only then goes back.
    pub fn previous(&mut self) {
        self.log_command("previous");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Previous));
            return;
        }
        if self.elapsed > 3.0 || !self.queue.rewind() {
            self.seek(0.0);
            return;
        }
        self.queue_did_change();
        if self.is_playing {
            self.pressed("previous");
        }
        self.log_skip("went back from", None);
        self.last_move_by_hand = Some(Instant::now());
        let playing = self.is_playing;
        self.rebuild_output(playing, 0.0);
    }

    /// A skip the mixes learn from: by hand, early, and of a track that was playing.
    pub(super) fn note_skip(&mut self) {
        let Some(song) = self.current_song.clone() else {
            return;
        };
        if self.is_comparing || !self.is_playing || self.is_buffering || !self.output.holds_current() {
            return;
        }
        if !skip::is_early(self.elapsed, self.current_length()) {
            return;
        }
        let since_move = self.last_move_by_hand.map(|t| t.elapsed().as_secs_f64());
        if skip::is_passing_through(since_move, self.elapsed) {
            self.log(
                "skips",
                &format!(
                    "\u{201c}{}\u{201d} ({}) passed over at {}: not counted",
                    song.title,
                    song.id,
                    clock(self.elapsed)
                ),
            );
            return;
        }
        self.app.record_skip(&song, self.elapsed);
    }

    pub(super) fn current_length(&self) -> f64 {
        if self.elapsed < 3.0
            && let Some(known) = self.current_song.as_ref().and_then(|s| s.duration).filter(|d| *d > 0)
        {
            return known as f64;
        }
        self.duration
    }

    pub(super) fn log_skip(&self, what: &str, target: Option<&str>) {
        let Some(song) = &self.current_song else {
            return;
        };
        let mut line = format!(
            "{what} \u{201c}{}\u{201d} ({}) at {} of {}",
            song.title,
            song.id,
            clock(self.elapsed),
            clock(self.current_length())
        );
        if let Some(target) = target {
            line.push_str(&format!(", to {target}"));
        }
        self.log("playback", &line);
    }

    pub fn set_speed(&mut self, value: f32) {
        self.log_command(&format!("speed {value}x"));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Speed);
            command.value = Some(value as f64);
            remote.send(command);
            return;
        }
        let stepped = (value.clamp(SPEED_RANGE.0, SPEED_RANGE.1) * 10.0).round() / 10.0;
        self.speed = stepped;
        self.output.set_rate(stepped);
        self.publish_now_playing();
    }

    pub fn skip_by(&mut self, seconds: f64) {
        self.log_command(&format!("skip {} s", seconds as i64));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Skip);
            command.seconds = Some(seconds);
            remote.send(command);
            return;
        }
        let target = self.elapsed + seconds;
        if self.duration > 0.0 && target >= self.duration - 1.0 {
            self.next();
            return;
        }
        self.seek(target.max(0.0));
    }

    pub fn seek(&mut self, seconds: f64) {
        if let Some(remote) = &self.remote {
            self.log_command(&format!("seek to {}", clock(seconds)));
            let mut command = RemoteCommand::new(Action::Seek);
            command.seconds = Some(seconds);
            remote.send(command);
            return;
        }
        if let Some(video) = self.video.as_mut() {
            video.seek(seconds);
            self.set_elapsed(seconds);
            self.tracker.interrupted(seconds);
            self.publish_now_playing();
            return;
        }
        if let Some(song) = self.queue.current() {
            self.log(
                "playback",
                &format!(
                    "\u{201c}{}\u{201d} ({}) moved from {} to {}",
                    song.title,
                    song.id,
                    clock(self.elapsed),
                    clock(seconds)
                ),
            );
        }
        if self.is_playing {
            self.pressed("seek");
        }
        self.output.seek(seconds);
        self.set_elapsed(seconds);
        self.tracker.interrupted(seconds);
        self.publish_now_playing();
    }

    pub fn jump(&mut self, index: usize) {
        self.log_command(&format!("jump to number {} in the queue", index + 1));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Jump);
            command.index = Some(index);
            remote.send(command);
            return;
        }
        self.pressed("jump");
        if index != self.queue.position {
            let target = format!("#{} of {}", index + 1, self.queue.order.len());
            self.log_skip("jumped from", Some(&target));
            self.note_skip();
        }
        self.last_move_by_hand = Some(Instant::now());
        self.queue.jump(index);
        self.queue_did_change();
        self.rebuild_output(true, 0.0);
    }

    pub fn remove_from_queue(&mut self, index: usize) {
        self.log_command(&format!("remove number {} from the queue", index + 1));
        let mut command = RemoteCommand::new(Action::Remove);
        command.index = Some(index);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        let was_current = index == self.queue.position;
        // The last entry, playing: nothing comes after it, so the queue is done. Its position
        // falls back to the entry before, which has already played and must not start again.
        let was_last = index + 1 == self.queue.order.len();
        self.queue.remove_at_order_index(index);
        self.queue_did_change();
        if was_current {
            let playing = self.is_playing && !was_last;
            if was_last {
                self.is_playing = false;
            }
            self.rebuild_output(playing, 0.0);
        } else {
            self.refill_window();
            self.persist();
        }
    }

    pub fn move_in_queue(&mut self, source: usize, destination: usize) {
        self.log_command(&format!(
            "move number {} to {} in the queue",
            source + 1,
            destination + 1
        ));
        let mut command = RemoteCommand::new(Action::Move);
        command.index = Some(source);
        command.to = Some(destination);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        self.queue.move_in_queue(source, destination);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    pub fn move_to_end(&mut self, index: usize) {
        let end = self.queue.order.len();
        self.move_in_queue(index, end);
    }

    pub fn toggle_shuffle(&mut self) {
        self.log_command(if self.queue.is_shuffled {
            "shuffle off"
        } else {
            "shuffle on"
        });
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Shuffle);
            command.shuffled = Some(!self.queue.is_shuffled);
            remote.send(command);
            return;
        }
        if self.queue.is_shuffled {
            self.queue.unshuffle();
        } else {
            let ordering = self.app.shuffle_ordering();
            let ordering_ref: Option<&Ordering> = ordering.as_ref().map(|f| f.as_ref() as &Ordering);
            self.queue.shuffle(true, ordering_ref);
            self.smoothen();
        }
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Smooth Shuffle's order for what is still to come, from the sonic service, put in
    /// place of the order the shuffle began with once it arrives -- if the queue is still
    /// that shuffle. Offline, or from a service that does not know, the Smart order stays.
    /// (Swift: `PlaybackController.smoothen`.)
    pub(super) fn smoothen(&mut self) {
        if self.remote.is_some() || !self.app.smooth_shuffle() {
            return;
        }
        let Some(current) = self.queue.current().map(|s| s.id.clone()) else {
            return;
        };
        let upcoming = self.queue.upcoming_shuffled_ids();
        if upcoming.len() < 2 {
            return;
        }
        let list = self.queue.list_id();
        let app = self.app.clone();
        let started = Instant::now();
        let mut ids = vec![current.clone()];
        ids.extend(upcoming.iter().cloned());
        let count = upcoming.len();
        let start = current.clone();
        self.ask(
            move || app.smooth_order(&ids, &start),
            move |c, answer| {
                let Some(answer) = answer.filter(|a| a.first() == Some(&current)) else {
                    c.log("shuffle", "smooth shuffle: no answer from sonic, the Smart order stays");
                    return;
                };
                if !c.reorder_upcoming(&list, &current, &answer[1..]) {
                    c.log("shuffle", "smooth shuffle: the queue changed before sonic answered");
                    return;
                }
                c.log(
                    "shuffle",
                    &format!(
                        "smooth shuffle: {count} songs put in order by sonic in {:.1} s",
                        started.elapsed().as_secs_f64()
                    ),
                );
            },
        );
    }

    pub fn cycle_repeat(&mut self) {
        self.log_command(&format!("repeat, was {:?}", self.queue.repeat_mode));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Repeat);
            command.repeat_mode = Some(self.queue.repeat_mode.next());
            remote.send(command);
            return;
        }
        self.queue.repeat_mode = self.queue.repeat_mode.next();
        self.refill_window();
        self.persist();
    }

    pub fn insert_picks(&mut self, songs: Vec<Song>, after: usize) {
        self.log_command(&format!("add {} picks after number {}", songs.len(), after + 1));
        if songs.is_empty() || self.remote.is_some() {
            return;
        }
        self.queue.insert_picks(songs, after);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    pub fn remove_upcoming(&mut self, ids: &HashSet<String>) {
        self.log_command(&format!("remove {} upcoming songs", ids.len()));
        if ids.is_empty() || self.remote.is_some() {
            return;
        }
        self.queue.remove_upcoming(ids);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Smooth Shuffle's answer from sonic, for the queue as it was when asked.
    pub fn reorder_upcoming(&mut self, list_id: &str, current_id: &str, ids: &[String]) -> bool {
        if self.queue.list_id() != list_id || self.queue.current().map(|s| s.id.as_str()) != Some(current_id) {
            return false;
        }
        if !self.queue.reorder_upcoming(ids) {
            return false;
        }
        self.queue_did_change();
        self.refill_window();
        self.persist();
        true
    }

    /// A mix playing keeps growing, so the queue never runs out mid-listen.
    pub fn mix_extended(&mut self, mix_title: &str, added: Vec<Song>) {
        if self.remote.is_none() && self.queue.source_description == mix_title && !added.is_empty() {
            self.append(added);
        }
    }

    pub fn is_self_extending(&self) -> bool {
        self.queue.station.as_ref().is_some_and(|s| s.is_endless())
            || self.app.mix_extends(&self.queue.source_description)
    }
}
