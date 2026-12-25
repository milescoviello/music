use std::sync::{Arc, Mutex};

use url::Url;

pub trait SettingsStore: Send + Sync {
    fn get_string(&self, key: &str) -> Option<String>;
    fn set_string(&self, key: &str, value: Option<&str>);
    fn get_string_list(&self, key: &str) -> Vec<String>;
    fn set_string_list(&self, key: &str, value: &[String]);
    fn get_data(&self, key: &str) -> Option<Vec<u8>> {
        self.get_string(key).map(String::into_bytes)
    }
    fn set_data(&self, key: &str, value: Option<&[u8]>) {
        self.set_string(key, value.and_then(|v| String::from_utf8(v.to_vec()).ok()).as_deref());
    }
}

#[derive(Default)]
pub struct MemoryStore {
    strings: Mutex<std::collections::HashMap<String, String>>,
    lists: Mutex<std::collections::HashMap<String, Vec<String>>>,
}

impl SettingsStore for MemoryStore {
    fn get_string(&self, key: &str) -> Option<String> {
        self.strings.lock().unwrap().get(key).cloned()
    }
    fn set_string(&self, key: &str, value: Option<&str>) {
        let mut strings = self.strings.lock().unwrap();
        match value {
            Some(v) => {
                strings.insert(key.into(), v.into());
            }
            None => {
                strings.remove(key);
            }
        }
    }
    fn get_string_list(&self, key: &str) -> Vec<String> {
        self.lists.lock().unwrap().get(key).cloned().unwrap_or_default()
    }
    fn set_string_list(&self, key: &str, value: &[String]) {
        self.lists.lock().unwrap().insert(key.into(), value.to_vec());
    }
}

const HOME_KEY: &str = "route.home";
const OTHERS_KEY: &str = "route.others";
const CURRENT_KEY: &str = "route.current";

type Hook = Arc<dyn Fn() + Send + Sync>;

pub struct ServerRoute {
    store: Arc<dyn SettingsStore>,
    state: Mutex<State>,
    on_unanswered: Mutex<Option<Hook>>,
}

struct State {
    home: Option<String>,
    others: Vec<String>,
    current: Option<String>,
}

impl ServerRoute {
    pub fn new(store: Arc<dyn SettingsStore>) -> Self {
        let state = Mutex::new(Self::saved(&store));
        Self {
            store,
            state,
            on_unanswered: Mutex::default(),
        }
    }

    pub fn set_on_unanswered(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.on_unanswered.lock().unwrap() = Some(Arc::new(hook));
    }

    pub fn unanswered(&self) {
        let hook = self.on_unanswered.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    fn saved(store: &Arc<dyn SettingsStore>) -> State {
        let others = store.get_string_list(OTHERS_KEY);
        State {
            home: store.get_string(HOME_KEY),
            current: store.get_string(CURRENT_KEY).filter(|c| others.contains(c)),
            others,
        }
    }

    /// On the phone the Swift side chooses the address and writes the same settings. True when
    /// that moved the server.
    pub fn reload(&self) -> bool {
        let saved = Self::saved(&self.store);
        let mut state = self.state.lock().unwrap();
        let moved = (&saved.home, &saved.current) != (&state.home, &state.current);
        *state = saved;
        moved
    }

    pub fn learn(&self, home: &str, others: &[String]) {
        let hosts: Vec<String> = others
            .iter()
            .filter(|h| !h.is_empty() && h.as_str() != home)
            .cloned()
            .collect();
        let mut state = self.state.lock().unwrap();
        if state.home.as_deref() != Some(home) {
            state.current = None;
        }
        state.home = Some(home.to_string());
        state.current = state.current.as_ref().filter(|c| hosts.contains(c)).cloned();
        state.others = hosts;
        Self::save(&self.store, &state);
    }

    pub fn away(&self) -> Option<String> {
        self.state.lock().unwrap().current.clone()
    }

    pub fn set_up(&self) -> Option<String> {
        self.state.lock().unwrap().home.clone()
    }

    pub fn hosts(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        let mut hosts = state.home.iter().cloned().collect::<Vec<_>>();
        hosts.extend(state.others.iter().cloned());
        hosts
    }

    pub fn use_host(&self, host: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        state.current = host
            .filter(|h| *h != state.home.as_deref().unwrap_or(""))
            .filter(|h| state.others.contains(&h.to_string()))
            .map(String::from);
        Self::save(&self.store, &state);
    }

    pub fn resolve(&self, url: &Url) -> Url {
        let state = self.state.lock().unwrap();
        let (Some(home), Some(current)) = (&state.home, &state.current) else {
            return url.clone();
        };
        let host = url.host_str().unwrap_or("");
        if host != home {
            return url.clone();
        }
        Self::swap_host(url, current)
    }

    pub fn swap_host(url: &Url, host: &str) -> Url {
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        let new = format!(
            "{}://{host}{port}{}{}",
            url.scheme(),
            url.path(),
            url.query().map(|q| format!("?{q}")).unwrap_or_default()
        );
        Url::parse(&new).unwrap_or_else(|_| url.clone())
    }

    fn save(store: &Arc<dyn SettingsStore>, state: &State) {
        store.set_string(HOME_KEY, state.home.as_deref());
        store.set_string_list(OTHERS_KEY, &state.others);
        store.set_string(CURRENT_KEY, state.current.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> Url {
        Url::parse("http://192.0.2.20:4533/rest/stream.view?id=a").unwrap()
    }

    #[test]
    fn only_the_machine_as_set_up_moves_and_only_when_away() {
        let route = ServerRoute::new(Arc::new(MemoryStore::default()));
        route.learn("192.0.2.20", &["198.51.100.103".to_string()]);
        assert_eq!(route.resolve(&stream()), stream(), "at home, as set up");

        route.use_host(Some("198.51.100.103"));
        assert_eq!(
            route.resolve(&stream()).as_str(),
            "http://198.51.100.103:4533/rest/stream.view?id=a"
        );
        let elsewhere = Url::parse("http://10.0.0.5:8080/x").unwrap();
        assert_eq!(route.resolve(&elsewhere), elsewhere);

        route.use_host(None);
        assert_eq!(route.resolve(&stream()), stream());
    }

    #[test]
    fn an_address_chosen_elsewhere_is_taken_up() {
        let store = Arc::new(MemoryStore::default());
        let chooses = ServerRoute::new(store.clone());
        chooses.learn("192.0.2.20", &["198.51.100.103".to_string()]);
        let follows = ServerRoute::new(store.clone());

        chooses.use_host(Some("198.51.100.103"));
        assert_eq!(follows.resolve(&stream()), stream(), "not told yet");
        assert!(follows.reload());
        assert_eq!(follows.resolve(&stream()).host_str(), Some("198.51.100.103"));
        assert!(!follows.reload(), "nothing moved since");

        chooses.use_host(None);
        assert!(follows.reload());
        assert_eq!(follows.resolve(&stream()), stream());
    }

    #[test]
    fn an_address_it_was_never_told_of_is_not_used() {
        let route = ServerRoute::new(Arc::new(MemoryStore::default()));
        route.learn("192.0.2.20", &["198.51.100.103".to_string()]);
        route.use_host(Some("10.9.9.9"));
        assert_eq!(route.away(), None);
        assert_eq!(route.hosts(), ["192.0.2.20", "198.51.100.103"]);
    }

    #[test]
    fn kept_across_launches_and_forgotten_with_a_new_home() {
        let store = Arc::new(MemoryStore::default());
        let route = ServerRoute::new(store.clone());
        route.learn(
            "192.0.2.20",
            &["198.51.100.103".to_string(), "192.0.2.20".to_string(), String::new()],
        );
        route.use_host(Some("198.51.100.103"));
        let reopened = ServerRoute::new(store.clone());
        assert_eq!(reopened.away().as_deref(), Some("198.51.100.103"));
        assert_eq!(reopened.hosts(), ["192.0.2.20", "198.51.100.103"]);

        route.learn("10.1.1.1", &["100.70.70.70".to_string()]);
        assert_eq!(route.away(), None);
        assert_eq!(route.resolve(&stream()), stream());
    }
}
