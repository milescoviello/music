//! Home's two discovery shelves: New Releases — new releases by the artists actually
//! played, that the library does not have, from the sonic service's radar, one tap to get
//! one lossless from Soulseek — and Shows Near You, concerts coming up by the artists
//! played most. Each loads at most every ten minutes: the service's answer changes once
//! a day. (Swift: `ReleaseRadar`, `NearbyShows`.)

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use music_core::sonic::{RadarItem, Show};

use crate::app::App;
use crate::library_filter::LibraryFilter;

const THROTTLE_SECS: u64 = 600;
/// The service is working out a newer answer; asked again in a minute and a half.
const REFRESH_SECS: u64 = 90;
/// Which releases were asked for already, by id, so a card says so — UserDefaults'
/// `radar.requested` string array, kept the same way.
const REQUESTED_KEY: &str = "radar.requested";

pub struct ReleaseRadar {
    items: Mutex<Vec<RadarItem>>,
    refreshing: Mutex<bool>,
    requested: Mutex<HashSet<String>>,
    last_load: Mutex<Option<Instant>>,
}

impl ReleaseRadar {
    pub fn new(settings: &music_core::settings::Settings) -> Self {
        let stored: Vec<String> = settings.json(REQUESTED_KEY).unwrap_or_default();
        ReleaseRadar {
            items: Mutex::new(Vec::new()),
            refreshing: Mutex::new(false),
            requested: Mutex::new(stored.into_iter().collect()),
            last_load: Mutex::new(None),
        }
    }

    pub fn items(&self) -> Vec<RadarItem> {
        self.items.lock().unwrap().clone()
    }

    /// The releases by artists the chosen library holds; every one with no library chosen.
    pub fn shown(&self, filter: Option<&LibraryFilter>) -> Vec<RadarItem> {
        let mut items = self.items();
        if let Some(filter) = filter {
            items.retain(|item| filter.holds_artist(None, &item.artist));
        }
        items
    }

    pub fn is_refreshing(&self) -> bool {
        *self.refreshing.lock().unwrap()
    }

    pub fn is_requested(&self, id: &str) -> bool {
        self.requested.lock().unwrap().contains(id)
    }

    /// Remembers a release as asked for, so its card says so. (Swift:
    /// `ReleaseRadar.request`, the part that is not the grab service's.)
    pub fn note_requested(&self, app: &App, id: &str) {
        let mut requested = self.requested.lock().unwrap();
        if requested.insert(id.to_string()) {
            let mut kept: Vec<String> = requested.iter().cloned().collect();
            kept.sort();
            app.settings.set_json(REQUESTED_KEY, &kept);
            drop(requested);
            app.emit(crate::app::Event::Discovery);
        }
    }

    /// At most every ten minutes. Nothing when the service cannot be reached or is too
    /// old to know; the throttle lifts so the next visit asks again. While the service
    /// is working out a newer answer, asks again in a minute and a half.
    pub fn load(self: &Arc<Self>, app: &Arc<App>) {
        if self
            .last_load
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed().as_secs() < THROTTLE_SECS)
        {
            return;
        }
        *self.last_load.lock().unwrap() = Some(Instant::now());
        let me = self.clone();
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        let retry_runtime = runtime.clone();
        runtime.spawn(async move {
            match me.fetch(&app).await {
                Some(radar) => {
                    *me.items.lock().unwrap() = radar.items;
                    *me.refreshing.lock().unwrap() = radar.refreshing;
                    app.emit(crate::app::Event::Discovery);
                    if radar.refreshing {
                        let retry = me.clone();
                        let again = app.clone();
                        retry_runtime.spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(REFRESH_SECS)).await;
                            *retry.last_load.lock().unwrap() = None;
                            retry.load(&again);
                        });
                    }
                }
                None => *me.last_load.lock().unwrap() = None,
            }
        });
    }

    async fn fetch(&self, app: &Arc<App>) -> Option<music_core::sonic::Radar> {
        app.sonic.radar(app).await
    }

    /// What tapping a release says, on both apps. (Swift: `ReleaseRadar.offer`.)
    pub fn offer(item: &RadarItem, can_request: bool) -> String {
        if item.upcoming {
            return format!("{}. It can be got once it is out.", Self::detail(item));
        }
        if !can_request {
            return format!("{}. Getting music is not reachable right now.", Self::detail(item));
        }
        format!(
            "{}. A lossless copy from Soulseek, into the library music was last got for.",
            Self::detail(item)
        )
    }

    /// Asks for one, lossless, into the library music was last got for. True when the
    /// ask went; the release is then remembered so its card says so. Through
    /// `GrabService`, so the test copy stays read-only. (Swift: `ReleaseRadar.request`.)
    pub async fn request(&self, app: &Arc<App>, item: &RadarItem) -> bool {
        app.grab.refresh_availability(app, false).await;
        if !app.grab.is_available() {
            return false;
        }
        let ask = music_core::grab::GrabAsk {
            kind: music_core::grab::Kind::Album,
            artist: item.artist.clone(),
            title: item.title.clone(),
            library: app.grab.last_library(app),
            choose: false,
            album: None,
            album_id: None,
            album_too: false,
            year: item.date.get(..4).map(String::from),
            tracks: None,
            length: None,
            replace: None,
            video_id: None,
        };
        let sent = app.grab.ask(app, &ask).await.is_ok();
        if sent {
            self.note_requested(app, &item.id);
        }
        app.log(
            "radar",
            &format!(
                "{} “{}” by {}",
                if sent { "requested" } else { "could not request" },
                item.title,
                item.artist
            ),
        );
        sent
    }

    /// "Single · Oct 10", or "EP · Coming Dec 1".
    pub fn detail(item: &RadarItem) -> String {
        let Ok(date) = NaiveDate::parse_from_str(&item.date, "%Y-%m-%d") else {
            return item.kind.clone();
        };
        let shown = if date.year() == chrono::Local::now().year() {
            date.format("%b %-d").to_string()
        } else {
            date.format("%b %-d %Y").to_string()
        };
        format!(
            "{} · {}{}",
            item.kind,
            if item.upcoming { "Coming " } else { "" },
            shown
        )
    }
}

pub struct Shows {
    items: Mutex<Vec<Show>>,
    last_load: Mutex<Option<Instant>>,
}

impl Default for Shows {
    fn default() -> Self {
        Self::new()
    }
}

impl Shows {
    pub fn new() -> Self {
        Shows {
            items: Mutex::new(Vec::new()),
            last_load: Mutex::new(None),
        }
    }

    pub fn items(&self) -> Vec<Show> {
        self.items.lock().unwrap().clone()
    }

    /// The shows by artists the chosen library holds; every one with no library chosen.
    pub fn shown(&self, filter: Option<&LibraryFilter>) -> Vec<Show> {
        let mut items = self.items();
        if let Some(filter) = filter {
            items.retain(|show| filter.holds_artist(None, &show.artist));
        }
        items
    }

    /// At most every ten minutes. Empty when the service has no Ticketmaster key (a nil
    /// answer) or cannot be reached; the throttle lifts on an error so the next visit
    /// asks again.
    pub fn load(self: &Arc<Self>, app: &Arc<App>) {
        if self
            .last_load
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed().as_secs() < THROTTLE_SECS)
        {
            return;
        }
        *self.last_load.lock().unwrap() = Some(Instant::now());
        let me = self.clone();
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            match me.fetch(&app).await {
                Ok(items) => {
                    *me.items.lock().unwrap() = items.unwrap_or_default();
                    app.emit(crate::app::Event::Discovery);
                }
                Err(_) => *me.last_load.lock().unwrap() = None,
            }
        });
    }

    async fn fetch(&self, app: &Arc<App>) -> Result<Option<Vec<Show>>, music_core::sonic::SonicError> {
        app.sonic.shows(app).await
    }

    /// "Sat, Dec 5 · 8:00 PM", in the venue's own time, as the ticket says it.
    /// (Swift: `NearbyShows.when`.)
    pub fn when(show: &Show) -> String {
        let parsed = match &show.time {
            Some(time) => NaiveDateTime::parse_from_str(&format!("{} {time}", show.date), "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|at| (at, true)),
            None => NaiveDate::parse_from_str(&show.date, "%Y-%m-%d")
                .ok()
                .map(|day| (day.and_hms_opt(0, 0, 0).unwrap(), false)),
        };
        let Some((at, with_time)) = parsed else {
            return show.date.clone();
        };
        if with_time {
            at.format("%a, %b %-d · %-I:%M %p").to_string()
        } else {
            at.format("%a, %b %-d").to_string()
        }
    }

    /// "Venue, City", either part left out when empty. (Swift: `NearbyShows.place`.)
    pub fn place(show: &Show) -> String {
        [show.venue.as_str(), show.city.as_str()]
            .iter()
            .filter(|part| !part.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: &str, date: &str, upcoming: bool) -> RadarItem {
        RadarItem {
            id: "r".into(),
            artist: "A".into(),
            title: "T".into(),
            kind: kind.into(),
            date: date.into(),
            upcoming,
            cover: None,
            cover_path: None,
        }
    }

    #[test]
    fn a_release_says_what_and_when() {
        let this_year = chrono::Local::now().year();
        let dated = |month: u32, day: u32| {
            NaiveDate::from_ymd_opt(this_year, month, day)
                .unwrap()
                .format("%Y-%m-%d")
                .to_string()
        };
        assert_eq!(
            ReleaseRadar::detail(&item("Single", &dated(10, 10), false)),
            "Single · Oct 10"
        );
        assert_eq!(
            ReleaseRadar::detail(&item("EP", &dated(12, 1), true)),
            "EP · Coming Dec 1"
        );
        // A year away keeps its year; an unreadable date falls back to the type.
        let away = format!("{}-03-05", this_year + 1);
        assert_eq!(
            ReleaseRadar::detail(&item("Album", &away, false)),
            format!("Album · Mar 5 {}", this_year + 1)
        );
        assert_eq!(ReleaseRadar::detail(&item("Single", "soon", false)), "Single");
        assert_eq!(
            ReleaseRadar::offer(&item("Single", &dated(10, 10), true), true),
            "Single · Coming Oct 10. It can be got once it is out."
        );
        assert_eq!(
            ReleaseRadar::offer(&item("Single", &dated(10, 10), false), false),
            "Single · Oct 10. Getting music is not reachable right now."
        );
        assert_eq!(
            ReleaseRadar::offer(&item("Single", &dated(10, 10), false), true),
            "Single · Oct 10. A lossless copy from Soulseek, into the library music was last got for."
        );
    }

    #[test]
    fn a_show_says_when_and_where() {
        let with_time = Show {
            id: "s".into(),
            artist: "A".into(),
            name: "N".into(),
            date: "2026-12-05".into(),
            time: Some("20:00:00".into()),
            venue: "V".into(),
            city: "C".into(),
            url: "u".into(),
            image: None,
        };
        assert_eq!(Shows::when(&with_time), "Sat, Dec 5 · 8:00 PM");
        let mut without = with_time.clone();
        without.time = None;
        assert_eq!(Shows::when(&without), "Sat, Dec 5");
        let mut unreadable = with_time.clone();
        unreadable.date = "sometime".into();
        assert_eq!(Shows::when(&unreadable), "sometime");
        assert_eq!(Shows::place(&with_time), "V, C");
        let mut half = with_time.clone();
        half.city = String::new();
        assert_eq!(Shows::place(&half), "V");
        let mut none = with_time;
        none.venue = String::new();
        none.city = String::new();
        assert_eq!(Shows::place(&none), "");
    }

    #[test]
    fn releases_and_shows_keep_to_the_chosen_library() {
        let filter = LibraryFilter::new(&[music_core::models::Album {
            id: "al1".into(),
            name: "Salt Year".into(),
            artist: Some("Glass Harbor".into()),
            ..Default::default()
        }]);
        let radar = ReleaseRadar::new(&music_core::settings::Settings::memory());
        *radar.items.lock().unwrap() = vec![
            RadarItem {
                artist: "Glass Harbor".into(),
                ..item("Album", "2026-12-01", false)
            },
            RadarItem {
                artist: "Test Artist".into(),
                ..item("Single", "2026-12-02", false)
            },
        ];
        let artists: Vec<String> = radar.shown(Some(&filter)).into_iter().map(|i| i.artist).collect();
        assert_eq!(artists, vec!["Glass Harbor".to_string()]);
        assert_eq!(radar.shown(None).len(), 2);

        let shows = Shows::new();
        let show = |artist: &str| Show {
            id: artist.into(),
            artist: artist.into(),
            name: "A Show".into(),
            date: "2026-12-20".into(),
            time: None,
            venue: "A Venue".into(),
            city: "A City".into(),
            url: "https://example.invalid/".into(),
            image: None,
        };
        *shows.items.lock().unwrap() = vec![show("Test Artist"), show("Glass Harbor")];
        let artists: Vec<String> = shows.shown(Some(&filter)).into_iter().map(|s| s.artist).collect();
        assert_eq!(artists, vec!["Glass Harbor".to_string()]);
    }
}
