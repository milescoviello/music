//! The computers this device knows of: seen on the network, paired, or this account's.
//! What Play On lists and plays to, and what a press of play asks for a handoff. (Swift:
//! `RemotePlayers`' `computers`, kept in the keychain item `remote-players`, which on the
//! desktop is `.remote-players.json` beside the paired devices.)

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{DEFAULT_PORT, RemotePeer};

/// A computer this device knows of: seen on the network, paired, or both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Computer {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Present once paired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Reached with the account's own token: one of this account's devices, which needs
    /// no pairing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_account: Option<bool>,
    /// Every address it has said it listens at, its tailnet's among them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addresses: Option<Vec<String>>,
}

impl Computer {
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            host: None,
            port: None,
            token: None,
            via_account: None,
            addresses: None,
        }
    }

    pub fn is_paired(&self) -> bool {
        self.token.is_some() || self.via_account == Some(true)
    }

    pub fn base_url(&self) -> Option<String> {
        Some(base_of(self.host.as_deref()?, self.port?))
    }

    /// Where to try, the last address that answered first.
    pub fn candidates(&self) -> Vec<String> {
        let Some(port) = self.port else { return Vec::new() };
        self.hosts().iter().map(|host| base_of(host, port)).collect()
    }

    fn hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = Vec::new();
        for host in self.host.iter().chain(self.addresses.iter().flatten()) {
            if !hosts.contains(host) {
                hosts.push(host.clone());
            }
        }
        hosts
    }

    /// As the handoff asks it: its addresses and the token it takes.
    pub fn as_peer(&self, account_token: Option<&str>) -> Option<RemotePeer> {
        let token = self.token.clone().or_else(|| account_token.map(str::to_string))?;
        let addresses = self.hosts();
        if addresses.is_empty() {
            return None;
        }
        Some(RemotePeer {
            id: self.id.clone(),
            name: self.name.clone(),
            port: self.port.unwrap_or(DEFAULT_PORT),
            addresses,
            token,
        })
    }
}

/// `http://host:port`, with an IPv6 host in brackets.
pub fn base_of(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("http://[{host}]:{port}")
    } else {
        format!("http://{host}:{port}")
    }
}

/// A computer seen on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sighting {
    pub id: String,
    pub name: String,
    pub host: Option<String>,
    pub port: Option<u16>,
}

#[derive(Debug, Default)]
pub struct Players {
    path: PathBuf,
    /// The paired computers, then any others seen on the network.
    pub computers: Vec<Computer>,
    /// The ids of the computers seen on the network while browsing.
    pub nearby: HashSet<String>,
    /// The devices linked to the home server, listed from its side.
    pub linked_through_server: HashSet<String>,
    /// Devices that refused the account's token: signed in as someone else.
    pub refused: HashSet<String>,
    /// Computers told this run who this device is: once each is enough.
    pub introduced: HashSet<String>,
    /// A test copy's whole world (`MUSIC_TEST_PEERS`): it sees, asks and plays to these
    /// alone, never the real devices on the network. `None` for the real app.
    pub only: Option<HashSet<String>>,
}

pub const FILE: &str = ".remote-players.json";

impl Players {
    pub fn load(path: &Path) -> Self {
        let computers = std::fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice::<Vec<Computer>>(&data).ok())
            .unwrap_or_default();
        Self {
            path: path.to_path_buf(),
            computers,
            ..Self::default()
        }
    }

    /// Only paired computers and this account's are kept; the rest are found again by
    /// browsing.
    pub fn save(&self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let paired: Vec<&Computer> = self.computers.iter().filter(|c| c.is_paired()).collect();
        super::server::write_json(&self.path, &paired);
    }

    /// Whether a test copy may see this computer at all.
    pub fn allows(&self, id: &str) -> bool {
        self.only.as_ref().is_none_or(|only| only.contains(id))
    }

    /// The test copy's peers from `MUSIC_TEST_PEERS` (ids, comma separated): none when it
    /// is unset.
    pub fn test_copy_only() -> HashSet<String> {
        std::env::var("MUSIC_TEST_PEERS")
            .unwrap_or_default()
            .split(',')
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect()
    }

    pub fn index(&self, id: &str) -> Option<usize> {
        self.computers.iter().position(|c| c.id == id)
    }

    /// The browser's whole set: names and addresses taken as they are seen.
    pub fn found(&mut self, sightings: &[Sighting]) {
        let mut changed = false;
        let sightings: Vec<&Sighting> = sightings.iter().filter(|s| self.allows(&s.id)).collect();
        for sighting in &sightings {
            match self.index(&sighting.id) {
                Some(index) => {
                    let computer = &mut self.computers[index];
                    // Renamed on the computer since it was paired.
                    if computer.name != sighting.name {
                        computer.name = sighting.name.clone();
                    }
                    // An address can change with every lease, so it is taken each time it
                    // is seen, and remembered for when it is not.
                    if let (Some(host), Some(port)) = (&sighting.host, sighting.port) {
                        if computer.host.as_ref() != Some(host) || computer.port != Some(port) {
                            computer.host = Some(host.clone());
                            computer.port = Some(port);
                            changed = true;
                        }
                    }
                }
                None => {
                    let mut computer = Computer::new(&sighting.id, &sighting.name);
                    computer.host = sighting.host.clone();
                    computer.port = sighting.port;
                    self.computers.push(computer);
                }
            }
        }
        self.nearby = sightings.iter().map(|s| s.id.clone()).collect();
        if changed {
            self.save();
        }
    }

    /// Browsing starts afresh: the unpaired ones are found again or not at all.
    pub fn start_browsing(&mut self, keep: Option<&str>) {
        self.computers.retain(|c| c.is_paired() || Some(c.id.as_str()) == keep);
        self.nearby.clear();
    }

    /// The home server's list: each is one of this account's devices.
    pub fn server_listed(&mut self, devices: &[crate::server_link::LinkDevice], me: &str) {
        let mut changed = false;
        let allowed: Vec<&crate::server_link::LinkDevice> =
            devices.iter().filter(|d| d.id != me && self.allows(&d.id)).collect();
        for device in allowed {
            let port = device.port.and_then(|p| u16::try_from(p).ok());
            match self.index(&device.id) {
                Some(index) => {
                    let computer = &mut self.computers[index];
                    if computer.name != device.name {
                        computer.name = device.name.clone();
                        changed = true;
                    }
                    if port.is_some() && computer.port != port {
                        computer.port = port;
                        changed = true;
                    }
                    if let Some(addresses) = device.addresses.as_ref().filter(|a| !a.is_empty()) {
                        if computer.addresses.as_ref() != Some(addresses) {
                            computer.addresses = Some(addresses.clone());
                            if computer.host.is_none() {
                                computer.host = addresses.first().cloned();
                            }
                            changed = true;
                        }
                    }
                    if computer.via_account != Some(true) {
                        computer.via_account = Some(true);
                        changed = true;
                    }
                }
                None => {
                    let mut computer = Computer::new(&device.id, &device.name);
                    computer.host = device.addresses.as_ref().and_then(|a| a.first().cloned());
                    computer.port = port;
                    computer.via_account = Some(true);
                    computer.addresses = device.addresses.clone();
                    self.computers.push(computer);
                    changed = true;
                }
            }
            self.refused.remove(&device.id);
        }
        self.linked_through_server = devices
            .iter()
            .filter(|d| d.online && self.allows(&d.id))
            .map(|d| d.id.clone())
            .collect();
        if changed {
            self.save();
        }
    }

    /// A paired device introduced itself: kept, or brought up to date, as one this device
    /// can take the music from and play to. `address` is where the introduction came from.
    pub fn met(&mut self, peer: &RemotePeer, address: Option<&str>) {
        if !self.allows(&peer.id) {
            return;
        }
        let mut addresses: Vec<String> = address.map(|a| vec![a.to_string()]).unwrap_or_default();
        for other in &peer.addresses {
            if !addresses.contains(other) {
                addresses.push(other.clone());
            }
        }
        let host = addresses.first().cloned();
        match self.index(&peer.id) {
            Some(index) => {
                let computer = &mut self.computers[index];
                computer.name = peer.name.clone();
                computer.token = Some(peer.token.clone());
                computer.host = host;
                computer.port = Some(peer.port);
                computer.addresses = Some(addresses);
            }
            None => self.computers.push(Computer {
                id: peer.id.clone(),
                name: peer.name.clone(),
                host,
                port: Some(peer.port),
                token: Some(peer.token.clone()),
                via_account: None,
                addresses: Some(addresses),
            }),
        }
        self.save();
    }

    /// The devices to take the music from and play to: paired, of this account, seen on
    /// the network, or linked through the server. Not this one.
    pub fn paired(&self, me: &str, has_account: bool) -> Vec<Computer> {
        self.computers
            .iter()
            .filter(|c| c.id != me && !self.refused.contains(&c.id) && self.allows(&c.id))
            .filter(|c| {
                c.is_paired()
                    || (has_account && (self.nearby.contains(&c.id) || self.linked_through_server.contains(&c.id)))
            })
            .cloned()
            .collect()
    }

    /// As the handoff asks them.
    pub fn paired_peers(&self, me: &str, account_token: Option<&str>) -> Vec<RemotePeer> {
        self.paired(me, account_token.is_some())
            .iter()
            .filter_map(|c| c.as_peer(account_token))
            .collect()
    }

    /// An address answered for `id`: tried first from now on, and an answer to the
    /// account's token says it is one of this account's.
    pub fn answered(&mut self, id: &str, host: &str) {
        let Some(index) = self.index(id) else { return };
        let computer = &mut self.computers[index];
        let mut changed = false;
        if computer.host.as_deref() != Some(host) {
            computer.host = Some(host.to_string());
            changed = true;
        }
        if computer.token.is_none() && computer.via_account != Some(true) {
            computer.via_account = Some(true);
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    /// A 401: its token is no use any more, or the account's was refused.
    pub fn refused_by(&mut self, id: &str) {
        let Some(index) = self.index(id) else { return };
        if self.computers[index].token.is_some() {
            self.computers[index].token = None;
        } else {
            self.computers[index].via_account = None;
            self.refused.insert(id.to_string());
        }
        self.save();
    }

    /// Forgotten here: kept as a sighting while it is on the network, else gone.
    pub fn forget(&mut self, id: &str) {
        if self.nearby.contains(id) {
            if let Some(index) = self.index(id) {
                self.computers[index].token = None;
            }
        } else {
            self.computers.retain(|c| c.id != id);
        }
        self.save();
    }

    pub fn paired_with(&mut self, id: &str, token: &str, name: &str, host: Option<&str>) {
        if let Some(index) = self.index(id) {
            let computer = &mut self.computers[index];
            computer.token = Some(token.to_string());
            computer.name = name.to_string();
            if let Some(host) = host {
                computer.host = Some(host.to_string());
            }
        }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(id: &str) -> RemotePeer {
        RemotePeer {
            id: id.into(),
            name: format!("Desk {id}"),
            port: 47823,
            addresses: vec!["100.64.0.9".into()],
            token: "t".into(),
        }
    }

    #[test]
    fn the_file_reads_as_swift_wrote_it_and_keeps_only_the_paired() {
        let dir = std::env::temp_dir().join(format!("players-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        std::fs::write(
            &path,
            r#"[{"id":"A","name":"Desk A","host":"192.0.2.4","port":47823,"token":"tok","addresses":["192.0.2.4"]},
                {"id":"B","name":"Desk B","host":"192.0.2.5","port":47823,"viaAccount":true,"addresses":["192.0.2.5","100.64.0.5"],"token":"x"}]"#,
        )
        .unwrap();
        let mut players = Players::load(&path);
        assert_eq!(players.computers.len(), 2);
        assert!(players.computers.iter().all(Computer::is_paired));
        players.found(&[Sighting {
            id: "C".into(),
            name: "Desk C".into(),
            host: Some("192.0.2.6".into()),
            port: Some(47823),
        }]);
        players.save();
        let back = Players::load(&path);
        assert_eq!(back.computers.len(), 2, "a sighting is not kept");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"viaAccount\":true"));
        assert!(!text.contains("null"), "absent, as Swift leaves a nil out: {text}");
    }

    #[test]
    fn the_account_reaches_its_own_devices_without_pairing() {
        let mut players = Players::default();
        players.found(&[Sighting {
            id: "C".into(),
            name: "Desk C".into(),
            host: Some("192.0.2.6".into()),
            port: Some(47823),
        }]);
        assert!(players.paired("me", false).is_empty());
        let peers = players.paired_peers("me", Some("acct-1"));
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].token, "acct-1");
        assert_eq!(peers[0].addresses, vec!["192.0.2.6"]);
        // Refused: signed in as someone else.
        players.refused_by("C");
        assert!(players.paired_peers("me", Some("acct-1")).is_empty());
    }

    #[test]
    fn a_test_copy_sees_only_its_own_peers() {
        let mut players = Players {
            only: Some(["T".to_string()].into_iter().collect()),
            ..Players::default()
        };
        players.found(&[
            Sighting {
                id: "REAL".into(),
                name: "Real".into(),
                host: Some("192.0.2.9".into()),
                port: Some(47823),
            },
            Sighting {
                id: "T".into(),
                name: "Test".into(),
                host: Some("192.0.2.9".into()),
                port: Some(47862),
            },
        ]);
        players.met(&peer("REAL2"), Some("192.0.2.10"));
        let ids: Vec<&str> = players.computers.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["T"]);
        assert_eq!(players.paired_peers("me", Some("acct")).len(), 1);
    }

    #[test]
    fn an_introduction_brings_its_address_first() {
        let mut players = Players::default();
        players.met(&peer("D"), Some("192.0.2.8"));
        let computer = &players.computers[0];
        assert_eq!(computer.host.as_deref(), Some("192.0.2.8"));
        assert_eq!(
            computer.candidates(),
            vec!["http://192.0.2.8:47823", "http://100.64.0.9:47823"]
        );
        assert_eq!(players.paired_peers("me", None).len(), 1);
        assert!(players.paired_peers("D", None).is_empty(), "never this one");
    }
}
