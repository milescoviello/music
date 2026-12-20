//! Keeps the songs most likely to be played downloaded, in their original quality, so they
//! play from the device instead of over a connection that may give out (Swift:
//! `MostPlayedDownloads`).
//!
//! Which songs: the same ranking as Heavy Rotation (plays on every device, the play log,
//! recent ones weighted up), less the ones skipped early lately. A download group of its
//! own, so a song that falls out of the top is removed unless another download has it.
//! When: only while charging, and only while nothing is streaming, a few at a time, so it
//! never competes with what is playing.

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
/// The sizes offered; 0 is off.
pub const CHOICES: [i64; 5] = [0, 100, 300, 500, 1_000];

/// Queued at a time: enough to keep a charger busy, few enough that a song started
/// meanwhile is not waiting behind an hour of them.
const BATCH: usize = 8;
/// Free space never used for this.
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

/// What decides whether the next few may download now, read from the device.
#[derive(Debug, Clone, Copy)]
struct Conditions {
    charging: bool,
    /// The bytes free where downloads go; 0 when the platform cannot say.
    free_bytes: i64,
    /// Music streams now, and downloads would compete with it.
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

/// Whether the device is on a charger. Downloading hundreds of lossless songs is for then.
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
    /// Wanted, and not yet downloaded or on its way.
    missing: Mutex<Vec<String>>,
    refreshing: AtomicBool,
    /// Why nothing is being fetched, logged once each time it changes.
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

    /// The songs that should be here, best first.
    pub fn wanted(app: &App) -> Vec<String> {
        app.settings.strings(KEY_WANTED).unwrap_or_default()
    }

    /// How many of the wanted songs are here now.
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

    /// Once a day, at launch or on coming back, or at once when the size changes.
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
        // Today's list stands only for the size it was made for: one changed anywhere but
        // the picker (another build, a settings file) kept the old list of 300.
        let last: Option<f64> = app.settings.double(KEY_REFRESHED);
        let made_for = app.settings.json::<i64>(KEY_FOR_COUNT).unwrap_or(0);
        let wanted = Self::wanted(app);
        if !force && last.is_some_and(Self::is_today) && !wanted.is_empty() && made_for == count {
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
        app.settings.set_strings(KEY_WANTED, &wanted);
        app.settings.set(KEY_REFRESHED, Date::now().0);
        app.settings.set(KEY_FOR_COUNT, count);
        app.log(
            "most played",
            &format!("wants the top {} of {} played songs", wanted.len(), ranked.len()),
        );
        Self::reconcile(app);
    }

    /// Takes out what fell out of the top, files songs already downloaded for something
    /// else under this too, and lists what is left to fetch.
    pub fn reconcile(app: &Arc<App>) {
        Self::reconcile_with(app, Conditions::now(app));
    }

    fn reconcile_with(app: &Arc<App>, conditions: Conditions) {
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
        // Songs already here or on their way for something else: this group takes them too.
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
        Self::advance_with(app, conditions);
    }

    /// Queues the next few, if now is a good time. Called when a download finishes, a
    /// track starts, the charger is plugged in, and on a timer where there is no
    /// notification for that.
    pub fn advance(app: &Arc<App>) {
        Self::advance_with(app, Conditions::now(app));
    }

    fn advance_with(app: &Arc<App>, conditions: Conditions) {
        let count = Self::count(app);
        if count == 0 {
            return;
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
            return;
        }
        if in_flight >= BATCH / 2 {
            return;
        }
        if !conditions.charging {
            Self::hold(app, Some("waiting for a charger"));
            return;
        }
        if conditions.streaming {
            Self::hold(app, Some("waiting while music streams"));
            return;
        }
        if conditions.free_bytes != 0 && conditions.free_bytes <= KEEP_FREE {
            Self::hold(app, Some("stopped: less than 8 GB free"));
            return;
        }
        if !conditions.online {
            Self::hold(app, Some("waiting for a network"));
            return;
        }
        Self::hold(app, None);
        let next: Vec<String> = missing.iter().take(BATCH - in_flight).cloned().collect();
        let left = missing.len() - next.len();
        {
            let mut missing = app.most_played.missing.lock().unwrap();
            for id in &next {
                missing.retain(|m| m != id);
            }
        }
        let a = app.clone();
        app.runtime.spawn(async move {
            let client = a.tasks_client();
            let mut songs = Vec::new();
            for id in &next {
                if let Ok(song) = client.song(id).await {
                    songs.push(song);
                }
            }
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

    /// Whether a moment (seconds since 2001, as Swift's `Date` codes) is today here.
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

    /// On a charger, the space unknown, nothing streaming, online: downloads may go on,
    /// whatever the machine the tests run on.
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
        // Yesterday, as seconds since 2001.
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
        MostPlayed::reconcile_with(&a, ready());
        {
            let mut store = a.downloads.lock().unwrap();
            let catalog = store.catalog();
            assert!(catalog.entries.contains_key("s1"), "still wanted, still here");
            assert!(!catalog.pending.contains_key("s2"));
        }
        assert!(
            a.most_played.missing.lock().unwrap().is_empty(),
            "s2 was queued for fetching, not left waiting"
        );
        // Now it falls out: the group takes it off, and its file goes.
        a.settings.set_strings(KEY_WANTED, &["s2".to_string()]);
        MostPlayed::reconcile_with(&a, ready());
        let mut store = a.downloads.lock().unwrap();
        let catalog = store.catalog();
        assert!(!catalog.entries.contains_key("s1"), "removed with the group");
        assert!(a.most_played.missing.lock().unwrap().is_empty(), "s2 queued again");
    }
}
