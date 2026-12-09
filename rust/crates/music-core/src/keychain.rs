//! The credentials and pairings: the iPhone's Keychain items, and on Linux one small file
//! each in the app's own folder, readable by this user alone (Swift: `Keychain`, the Linux
//! one). Same names and the same JSON as before, so the Rust app is signed in as the Swift
//! app was.
//!
//! Not the desktop keyring: through the Secret Service that is KWallet or GNOME Keyring,
//! which can ask for a password at any moment, fail to answer, or keep things in memory
//! only and sign the app out at the next reboot.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Where secrets are kept. The phone's Swift side implements it over the Keychain.
pub trait SecretStore: Send + Sync {
    fn read(&self, account: &str) -> Option<Vec<u8>>;
    fn write(&self, account: &str, data: &[u8]) -> bool;
    fn delete(&self, account: &str);
}

/// `<root>/.<account>.json`, mode 0600, written to a new file then renamed over the old.
pub struct FileSecrets {
    pub root: PathBuf,
}

impl FileSecrets {
    fn file(&self, account: &str) -> PathBuf {
        self.root.join(format!(".{account}.json"))
    }
}

impl SecretStore for FileSecrets {
    fn read(&self, account: &str) -> Option<Vec<u8>> {
        std::fs::read(self.file(account)).ok()
    }

    fn write(&self, account: &str, data: &[u8]) -> bool {
        let url = self.file(account);
        let temporary = url.with_extension("json.new");
        let _ = std::fs::create_dir_all(&self.root);
        #[cfg(unix)]
        let written = {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&temporary)
                .and_then(|mut f| f.write_all(data))
                .is_ok()
        };
        #[cfg(not(unix))]
        let written = std::fs::write(&temporary, data).is_ok();
        written && std::fs::rename(&temporary, &url).is_ok()
    }

    fn delete(&self, account: &str) {
        let _ = std::fs::remove_file(self.file(account));
    }
}

/// The server and who to sign in as. JSON as Swift's `Codable` wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredentials {
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub username: String,
    pub password: String,
}

pub const SERVER_CREDENTIALS: &str = "server-credentials";
pub const REMOTE_DEVICES: &str = "remote-devices";
pub const REMOTE_PLAYERS: &str = "remote-players";
pub const SERVER_LINK: &str = "server-link";
pub const LAST_SERVER_KEY: &str = "signIn.server";
pub const LAST_USERNAME_KEY: &str = "signIn.username";

#[derive(Clone)]
pub struct Keychain {
    store: Arc<dyn SecretStore>,
    settings: crate::settings::Settings,
}

impl Keychain {
    pub fn new(store: Arc<dyn SecretStore>, settings: crate::settings::Settings) -> Self {
        Keychain { store, settings }
    }

    /// Saved with the server and username also in the settings, which are not secret, so
    /// signing in again starts filled in.
    pub fn save_credentials(&self, credentials: &StoredCredentials) {
        self.settings.set(LAST_SERVER_KEY, credentials.base_url.clone());
        self.settings.set(LAST_USERNAME_KEY, credentials.username.clone());
        if let Ok(data) = serde_json::to_vec(credentials) {
            if !self.store.write(SERVER_CREDENTIALS, &data) {
                crate::diagnostics::record_shared("credentials", "could not save the sign-in");
            }
        }
    }

    pub fn credentials(&self) -> Option<StoredCredentials> {
        serde_json::from_slice(&self.store.read(SERVER_CREDENTIALS)?).ok()
    }

    pub fn clear_credentials(&self) {
        self.store.delete(SERVER_CREDENTIALS);
    }

    pub fn read(&self, account: &str) -> Option<Vec<u8>> {
        self.store.read(account)
    }

    pub fn write(&self, account: &str, data: Option<&[u8]>) {
        match data {
            Some(d) => {
                self.store.write(account, d);
            }
            None => self.store.delete(account),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_the_swift_json_in_a_private_file() {
        let root = std::env::temp_dir().join(format!("keychain-{}", std::process::id()));
        let k = Keychain::new(
            Arc::new(FileSecrets { root: root.clone() }),
            crate::settings::Settings::memory(),
        );
        // As the Swift app wrote it.
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(".server-credentials.json"),
            br#"{"baseURL":"http:\/\/example.invalid:4533","username":"someone","password":"x"}"#,
        )
        .unwrap();
        let c = k.credentials().unwrap();
        assert_eq!(c.base_url, "http://example.invalid:4533");
        assert_eq!(c.username, "someone");
        k.save_credentials(&StoredCredentials {
            base_url: "http://other.invalid".into(),
            username: "u".into(),
            password: "p".into(),
        });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(root.join(".server-credentials.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(k.credentials().unwrap().username, "u");
    }
}
