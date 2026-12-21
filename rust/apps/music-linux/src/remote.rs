use std::sync::{Arc, Mutex};

use music_engine::app::App;
use music_engine::engine_file;
use music_engine::remote::PairingLink;
use music_engine::remote::bridge::EnginePlayer;
use music_engine::remote::http::{ControlServer, Registry};
use music_engine::remote::server::{Device, Pairing, ServerState, random_token};
use music_engine::runtime::EngineHandle;

pub enum News {
    Pairing(Option<Pairing>),
    Paired(String),
}

#[derive(Default)]
struct Listening {
    port: Option<u16>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    advert: Option<tokio::task::JoinHandle<()>>,
}

pub struct Remote {
    pub server: Arc<ControlServer>,
    pub link: Arc<music_engine::server_link::ServerLink>,
    pub play_on: Arc<Mutex<Vec<music_engine::remote::browse::Sighting>>>,
    pub news: async_channel::Receiver<News>,
    pub(crate) app: Arc<App>,
    pub(crate) engine: EngineHandle,
    pub(crate) play_on_state: Mutex<crate::remote_session::PlayOnState>,
    pub play_on_changed: (async_channel::Sender<()>, async_channel::Receiver<()>),
    listening: Mutex<Listening>,
    local_token: String,
    headless: bool,
}

static SHARED: std::sync::OnceLock<Arc<ControlServer>> = std::sync::OnceLock::new();

pub fn shared() -> Option<Arc<ControlServer>> {
    SHARED.get().cloned()
}

static LINK: std::sync::OnceLock<Arc<music_engine::server_link::ServerLink>> = std::sync::OnceLock::new();

/// The devices the home server lists as not linked, while this one is: their apps closed,
/// most likely, so a press of play here does not wait on them. Empty when this one is not
/// linked itself, as then the list says nothing.
pub fn away_ids() -> std::collections::HashSet<String> {
    let Some(link) = LINK.get() else {
        return Default::default();
    };
    if link.status() != music_engine::server_link::Status::Linked {
        return Default::default();
    }
    link.devices().into_iter().filter(|d| !d.online).map(|d| d.id).collect()
}

/// The account's own token (`AccountTrust`): every app signed in to the same account is one
/// of its owner's devices and needs no pairing.
pub fn account_token(app: &App) -> Option<String> {
    app.sign_in_secret()
        .map(|(user, password)| music_engine::remote::server::account_token(&password, &user))
}

impl Remote {
    pub fn port(&self) -> Option<u16> {
        self.listening.lock().unwrap().port
    }

    pub fn listener_count(&self) -> usize {
        self.server.registry.count()
    }

    pub fn devices(&self) -> Vec<Device> {
        self.server.state.lock().unwrap().devices.clone()
    }

    pub fn forget(&self, device: &Device) {
        self.server
            .state
            .lock()
            .unwrap()
            .forget(device, &self.server.devices_path);
    }

    pub fn cancel_pairing(&self) {
        self.server.cancel_pairing();
    }

    pub fn pairing_link(&self) -> Option<PairingLink> {
        if !self.app.remote_enabled() {
            return None;
        }
        let port = self.port()?;
        Some(self.server.pairing_link(port, local_addresses()))
    }

    pub fn set_enabled(&self, on: bool) {
        if on == self.app.remote_enabled() && (self.port().is_some() == on) {
            return;
        }
        self.app.settings.set("remote.enabled", on);
        if on { self.listen() } else { self.stop_listening() }
    }

    pub fn set_name(&self, name: &str) {
        if name == self.server.name() {
            return;
        }
        self.app.settings.set("remote.name", name.to_string());
        self.server.set_name(name);
        self.advertise();
    }

    fn listen(&self) {
        if self.port().is_some() {
            return;
        }
        let handle = self.app.runtime.handle().clone();
        let Some((port, stop)) = handle.block_on(music_engine::remote::http::listen_until(
            self.server.clone(),
            preferred_port(),
        )) else {
            music_player::log::record("remote", "could not listen for phones");
            return;
        };
        {
            let mut listening = self.listening.lock().unwrap();
            listening.port = Some(port);
            listening.stop = Some(stop);
        }
        self.link.set_port(Some(port));
        let _ = engine_file::write(port, &self.local_token, self.headless);
        self.advertise();
    }

    fn stop_listening(&self) {
        let mut listening = self.listening.lock().unwrap();
        if let Some(stop) = listening.stop.take() {
            let _ = stop.send(());
        }
        if let Some(advert) = listening.advert.take() {
            advert.abort();
        }
        listening.port = None;
        self.link.set_port(None);
    }

    /// Announced on the LAN, as Swift's advertiser does: the entry lives while the task
    /// holds its connection, so a new name replaces the task. A desktop without Avahi just
    /// goes unannounced.
    fn advertise(&self) {
        let mut listening = self.listening.lock().unwrap();
        let Some(port) = listening.port else { return };
        if let Some(advert) = listening.advert.take() {
            advert.abort();
        }
        let name = self.server.name();
        let id = self.server.id.clone();
        listening.advert = Some(self.app.runtime.spawn(async move {
            let service = music_engine::remote::SERVICE_TYPE;
            match music_engine::remote::avahi::publish(
                &name,
                service,
                port,
                music_engine::remote::avahi::txt_records(&id),
            )
            .await
            {
                Ok(_advertisement) => std::future::pending::<()>().await,
                Err(error) => music_player::log::record("remote", &format!("Avahi: {error}")),
            }
        }));
    }
}

pub fn start(
    app: &Arc<App>,
    engine: EngineHandle,
    volume: Arc<Mutex<f64>>,
    set_volume: Arc<dyn Fn(f64) + Send + Sync>,
    headless: bool,
    on_local_quit: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Option<Arc<Remote>> {
    // The ring the terminal's spectrum reads, fed from the start: the window's
    // visualiser replaces it with its own while it is on screen, and neither stops
    // being fed. (Swift: `AppState`'s `spectrumBuffer`.)
    engine.send(|e| e.playback.set_spectrum_sink(Some(music_engine::local_spectrum::ring())));
    let path_app = app.clone();
    let player = Arc::new(
        EnginePlayer::new(engine.clone(), volume, set_volume)
            .with_signal_path(move || path_app.signal_path(None, None)),
    );
    let devices = app.paths.root.join(".remote-devices.json");
    let mut loaded = ServerState::load(&devices);
    loaded.account_token = account_token(app);
    // A test copy keeps to the test devices it is told of, never the real ones around it.
    if app.is_test_copy() {
        let only = music_engine::remote::players::Players::test_copy_only();
        loaded.players.computers.retain(|c| only.contains(&c.id));
        loaded.players.only = Some(only);
    }
    let state = Arc::new(Mutex::new(loaded));
    let local_token = random_token();
    let id = app.remote_id();
    let registry = Arc::new(Registry::new());
    music_engine::local::watch(app, registry.clone());
    let (news_tx, news) = async_channel::unbounded::<News>();
    let pairing_tx = news_tx.clone();
    let server = Arc::new(ControlServer {
        id: id.clone(),
        name: std::sync::RwLock::new(app.device_name()),
        addresses: local_addresses(),
        devices_path: devices,
        state,
        local_token: local_token.clone(),
        player,
        registry,
        on_paired: Some(Arc::new(move |device: String| {
            let _ = news_tx.send_blocking(News::Paired(device));
        })),
        on_pairing: Some(Arc::new(move |pairing: Option<Pairing>| {
            let _ = pairing_tx.send_blocking(News::Pairing(pairing));
        })),
        local_route: Some(music_engine::remote::http::local_route(app.clone())),
        on_local_quit,
        uplink: Default::default(),
    });
    let _ = SHARED.set(server.clone());
    music_engine::remote::publish::start(&server);
    {
        let server = Arc::downgrade(&server);
        engine.subscribe(move |_| {
            if let Some(server) = server.upgrade() {
                server.uplink.poke();
            }
        });
    }
    // The computers Play On has found, replaced whole each time the set changes --
    // Swift's `RemotePlayers` list. Browsing goes on whether or not this computer
    // listens: a desktop whose Avahi refuses new entries can still see the others.
    let play_on = Arc::new(Mutex::new(Vec::new()));
    let browser_set = play_on.clone();
    let browse_id = id.clone();
    let browse_server = server.clone();
    app.runtime.spawn(async move {
        if let Err(error) =
            music_engine::remote::browse::browse(music_engine::remote::SERVICE_TYPE, &browse_id, move |sightings| {
                let count = sightings.len();
                let seen: Vec<music_engine::remote::players::Sighting> = sightings
                    .iter()
                    .map(|s| music_engine::remote::players::Sighting {
                        id: s.id.clone(),
                        name: s.name.clone(),
                        host: Some(s.host.clone()),
                        port: Some(s.port),
                    })
                    .collect();
                browse_server.state.lock().unwrap().players.found(&seen);
                *browser_set.lock().unwrap() = sightings;
                music_player::log::record("remote", &format!("Play On sees {count} computers"));
            })
            .await
        {
            music_player::log::record("remote", &format!("Play On: {error}"));
        }
    });
    server.uplink.set_server(app.base_url());
    let version = std::env::var("MUSIC_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| app.updater.installed().map(|i| i.commit.chars().take(7).collect()))
        .unwrap_or_default();
    let link = music_engine::server_link::ServerLink::new(app.clone(), server.clone(), version);
    let _ = LINK.set(link.clone());
    let remote = Remote {
        server,
        link: link.clone(),
        play_on,
        news,
        app: app.clone(),
        engine: engine.clone(),
        play_on_state: Mutex::new(Default::default()),
        play_on_changed: async_channel::bounded(1),
        listening: Mutex::new(Listening::default()),
        local_token,
        headless,
    };
    if app.remote_enabled() {
        remote.listen();
    }
    link.start();
    Some(Arc::new(remote))
}

/// `MUSIC_REMOTE_PORT` when set (a test copy beside the real app), else 47823 as always
/// (AGENTS.md: the engine file and remote port).
pub fn preferred_port() -> u16 {
    std::env::var("MUSIC_REMOTE_PORT")
        .ok()
        .and_then(|p| p.trim().parse().ok())
        .unwrap_or(music_engine::remote::DEFAULT_PORT)
}

pub fn local_addresses() -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    unsafe {
        let mut raw: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut raw) != 0 {
            return list;
        }
        let mut entries = raw;
        while !entries.is_null() {
            let entry = &*entries;
            let addr = entry.ifa_addr;
            let name = std::ffi::CStr::from_ptr(entry.ifa_name).to_string_lossy();
            if !addr.is_null() && (*addr).sa_family == libc::AF_INET as u16 && !is_bridge(&name) {
                let sin = addr as *const libc::sockaddr_in;
                let ip = std::net::Ipv4Addr::from(u32::from_be((*sin).sin_addr.s_addr));
                if music_engine::remote::http::is_local(ip.into()) && ip.octets()[0] != 127 {
                    let text = ip.to_string();
                    if !list.contains(&text) {
                        list.push(text);
                    }
                }
            }
            entries = entry.ifa_next;
        }
        libc::freeifaddrs(raw);
    }
    list
}

const BRIDGE_PREFIXES: [&str; 9] = ["docker", "br-", "veth", "virbr", "vnet", "lxc", "lxd", "podman", "cni"];

fn is_bridge(interface: &str) -> bool {
    BRIDGE_PREFIXES.iter().any(|prefix| interface.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::is_bridge;

    #[test]
    fn container_and_vm_bridges_are_not_advertised() {
        for bridge in [
            "docker0", "br-3f2a", "veth12ab", "virbr0", "vnet3", "lxcbr0", "lxdbr0", "podman0", "cni0",
        ] {
            assert!(is_bridge(bridge), "{bridge}");
        }
        for real in ["eth0", "enp129s0", "wlp130s0f0", "wlan0", "tailscale0", "bond0"] {
            assert!(!is_bridge(real), "{real}");
        }
    }
}
