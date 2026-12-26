use super::*;

impl Core {
    pub(super) fn rebuild_tail(self: &Arc<Self>, upcoming_edited: bool) {
        self.align_window();
        let window = self.state.lock().unwrap().window.clone();
        let Some(current) = window.first().cloned() else {
            return;
        };
        let rate = self.with_mixer(|mixer| mixer.rate);
        let at_this_rate = |song: &&Song| self.backend.rate_for(own_rate(song)) == rate;
        let together = 1 + window[1..].iter().take_while(at_this_rate).count();
        self.ready_apart(window.get(1).filter(|_| together == 1));
        let window = &window[..together];
        let fade: Option<(Song, Fade)> = window
            .get(1)
            .and_then(|next| self.policy.transition(&current, next).map(|f| (next.clone(), f)));
        let desired_tail: Vec<Song> = if fade.is_none() {
            self.gapless_run(window).into_iter().skip(1).collect()
        } else {
            Vec::new()
        };
        let desired_incoming: Vec<Song> = if fade.is_some() {
            self.gapless_run(&window[1..])
        } else {
            Vec::new()
        };

        let (present_tail, present_incoming) = self.with_mixer(|mixer| {
            (
                mixer
                    .active
                    .as_ref()
                    .map(|v| v.sources.iter().skip(1).map(|s| s.song.id.clone()).collect::<Vec<_>>())
                    .unwrap_or_default(),
                mixer
                    .incoming
                    .as_ref()
                    .map(|v| v.sources.iter().map(|s| s.song.id.clone()).collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
        });
        // Sources are made outside the lock: making one asks the controller where its bytes
        // are, and allocates its ring.
        let kept_tail = common_prefix(&present_tail, &desired_tail);
        let new_tail: Vec<Arc<TrackSource>> = desired_tail
            .iter()
            .skip(kept_tail)
            .filter_map(|s| self.make_source(s, rate))
            .collect();
        let kept_incoming = common_prefix(&present_incoming, &desired_incoming);
        let new_incoming: Vec<Arc<TrackSource>> = desired_incoming
            .iter()
            .skip(kept_incoming)
            .filter_map(|s| self.make_source(s, rate))
            .collect();

        let mut released: Vec<Arc<TrackSource>> = Vec::new();
        let applied = self.with_mixer(|mixer| {
            let Some(active) = mixer.active.as_mut() else {
                return false;
            };
            if active.sources.first().map(|s| s.song.id.as_str()) != Some(current.id.as_str()) {
                return false;
            }
            let outgoing_serial = active.sources[0].serial;
            let mut tail: Vec<Arc<TrackSource>> = active.sources.drain(1..).collect();
            released.extend(tail.drain(kept_tail.min(tail.len())..));
            active.sources.extend(tail);
            active.sources.extend(new_tail.iter().cloned());
            if desired_incoming.is_empty() {
                if let Some(incoming) = mixer.incoming.take() {
                    released.extend(incoming.sources);
                }
            } else if let (Some(incoming), true) = (mixer.incoming.as_mut(), kept_incoming > 0) {
                let dropped: Vec<_> = incoming
                    .sources
                    .drain(kept_incoming.min(incoming.sources.len())..)
                    .collect();
                released.extend(dropped);
                incoming.sources.extend(new_incoming.iter().cloned());
            } else {
                if let Some(incoming) = mixer.incoming.take() {
                    released.extend(incoming.sources);
                }
                mixer.incoming = (!new_incoming.is_empty()).then(|| Voice::new(new_incoming.clone()));
            }
            mixer.plan = match (&fade, mixer.incoming.as_ref()) {
                (Some((song, f)), Some(incoming))
                    if incoming.sources.first().map(|s| s.song.id.as_str()) == Some(song.id.as_str()) =>
                {
                    Some(FadePlan {
                        outgoing_serial,
                        incoming_id: song.id.clone(),
                        overlap: f.overlap,
                        beats: f.beats.clone(),
                        plain_because: f.plain_because.clone(),
                    })
                }
                _ => None,
            };
            true
        });
        if !applied {
            released = new_tail.into_iter().chain(new_incoming).collect();
        } else if !new_tail.is_empty() || !new_incoming.is_empty() {
            self.state.lock().unwrap().tail_changed_at = upcoming_edited.then(Instant::now);
        }
        for source in released {
            source.cancel();
        }
        self.start_ahead();
    }

    pub(super) fn align_window(&self) {
        let actual = self.with_mixer(|mixer| {
            mixer
                .active
                .as_ref()
                .and_then(|v| v.sources.first())
                .map(|s| (s.song.id.clone(), s.serial))
        });
        let Some((id, serial)) = actual else { return };
        let mut state = self.state.lock().unwrap();
        if serial == state.window_serial {
            return;
        }
        if let Some(index) = state.window.iter().skip(1).position(|s| s.id == id).map(|i| i + 1) {
            state.window.drain(..index);
            state.window_serial = serial;
        }
    }

    fn ready_apart(&self, next: Option<&Song>) {
        let waiting = self.state.lock().unwrap().waiting_apart.clone();
        if waiting.as_ref().map(|s| &s.song.id) == next.map(|s| &s.id) {
            return;
        }
        let made = next.and_then(|song| self.make_source(song, self.backend.rate_for(own_rate(song))));
        self.state.lock().unwrap().waiting_apart = made;
        if let Some(waiting) = waiting {
            waiting.cancel();
        }
    }

    fn gapless_run(&self, songs: &[Song]) -> Vec<Song> {
        let Some(first) = songs.first() else {
            return Vec::new();
        };
        let mut run = vec![first.clone()];
        let mut previous = first;
        for song in &songs[1..] {
            if self.policy.transition(previous, song).is_some() {
                break;
            }
            run.push(song.clone());
            previous = song;
        }
        run
    }

    pub(super) fn start_ahead(&self) {
        let (current, follower, incoming, trigger) = self.with_mixer(|mixer| {
            let active = mixer.active.as_ref();
            (
                active.and_then(|v| v.sources.first().cloned()),
                active.and_then(|v| v.sources.get(1).cloned()),
                mixer.incoming.as_ref().and_then(|v| v.sources.first().cloned()),
                mixer
                    .plan
                    .as_ref()
                    .map(|p| p.beats.as_ref().map(|b| b.start).unwrap_or(0.0)),
            )
        });
        let Some(current) = current else { return };
        current.start();
        let position = current.position();
        let remaining = if current.duration() > 0.0 {
            current.duration() - position
        } else {
            0.0
        };
        let settled = current.is_ready() || position > START_AFTER;
        let tail_age = self.state.lock().unwrap().tail_changed_at.map(|at| at.elapsed());
        if let Some(follower) = follower
            && starts_now(follower.location.is_local, remaining, settled, tail_age)
        {
            follower.start();
        }
        if let Some(incoming) = incoming {
            let due = trigger
                .map(|t| if t > 0.0 { t - position } else { remaining })
                .unwrap_or(remaining);
            if starts_now(incoming.location.is_local, due, settled, tail_age) {
                incoming.start();
            }
        }
        let apart = self.state.lock().unwrap().waiting_apart.clone();
        if let Some(apart) = apart
            && starts_now(apart.location.is_local, remaining, settled, tail_age)
        {
            apart.start();
        }
    }
}

fn common_prefix(present: &[String], desired: &[Song]) -> usize {
    present.iter().zip(desired).take_while(|(p, d)| **p == d.id).count()
}
