//! The app's settings: what Foundation's `UserDefaults.standard` was in both Swift apps.
//!
//! On Linux they live where Foundation put them, `<XDG_CONFIG_HOME>/music.plist` (the
//! binary's name), as an XML property list, so the Rust app opens the Swift app's settings
//! as they are: same file, same keys, same types. On the phone the Swift side keeps
//! `UserDefaults` and plugs in as a [`SettingsBackend`].
//!
//! Written straight after each change (atomically: a new file renamed over the old), so a
//! crash never loses a setting and never leaves half a file.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use plist::{Dictionary, Value};

/// Where settings are kept. One per platform.
pub trait SettingsBackend: Send + Sync {
    fn get(&self, key: &str) -> Option<Value>;
    fn set(&self, key: &str, value: Option<Value>);
    fn keys(&self) -> Vec<String>;
}

/// A property list file, as Foundation keeps `UserDefaults` on Linux.
pub struct PlistFile {
    path: PathBuf,
    values: Mutex<BTreeMap<String, Value>>,
}

impl PlistFile {
    pub fn open(path: PathBuf) -> Self {
        let values = plist::from_file::<_, plist::Dictionary>(&path)
            .map(|d| d.into_iter().collect())
            .unwrap_or_default();
        PlistFile {
            path,
            values: Mutex::new(values),
        }
    }

    /// `<XDG_CONFIG_HOME>/music.plist`, else `~/.config/music.plist`.
    pub fn default_path() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("music.plist")
    }

    fn write(&self, values: &BTreeMap<String, Value>) {
        let dict: plist::Dictionary = values.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let temporary = self.path.with_extension("plist.new");
        if plist::to_file_xml(&temporary, &Value::Dictionary(dict)).is_ok() {
            let _ = std::fs::rename(&temporary, &self.path);
        }
    }
}

impl SettingsBackend for PlistFile {
    fn get(&self, key: &str) -> Option<Value> {
        self.values.lock().unwrap().get(key).cloned()
    }

    fn set(&self, key: &str, value: Option<Value>) {
        let mut values = self.values.lock().unwrap();
        match value {
            Some(v) => {
                if values.get(key) == Some(&v) {
                    return;
                }
                values.insert(key.to_string(), v);
            }
            None => {
                if values.remove(key).is_none() {
                    return;
                }
            }
        }
        self.write(&values);
    }

    fn keys(&self) -> Vec<String> {
        self.values.lock().unwrap().keys().cloned().collect()
    }
}

/// In memory only: tests, and a test copy that must not touch the real file.
#[derive(Default)]
pub struct MemorySettings(Mutex<BTreeMap<String, Value>>);

impl SettingsBackend for MemorySettings {
    fn get(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, value: Option<Value>) {
        let mut values = self.0.lock().unwrap();
        match value {
            Some(v) => {
                values.insert(key.to_string(), v);
            }
            None => {
                values.remove(key);
            }
        }
    }
    fn keys(&self) -> Vec<String> {
        self.0.lock().unwrap().keys().cloned().collect()
    }
}

/// Typed reads and writes, with Foundation's coercions: a number read as a bool is true
/// when non-zero, an integer read as a double is that number, and so on.
#[derive(Clone)]
pub struct Settings(Arc<dyn SettingsBackend>);

impl Settings {
    pub fn new(backend: Arc<dyn SettingsBackend>) -> Self {
        Settings(backend)
    }

    /// The platform's: the plist file on Linux.
    pub fn standard() -> Self {
        Settings(Arc::new(PlistFile::open(PlistFile::default_path())))
    }

    pub fn memory() -> Self {
        Settings(Arc::new(MemorySettings::default()))
    }

    pub fn value(&self, key: &str) -> Option<Value> {
        self.0.get(key)
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.get(key).is_some()
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.0.get(key)? {
            Value::Boolean(b) => Some(b),
            Value::Integer(i) => i.as_signed().map(|n| n != 0),
            Value::Real(r) => Some(r != 0.0),
            Value::String(s) => match s.as_str() {
                "YES" | "true" | "1" => Some(true),
                "NO" | "false" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        self.bool(key).unwrap_or(default)
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        match self.0.get(key)? {
            Value::Integer(i) => i.as_signed().or_else(|| i.as_unsigned().map(|u| u as i64)),
            Value::Real(r) => Some(r as i64),
            Value::Boolean(b) => Some(b as i64),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn double(&self, key: &str) -> Option<f64> {
        match self.0.get(key)? {
            Value::Real(r) => Some(r),
            Value::Integer(i) => i.as_signed().map(|n| n as f64),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.0.get(key)? {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn strings(&self, key: &str) -> Option<Vec<String>> {
        match self.0.get(key)? {
            Value::Array(items) => Some(items.into_iter().filter_map(|v| v.into_string()).collect()),
            _ => None,
        }
    }

    pub fn data(&self, key: &str) -> Option<Vec<u8>> {
        match self.0.get(key)? {
            Value::Data(d) => Some(d),
            Value::String(s) => Some(s.into_bytes()),
            _ => None,
        }
    }

    /// A Codable value stored as JSON data (how the Swift apps kept structs in defaults).
    pub fn json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_slice(&self.data(key)?).ok()
    }

    pub fn set(&self, key: &str, value: impl Into<Value>) {
        self.0.set(key, Some(value.into()));
    }

    pub fn set_json<T: serde::Serialize>(&self, key: &str, value: &T) {
        if let Ok(bytes) = serde_json::to_vec(value) {
            self.0.set(key, Some(Value::Data(bytes)));
        }
    }

    pub fn set_strings(&self, key: &str, values: &[String]) {
        self.0.set(
            key,
            Some(Value::Array(values.iter().cloned().map(Value::String).collect())),
        );
    }

    pub fn remove(&self, key: &str) {
        self.0.set(key, None);
    }

    pub fn keys(&self) -> Vec<String> {
        self.0.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_foundation_wrote_and_writes_it_back_the_same_way() {
        let dir = std::env::temp_dir().join(format!("settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("music.plist");
        std::fs::write(
            &path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>audio.eq.enabled</key><true/>
<key>window.width</key><integer>1280</integer>
<key>audio.eq.preamp</key><real>-1.5</real>
<key>playlists.pinned</key><array><string>p1</string><string>p2</string></array>
<key>signIn.server</key><string>http://example.invalid:4533</string>
</dict></plist>"#,
        )
        .unwrap();
        let s = Settings::new(Arc::new(PlistFile::open(path.clone())));
        assert_eq!(s.bool("audio.eq.enabled"), Some(true));
        assert_eq!(s.int("window.width"), Some(1280));
        assert_eq!(s.double("window.width"), Some(1280.0));
        assert_eq!(s.double("audio.eq.preamp"), Some(-1.5));
        assert_eq!(s.strings("playlists.pinned"), Some(vec!["p1".into(), "p2".into()]));
        s.set("window.width", 1440);
        s.remove("signIn.server");
        let again = Settings::new(Arc::new(PlistFile::open(path)));
        assert_eq!(again.int("window.width"), Some(1440));
        assert_eq!(again.string("signIn.server"), None);
        assert_eq!(again.bool("audio.eq.enabled"), Some(true));
    }
}
