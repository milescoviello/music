//! The controller's view of the app (`AppContext`), over the app's services.

use super::*;

/// The controller's view of the app.
pub struct EngineContext(pub Arc<App>);

impl EngineContext {
    /// Whether the app has its own Autoplay ([`PlayHooks::has_autoplay`]).
    fn phone_autoplay(&self) -> bool {
        self.0
            .play_hooks
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|h| h.has_autoplay())
    }
}

impl AppContext for EngineContext {
    fn network(&self) -> Network {
        *self.0.network.read().unwrap()
    }

    fn download_path(&self, song: &Song) -> Option<String> {
        self.0
            .download_path_of(&song.id)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn download_is_original(&self, song_id: &str) -> bool {
        let mut downloads = self.0.downloads.lock().unwrap();
        downloads
            .catalog()
            .entries
            .get(song_id)
            .is_none_or(|e| e.quality() == music_core::download_catalog::DownloadQuality::Original)
    }

    fn uses_download(&self, network: Network) -> bool {
        self.0.streaming_policy().uses_download(App::network_kind(network))
    }

    fn variant(&self, song: &Song, network: Network) -> Variant {
        match self.0.streaming_policy().variant(song, App::network_kind(network)) {
            StreamVariant::Original => Variant::Original,
            StreamVariant::Mp3(_) => Variant::Mp3,
        }
    }

    fn cached_file(&self, song_id: &str, variant: Variant) -> Option<String> {
        let wanted = match variant {
            Variant::Original => StreamVariant::Original,
            Variant::Mp3 => StreamVariant::Mp3(0),
        };
        self.0
            .stream_cache
            .file(song_id, &wanted)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn any_cached_file(&self, song_id: &str) -> Option<String> {
        self.0
            .stream_cache
            .any_file(song_id)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn stream_url(&self, song: &Song, variant: Variant) -> Option<String> {
        let policy = self.0.streaming_policy();
        let core = App::core_variant(variant, song, &policy, self.network());
        self.0
            .signed_url("stream.view", &StreamingPolicy::stream_query(song, &core))
    }

    fn converted_url(&self, song: &Song) -> Option<String> {
        let conversion = self.0.streaming_policy().conversion(App::network_kind(self.network()));
        self.0
            .signed_url("stream.view", &StreamingPolicy::stream_query(song, &conversion))
    }

    fn is_server_silent(&self) -> bool {
        self.0.is_server_silent()
    }

    fn is_server_unreachable(&self) -> bool {
        self.is_server_silent() || self.network() == Network::Offline
    }

    fn is_playable_here(&self, song: &Song) -> bool {
        self.0.download_path_of(&song.id).is_some() || self.0.stream_cache.any_file(&song.id).is_some()
    }

    /// Smart Shuffle's order (and Smooth Shuffle's first one), from the play log and the
    /// skips as they are now; the plain shuffle for Random. (Swift: `shuffleOrdering`.)
    fn shuffle_ordering(&self) -> Option<crate::context::ShuffleOrdering> {
        if self.0.player_settings().shuffle == crate::player_settings::ShuffleStyle::Random {
            return None;
        }
        let mut last_played: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for play in self.0.history.plays().iter() {
            let key = crate::mix::identity(&play.title, Some(&play.artist));
            let at = play.at.unix();
            let entry = last_played.entry(key).or_insert(at);
            if at > *entry {
                *entry = at;
            }
        }
        let skipped = self.0.skip_penalties();
        Some(Box::new(move |indices: &[usize], tracks: &[Song]| {
            let mut random = || rand::random::<f64>();
            crate::smart_shuffle::order(
                indices,
                tracks,
                &last_played,
                &skipped,
                crate::dates::now_unix(),
                &mut random,
            )
        }))
    }

    fn smooth_shuffle(&self) -> bool {
        self.0.player_settings().shuffle == crate::player_settings::ShuffleStyle::Smooth
    }

    fn smooth_order(&self, ids: &[String], start: &str) -> Option<Vec<String>> {
        let client = self.0.sonic.client(&self.0);
        let ids = ids.to_vec();
        let start = start.to_string();
        self.0
            .runtime
            .block_on(async move { client.smooth(&ids, Some(&start)).await.ok().flatten() })
    }

    fn video_mode(&self) -> bool {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            return hooks.mode();
        }
        self.0.video.mode(&self.0)
    }

    fn video_takes_over(&self, song: &Song) -> bool {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            return hooks.mode();
        }
        self.0.video.takes_over(&self.0, song)
    }

    fn video_follow(&self, song: Option<Song>, at: f64, playing: bool, changed: bool) {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            hooks.follow(song, at, playing, changed);
            return;
        }
        self.0.video.follow(&self.0, song, at, playing, changed);
    }

    fn video_went_remote(&self) {
        if let Some(hooks) = self.0.video_hooks.read().unwrap().as_ref() {
            hooks.went_remote();
            return;
        }
        self.0.video.player_went_remote();
    }

    fn server_answers_quickly(&self) -> bool {
        let app = self.0.clone();
        self.0
            .runtime
            .block_on(async move { app.server_answers_quickly().await })
    }

    fn record_start(&self, songs: &[Song], source: &str, station: Option<&Station>) {
        let playlists = self.0.playlists.read().unwrap().clone();
        self.0
            .record_origin(PlayOrigin::infer(songs, source, station, &playlists));
    }

    fn mix_extends(&self, source: &str) -> bool {
        self.0.mixes.extends(source)
    }

    fn extend_mix(&self, source: &str) {
        crate::daily_mixes::DailyMixes::extend(&self.0, source, self.0.scope.mix_scope());
    }

    fn top_up_mixes_while_listening(&self) {
        // The phone's mixes are its Swift side's, which grow them itself.
        if RUNS_BACKGROUND_SYNC {
            crate::daily_mixes::DailyMixes::top_up_while_listening(&self.0, self.0.scope.mix_scope());
        }
    }

    fn record_skip(&self, song: &Song, at: f64) {
        if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref() {
            hooks.skipped(song, at);
            return;
        }
        self.0.record_skip(song, at);
    }

    fn queue_changed(&self, queue: &PlaybackQueue, about: crate::autoplay::QueueAbout) {
        crate::station_service::StationService::queue_changed(&self.0, queue);
        // The phone works out its own options, to show them: asking the server twice over
        // for the same thing would be waste, and the two picks would differ.
        if !self.phone_autoplay() {
            crate::autoplay::AutoplayService::queue_changed(&self.0, queue, about);
        }
        crate::guest_dj_service::GuestDJService::queue_changed(&self.0);
    }

    fn queue_replaced(&self) {
        crate::guest_dj_service::GuestDJService::queue_replaced(&self.0);
    }

    fn track_did_finish(&self, next: Option<&Song>) -> bool {
        let stops = self.0.sleep_timer.lock().unwrap().track_did_finish(next);
        if stops {
            self.0.log("sleep", "the track ended: stopping");
            self.0.emit(Event::SleepTimer);
            if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref() {
                hooks.sleep_stopped();
            }
        }
        stops
    }

    fn autoplay_enabled(&self) -> bool {
        self.0.autoplay.is_enabled()
    }

    fn autoplay_extend(&self, generation: u64) -> Vec<Song> {
        if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref().filter(|h| h.has_autoplay()) {
            let songs = hooks.autoplay_songs();
            self.0.log(
                "autoplay",
                &format!(
                    "the phone's Autoplay gave {} songs for the end of the queue",
                    songs.len()
                ),
            );
            return songs;
        }
        let app = self.0.clone();
        self.0
            .runtime
            .block_on(async move { crate::autoplay::AutoplayService::extend(&app, generation).await })
    }

    fn record_play(&self, song: &Song, at: Date) {
        if let Some(hooks) = self.0.play_hooks.read().unwrap().as_ref() {
            hooks.played(song, at.unix());
            return;
        }
        self.0.history.record(song, SwiftDate(at.0));
    }

    /// A chain per track: its own ReplayGain, the shared leveling, EQ and limiter.
    fn make_chain(&self, song: &Song) -> Option<DspChain> {
        Some(DspChain::new(song.replay_gain.clone(), self.0.audio.dsp.clone()))
    }

    fn transition_overlap(&self, from: &Song, to: &Song) -> Option<f64> {
        self.0.audio.transition_overlap(from, to)
    }

    fn beat_matched_fades(&self) -> bool {
        self.0.audio.beat_matched_fades()
    }

    fn beat_match(&self, from: &Song, to: &Song, overlap: f64) -> Result<music_player::beatmatch::Plan, String> {
        self.0.audio.beat_match(from, to, overlap)
    }

    fn plan_cache(&self, window: &[Song], upcoming: &[Song], hold: bool) {
        let app = &self.0;
        let near: Vec<Song> = window.iter().chain(upcoming.iter()).take(3).cloned().collect();
        crate::audio_settings::AudioSettings::prepare(app, &near);
        let network = self.network();
        if hold || network == Network::Offline || app.phase() != Phase::Ready {
            app.stream_cache.pause();
            return;
        }
        let policy = app.streaming_policy();
        app.stream_cache.set_max_bytes(policy.cache_bytes());
        let ahead = policy.tracks_ahead(App::network_kind(network)).max(0) as usize;
        let mut wanted: Vec<&Song> = window.iter().take(1).collect();
        wanted.extend(upcoming.iter().take(ahead));
        let mut requests = Vec::new();
        for song in wanted {
            if app.download_path_of(&song.id).is_some() && policy.uses_download(App::network_kind(network)) {
                continue;
            }
            let variant = policy.variant(song, App::network_kind(network));
            if let Some(url) = app.cache_url(song, &variant) {
                requests.push(CacheRequest {
                    song: song.clone(),
                    variant,
                    url,
                });
            }
        }
        app.stream_cache.prefetch(requests);
    }

    fn scrobble(&self, song_id: &str, submission: bool, at: Date) {
        let app = &self.0;
        if app.test_copy {
            return;
        }
        let listened = SwiftDate(at.0);
        if submission && self.is_server_silent() {
            app.outbox.enqueue_play(song_id, listened, false);
            return;
        }
        let client = app.tasks_client();
        let outbox = app.outbox.clone();
        let id = song_id.to_string();
        let ms = (listened.unix() * 1000.0) as i64;
        app.runtime.spawn(async move {
            let result = client
                .scrobble(&id, submission, if submission { Some(ms) } else { None })
                .await;
            if let Err(error) = result
                && submission
            {
                outbox.enqueue_play(&id, listened, error.is_unanswered());
            }
        });
    }

    fn bookmark(&self, write: BookmarkWrite) {
        let app = &self.0;
        if app.test_copy {
            return;
        }
        let client = app.tasks_client();
        let outbox = app.outbox.clone();
        app.runtime.spawn(async move {
            let (id, position) = match &write {
                BookmarkWrite::Set { id, position_ms } => (id.clone(), Some(*position_ms)),
                BookmarkWrite::Delete { id } => (id.clone(), None),
            };
            let result = match position {
                Some(p) => client.create_bookmark(&id, p, None).await,
                None => client.delete_bookmark(&id).await,
            };
            match result {
                Ok(()) => outbox.discard(&id, &[music_core::outbox::Kind::Bookmark]),
                Err(_) => outbox.enqueue_bookmark(&id, position),
            }
        });
    }

    fn now_playing(&self, info: Option<NowPlaying>) {
        if let Some(hook) = self.0.now_playing_hook.lock().unwrap().as_ref() {
            hook(info);
        }
    }

    fn push_queue(&self, queue: &PlaybackQueue, elapsed: f64) {
        crate::queue_sync::QueueSync::push(&self.0, queue, elapsed);
    }

    fn push_queue_now(&self, queue: &PlaybackQueue, elapsed: f64) {
        crate::queue_sync::QueueSync::push_now(&self.0, queue, elapsed);
    }

    fn push_place(&self, queue: &PlaybackQueue, elapsed: f64) {
        crate::queue_sync::QueueSync::push_place(&self.0, queue, elapsed);
    }

    fn hold_uploads(&self, seconds: f64) {
        self.0.queue_sync.hold_uploads(seconds);
    }

    fn log(&self, area: &str, line: &str) {
        self.0.log(area, line);
    }
}
