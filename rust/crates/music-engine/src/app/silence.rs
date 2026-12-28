use super::*;

#[cfg(not(test))]
const FIRST_PROBE_SECONDS: f64 = 15.0;
#[cfg(test)]
const FIRST_PROBE_SECONDS: f64 = 0.05;
const QUICK: std::time::Duration = std::time::Duration::from_secs(3);

impl App {
    pub fn network(&self) -> Network {
        *self.network.read().unwrap()
    }

    pub fn is_server_silent(&self) -> bool {
        self.server_silent_since.borrow().is_some()
    }

    pub fn server_silent_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        *self.server_silent_at.lock().unwrap()
    }

    pub fn is_server_unreachable(&self) -> bool {
        self.is_server_silent() || *self.network.read().unwrap() == Network::Offline
    }

    pub fn is_showing_cached_data(&self) -> bool {
        self.cached_data_since.lock().unwrap().is_some()
    }

    pub fn begin_load_pass(&self) {
        if self.cached_data_since.lock().unwrap().take().is_some() {
            self.emit(Event::CachedData);
        }
    }

    pub(super) fn showing_cached(&self) {
        *self.cached_data_since.lock().unwrap() = Some(Instant::now());
        self.emit(Event::CachedData);
    }

    pub fn server_answered(&self) {
        self.server_answered_request(Instant::now());
    }

    pub fn server_answered_request(&self, sent: Instant) {
        let was = self.server_silent_since.send_replace(None);
        *self.server_silent_at.lock().unwrap() = None;
        if let Some(silent) = was {
            self.log(
                "network",
                &format!(
                    "the server answers again, after {} without",
                    music_core::diagnostics::duration(silent.elapsed().as_secs_f64())
                ),
            );
            self.server_found();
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

    /// One request can hang on its own, the server stuck reading one song's file, while it answers everything
    /// else: taking that for silence flipped the whole app offline and back every fifteen seconds.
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
        let went_silent = self.server_silent_since.send_if_modified(|since| {
            let first = since.is_none();
            since.get_or_insert_with(Instant::now);
            first
        });
        if !went_silent {
            return;
        }
        *self.server_silent_at.lock().unwrap() = Some(chrono::Utc::now());
        self.route.changed();
        self.log(
            "network",
            "the server isn't answering: saved copies first until it does",
        );
        self.emit(Event::ServerSilent);
        let app = self.clone();
        self.runtime.spawn(async move { app.server_answers_quickly().await });
        self.probe_while_silent();
    }

    pub(super) fn probe_while_silent(self: &Arc<Self>) {
        if self.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.runtime.spawn(async move {
            let mut wait = FIRST_PROBE_SECONDS;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs_f64(wait)).await;
                if !app.is_server_silent() {
                    break;
                }
                app.server_answers_quickly().await;
                wait = (wait * 2.0).min(60.0);
            }
            app.probing.store(false, Ordering::SeqCst);
        });
    }

    pub fn server_may_be_back(self: &Arc<Self>) {
        if self.is_server_silent() {
            let app = self.clone();
            self.runtime.spawn(async move { app.server_answers_quickly().await });
        }
    }

    pub async fn server_answers_quickly(self: &Arc<Self>) -> bool {
        let client = self.tasks_client();
        if self.route.hosts().len() < 2 {
            let answered = client.ping_with_timeout(QUICK).await.is_ok();
            if answered {
                self.server_found();
            }
            return answered;
        }
        let asked = Instant::now();
        let Some(host) = self
            .route
            .first_to_answer(|host| {
                let client = client.clone();
                async move { client.answers_at(&host, QUICK).await }
            })
            .await
        else {
            if client.is_configured() {
                self.request_unanswered(true);
            }
            return false;
        };
        self.use_address(&host);
        self.server_found();
        self.server_answered_request(asked);
        true
    }

    fn use_address(&self, host: &str) {
        let in_use = self.route.away().or_else(|| self.route.set_up());
        if in_use.as_deref() == Some(host) {
            return;
        }
        self.route.use_host(Some(host));
        self.log(
            "network",
            &format!("the server answers at {host} first, used from now on"),
        );
    }

    fn server_found(&self) {
        let Some(waiting) = self.route.found_asking_again() else {
            return;
        };
        if waiting > 0 {
            self.log(
                "network",
                &format!("the server is found: {waiting} waiting requests asked again"),
            );
        }
        self.audio.forget_failed_fetches();
        self.engine_send(|e| e.playback.prepare_transitions());
    }

    pub fn server_address_changed(&self) {
        if !self.route.reload() {
            return;
        }
        let host = self.route.away().or_else(|| self.route.set_up());
        self.log(
            "network",
            &format!(
                "the engine asks the server at {} too",
                host.as_deref().unwrap_or("its address")
            ),
        );
        self.server_found();
    }

    pub async fn cached<T, F, Fut>(self: &Arc<Self>, key: &str, fetch: F) -> Option<T>
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + 'static,
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    {
        let (value, is_stale) = self.latest(key, fetch).await;
        if is_stale && value.is_some() {
            self.showing_cached();
        }
        value
    }

    /// The fetch goes on after the saved copy is returned, for next time.
    pub async fn latest<T, F, Fut>(self: &Arc<Self>, key: &str, fetch: F) -> (Option<T>, bool)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Send + 'static,
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    {
        let app = self.clone();
        let owned = key.to_string();
        let mut loading = Box::pin(async move { app.cache.value(&owned, fetch).await });
        tokio::select! {
            answer = &mut loading => answer,
            saved = self.saved_once_silent(key) => {
                self.runtime.spawn(loading);
                (Some(saved), true)
            }
        }
    }

    async fn saved_once_silent<T: serde::de::DeserializeOwned>(&self, key: &str) -> T {
        let mut silent = self.server_silent_since.subscribe();
        if silent.wait_for(Option::is_some).await.is_ok()
            && let Some(saved) = self.cache.load(key)
        {
            return saved;
        }
        std::future::pending().await
    }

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

    pub(super) fn play_identities(&self) -> Vec<(String, Date)> {
        self.history
            .plays()
            .iter()
            .map(|p| (crate::mix::identity(&p.title, Some(&p.artist)), Date(p.at.0)))
            .collect()
    }

    pub fn skip_penalties(&self) -> std::collections::HashMap<String, f64> {
        let log = self.skips.lock().unwrap();
        if !log.shapes_what_plays() {
            return Default::default();
        }
        log.penalties(&self.play_identities(), Date::now())
    }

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

    pub fn network_changed(self: &Arc<Self>, network: Network) {
        let previous = self.network();
        if previous == network {
            return;
        }
        self.set_network(network);
        self.route.changed();
        if network != Network::Offline {
            let app = self.clone();
            self.runtime.spawn(async move { app.server_answers_quickly().await });
        }
        self.engine_send(|e| e.playback.network_changed());
        if previous == Network::Offline {
            self.flush_outbox();
        }
        self.emit(Event::Network);
    }

    pub fn flush_outbox(&self) {
        if self.test_copy || self.flushing.swap(true, Ordering::SeqCst) {
            return;
        }
        let client = self.tasks_client();
        let outbox = self.outbox.clone();
        let logs = self.sonic.client(self);
        let paths = self.paths.clone();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        self.runtime.spawn(async move {
            outbox.flush(&client).await;
            crate::log_report::flush_unsent_logs(&logs, &paths.root).await;
            flag.store(true, Ordering::SeqCst);
        });
        self.flushing.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_core::keychain::StoredCredentials;
    use music_core::paths::Paths;
    use std::time::Duration;

    async fn answer_pings(listener: tokio::net::TcpListener) {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let body = r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    }

    #[test]
    fn an_address_chosen_by_the_phone_is_what_the_engine_asks() {
        let dir = std::env::temp_dir().join(format!("address-{}", uuid::Uuid::new_v4()));
        let settings = Settings::memory();
        let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), settings.clone());
        app.route.learn("192.0.2.1", &["198.51.100.1".to_string()]);
        let phone = music_core::server_route::ServerRoute::new(Arc::new(RouteSettings(settings)));
        phone.use_host(Some("198.51.100.1"));
        let configured = url::Url::parse("http://192.0.2.1:8650/v1/status").unwrap();
        assert_eq!(app.route.resolve(&configured).host_str(), Some("192.0.2.1"));

        app.server_address_changed();
        assert_eq!(app.route.resolve(&configured).host_str(), Some("198.51.100.1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unanswered_request_to_the_service_finds_the_other_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = std::env::temp_dir().join(format!("unanswered-{}", uuid::Uuid::new_v4()));
        let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
        app.use_credentials(Some(StoredCredentials {
            base_url: format!("http://192.0.2.1:{port}"),
            username: "tester".into(),
            password: "secret".into(),
        }));
        app.route.learn("192.0.2.1", &["127.0.0.1".to_string()]);
        app.route.unanswered();
        app.runtime.block_on(async {
            tokio::spawn(answer_pings(tokio::net::TcpListener::from_std(listener).unwrap()));
            let started = Instant::now();
            while app.route.away().is_none() && started.elapsed() < Duration::from_secs(20) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        assert_eq!(app.route.away().as_deref(), Some("127.0.0.1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_silent_server_is_found_at_another_address_that_answers_later() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = std::env::temp_dir().join(format!("silence-{}", uuid::Uuid::new_v4()));
        let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
        app.use_credentials(Some(StoredCredentials {
            base_url: format!("http://192.0.2.1:{port}"),
            username: "tester".into(),
            password: "secret".into(),
        }));
        app.route.learn("192.0.2.1", &["127.0.0.1".to_string()]);
        app.server_went_silent();
        let found = app.runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
            tokio::spawn(answer_pings(listener));
            let started = Instant::now();
            while app.is_server_silent() && started.elapsed() < Duration::from_secs(20) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            !app.is_server_silent()
        });
        assert!(found, "still silent though another address answers");
        assert_eq!(app.route.away().as_deref(), Some("127.0.0.1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    async fn answer_only_when_asked_at_127_0_0_1(listener: tokio::net::TcpListener, body: &'static str) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut asked = [0u8; 4096];
                let read = socket.read(&mut asked).await.unwrap_or(0);
                if !String::from_utf8_lossy(&asked[..read])
                    .to_ascii_lowercase()
                    .contains("host: 127.0.0.1")
                {
                    return std::future::pending().await;
                }
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    }

    #[test]
    fn a_read_under_way_when_the_network_changes_is_answered_at_the_other_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = std::env::temp_dir().join(format!("under-way-{}", uuid::Uuid::new_v4()));
        let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
        app.use_credentials(Some(StoredCredentials {
            base_url: format!("http://localhost:{port}"),
            username: "tester".into(),
            password: "secret".into(),
        }));
        app.route.learn("localhost", &["127.0.0.1".to_string()]);
        let body = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","playlists":{"playlist":[{"id":"p1","name":"List A","songCount":1,"duration":60}]}}}"#;
        let (playlists, took) = app.runtime.block_on(async {
            tokio::spawn(answer_only_when_asked_at_127_0_0_1(
                tokio::net::TcpListener::from_std(listener).unwrap(),
                body,
            ));
            let client = app.tasks_client();
            let started = Instant::now();
            let loading = tokio::spawn(async move { client.playlists().await });
            tokio::time::sleep(Duration::from_millis(200)).await;
            app.network_changed(Network::Cellular);
            (loading.await.unwrap(), started.elapsed())
        });
        assert_eq!(playlists.expect("an answer").len(), 1);
        assert!(took < Duration::from_secs(3), "{took:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_page_already_loading_shows_its_saved_copy_once_the_server_is_silent() {
        let dir = std::env::temp_dir().join(format!("saved-{}", uuid::Uuid::new_v4()));
        let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
        app.cache.store(&"saved".to_string(), "page");
        let shown = app.runtime.block_on(async {
            let page = app.clone();
            let loading = tokio::spawn(async move {
                page.cached("page", || async {
                    tokio::time::sleep(Duration::from_secs(8)).await;
                    Err::<String, _>("timed out".to_string())
                })
                .await
            });
            tokio::time::sleep(Duration::from_millis(100)).await;
            app.server_went_silent();
            tokio::time::timeout(Duration::from_secs(1), loading).await
        });
        assert_eq!(
            shown.expect("still waiting for the server").unwrap().as_deref(),
            Some("saved")
        );
        assert!(app.is_showing_cached_data());
        let _ = std::fs::remove_dir_all(dir);
    }
}
