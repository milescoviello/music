//! Signing in and out, and what the sign-in gives: the server's address, signed stream and
//! cover addresses, and the phase.

use super::*;

impl App {
    // MARK: Signing in

    /// The saved sign-in, at launch: ready if there is one, else waiting for setup.
    pub(super) fn restore(&self) {
        match self.keychain.credentials() {
            Some(saved) => self.adopt_credentials(saved),
            None => self.set_phase(Phase::NeedsSetup),
        }
        let mut downloads = self.downloads.lock().unwrap();
        downloads.load();
        downloads.reconcile();
    }

    pub(super) fn adopt_credentials(&self, saved: StoredCredentials) {
        let Ok(base_url) = saved.base_url.parse() else {
            self.set_phase(Phase::NeedsSetup);
            return;
        };
        let credentials = Credentials {
            base_url,
            username: saved.username.clone(),
            password: saved.password.clone(),
        };
        self.native.configure(Some(credentials.clone()));
        let mut client = self.client.write().unwrap();
        client.configure(Some(credentials.clone()));
        *self.signer.write().unwrap() = client.make_signer().or_else(|| Some(SubsonicSigner::new(&credentials)));
        drop(client);
        self.sonic.signed_in_to(Some(&saved.base_url));
        *self.credentials.write().unwrap() = Some(saved);
        self.set_phase(Phase::Ready);
    }

    /// The sign-in the phone keeps in its own Keychain, handed over and not saved here: the
    /// Keychain is where it lives, and the engine's streams, scrobbles and syncs need it.
    /// `None` signs out, in memory only. (The desktop signs in through `sign_in`.)
    pub fn use_credentials(&self, saved: Option<StoredCredentials>) {
        if *self.credentials.read().unwrap() == saved && (saved.is_some() == (self.phase() == Phase::Ready)) {
            return;
        }
        match saved {
            Some(saved) => {
                self.adopt_credentials(saved);
                self.log("app", "signed in, from the phone's Keychain");
            }
            None => {
                self.client.write().unwrap().configure(None);
                self.native.configure(None);
                *self.signer.write().unwrap() = None;
                *self.credentials.write().unwrap() = None;
                self.sonic.signed_in_to(None);
                self.queue_sync.reset();
                self.set_phase(Phase::NeedsSetup);
            }
        }
    }

    /// Signs in after asking the server: saved only when it answers.
    pub async fn sign_in(&self, server: &str, username: &str, password: &str) -> Result<(), String> {
        let base_url = server
            .trim()
            .parse()
            .map_err(|_| "That is not a server address.".to_string())?;
        let credentials = Credentials {
            base_url,
            username: username.trim().to_string(),
            password: password.to_string(),
        };
        let mut probe = SubsonicClient::new();
        probe.configure(Some(credentials.clone()));
        probe.ping().await.map_err(|e| e.to_string())?;
        let stored = StoredCredentials {
            base_url: server.trim().to_string(),
            username: username.trim().to_string(),
            password: password.to_string(),
        };
        self.keychain.save_credentials(&stored);
        self.adopt_credentials(stored);
        self.log("app", "signed in");
        Ok(())
    }

    pub fn sign_out(&self) {
        self.keychain.clear_credentials();
        self.client.write().unwrap().configure(None);
        self.native.configure(None);
        *self.signer.write().unwrap() = None;
        *self.credentials.write().unwrap() = None;
        self.sonic.signed_in_to(None);
        // The queue uploads stop with the account (Swift: `AppState` sign-out).
        self.queue_sync.reset();
        self.set_phase(Phase::NeedsSetup);
    }

    /// The downloads as albums and playlists, built again after they change.
    pub fn folders(&self) -> Arc<crate::download_folders::DownloadFolders> {
        self.download_folders
            .folders(self, self.downloads_generation.load(Ordering::SeqCst))
    }

    pub fn username(&self) -> Option<String> {
        self.credentials.read().unwrap().as_ref().map(|c| c.username.clone())
    }

    /// The server's address as set up, for the Settings screen's Server group. Read-only;
    /// the password is never handed out here.
    pub fn base_url(&self) -> Option<String> {
        self.credentials.read().unwrap().as_ref().map(|c| c.base_url.clone())
    }

    /// The host of the server as set up (not the address in use).
    pub fn server_host(&self) -> Option<String> {
        let credentials = self.credentials.read().unwrap();
        let url: url::Url = credentials.as_ref()?.base_url.parse().ok()?;
        url.host_str().map(String::from)
    }

    pub fn phase(&self) -> Phase {
        *self.phase.read().unwrap()
    }

    pub(super) fn set_phase(&self, phase: Phase) {
        *self.phase.write().unwrap() = phase;
        if let Some(hook) = self.on_phase.lock().unwrap().as_ref() {
            hook(phase);
        }
    }

    /// A signed address for a Subsonic endpoint (streams, downloads, covers).
    pub fn signed_url(&self, endpoint: &str, query: &[(String, String)]) -> Option<String> {
        let signer = self.signer.read().unwrap();
        let query: Vec<(String, Option<String>)> = query.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect();
        signer
            .as_ref()?
            .url(endpoint, &query)
            .map(|u| self.route.resolve(&u).to_string())
    }

    pub fn cover_url(&self, cover_art: &str, size: u32) -> Option<String> {
        self.signed_url(
            "getCoverArt.view",
            &[("id".into(), cover_art.into()), ("size".into(), size.to_string())],
        )
    }
}
