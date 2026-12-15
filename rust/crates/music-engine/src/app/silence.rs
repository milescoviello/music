//! The server's silence and the network, and what is read or kept around them: the cached
//! library, the library scope, skips, play origins and the outbox.

use super::*;

impl App {
    // MARK: The server's silence

    pub fn network(&self) -> Network {
        *self.network.read().unwrap()
    }

    pub fn is_server_silent(&self) -> bool {
        self.server_silent_since.lock().unwrap().is_some()
    }

    /// When the server went silent, on the wall clock: for a Send Logs report.
    pub fn server_silent_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        *self.server_silent_at.lock().unwrap()
    }

    /// No server to be had: no network at all, or one that reaches nothing.
    pub fn is_server_unreachable(&self) -> bool {
        self.is_server_silent() || *self.network.read().unwrap() == Network::Offline
    }

    pub fn is_showing_cached_data(&self) -> bool {
        self.cached_data_since.lock().unwrap().is_some()
    }

    /// Before a screen begins a round of loads: the "saved copies" flag reflects this pass.
    pub fn begin_load_pass(&self) {
        if self.cached_data_since.lock().unwrap().take().is_some() {
            self.emit(Event::CachedData);
        }
    }

    pub(super) fn showing_cached(&self) {
        *self.cached_data_since.lock().unwrap() = Some(Instant::now());
        self.emit(Event::CachedData);
    }

    /// The server answered something (no request in hand: a quick question's answer).
    pub fn server_answered(&self) {
        self.server_answered_request(Instant::now());
    }

    /// The server answered a request sent at `sent`. After a silence it is there again;
    /// sent after the saved copies went up, the app stops saying otherwise.
    pub fn server_answered_request(&self, sent: Instant) {
        let was = self.server_silent_since.lock().unwrap().take();
        *self.server_silent_at.lock().unwrap() = None;
        if let Some(silent) = was {
            self.log(
                "network",
                &format!(
                    "the server answers again, after {} without",
                    music_core::diagnostics::duration(silent.elapsed().as_secs_f64())
                ),
            );
            self.server_returns.fetch_add(1, Ordering::SeqCst);
            self.flush_outbox();
            self.emit(Event::ServerReturned);
        }
        let mut since = self.cached_data_since.lock().unwrap();
        if since.is_some_and(|s| sent > s) {
            *since = None;
            drop(since);
            self.emit(Event::CachedData);
        }
    }

    /// A request went unanswered. Silent only when the quick question goes unanswered too:
    /// one request can hang on its own -- the server stuck reading one song's file -- while
    /// it answers everything else, and taking that for silence flipped the whole app into
    /// its offline ways and back every fifteen seconds.
    pub(super) fn request_unanswered(self: &Arc<Self>, confirmed: bool) {
        if confirmed {
            return self.server_went_silent();
        }
        if self.is_server_silent() || self.silence_check.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.runtime.spawn(async move {
            app.server_answers_quickly().await;
            app.silence_check.store(false, Ordering::SeqCst);
        });
    }

    pub fn server_went_silent(self: &Arc<Self>) {
        {
            let mut since = self.server_silent_since.lock().unwrap();
            if since.is_some() {
                return;
            }
            *since = Some(Instant::now());
            *self.server_silent_at.lock().unwrap() = Some(chrono::Utc::now());
        }
        self.log(
            "network",
            "the server isn't answering: saved copies first until it does",
        );
        self.emit(Event::ServerSilent);
        let app = self.clone();
        self.runtime.spawn(async move {
            if app.try_other_addresses().await {
                let client = app.tasks_client();
                let _ = client.ping_with_timeout(std::time::Duration::from_secs(3)).await;
            }
        });
        self.probe_while_silent();
    }

    /// The smallest request there is, now and then while the server answers nothing: what
    /// waits on it comes back by itself when it does. 15 s, doubling to a minute.
    pub(super) fn probe_while_silent(self: &Arc<Self>) {
        if self.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.runtime.spawn(async move {
            let mut wait = 15.0f64;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs_f64(wait)).await;
                if !app.is_server_silent() {
                    break;
                }
                let client = app.tasks_client();
                let _ = client.ping().await;
                wait = (wait * 2.0).min(60.0);
            }
            app.probing.store(false, Ordering::SeqCst);
        });
    }

    /// Whether the server answers, asked with a short wait; at another of its machine's
    /// addresses when not at this one.
    pub async fn server_answers_quickly(self: &Arc<Self>) -> bool {
        let client = self.tasks_client();
        if client
            .ping_with_timeout(std::time::Duration::from_secs(3))
            .await
            .is_ok()
        {
            return true;
        }
        if !self.try_other_addresses().await {
            return false;
        }
        client
            .ping_with_timeout(std::time::Duration::from_secs(3))
            .await
            .is_ok()
    }

    /// Another of the server machine's addresses, when the one in use answers nothing: the
    /// first of them to answer is used from now on. True when one answered.
    pub(super) async fn try_other_addresses(&self) -> bool {
        let _one_at_a_time = self.rerouting.lock().await;
        let client = self.tasks_client();
        let in_use = self.route.away().or_else(|| self.route.set_up());
        for host in self.route.hosts() {
            if Some(&host) == in_use.as_ref() {
                continue;
            }
            if !client.answers_at(&host, std::time::Duration::from_secs(3)).await {
                continue;
            }
            self.route.use_host(Some(&host));
            self.log(
                "network",
                &format!(
                    "{} answers nothing; the server answers at {host}, used from now on",
                    in_use.as_deref().unwrap_or("the server's address")
                ),
            );
            return true;
        }
        false
    }

    /// The server's answer, saved for next time; the saved copy when it answers nothing.
    /// While it is silent, the saved copy at once and the server asked behind it.
    pub async fn cached<T, F, Fut>(self: &Arc<Self>, key: &str, fetch: F) -> Option<T>
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + 'static,
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    {
        if self.is_server_silent()
            && let Some(saved) = self.cache.load::<T>(key)
        {
            let app = self.clone();
            let key = key.to_string();
            self.runtime.spawn(async move {
                let _ = app.cache.value(&key, fetch).await;
            });
            self.showing_cached();
            return Some(saved);
        }
        let (value, is_stale) = self.cache.value(key, fetch).await;
        if is_stale && value.is_some() {
            self.showing_cached();
        }
        value
    }

    /// The library being browsed.
    pub fn library_scope(&self) -> LibraryScope {
        self.scope.scope()
    }

    pub fn set_library_scope(&self, scope: &LibraryScope) {
        let before = self.scope.generation.load(Ordering::SeqCst);
        self.scope.set_scope(scope);
        if self.scope.generation.load(Ordering::SeqCst) != before {
            self.emit(Event::Scope);
        }
    }

    pub fn set_playlists(&self, playlists: Vec<music_core::models::Playlist>) {
        *self.playlists.write().unwrap() = playlists;
        self.emit(Event::Playlists);
    }

    /// The play log as the skip scores read it: each play's recording and time.
    pub(super) fn play_identities(&self) -> Vec<(String, Date)> {
        self.history
            .plays()
            .iter()
            .map(|p| (crate::mix::identity(&p.title, Some(&p.artist)), Date(p.at.0)))
            .collect()
    }

    /// Skips held against recordings (empty while skips do not shape what plays).
    pub fn skip_penalties(&self) -> std::collections::HashMap<String, f64> {
        let log = self.skips.lock().unwrap();
        if !log.shapes_what_plays() {
            return Default::default();
        }
        log.penalties(&self.play_identities(), Date::now())
    }

    /// The recordings the mixes and radio leave out.
    pub fn skips_avoided(&self) -> std::collections::HashSet<String> {
        crate::skip::avoided(&self.skip_penalties())
    }

    pub fn record_skip(self: &Arc<Self>, song: &Song, position: f64) {
        let shapes = {
            let mut log = self.skips.lock().unwrap();
            log.record(song, position);
            log.shapes_what_plays()
        };
        let mut line = format!(
            "“{}” ({}) skipped at {}",
            song.title,
            song.id,
            crate::controller::clock(position)
        );
        if shapes {
            let avoided = self.skips_avoided().contains(&crate::mix::song_identity(song));
            line += if avoided {
                ": now left out of mixes and radio"
            } else {
                ": counts against it"
            };
        }
        self.log("skips", &line);
        // Saved three seconds after the last skip.
        let ticket = self.skips_saving.fetch_add(1, Ordering::SeqCst) + 1;
        let app = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            if app.skips_saving.load(Ordering::SeqCst) == ticket {
                let _ = app.skips.lock().unwrap().save();
            }
        });
    }

    pub fn record_origin(&self, origin: Option<PlayOrigin>) {
        let Some(origin) = origin else { return };
        let mut recent = self.recent_plays.lock().unwrap();
        recent.record(origin);
        recent.save(&self.settings);
        drop(recent);
        self.emit(Event::RecentPlays);
    }

    pub fn set_network(&self, network: Network) {
        let previous = std::mem::replace(&mut *self.network.write().unwrap(), network);
        if previous != network {
            self.log("network", &format!("now {network}"));
            if network != Network::Offline {
                self.stream_cache.network_returned();
            }
        }
    }

    /// The network changed (GIO's monitor on the desktop, the phone's path monitor): the
    /// streaming settings follow it, the player plans again, and what was done offline goes
    /// up as soon as there is a network. (Swift: `reachability.onNetworkChange` and
    /// `onCameOnline`.)
    pub fn network_changed(self: &Arc<Self>, network: Network) {
        let previous = self.network();
        if previous == network {
            return;
        }
        self.set_network(network);
        self.engine_send(|e| e.playback.network_changed());
        if previous == Network::Offline {
            self.flush_outbox();
        }
        self.emit(Event::Network);
    }

    /// Sends what is owed, once, in the background.
    pub fn flush_outbox(&self) {
        if self.test_copy || self.flushing.swap(true, Ordering::SeqCst) {
            return;
        }
        let client = self.tasks_client();
        let outbox = self.outbox.clone();
        let settings = self.settings.clone();
        let paths = self.paths.clone();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        self.runtime.spawn(async move {
            outbox.flush(&client).await;
            // The reports kept from failed sends go up with this flush, as Swift's does.
            crate::log_report::flush_unsent_logs(&settings, &paths.root).await;
            flag.store(true, Ordering::SeqCst);
        });
        self.flushing.store(false, Ordering::SeqCst);
    }
}
