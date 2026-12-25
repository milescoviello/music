use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use hmac::{Hmac, Mac};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::Sha256;

use crate::events::{Event, matches};
use crate::keys::{hex, random_hex, random_token};
use crate::reply::Refused;
use crate::times::now;

const MOST_ADDRESS: usize = 2000;
const MOST_NAME: usize = 80;
const TRIES_AFTER: [Duration; 3] = [Duration::ZERO, Duration::from_secs(5), Duration::from_secs(55)];
const GIVEN_UP_AFTER: f64 = 86_400.0;
const CHANGEABLE: [&str; 5] = ["url", "types", "name", "enabled", "style"];

type Hook = Map<String, Value>;

pub struct Webhooks {
    path: PathBuf,
    writing: Mutex<()>,
    agent: ureq::Agent,
}

enum Outcome {
    Status(u16),
    Unreachable(String),
}

impl Outcome {
    fn is_final(&self) -> bool {
        match self {
            Outcome::Status(status) => *status < 500 && !matches!(status, 408 | 429),
            Outcome::Unreachable(_) => false,
        }
    }

    fn is_good(&self) -> bool {
        matches!(self, Outcome::Status(200..300))
    }

    fn json(&self) -> Value {
        match self {
            Outcome::Status(status) => json!(status),
            Outcome::Unreachable(why) => json!(why),
        }
    }
}

fn without_secret(mut hook: Hook) -> Hook {
    hook.remove("secret");
    hook
}

fn types_of(value: &Value) -> Result<Vec<String>, Refused> {
    let wrong = || Refused::new(400, "types must be event types or prefixes, or *");
    let types: Vec<String> = match value {
        Value::Null => Vec::new(),
        Value::String(kind) => vec![kind.clone()],
        Value::Array(types) => types
            .iter()
            .map(|kind| kind.as_str().map(String::from).ok_or_else(wrong))
            .collect::<Result<_, _>>()?,
        _ => return Err(wrong()),
    };
    if types.iter().any(String::is_empty) {
        return Err(wrong());
    }
    Ok(if types.is_empty() { vec!["*".into()] } else { types })
}

fn address_of(value: &Value) -> Result<&str, Refused> {
    let address = value.as_str().unwrap_or("");
    let is_web = address.starts_with("http://") || address.starts_with("https://");
    if !is_web || address.len() > MOST_ADDRESS {
        return Err(Refused::new(400, "url must be an http(s) address"));
    }
    Ok(address)
}

fn style_of(value: &Value) -> &'static str {
    if value == "hermes" { "hermes" } else { "plain" }
}

fn id_of(hook: &Hook) -> &str {
    hook.get("id").and_then(Value::as_str).unwrap_or("")
}

impl Webhooks {
    pub fn new(path: PathBuf) -> Webhooks {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent("music-server/2")
            .http_status_as_error(false);
        Webhooks {
            path,
            writing: Mutex::default(),
            agent: config.build().into(),
        }
    }

    fn all(&self) -> Vec<Hook> {
        let text = std::fs::read(&self.path).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self, hooks: &[Hook]) -> std::io::Result<()> {
        let mut text = Vec::new();
        let format = serde_json::ser::PrettyFormatter::with_indent(b" ");
        hooks.serialize(&mut serde_json::Serializer::with_formatter(&mut text, format))?;
        let partial = self.path.with_extension("part");
        std::fs::write(&partial, text)?;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&partial, &self.path)
    }

    fn save(&self, hooks: &[Hook]) -> Result<(), Refused> {
        self.write(hooks)
            .map_err(|e| Refused::new(500, format!("could not keep the webhooks: {e}")))
    }

    pub fn listed(&self) -> Vec<Hook> {
        self.all().into_iter().map(without_secret).collect()
    }

    pub fn add(&self, asked: &Value) -> Result<Hook, Refused> {
        let address = address_of(&asked["url"])?;
        let types = types_of(&asked["types"])?;
        let given = |name: &str| asked[name].as_str().filter(|text| !text.is_empty());
        let name: String = given("name").unwrap_or(address).chars().take(MOST_NAME).collect();
        let hook = json!({
            "id": random_hex::<5>(), "name": name, "url": address, "types": types,
            "secret": given("secret").map_or_else(random_token::<24>, String::from),
            "enabled": true, "created": now(), "style": style_of(&asked["style"]),
            "lastStatus": null, "lastAt": null, "failingSince": null,
        });
        let hook = hook.as_object().cloned().unwrap_or_default();
        let _writing = self.lock();
        let mut hooks = self.all();
        hooks.push(hook.clone());
        self.save(&hooks)?;
        Ok(hook)
    }

    pub fn update(&self, id: &str, changes: &Value) -> Result<Option<Hook>, Refused> {
        let mut changed = Hook::new();
        for name in CHANGEABLE {
            let value = match (name, &changes[name]) {
                (_, Value::Null) => continue,
                ("url", address) => json!(address_of(address)?),
                ("types", types) => json!(types_of(types)?),
                ("style", style) => json!(style_of(style)),
                (_, value) => value.clone(),
            };
            changed.insert(name.into(), value);
        }
        if changed.get("enabled") == Some(&Value::Bool(true)) {
            changed.insert("failingSince".into(), Value::Null);
        }
        let _writing = self.lock();
        let mut hooks = self.all();
        let Some(hook) = hooks.iter_mut().find(|hook| id_of(hook) == id) else {
            return Ok(None);
        };
        hook.extend(changed);
        let hook = hook.clone();
        self.save(&hooks)?;
        Ok(Some(without_secret(hook)))
    }

    pub fn remove(&self, id: &str) -> Result<bool, Refused> {
        let _writing = self.lock();
        let hooks = self.all();
        let kept: Vec<Hook> = hooks.iter().filter(|hook| id_of(hook) != id).cloned().collect();
        if kept.len() == hooks.len() {
            return Ok(false);
        }
        self.save(&kept)?;
        Ok(true)
    }

    pub fn tell(self: &Arc<Self>, event: &Arc<Event>) {
        for hook in self.all() {
            let is_enabled = hook.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let types = types_of(hook.get("types").unwrap_or(&Value::Null)).unwrap_or_default();
            if is_enabled && matches(&event.kind, &types) {
                let (hooks, event) = (self.clone(), event.clone());
                std::thread::spawn(move || hooks.deliver(&hook, &event));
            }
        }
    }

    pub fn test(&self, id: &str) -> Option<Hook> {
        let hook = self.all().into_iter().find(|hook| id_of(hook) == id)?;
        let event = Event {
            id: 0,
            kind: "test".into(),
            at: now(),
            data: json!({"hello": "from music"}),
        };
        self.deliver(&hook, &event);
        self.listed().into_iter().find(|hook| id_of(hook) == id)
    }

    fn post(&self, hook: &Hook, event: &Event) -> Outcome {
        let text = |name: &str| hook.get(name).and_then(Value::as_str).unwrap_or("");
        let is_hermes = text("style") == "hermes";
        let mut payload = json!(event);
        if is_hermes {
            payload["event_type"] = json!(event.kind);
        }
        let body = payload.to_string();
        let signature = Hmac::<Sha256>::new_from_slice(text("secret").as_bytes()).map(|mut mac| {
            mac.update(body.as_bytes());
            format!("sha256={}", hex(&mac.finalize().into_bytes()))
        });
        let signature = signature.unwrap_or_default();
        let mut request = self
            .agent
            .post(text("url"))
            .header("Content-Type", "application/json")
            .header("X-Music-Event", &event.kind)
            .header("X-Music-Signature", &signature)
            .header("X-Music-Delivery", event.id.to_string())
            .header("X-Request-ID", format!("music-{}", event.id));
        if is_hermes {
            request = request.header("X-Hub-Signature-256", &signature);
        }
        match request.send(body) {
            Ok(answer) => Outcome::Status(answer.status().as_u16()),
            Err(error) => Outcome::Unreachable(error.to_string()),
        }
    }

    fn deliver(&self, hook: &Hook, event: &Event) {
        let mut outcome = None;
        for wait in TRIES_AFTER {
            std::thread::sleep(wait);
            let tried = self.post(hook, event);
            let is_final = tried.is_final();
            outcome = Some(tried);
            if is_final {
                break;
            }
        }
        if let Some(outcome) = outcome
            && let Err(refused) = self.record(id_of(hook), &outcome)
        {
            eprintln!("music-server: {}", refused.message);
        }
    }

    fn record(&self, id: &str, outcome: &Outcome) -> Result<(), Refused> {
        let _writing = self.lock();
        let mut hooks = self.all();
        let Some(hook) = hooks.iter_mut().find(|hook| id_of(hook) == id) else {
            return Ok(());
        };
        let status = outcome.json();
        let failing_since = hook.get("failingSince").and_then(Value::as_f64);
        hook.insert("lastStatus".into(), status.clone());
        hook.insert("lastAt".into(), json!(now()));
        match failing_since {
            _ if outcome.is_good() => {
                hook.insert("failingSince".into(), Value::Null);
            }
            None => {
                hook.insert("failingSince".into(), json!(now()));
            }
            Some(since) if now() - since > GIVEN_UP_AFTER => {
                let last = status.as_str().map_or_else(|| status.to_string(), String::from);
                hook.insert("enabled".into(), json!(false));
                hook.insert("disabledWhy".into(), json!(format!("failing for a day (last: {last})")));
            }
            Some(_) => {}
        }
        self.save(&hooks)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn receiver(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/x", listener.local_addr().unwrap());
        let received = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut text = String::new();
            let mut piece = [0; 4096];
            while !text.ends_with('}') {
                let read = stream.read(&mut piece).unwrap();
                text.push_str(&String::from_utf8_lossy(&piece[..read]));
            }
            stream.write_all(answer.as_bytes()).unwrap();
            text
        });
        (address, received)
    }

    fn hooks() -> (tempfile::TempDir, Webhooks) {
        let folder = tempfile::tempdir().unwrap();
        let hooks = Webhooks::new(folder.path().join("webhooks.json"));
        (folder, hooks)
    }

    fn event() -> Event {
        Event {
            id: 9,
            kind: "milestone.reached".into(),
            at: 1.5,
            data: json!({"hours": 1000}),
        }
    }

    #[test]
    fn a_delivery_is_signed_and_its_outcome_kept() {
        let (_folder, hooks) = hooks();
        let (address, received) = receiver("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        let hook = hooks
            .add(&json!({"url": address, "types": ["milestone"], "style": "hermes", "secret": "s3cret"}))
            .unwrap();
        hooks.deliver(&hook, &event());
        let received = received.join().unwrap();
        let (head, body) = received.split_once("\r\n\r\n").unwrap();
        let mut mac = Hmac::<Sha256>::new_from_slice(b"s3cret").unwrap();
        mac.update(body.as_bytes());
        let signature = format!("sha256={}", hex(&mac.finalize().into_bytes()));
        let head = head.to_lowercase();
        assert!(head.contains(&format!("x-music-signature: {signature}")));
        assert!(head.contains(&format!("x-hub-signature-256: {signature}")));
        assert!(head.contains("x-music-event: milestone.reached"));
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            (&body["event_type"], &body["id"]),
            (&json!("milestone.reached"), &json!(9))
        );
        let listed = hooks.listed();
        assert_eq!(listed[0]["lastStatus"], 204);
        assert!(!listed[0].contains_key("secret"));
    }

    #[test]
    fn a_refusal_is_not_tried_again() {
        let (_folder, hooks) = hooks();
        let (address, received) = receiver("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let hook = hooks.add(&json!({"url": address})).unwrap();
        hooks.deliver(&hook, &event());
        received.join().unwrap();
        let kept = &hooks.listed()[0];
        assert!(kept["lastStatus"] == 404 && kept["failingSince"].is_f64() && kept["enabled"] == true);
    }

    #[test]
    fn a_hook_failing_for_a_day_is_switched_off_until_it_is_switched_on() {
        let (_folder, hooks) = hooks();
        let hook = hooks
            .add(&json!({"url": "https://example.com/x", "types": "queue"}))
            .unwrap();
        let id = id_of(&hook).to_string();
        let mut kept = hooks.all();
        kept[0].insert("failingSince".into(), json!(now() - GIVEN_UP_AFTER - 1.0));
        hooks.write(&kept).unwrap();
        hooks.record(&id, &Outcome::Unreachable("no route".into())).unwrap();
        let off = &hooks.listed()[0];
        assert_eq!(off["enabled"], false);
        assert_eq!(off["disabledWhy"], "failing for a day (last: no route)");
        let on = hooks
            .update(&id, &json!({"enabled": true, "name": "Again"}))
            .unwrap()
            .unwrap();
        assert!(on["enabled"] == true && on["failingSince"].is_null() && on["name"] == "Again");
        assert_eq!(on["types"], json!(["queue"]));
        assert!(hooks.update("none", &json!({})).unwrap().is_none());
        assert!(hooks.remove(&id).unwrap() && !hooks.remove(&id).unwrap());
    }

    #[test]
    fn only_a_web_address_and_real_types_are_taken() {
        let (_folder, hooks) = hooks();
        for wrong in [
            json!({"url": "ftp://example.com"}),
            json!({}),
            json!({"url": "https://example.com", "types": [""]}),
            json!({"url": "https://example.com", "types": 4}),
        ] {
            assert_eq!(hooks.add(&wrong).unwrap_err().status, 400, "{wrong}");
        }
        let hook = hooks.add(&json!({"url": "https://example.com", "types": []})).unwrap();
        assert_eq!(
            (&hook["types"], &hook["name"]),
            (&json!(["*"]), &json!("https://example.com"))
        );
    }
}
