use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use music_core::download_catalog::DownloadQuality;
use music_core::models::Song;

use crate::app::App;
use crate::dates::{Date, REF_EPOCH};
use crate::downloads::DownloadCenter;

pub const GROUP_ID: &str = "most-played";
pub const GROUP_NAME: &str = "Most Played";
pub const CHOICES: [i64; 5] = [0, 100, 300, 500, 1_000];

/// Queued at a time: enough to keep a charger busy, few enough that a song started
/// meanwhile is not waiting behind an hour of them.
const BATCH: usize = 8;
const KEEP_FREE: i64 = 8 << 30;

const KEY_COUNT: &str = "downloads.mostPlayed.count";
const KEY_WANTED: &str = "downloads.mostPlayed.wanted";
const KEY_REFRESHED: &str = "downloads.mostPlayed.refreshed";
const KEY_FOR_COUNT: &str = "downloads.mostPlayed.forCount";

pub fn label(count: i64) -> String {
    if count == 0 {
        "off".to_string()
    } else {
        format!("{count} songs")
    }
}

#[derive(Debug, Clone, Copy)]
struct Conditions {
    charging: bool,
    /// The bytes free where downloads go; 0 when the platform cannot say.
    free_bytes: i64,
    streaming: bool,
    online: bool,
}

impl Conditions {
    fn now(app: &App) -> Self {
        Conditions {
            charging: is_charging(),
            free_bytes: app.paths.available_bytes(),
            streaming: app.stream_cache.fetching_song_id().is_some(),
            online: app.network() != crate::context::Network::Offline,
        }
    }
}

pub fn is_charging() -> bool {
    #[cfg(target_os = "linux")]
    {
        // Any mains supply online. A machine with no battery at all is always on power.
        let base = std::path::Path::new("/sys/class/power_supply");
        let Ok(entries) = std::fs::read_dir(base) else {
            return true;
        };
        let mut saw_mains = false;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = std::fs::read_to_string(path.join("type")) else {
                continue;
            };
            if kind.trim() != "Mains" {
                continue;
            }
            saw_mains = true;
            if std::fs::read_to_string(path.join("online"))
                .map(|v| v.trim() == "1")
                .unwrap_or(false)
            {
                return true;
            }
        }
        !saw_mains
    }
    #[cfg(not(target_os = "linux"))]
    {
        // The phone's battery state is the Swift layer's to report; assume power here.
        true
    }
}

#[derive(Default)]
pub struct MostPlayed {
    missing: Mutex<Vec<String>>,
    refreshing: AtomicBool,
    last_hold: Mutex<Option<String>>,
}

impl MostPlayed {
    pub fn count(app: &App) -> i64 {
        app.settings.int(KEY_COUNT).unwrap_or(300)
    }

    pub fn set_count(app: &Arc<App>, count: i64) {
        let old = Self::count(app);
        if old == count {
            return;
        }
        app.settings.set(KEY_COUNT, count);
        app.log(
            "settings",
            &format!("Keep most played downloaded: {} -> {}", label(old), label(count)),
        );
        let a = app.clone();
        app.runtime.spawn(async move { Self::refresh(&a, true).await });
    }

    pub fn wanted(app: &App) -> Vec<String> {
        app.settings.strings(KEY_WANTED).unwrap_or_default()
    }

    pub fn downloaded_count(app: &App) -> usize {
        let wanted = Self::wanted(app);
        let mut store = app.downloads.lock().unwrap();
        let catalog = store.catalog();
        wanted.iter().filter(|id| catalog.entries.contains_key(*id)).count()
    }

    pub fn downloaded_bytes(app: &App) -> i64 {
        let mut store = app.downloads.lock().unwrap();
        let catalog = store.catalog();
        catalog
            .entries
            .values()
            .filter(|e| e.is_member_of(GROUP_ID))
            .map(|e| e.byte_count)
            .sum()
    }

    pub async fn refresh(app: &Arc<App>, force: bool) {
        if app.most_played.refreshing.swap(true, Ordering::SeqCst) {
            return;
        }
        Self::refresh_inner(app, force).await;
        app.most_played.refreshing.store(false, Ordering::SeqCst);
    }

    async fn refresh_inner(app: &Arc<App>, force: bool) {
        let count = Self::count(app);
        if count == 0 {
            app.settings.remove(KEY_WANTED);
            if app.downloads_center.has_download(app, GROUP_ID) {
                DownloadCenter::remove_group(app, GROUP_ID, None);
                app.log("most played", "off: removing its songs");
            }
            return;
        }
        if !force && Self::is_current(app, count) {
            Self::reconcile(app);
            return;
        }
        let ranked = crate::daily_mixes::rank_plays(app).await;
        // Offline, or the server not answering: what is here stays, and nothing is removed.
        if ranked.is_empty() {
            return;
        }
        let avoided = {
            let history = app.history.plays();
            let plays: Vec<(String, Date)> = history.iter().map(|p| (p.song_id.clone(), Date(p.at.0))).collect();
            app.skips.lock().unwrap().avoided(&plays, Date::now())
        };
        let wanted: Vec<String> = ranked
            .iter()
            .filter(|played| !avoided.contains(&played.identity()))
            .filter_map(|played| played.ids.first().cloned())
            .take(count as usize)
            .collect();
        Self::keep_made(app, &wanted, count);
        app.log(
            "most played",
            &format!("wants the top {} of {} played songs", wanted.len(), ranked.len()),
        );
        Self::reconcile(app);
    }

    // Today's list stands only for the size it was made for: one changed anywhere but
    // the picker (another build, a settings file) kept the old list of 300.
    fn is_current(app: &App, count: i64) -> bool {
        app.settings.double(KEY_REFRESHED).is_some_and(Self::is_today)
            && !Self::wanted(app).is_empty()
            && app.settings.int(KEY_FOR_COUNT) == Some(count)
    }

    fn keep_made(app: &App, wanted: &[String], count: i64) {
        app.settings.set_strings(KEY_WANTED, wanted);
        app.settings.set(KEY_REFRESHED, Date::now().0);
        app.settings.set(KEY_FOR_COUNT, count);
    }

    pub fn reconcile(app: &Arc<App>) {
        Self::reconcile_with(app, Conditions::now(app));
    }

    fn reconcile_with(app: &Arc<App>, conditions: Conditions) -> Vec<String> {
        let wanted = Self::wanted(app);
        let (members, here, pending): (HashSet<String>, HashSet<String>, HashSet<String>) = {
            let mut store = app.downloads.lock().unwrap();
            let catalog = store.catalog();
            (
                catalog.song_ids_downloaded_as(GROUP_ID).into_iter().collect(),
                catalog.entries.keys().cloned().collect(),
                catalog.pending.keys().cloned().collect(),
            )
        };
        let target: HashSet<String> = wanted.iter().cloned().collect();
        let leaving: Vec<String> = members.iter().filter(|id| !target.contains(*id)).cloned().collect();
        if !leaving.is_empty() {
            let ids: HashSet<String> = leaving.iter().cloned().collect();
            DownloadCenter::remove_group(app, GROUP_ID, Some(&ids));
            app.log(
                "most played",
                &format!(
                    "{} fell out of the top, removed unless another download has them",
                    leaving.len()
                ),
            );
        }
        let present: Vec<Song> = {
            let mut store = app.downloads.lock().unwrap();
            let catalog = store.catalog();
            wanted
                .iter()
                .filter(|id| !members.contains(*id))
                .filter_map(|id| {
                    catalog
                        .entries
                        .get(id)
                        .or_else(|| catalog.pending.get(id))
                        .map(|e| e.song.clone())
                })
                .collect()
        };
        if !present.is_empty() {
            DownloadCenter::download(app, &present, Some((GROUP_ID, GROUP_NAME)), DownloadQuality::Original);
        }
        let missing: Vec<String> = wanted
            .iter()
            .filter(|id| !here.contains(*id) && !pending.contains(*id))
            .cloned()
            .collect();
        *app.most_played.missing.lock().unwrap() = missing;
        Self::advance_with(app, conditions)
    }

    pub fn advance(app: &Arc<App>) {
        Self::advance_with(app, Conditions::now(app));
    }

    fn advance_with(app: &Arc<App>, conditions: Conditions) -> Vec<String> {
        let next = Self::next_to_fetch(app, conditions);
        if !next.is_empty() {
            Self::fetch(app, next.clone());
        }
        next
    }

    fn next_to_fetch(app: &Arc<App>, conditions: Conditions) -> Vec<String> {
        if Self::count(app) == 0 {
            return Vec::new();
        }
        let (in_flight, missing) = {
            let mut store = app.downloads.lock().unwrap();
            let catalog = store.catalog();
            let in_flight = catalog.pending.values().filter(|e| e.is_member_of(GROUP_ID)).count();
            let mut missing = app.most_played.missing.lock().unwrap();
            missing.retain(|id| !catalog.entries.contains_key(id) && !catalog.pending.contains_key(id));
            (in_flight, missing.clone())
        };
        if missing.is_empty() {
            Self::hold(app, None);
            return Vec::new();
        }
        if in_flight >= BATCH / 2 {
            return Vec::new();
        }
        if !conditions.charging {
            Self::hold(app, Some("waiting for a charger"));
            return Vec::new();
        }
        if conditions.streaming {
            Self::hold(app, Some("waiting while music streams"));
            return Vec::new();
        }
        if conditions.free_bytes != 0 && conditions.free_bytes <= KEEP_FREE {
            Self::hold(app, Some("stopped: less than 8 GB free"));
            return Vec::new();
        }
        if !conditions.online {
            Self::hold(app, Some("waiting for a network"));
            return Vec::new();
        }
        Self::hold(app, None);
        let next: Vec<String> = missing.iter().take(BATCH - in_flight).cloned().collect();
        app.most_played.missing.lock().unwrap().retain(|id| !next.contains(id));
        next
    }

    fn put_back(&self, ids: Vec<String>) {
        let mut missing = self.missing.lock().unwrap();
        missing.retain(|id| !ids.contains(id));
        missing.splice(0..0, ids);
    }

    fn fetch(app: &Arc<App>, next: Vec<String>) {
        let left = app.most_played.missing.lock().unwrap().len();
        let a = app.clone();
        app.runtime.spawn(async move {
            let Ok(songs) = a.tasks_client().songs(&next).await else {
                a.most_played.put_back(next);
                return;
            };
            if songs.is_empty() || Self::count(&a) == 0 {
                return;
            }
            DownloadCenter::download(&a, &songs, Some((GROUP_ID, GROUP_NAME)), DownloadQuality::Original);
            a.log(
                "most played",
                &format!("queued {}, {} more to fetch", songs.len(), left),
            );
        });
    }

    fn hold(app: &Arc<App>, reason: Option<&str>) {
        let mut last = app.most_played.last_hold.lock().unwrap();
        if reason == last.as_deref() {
            return;
        }
        *last = reason.map(str::to_string);
        if let Some(reason) = reason {
            let missing = app.most_played.missing.lock().unwrap();
            app.log("most played", &format!("{} to fetch, {reason}", missing.len()));
        }
    }

    fn is_today(seconds_since_2001: f64) -> bool {
        use chrono::{Local, TimeZone};
        let unix = seconds_since_2001 + REF_EPOCH;
        let Some(at) = Local.timestamp_opt(unix as i64, 0).single() else {
            return false;
        };
        at.date_naive() == Local::now().date_naive()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use music_core::download_catalog::{Entry, SwiftDate};
    use music_core::paths::Paths;
    use music_core::settings::Settings;
    use std::sync::atomic::{AtomicUsize, Ordering as AOrdering};

    static N: AtomicUsize = AtomicUsize::new(0);

    fn app(tag: &str) -> Arc<App> {
        let dir = std::env::temp_dir().join(format!(
            "music-most-played-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, AOrdering::SeqCst)
        ));
        App::with(Paths::new(Some(dir), None), Settings::memory())
    }

    fn ready() -> Conditions {
        Conditions {
            charging: true,
            free_bytes: 0,
            streaming: false,
            online: true,
        }
    }

    #[test]
    fn little_space_left_holds_the_downloads() {
        let a = app("space");
        a.settings.set_strings(KEY_WANTED, &["s1".to_string()]);
        MostPlayed::reconcile_with(
            &a,
            Conditions {
                free_bytes: 1 << 30,
                ..ready()
            },
        );
        assert_eq!(*a.most_played.missing.lock().unwrap(), ["s1".to_string()]);
        assert_eq!(
            a.most_played.last_hold.lock().unwrap().as_deref(),
            Some("stopped: less than 8 GB free")
        );
    }

    fn song(id: &str) -> Song {
        serde_json::from_str(&format!("{{\"id\":\"{id}\",\"title\":\"Song {id}\"}}")).unwrap()
    }

    #[test]
    fn the_label_and_the_day() {
        assert_eq!(label(0), "off");
        assert_eq!(label(300), "300 songs");
        assert!(MostPlayed::is_today(Date::now().0));
        assert!(!MostPlayed::is_today(Date::now().0 - 86_400.0));
    }

    #[test]
    fn the_size_stays_what_it_was_set_to() {
        let a = app("count");
        assert_eq!(MostPlayed::count(&a), 300, "the default");
        MostPlayed::set_count(&a, 500);
        assert_eq!(MostPlayed::count(&a), 500);
        assert_eq!(MostPlayed::count(&a), 500);
        let _ = a;
    }

    #[test]
    fn a_song_that_falls_out_of_the_top_is_removed() {
        let a = app("reconcile");
        {
            let mut store = a.downloads.lock().unwrap();
            store.mark_pending(vec![Entry {
                song: song("s1"),
                filename: "s1.flac".into(),
                byte_count: 100,
                added_at: SwiftDate::now(),
                group_id: Some(GROUP_ID.to_string()),
                group_name: Some(GROUP_NAME.to_string()),
                quality_raw: None,
                memberships_stored: None,
            }]);
            store.complete("s1", 100);
        }
        a.settings
            .set_strings(KEY_WANTED, &["s1".to_string(), "s2".to_string()]);
        let fetched = MostPlayed::reconcile_with(&a, ready());
        assert_eq!(fetched, ["s2"], "s2 is fetched, not left waiting");
        {
            let mut store = a.downloads.lock().unwrap();
            let catalog = store.catalog();
            assert!(catalog.entries.contains_key("s1"), "still wanted, still here");
            assert!(!catalog.pending.contains_key("s2"));
        }
        a.settings.set_strings(KEY_WANTED, &["s2".to_string()]);
        assert_eq!(MostPlayed::reconcile_with(&a, ready()), ["s2"], "s2 is fetched again");
        let mut store = a.downloads.lock().unwrap();
        let catalog = store.catalog();
        assert!(!catalog.entries.contains_key("s1"), "removed with the group");
    }

    #[test]
    fn songs_whose_lookup_failed_are_listed_once() {
        let most_played = MostPlayed::default();
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        *most_played.missing.lock().unwrap() = ids(&["s1", "s2", "s3"]);
        most_played.put_back(ids(&["s2", "s4"]));
        assert_eq!(*most_played.missing.lock().unwrap(), ["s2", "s4", "s1", "s3"]);
    }

    #[test]
    fn a_list_made_today_stands_for_the_size_it_was_made_for() {
        let a = app("made-for");
        assert!(!MostPlayed::is_current(&a, 300), "nothing made yet");
        MostPlayed::keep_made(&a, &["s1".to_string()], 300);
        assert!(MostPlayed::is_current(&a, 300));
        assert!(!MostPlayed::is_current(&a, 500), "made for another size");
    }
}
