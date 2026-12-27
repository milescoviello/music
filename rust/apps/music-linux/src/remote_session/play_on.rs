use super::*;

pub fn device_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "Desktop".into())
}

#[derive(Default)]
pub struct PlayOnState {
    pub session: Option<Arc<Session>>,
    pub pairing: Option<Computer>,
    pub problem: Option<String>,
}

impl Remote {
    pub fn session(&self) -> Option<Arc<Session>> {
        self.play_on_state.lock().unwrap().session.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.play_on_state.lock().unwrap().problem.clone()
    }

    pub fn pairing_with(&self) -> Option<Computer> {
        self.play_on_state.lock().unwrap().pairing.clone()
    }

    fn set_problem(&self, problem: Option<String>) {
        self.play_on_state.lock().unwrap().problem = problem;
        self.changed();
    }

    pub fn changed(&self) {
        let _ = self.play_on_changed.0.try_send(());
    }

    pub fn computers(
        &self,
    ) -> (
        Vec<Computer>,
        std::collections::HashSet<String>,
        std::collections::HashSet<String>,
    ) {
        let state = self.server.state.lock().unwrap();
        (
            state.players.computers.clone(),
            state.players.nearby.clone(),
            state.players.linked_through_server.clone(),
        )
    }

    pub fn has_account(&self) -> bool {
        self.server.state.lock().unwrap().account_token.is_some()
    }

    pub fn paired_computers(&self) -> Vec<Computer> {
        let state = self.server.state.lock().unwrap();
        state.players.paired(&self.server.id, state.account_token.is_some())
    }

    pub fn start_browsing(&self) {
        let keep = self.session().map(|s| s.computer.id.clone());
        self.server
            .state
            .lock()
            .unwrap()
            .players
            .start_browsing(keep.as_deref());
        let seen: Vec<music_engine::remote::players::Sighting> = self
            .play_on
            .lock()
            .unwrap()
            .iter()
            .map(|s| music_engine::remote::players::Sighting {
                id: s.id.clone(),
                name: s.name.clone(),
                host: Some(s.host.clone()),
                port: Some(s.port),
            })
            .collect();
        self.server.state.lock().unwrap().players.found(&seen);
    }

    /// Every way to a device, each with the token it takes: its own addresses with its pairing token or the
    /// account's, then the home server's relay while it is linked.
    fn routes(&self, computer: &Computer) -> Vec<(String, String)> {
        let account = self.server.state.lock().unwrap().account_token.clone();
        let mut routes: Vec<(String, String)> = Vec::new();
        if let Some(token) = computer.token.clone().or(account) {
            routes = computer
                .candidates()
                .into_iter()
                .map(|base| (base, token.clone()))
                .collect();
        }
        if let Some((relay, key)) = self.link.relay(&computer.id) {
            routes.push((relay.as_str().trim_end_matches('/').to_string(), key));
        }
        routes
    }

    async fn ask_now(&self, computer: &Computer, timeout: Duration) -> Option<(RemoteNow, String, String)> {
        let routes = self.routes(computer);
        if routes.is_empty() {
            return None;
        }
        let client = reqwest::Client::new();
        let asks = routes.into_iter().map(|(base, token)| {
            let client = client.clone();
            Box::pin(async move {
                let answer = client
                    .get(format!("{base}/v1/now"))
                    .bearer_auth(&token)
                    .timeout(timeout)
                    .send()
                    .await
                    .ok()?;
                let status = answer.status().as_u16();
                if status == 401 && !base.contains("/v2/devices/") {
                    return Some(Err(()));
                }
                if status != 200 {
                    return None;
                }
                let now: RemoteNow = answer.json().await.ok()?;
                Some(Ok((now, base, token)))
            })
        });
        let mut pending: Vec<_> = asks.collect();
        let mut refused = false;
        while !pending.is_empty() {
            let (answer, _, rest) = futures::future::select_all(pending).await;
            pending = rest;
            match answer {
                Some(Ok((now, base, token))) => {
                    if !base.contains("/v2/devices/")
                        && let Some(host) = url::Url::parse(&base)
                            .ok()
                            .and_then(|u| u.host_str().map(str::to_string))
                    {
                        self.server.state.lock().unwrap().players.answered(&computer.id, &host);
                    }
                    return Some((now, base, token));
                }
                Some(Err(())) => refused = true,
                None => {}
            }
        }
        if refused {
            self.server.state.lock().unwrap().players.refused_by(&computer.id);
        }
        None
    }

    fn introduction(&self, peer_id: &str, peer_name: &str) -> Option<RemotePeer> {
        let port = self.port()?;
        let token = self.server.state.lock().unwrap().token_for(peer_id, peer_name);
        Some(RemotePeer {
            id: self.server.id.clone(),
            name: self.server.name(),
            port,
            addresses: crate::remote::local_addresses(),
            token,
        })
    }

    /// Plays to `computer` from now on, pairing first if need be.
    pub async fn select(self: &Arc<Self>, computer: Computer, moving: bool) {
        if self.session().is_some_and(|s| s.computer.id == computer.id) {
            return;
        }
        let reached = self.ask_now(&computer, Duration::from_secs(3)).await;
        let Some((base, token)) = reached.map(|(_, base, token)| (base, token)) else {
            let refused = self.server.state.lock().unwrap().players.refused.contains(&computer.id);
            if refused || !self.has_account() {
                self.begin_pairing(computer).await;
            } else {
                self.app
                    .log("remote", &format!("{} didn't answer: not played to", computer.name));
                self.set_problem(Some(format!(
                    "{} isn't answering. Open Sonic there, then try again.",
                    computer.name
                )));
            }
            return;
        };
        let handover = if moving { self.handover() } else { None };
        if let Some(old) = self.play_on_state.lock().unwrap().session.take() {
            old.stop();
        }
        let notify = self.play_on_changed.0.clone();
        let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = notify.try_send(());
        });
        let session = Session::new(computer.clone(), base, token, self.engine.clone(), on_change);
        {
            let weak = Arc::downgrade(self);
            let lost = computer.clone();
            *session.on_unauthorized.lock().unwrap() = Some(Box::new(move || {
                if let Some(remote) = weak.upgrade() {
                    remote.lost_pairing(&lost);
                }
            }));
            let weak = Arc::downgrade(self);
            let gone = Arc::downgrade(&session);
            *session.on_lost.lock().unwrap() = Some(Box::new(move |undelivered| {
                let (Some(remote), Some(session)) = (weak.upgrade(), gone.upgrade()) else {
                    return;
                };
                remote.lost(&session, undelivered);
            }));
        }
        self.app.log(
            "remote",
            &format!(
                "playing to {}{}",
                computer.name,
                if moving { ", moving what was playing" } else { "" }
            ),
        );
        self.play_on_state.lock().unwrap().session = Some(session.clone());
        self.play_on_state.lock().unwrap().problem = None;
        let link = Link(session.clone());
        self.engine.send(move |e| e.playback.control(Box::new(link)));
        session.start(self.app.runtime.handle());
        if let Some(handover) = handover {
            session.send(handover);
        }
        self.changed();
    }

    fn handover(&self) -> Option<RemoteCommand> {
        let (queue, elapsed) = self
            .engine
            .ask(|e| (e.playback.queue().clone(), e.playback.elapsed_now()))?;
        if queue.order.is_empty() {
            return None;
        }
        let songs: Vec<_> = queue
            .order
            .iter()
            .filter_map(|i| queue.tracks.get(*i).cloned())
            .collect();
        let source = if queue.source_description.is_empty() {
            "Queue".to_string()
        } else {
            queue.source_description.clone()
        };
        Some(RemoteCommand::play_songs(
            songs,
            queue.position,
            &source,
            false,
            elapsed,
            queue.station.clone(),
            false,
        ))
    }

    pub async fn play_here(self: &Arc<Self>, moving: bool) {
        let Some(session) = self.play_on_state.lock().unwrap().session.take() else {
            return;
        };
        let (queue, elapsed) = {
            let mirror = session.mirror.lock().unwrap();
            (mirror.queue().clone(), mirror.elapsed(Date::now()))
        };
        if moving {
            session.send(RemoteCommand::new(Action::Pause));
        }
        session.finish_sending().await;
        session.stop();
        self.engine.send(|e| e.playback.control_locally());
        self.changed();
        if !moving || queue.order.is_empty() {
            return;
        }
        let songs: Vec<_> = queue
            .order
            .iter()
            .filter_map(|i| queue.tracks.get(*i).cloned())
            .collect();
        let source = if queue.source_description.is_empty() {
            "Queue".to_string()
        } else {
            queue.source_description.clone()
        };
        let (position, station) = (queue.position, queue.station.clone());
        self.engine
            .send(move |e| e.playback.play_songs(songs, position, &source, false, elapsed, station));
    }

    /// The computer played to stopped answering (its app closed, its network gone): back to this computer and
    /// its own queue, said so, and a song or list just chosen played here rather than lost on the way.
    fn lost(self: &Arc<Self>, session: &Arc<Session>, undelivered: Option<RemoteCommand>) {
        {
            let mut state = self.play_on_state.lock().unwrap();
            if !state.session.as_ref().is_some_and(|s| Arc::ptr_eq(s, session)) {
                return;
            }
            state.session = None;
        }
        let name = session.computer.name.clone();
        session.stop();
        self.engine.send(|e| e.playback.control_locally());
        let replay = undelivered.filter(|c| {
            c.action == Action::PlaySongs && c.paused != Some(true) && c.songs.as_ref().is_some_and(|s| !s.is_empty())
        });
        if let Some(command) = replay {
            self.app.log(
                "remote",
                &format!("{name} stopped answering: playing here again, and what was chosen plays here"),
            );
            let songs = command.songs.unwrap_or_default();
            let index = command.index.unwrap_or(0).min(songs.len().saturating_sub(1));
            let source = command.source.unwrap_or_else(|| "Queue".into());
            let (shuffled, start_at, station) = (
                command.shuffled.unwrap_or(false),
                command.seconds.unwrap_or(0.0),
                command.station,
            );
            self.engine.send(move |e| {
                e.playback
                    .play_songs(songs, index, &source, shuffled, start_at, station)
            });
            self.set_problem(Some(format!("{name} isn't answering, so this is playing here.")));
        } else {
            self.app
                .log("remote", &format!("{name} stopped answering: playing here again"));
            self.set_problem(Some(format!("Lost {name}: back to this computer.")));
        }
    }

    fn lost_pairing(self: &Arc<Self>, computer: &Computer) {
        {
            let mut state = self.server.state.lock().unwrap();
            if let Some(index) = state.players.index(&computer.id) {
                state.players.computers[index].token = None;
                state.players.save();
            }
        }
        self.set_problem(Some(format!(
            "{} has forgotten this computer. Choose it to pair again.",
            computer.name
        )));
        let remote = self.clone();
        self.app.runtime.spawn(async move { remote.play_here(false).await });
    }

    pub async fn begin_pairing(&self, computer: Computer) {
        let Some(base) = computer.base_url() else {
            self.set_problem(Some(format!(
                "{} hasn't been found on this network yet.",
                computer.name
            )));
            return;
        };
        let body = pairing::Request { device: device_name() };
        let answer = reqwest::Client::new()
            .post(format!("{base}/v1/pair/request"))
            .timeout(Duration::from_secs(8))
            .json(&body)
            .send()
            .await;
        match answer {
            Ok(response) if response.status().as_u16() == 202 => {
                self.play_on_state.lock().unwrap().pairing = Some(computer);
                self.changed();
            }
            _ => self.set_problem(Some(format!("Couldn't reach {}.", computer.name))),
        }
    }

    pub async fn finish_pairing(self: &Arc<Self>, code: &str) {
        let Some(computer) = self.play_on_state.lock().unwrap().pairing.take() else {
            return;
        };
        let Some(base) = computer.base_url() else {
            return;
        };
        let peer = self.introduction(&computer.id, &computer.name);
        let body = pairing::Confirm {
            device: device_name(),
            code: code.to_string(),
            peer: peer.clone(),
        };
        let answer = reqwest::Client::new()
            .post(format!("{base}/v1/pair/confirm"))
            .timeout(Duration::from_secs(8))
            .json(&body)
            .send()
            .await;
        let Ok(response) = answer else {
            self.set_problem(Some(format!("Couldn't reach {}.", computer.name)));
            return;
        };
        match response.status().as_u16() {
            200 => {
                let Ok(grant) = response.json::<pairing::Grant>().await else {
                    self.set_problem(Some(format!("Couldn't reach {}.", computer.name)));
                    return;
                };
                let updated = {
                    let mut state = self.server.state.lock().unwrap();
                    state.players.paired_with(&computer.id, &grant.token, &grant.name, None);
                    if peer.is_some() {
                        state.players.introduced.insert(computer.id.clone());
                    }
                    state
                        .players
                        .index(&computer.id)
                        .map(|i| state.players.computers[i].clone())
                };
                if let Some(updated) = updated {
                    self.select(updated, false).await;
                }
            }
            403 => self.set_problem(Some(format!(
                "That isn't the code {} showed. Choose it to get a new one.",
                computer.name
            ))),
            _ => self.set_problem(Some(format!(
                "The code on {} has expired. Choose it to get a new one.",
                computer.name
            ))),
        }
    }

    pub async fn forget_computer(self: &Arc<Self>, computer: Computer) {
        if self.session().is_some_and(|s| s.computer.id == computer.id) {
            self.play_here(false).await;
        }
        if let (Some(base), Some(token)) = (computer.base_url(), computer.token.clone()) {
            let _ = reqwest::Client::new()
                .delete(format!("{base}/v1/pair"))
                .bearer_auth(token)
                .timeout(Duration::from_secs(8))
                .send()
                .await;
        }
        self.server.state.lock().unwrap().players.forget(&computer.id);
        self.changed();
    }

    pub async fn add_address(self: &Arc<Self>, text: &str) {
        let trimmed = text.trim();
        let mut parts = trimmed.split(':');
        let host = parts.next().unwrap_or("").to_string();
        let port = match parts.next() {
            Some(port) => port.parse::<u16>().ok(),
            None => Some(music_engine::remote::DEFAULT_PORT),
        };
        let (false, Some(port)) = (host.is_empty(), port) else {
            self.set_problem(Some("That doesn't look like an address.".into()));
            return;
        };
        let answer = reqwest::Client::new()
            .get(format!(
                "{}/v1/info",
                music_engine::remote::players::base_of(&host, port)
            ))
            .timeout(Duration::from_secs(8))
            .send()
            .await;
        let info = match answer {
            Ok(response) if response.status().as_u16() == 200 => {
                response.json::<RemoteInfo>().await.map_err(|e| e.to_string())
            }
            Ok(response) => Err(format!("it said {}", response.status().as_u16())),
            Err(error) => Err(error.to_string()),
        };
        let info = match info {
            Ok(info) => info,
            Err(why) => {
                self.set_problem(Some(format!(
                    "Nothing at {host} answered ({why}). Is Music open there, with Remote Control on?"
                )));
                return;
            }
        };
        let computer = {
            let mut state = self.server.state.lock().unwrap();
            match state.players.index(&info.id) {
                Some(index) => {
                    let computer = &mut state.players.computers[index];
                    computer.host = Some(host.clone());
                    computer.port = Some(port);
                    computer.name = info.name.clone();
                }
                None => {
                    let mut computer = Computer::new(&info.id, &info.name);
                    computer.host = Some(host.clone());
                    computer.port = Some(port);
                    state.players.computers.push(computer);
                }
            }
            state.players.save();
            state
                .players
                .index(&info.id)
                .map(|i| state.players.computers[i].clone())
        };
        self.changed();
        if let Some(computer) = computer.filter(|c| !c.is_paired()) {
            self.begin_pairing(computer).await;
        }
    }

    /// Whether the computer being played to plays from a different server than this one: its songs' ids would
    /// mean nothing there.
    pub fn plays_from_another_server(&self) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let Some(server) = session.hello.lock().unwrap().as_ref().and_then(|h| h.server.clone()) else {
            return false;
        };
        let Some(ours) = self.app.base_url() else {
            return false;
        };
        server.trim_end_matches('/') != ours.trim_end_matches('/')
    }
}
