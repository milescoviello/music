use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::reply::Refused;
use crate::times::now;

const PREFIX: &str = "smk_";
const MOST_LETTERS: usize = 80;
const TOUCHED_EVERY: f64 = 60.0;
const COLUMNS: &str = "id, name, scopes, created, last_used, kind, device, revoked";
const SCHEMA: &str = "
create table if not exists keys (
    id text primary key,
    hash text unique not null,
    name text not null,
    scopes text not null,
    kind text not null default 'integration',
    device text,
    created real not null,
    last_used real,
    revoked real)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Read,
    Play,
    Library,
    Get,
    Admin,
}

impl Scope {
    pub const ALL: [Scope; 5] = [Scope::Read, Scope::Play, Scope::Library, Scope::Get, Scope::Admin];

    pub fn name(self) -> &'static str {
        match self {
            Scope::Read => "read",
            Scope::Play => "play",
            Scope::Library => "library",
            Scope::Get => "get",
            Scope::Admin => "admin",
        }
    }

    fn named(name: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|scope| scope.name() == name)
    }
}

pub type Scopes = BTreeSet<Scope>;

fn listed() -> String {
    Scope::ALL.map(Scope::name).join(", ")
}

pub fn scopes<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Scopes, Refused> {
    let mut chosen = Scopes::new();
    for name in names {
        let scope = Scope::named(name).ok_or_else(|| {
            let why = format!("unknown scope '{name}'; the scopes are {}", listed());
            Refused::new(400, why)
        })?;
        chosen.insert(scope);
    }
    if chosen.is_empty() {
        return Err(Refused::new(400, format!("scopes must be some of {}", listed())));
    }
    chosen.insert(Scope::Read);
    Ok(chosen)
}

pub fn scopes_in(text: &str) -> Result<Scopes, Refused> {
    scopes(text.split([',', ' ']).filter(|name| !name.is_empty()))
}

pub fn asked_scopes(value: &Value) -> Result<Scopes, Refused> {
    match value {
        Value::String(text) => scopes_in(text),
        Value::Array(names) => scopes(names.iter().map(|name| name.as_str().unwrap_or("?"))),
        _ => scopes([]),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    pub id: String,
    pub name: String,
    pub scopes: Scopes,
    pub created: f64,
    pub last_used: Option<f64>,
    pub kind: String,
    pub device: Option<String>,
    pub revoked: bool,
}

impl Key {
    pub fn allows(&self, scope: Scope) -> bool {
        self.scopes.contains(&Scope::Admin) || self.scopes.contains(&scope)
    }

    fn read(row: &Row) -> rusqlite::Result<Key> {
        let scopes: String = row.get(2)?;
        Ok(Key {
            id: row.get(0)?,
            name: row.get(1)?,
            scopes: scopes.split(',').filter_map(Scope::named).collect(),
            created: row.get(3)?,
            last_used: row.get(4)?,
            kind: row.get(5)?,
            device: row.get(6)?,
            revoked: row.get::<_, Option<f64>>(7)?.is_some(),
        })
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    rand::rng().fill_bytes(&mut bytes);
    bytes
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

pub fn random_hex<const N: usize>() -> String {
    hex(&random::<N>())
}

pub fn random_token<const N: usize>() -> String {
    URL_SAFE_NO_PAD.encode(random::<N>())
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn named(name: &str) -> Result<&str, Refused> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MOST_LETTERS {
        let why = format!("a key needs a name of at most {MOST_LETTERS} characters");
        return Err(Refused::new(400, why));
    }
    Ok(name)
}

fn stored(scopes: &Scopes) -> String {
    scopes.iter().map(|scope| scope.name()).collect::<Vec<_>>().join(",")
}

pub struct KeyStore {
    connection: Mutex<Connection>,
    touched: Mutex<HashMap<String, f64>>,
}

impl KeyStore {
    pub fn open(path: &Path) -> rusqlite::Result<KeyStore> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(SCHEMA)?;
        Ok(KeyStore {
            connection: Mutex::new(connection),
            touched: Mutex::default(),
        })
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn create(
        &self,
        name: &str,
        scopes: Scopes,
        kind: &str,
        device: Option<&str>,
    ) -> Result<(Key, String), Refused> {
        if !["integration", "device", "mcp", "admin"].contains(&kind) {
            return Err(Refused::new(400, "kind is integration, device, mcp or admin"));
        }
        let token = format!("{PREFIX}{}", random_token::<32>());
        let key = Key {
            id: random_hex::<6>(),
            name: named(name)?.into(),
            scopes,
            created: now(),
            last_used: None,
            kind: kind.into(),
            device: device.map(String::from),
            revoked: false,
        };
        self.connection().execute(
            "insert into keys (id, hash, name, scopes, kind, device, created) values (?, ?, ?, ?, ?, ?, ?)",
            params![
                key.id,
                hash(&token),
                key.name,
                stored(&key.scopes),
                key.kind,
                key.device,
                key.created
            ],
        )?;
        Ok((key, token))
    }

    pub fn check(&self, token: Option<&str>) -> Result<Key, Refused> {
        let token = token
            .filter(|token| token.starts_with(PREFIX))
            .ok_or_else(|| Refused::new(401, "an API key is needed: Authorization: Bearer smk_..."))?;
        let query = format!("select {COLUMNS} from keys where hash = ? and revoked is null");
        let key = self
            .connection()
            .query_row(&query, [hash(token)], Key::read)
            .optional()?;
        let key = key.ok_or_else(|| Refused::new(401, "that API key is not known, or was revoked"))?;
        self.touch(&key.id)?;
        Ok(key)
    }

    fn touch(&self, id: &str) -> rusqlite::Result<()> {
        let at = now();
        {
            let mut touched = self.touched.lock().unwrap_or_else(|p| p.into_inner());
            if touched.get(id).is_some_and(|last| at - last < TOUCHED_EVERY) {
                return Ok(());
            }
            touched.insert(id.into(), at);
        }
        self.connection()
            .execute("update keys set last_used = ? where id = ?", params![at, id])?;
        Ok(())
    }

    pub fn all(&self, with_revoked: bool) -> rusqlite::Result<Vec<Key>> {
        let connection = self.connection();
        let query = format!("select {COLUMNS} from keys where ? or revoked is null order by created");
        connection
            .prepare(&query)?
            .query_map([with_revoked], Key::read)?
            .collect()
    }

    pub fn revoke(&self, id: &str) -> rusqlite::Result<bool> {
        let changed = self.connection().execute(
            "update keys set revoked = ? where id = ? and revoked is null",
            params![now(), id],
        )?;
        Ok(changed > 0)
    }

    pub fn update(&self, id: &str, name: Option<&str>, scopes: Option<&Scopes>) -> Result<Option<Key>, Refused> {
        let name = name.map(named).transpose()?;
        let connection = self.connection();
        connection.execute(
            "update keys set name = coalesce(?, name), scopes = coalesce(?, scopes) where id = ?",
            params![name, scopes.map(stored), id],
        )?;
        let query = format!("select {COLUMNS} from keys where id = ?");
        Ok(connection.query_row(&query, [id], Key::read).optional()?)
    }

    pub fn of_device(&self, device: &str) -> rusqlite::Result<Option<Key>> {
        let query = format!(
            "select {COLUMNS} from keys where kind = 'device' and device = ? and revoked is null order by created"
        );
        self.connection().query_row(&query, [device], Key::read).optional()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn store() -> KeyStore {
        KeyStore::open(Path::new(":memory:")).unwrap()
    }

    #[test]
    fn a_key_is_known_by_its_token_until_it_is_revoked() {
        let store = store();
        let (key, token) = store
            .create(" Test ", scopes(["play"]).unwrap(), "integration", None)
            .unwrap();
        assert!(token.starts_with("smk_") && token.len() == 47);
        let found = store.check(Some(&token)).unwrap();
        assert_eq!((found.id.as_str(), found.name.as_str()), (key.id.as_str(), "Test"));
        assert!(found.allows(Scope::Read) && found.allows(Scope::Play) && !found.allows(Scope::Library));
        assert!(store.all(false).unwrap()[0].last_used.is_some());
        assert!(store.revoke(&key.id).unwrap() && !store.revoke(&key.id).unwrap());
        assert_eq!(store.check(Some(&token)).unwrap_err().status, 401);
        assert_eq!(store.check(None).unwrap_err().status, 401);
        assert!(store.all(false).unwrap().is_empty() && store.all(true).unwrap()[0].revoked);
    }

    #[test]
    fn scopes_are_listed_in_their_order_and_admin_holds_them_all() {
        assert_eq!(stored(&scopes_in("get, play").unwrap()), "read,play,get");
        assert_eq!(stored(&asked_scopes(&json!(["admin"])).unwrap()), "read,admin");
        let unknown = asked_scopes(&json!(["fly"])).unwrap_err();
        assert!(unknown.message.starts_with("unknown scope 'fly'"));
        assert!(asked_scopes(&Value::Null).is_err() && scopes_in("").is_err());
        let store = store();
        let (key, _) = store.create("Test", scopes(["admin"]).unwrap(), "admin", None).unwrap();
        assert!(Scope::ALL.into_iter().all(|scope| key.allows(scope)));
    }

    #[test]
    fn a_key_is_renamed_and_a_devices_key_is_found_by_its_device() {
        let store = store();
        let (key, _) = store
            .create("Phone", scopes(["read"]).unwrap(), "device", Some("dev-a"))
            .unwrap();
        assert_eq!(store.of_device("dev-a").unwrap().unwrap().id, key.id);
        assert_eq!(store.of_device("dev-b").unwrap(), None);
        let changed = store.update(&key.id, Some("Desk"), None).unwrap().unwrap();
        assert_eq!((changed.name.as_str(), changed.scopes), ("Desk", key.scopes.clone()));
        let changed = store.update(&key.id, None, Some(&scopes(["get"]).unwrap())).unwrap();
        assert!(changed.unwrap().allows(Scope::Get));
        assert_eq!(store.update("none", None, None).unwrap(), None);
        assert!(store.update(&key.id, Some(" "), None).is_err());
        assert!(store.create("x", key.scopes, "robot", None).is_err());
    }
}
