//! Keeps chosen playlists on this computer automatically: opt-in, per playlist. A
//! downloaded playlist follows the server -- songs added there download, songs taken off
//! leave its download (deleted only when nothing else has them), its order is the
//! server's -- and nothing leaves on an answer that looks short. (Swift: `PlaylistSync`.)

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use music_core::download_catalog::DownloadQuality;
use music_core::models::{Playlist, PlaylistDetail, Song};
use music_core::settings::Settings;

use crate::app::{App, Event};
use crate::downloads::{DownloadCenter, Status};

mod keys {
    pub const ENABLED: &str = "playlistSync.enabled";
    pub const WIFI_ONLY: &str = "playlistSync.wifiOnly";
    pub const INCLUDED: &str = "playlistSync.includedIDs";
    pub const FAVOURITES: &str = "playlistSync.favourites";
    /// Set once the opt-in switch-over has run on this device.
    pub const OPT_IN: &str = "playlistSync.optInMigrated";
    /// Set once Wi-Fi-only has been turned off by default.
    pub const WIFI_CLEARED: &str = "playlistSync.wifiOnlyCleared.1";
    /// The old "every playlist, less these" list, removed at the switch-over.
    pub const EXCLUDED: &str = "playlistSync.excludedIDs";
}

pub struct PlaylistSync {
    settings: Settings,
    syncing: AtomicBool,
    last_summary: Mutex<Option<String>>,
    soon: AtomicU64,
    /// The switch-over ran and the catalog has not been acted on yet (Swift: `needsStop`).
    needs_stop: AtomicBool,
}

impl PlaylistSync {
    pub fn new(settings: &Settings) -> PlaylistSync {
        // The switch from "every playlist" to "only the ones you choose" (Swift's
        // `PlaylistSync.init`): off, nothing chosen; whatever the old default queued is
        // cancelled once the download catalog has loaded (`catalog_loaded`).
        let mut needs_stop = false;
        if !settings.bool_or(keys::OPT_IN, false) {
            settings.set(keys::ENABLED, false);
            settings.set(keys::FAVOURITES, false);
            settings.remove(keys::EXCLUDED);
            settings.set(keys::OPT_IN, true);
            needs_stop = true;
        }
        // Once: Wi-Fi only is off by default now -- downloaded playlists follow the server
        // on cellular as on Wi-Fi (his call, 11-22: never less on cellular).
        if !settings.bool_or(keys::WIFI_CLEARED, false) {
            settings.set(keys::WIFI_CLEARED, true);
            settings.set(keys::WIFI_ONLY, false);
        }
        PlaylistSync {
            settings: settings.clone(),
            syncing: AtomicBool::new(false),
            last_summary: Mutex::new(None),
            soon: AtomicU64::new(0),
            needs_stop: AtomicBool::new(needs_stop),
        }
    }

    /// Called by the download catalog once it has loaded: cancels what the old
    /// everything-by-default queued (Swift: `catalogLoaded`).
    pub fn catalog_loaded(app: &Arc<App>) {
        let me = &app.playlist_sync;
        if !me.needs_stop.swap(false, Ordering::SeqCst) {
            return;
        }
        Self::stop_unchosen(app);
    }

    pub fn is_enabled(&self) -> bool {
        self.settings.bool_or(keys::ENABLED, false)
    }
    pub fn is_wifi_only(&self) -> bool {
        self.settings.bool_or(keys::WIFI_ONLY, false)
    }
    pub fn includes_favourites(&self) -> bool {
        self.settings.bool_or(keys::FAVOURITES, false)
    }
    pub fn included_ids(&self) -> HashSet<String> {
        self.settings
            .strings(keys::INCLUDED)
            .unwrap_or_default()
            .into_iter()
            .collect()
    }
    pub fn is_syncing(&self) -> bool {
        self.syncing.load(Ordering::SeqCst)
    }
    pub fn last_summary(&self) -> Option<String> {
        self.last_summary.lock().unwrap().clone()
    }
    pub fn is_included(&self, playlist: &Playlist) -> bool {
        self.is_enabled() && self.included_ids().contains(&playlist.id)
    }

    fn set_included_ids(&self, ids: &HashSet<String>) {
        let mut list: Vec<String> = ids.iter().cloned().collect();
        list.sort();
        self.settings.set_strings(keys::INCLUDED, &list);
    }

    pub fn set_enabled(app: &Arc<App>, on: bool) {
        app.playlist_sync.settings.set(keys::ENABLED, on);
        app.emit(Event::PlaylistSync);
        if on {
            Self::sync_soon(app, 0);
        }
    }

    pub fn set_wifi_only(app: &Arc<App>, on: bool) {
        app.playlist_sync.settings.set(keys::WIFI_ONLY, on);
        app.emit(Event::PlaylistSync);
    }

    pub fn set_favourites(app: &Arc<App>, on: bool) {
        app.playlist_sync.settings.set(keys::FAVOURITES, on);
        app.emit(Event::PlaylistSync);
        if on {
            Self::sync_soon(app, 0);
        } else {
            Self::stop_unchosen(app);
        }
    }

    /// Cancels every waiting download queued for a playlist (or the favourites) not chosen.
    /// Finished downloads are left alone.
    pub fn stop_unchosen(app: &Arc<App>) {
        let me = &app.playlist_sync;
        let (enabled, favourites, included) = (me.is_enabled(), me.includes_favourites(), me.included_ids());
        let waiting: Vec<String> = {
            let mut downloads = app.downloads.lock().unwrap();
            downloads
                .catalog()
                .pending
                .values()
                .filter(|entry| {
                    let Some(group) = entry.group_id.as_deref() else {
                        return false;
                    };
                    if Some(group) == entry.song.album_id.as_deref() {
                        return false;
                    }
                    if group == "favourites" {
                        return !(enabled && favourites);
                    }
                    !(enabled && included.contains(group))
                })
                .map(|e| e.song.id.clone())
                .collect()
        };
        if waiting.is_empty() {
            return;
        }
        DownloadCenter::remove(app, &waiting);
        *me.last_summary.lock().unwrap() = Some(format!("Cancelled {} downloads", waiting.len()));
        app.emit(Event::PlaylistSync);
    }

    pub fn set_included(app: &Arc<App>, included: bool, playlist: &Playlist) {
        let me = &app.playlist_sync;
        let mut ids = me.included_ids();
        if included {
            ids.insert(playlist.id.clone());
            me.set_included_ids(&ids);
            Self::sync_soon(app, 0);
        } else {
            ids.remove(&playlist.id);
            me.set_included_ids(&ids);
            // This playlist's waiting downloads only.
            let waiting: HashSet<String> = app
                .downloads
                .lock()
                .unwrap()
                .catalog()
                .pending
                .values()
                .filter(|e| e.is_member_of(&playlist.id))
                .map(|e| e.song.id.clone())
                .collect();
            if !waiting.is_empty() {
                DownloadCenter::remove_group(app, &playlist.id, Some(&waiting));
            }
        }
        app.emit(Event::PlaylistSync);
    }

    /// A playlist's download removed with its button: stop syncing it too.
    pub fn stop_syncing(app: &App, group_id: &str) {
        let me = &app.playlist_sync;
        let mut ids = me.included_ids();
        if ids.remove(group_id) {
            me.set_included_ids(&ids);
        }
    }

    /// A sync a few seconds from now, for a playlist just edited here. Several edits make one.
    pub fn sync_soon(app: &Arc<App>, delay_seconds: u64) {
        let ticket = app.playlist_sync.soon.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        app.runtime.spawn({
            let app = app.clone();
            async move {
                tokio::time::sleep(Duration::from_secs(delay_seconds)).await;
                if app.playlist_sync.soon.load(Ordering::SeqCst) == ticket {
                    Self::sync(&app).await;
                }
            }
        });
    }

    /// Brings every downloaded playlist into line with the server, and downloads the chosen
    /// ones.
    pub async fn sync(app: &Arc<App>) {
        let me = &app.playlist_sync;
        if app.network() == crate::context::Network::Offline || me.syncing.swap(true, Ordering::SeqCst) {
            return;
        }
        app.emit(Event::PlaylistSync);
        let may_fetch = !(me.is_wifi_only() && app.network() == crate::context::Network::Cellular);
        let client = app.client.read().unwrap().clone_for_tasks();
        let (enabled, included) = (me.is_enabled(), me.included_ids());
        let mut queued = 0;
        let mut dropped = 0;
        if let Ok(playlists) = client.playlists().await {
            let downloaded = app.downloads.lock().unwrap().catalog().group_ids();
            for playlist in playlists
                .iter()
                .filter(|p| downloaded.contains(&p.id) || (enabled && included.contains(&p.id)))
            {
                let Ok(detail) = client.playlist_detail(&playlist.id).await else {
                    continue;
                };
                let (q, d) = Self::follow(app, &detail, &playlist.name, &playlist.id, may_fetch);
                queued += q;
                dropped += d;
                // The Downloads folder takes its order from the cached copy.
                app.cache.store(&detail, &format!("playlist-{}", playlist.id));
                app.download_folders
                    .update_order(&playlist.id, detail.songs().iter().map(|s| s.id.clone()).collect());
            }
            if enabled && me.includes_favourites() {
                if let Ok(starred) = client.starred(&music_core::cache::LibraryScope::All).await {
                    let songs = starred.songs().to_vec();
                    let favourites = PlaylistDetail {
                        id: "favourites".into(),
                        name: "Favourites".into(),
                        song_count: Some(songs.len() as i64),
                        entry: Some(songs),
                        ..Default::default()
                    };
                    let (q, d) = Self::follow(app, &favourites, "Favourites", "favourites", may_fetch);
                    queued += q;
                    dropped += d;
                }
            }
            let summary = if queued == 0 && dropped == 0 {
                if may_fetch {
                    "Everything is on this computer".to_string()
                } else {
                    "Waiting for an unmetered connection".to_string()
                }
            } else {
                [
                    (queued > 0)
                        .then(|| format!("Downloading {queued} {}", if queued == 1 { "track" } else { "tracks" })),
                    (dropped > 0).then(|| format!("{dropped} taken off")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
            };
            *me.last_summary.lock().unwrap() = Some(summary);
            if queued > 0 || dropped > 0 {
                app.log("playlist sync", &format!("queued {queued}, dropped {dropped}"));
            }
        }
        me.syncing.store(false, Ordering::SeqCst);
        app.emit(Event::PlaylistSync);
    }

    /// One playlist's download made the server's; nothing leaves on a short answer.
    fn follow(app: &Arc<App>, detail: &PlaylistDetail, name: &str, group_id: &str, may_fetch: bool) -> (usize, usize) {
        let songs: Vec<Song> = detail.songs().to_vec();
        let centre = &app.downloads_center;
        let missing = songs
            .iter()
            .filter(|s| centre.status(app, &s.id) == Status::None)
            .count();
        if may_fetch {
            DownloadCenter::download(app, &songs, Some((group_id, name)), DownloadQuality::Original);
        } else {
            let here: Vec<Song> = songs
                .iter()
                .filter(|s| centre.status(app, &s.id) != Status::None)
                .cloned()
                .collect();
            DownloadCenter::download(app, &here, Some((group_id, name)), DownloadQuality::Original);
        }
        let is_whole = !songs.is_empty() && detail.song_count.is_none_or(|c| c as usize == songs.len());
        if !is_whole {
            return (if may_fetch { missing } else { 0 }, 0);
        }
        let on_server: HashSet<String> = songs.iter().map(|s| s.id.clone()).collect();
        let stale: HashSet<String> = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .song_ids_downloaded_as(group_id)
            .into_iter()
            .filter(|id| !on_server.contains(id))
            .collect();
        if !stale.is_empty() {
            DownloadCenter::remove_group(app, group_id, Some(&stale));
        }
        (if may_fetch { missing } else { 0 }, stale.len())
    }

    /// A rough projection for the settings screen, from the playlists' own durations and
    /// the rate measured from the files already here.
    pub fn estimated_size(&self, playlists: &[Playlist], bytes_per_second: f64) -> i64 {
        let included = self.included_ids();
        let seconds: i64 = playlists
            .iter()
            .filter(|p| included.contains(&p.id))
            .map(|p| p.duration.unwrap_or(0))
            .sum();
        (seconds as f64 * bytes_per_second) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_over_runs_once() {
        let settings = Settings::memory();
        // The old everything-by-default state.
        settings.set(keys::ENABLED, true);
        settings.set(keys::FAVOURITES, true);
        settings.set_strings(keys::EXCLUDED, &["one".to_string()]);
        let sync = PlaylistSync::new(&settings);
        assert!(!sync.is_enabled());
        assert!(!sync.includes_favourites());
        assert!(settings.strings(keys::EXCLUDED).is_none());
        assert!(settings.bool_or(keys::OPT_IN, false));
        // Once migrated, the switches are the user's again.
        settings.set(keys::ENABLED, true);
        let again = PlaylistSync::new(&settings);
        assert!(again.is_enabled());
    }

    #[test]
    fn wifi_only_starts_off_and_stays_off_until_asked() {
        let settings = Settings::memory();
        let sync = PlaylistSync::new(&settings);
        assert!(!sync.is_wifi_only());
        // Cleared once; a later "on" is the user's and stays.
        settings.set(keys::WIFI_ONLY, true);
        let again = PlaylistSync::new(&settings);
        assert!(again.is_wifi_only());
    }

    #[test]
    fn included_round_trips() {
        let settings = Settings::memory();
        let sync = PlaylistSync::new(&settings);
        let playlist = Playlist {
            id: "p1".into(),
            name: "Chill".into(),
            comment: None,
            owner: None,
            song_count: Some(3),
            duration: None,
            cover_art: None,
            changed: None,
            readonly: None,
        };
        assert!(!sync.is_included(&playlist));
        sync.set_included_ids(&["p1".to_string(), "p2".to_string()].into_iter().collect());
        // Chosen, but the sync is off: not included until it is.
        assert!(!sync.is_included(&playlist));
        settings.set(keys::ENABLED, true);
        assert!(sync.is_included(&playlist));
        assert_eq!(sync.included_ids().len(), 2);
    }
}
