//! Music asked for from the app (`GrabService` in `App/Core`): sent, watched until it is
//! in the library or has failed, and picked a copy for when that was wanted.
//!
//! Watched closely -- every few seconds -- while the Requests screen or a copy picker is
//! open; while anything is still under way, every half minute at first and less often the
//! longer nothing changes (`GrabWatchPace`); not at all otherwise, and never while the
//! window is hidden, where nothing shows what a look finds.
//!
//! A test copy never writes: asking, choosing, retrying and cancelling are refused here,
//! as Swift's switch widened to every write (AGENTS.md: a test copy never writes).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::grab::{GrabAsk, GrabRequest, GrabState, GrabWatchPace, Library, SlskdMonitor};
use music_core::models::test_copy;
use music_core::sonic::{SonicError, SonicErrorKind};

use crate::app::{App, Event};

/// The library chosen last in the Add sheet, which it starts on next time.
const LIBRARY_KEY: &str = "grab.lastLibrary";

/// What a test copy answers instead of writing: every request write goes through here
/// (AGENTS.md: a test copy never writes), as Swift's switch widened to all of them.
fn write_gate() -> Result<(), SonicError> {
    if test_copy::is_on() {
        Err(SonicError {
            kind: SonicErrorKind::Refused("A test copy doesn't write to the server.".into()),
        })
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct Inner {
    is_available: bool,
    requests: Vec<GrabRequest>,
    /// What has just landed, for a moment's notice on screen.
    landed: Option<GrabRequest>,
    monitor: Option<SlskdMonitor>,
    /// The last look at it failed: the request service or sonic didn't answer.
    monitor_failed: bool,
    pace: GrabWatchPace,
    /// Requests already known to be over, so a landing is noticed once.
    over: HashSet<String>,
    last_check: Option<Instant>,
    close_watchers: u32,
    monitor_watchers: u32,
    /// On screen (the window shown): the only time anything is watched.
    in_front: bool,
}

/// Everything the screens read at once.
#[derive(Clone)]
pub struct GrabView {
    pub is_available: bool,
    pub requests: Vec<GrabRequest>,
    pub landed: Option<GrabRequest>,
    pub monitor: Option<SlskdMonitor>,
    pub monitor_failed: bool,
    /// Asked for and not finished: under way, or waiting for a copy to be picked.
    pub open_count: usize,
}

#[derive(Default)]
pub struct GrabService {
    inner: Mutex<Inner>,
    /// A watch loop or a monitor loop is running; the generations keep one that ended
    /// from clearing the one that replaced it.
    watching: AtomicBool,
    watch_generation: AtomicU64,
    monitoring: AtomicBool,
    monitor_generation: AtomicU64,
}

/// Sleeps `seconds`, ending early (false) once the window goes to the back -- a look in
/// the background would wake the radio for nothing.
async fn paced_sleep(service: &GrabService, seconds: f64) -> bool {
    let mut left = seconds;
    while left > 0.0 && service.in_front() {
        let step = left.min(1.0);
        tokio::time::sleep(Duration::from_secs_f64(step)).await;
        left -= step;
    }
    service.in_front()
}

impl GrabService {
    pub fn view(&self) -> GrabView {
        let inner = self.inner.lock().unwrap();
        GrabView {
            is_available: inner.is_available,
            requests: inner.requests.clone(),
            landed: inner.landed.clone(),
            monitor: inner.monitor.clone(),
            monitor_failed: inner.monitor_failed,
            open_count: inner
                .requests
                .iter()
                .filter(|r| r.state.is_active() || r.state == GrabState::Choosing)
                .count(),
        }
    }

    pub fn requests(&self) -> Vec<GrabRequest> {
        self.inner.lock().unwrap().requests.clone()
    }

    pub fn monitor(&self) -> Option<SlskdMonitor> {
        self.inner.lock().unwrap().monitor.clone()
    }

    pub fn monitor_failed(&self) -> bool {
        self.inner.lock().unwrap().monitor_failed
    }

    pub fn is_available(&self) -> bool {
        self.inner.lock().unwrap().is_available
    }

    pub fn landed(&self) -> Option<GrabRequest> {
        self.inner.lock().unwrap().landed.clone()
    }

    pub fn dismiss_landed(&self) {
        self.inner.lock().unwrap().landed = None;
    }

    /// The library chosen last in the Add sheet.
    pub fn last_library(&self, app: &App) -> Library {
        app.settings
            .string(LIBRARY_KEY)
            .and_then(|saved| Library::from_raw(&saved))
            .unwrap_or(Library::Music)
    }

    /// At most once a minute unless forced, on launch and foreground like sonic's status;
    /// a failed check is tried again after ten seconds, as launch can come before the
    /// network.
    pub async fn refresh_availability(&self, app: &Arc<App>, force: bool) {
        {
            let inner = self.inner.lock().unwrap();
            if let Some(last) = inner.last_check {
                let limit = if inner.is_available { 60 } else { 10 };
                if !force && last.elapsed().as_secs() < limit {
                    return;
                }
            }
        }
        self.inner.lock().unwrap().last_check = Some(Instant::now());
        let available = app.sonic.client(app).grab_available().await;
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            if inner.is_available != available {
                inner.is_available = available;
                true
            } else {
                false
            }
        };
        if changed {
            app.emit(Event::Requests);
        }
        if available {
            self.refresh(app).await;
        }
    }

    pub async fn refresh(&self, app: &Arc<App>) {
        let fresh = match app.sonic.client(app).grab_requests().await {
            Ok(fresh) => fresh,
            Err(_) => return,
        };
        let (notes, changed) = self.apply_look(fresh);
        if changed {
            app.emit(Event::Requests);
        }
        for request in &notes {
            self.note(app, request);
        }
        self.keep_watching(app);
    }

    /// Applies one look: the pace, and the landings noticed once. Returns what to note
    /// and whether the list changed (so only a change redraws).
    fn apply_look(&self, fresh: Vec<GrabRequest>) -> (Vec<GrabRequest>, bool) {
        let mut inner = self.inner.lock().unwrap();
        let changed = fresh != inner.requests;
        inner.pace.looked(changed);
        let first_look = inner.requests.is_empty() && inner.over.is_empty();
        let mut notes: Vec<GrabRequest> = Vec::new();
        for request in fresh
            .iter()
            .filter(|r| !r.state.is_active() && r.state != GrabState::Choosing)
        {
            if inner.over.insert(request.id.clone()) && !first_look {
                notes.push(request.clone());
            }
        }
        inner.requests = fresh;
        (notes, changed)
    }

    /// One request with every copy found, for the picker.
    pub async fn details(&self, app: &Arc<App>, id: &str) -> Option<GrabRequest> {
        let found = app.sonic.client(app).grab_request(id).await.ok().flatten();
        if let Some(found) = found.clone() {
            self.replace(&found);
        }
        found
    }

    pub async fn ask(&self, app: &Arc<App>, ask: &GrabAsk) -> Result<GrabRequest, SonicError> {
        write_gate()?;
        let request = app.sonic.client(app).ask(ask).await?;
        {
            let mut inner = self.inner.lock().unwrap();
            if ask.replace.is_none() {
                app.settings.set(LIBRARY_KEY, ask.library.as_str().to_string());
            }
            inner.requests.insert(0, request.clone());
            inner.pace = GrabWatchPace::default();
        }
        let mut line = format!("asked for the {} \"{}\" by {}", kind_of(ask), ask.title, ask.artist);
        if ask.album_too {
            line.push_str(", then its album");
        }
        if ask.replace.is_some() {
            line.push_str(", lossless in place");
        }
        line.push_str(&format!(" into {}", ask.library.label()));
        if ask.choose {
            line.push_str(", to pick the copy");
        }
        app.log("requests", &line);
        app.emit(Event::Requests);
        self.keep_watching(app);
        Ok(request)
    }

    pub async fn choose(
        &self,
        app: &Arc<App>,
        request: &GrabRequest,
        target: &str,
        copy: i64,
    ) -> Result<GrabRequest, SonicError> {
        write_gate()?;
        let fresh = app.sonic.client(app).choose(&request.id, target, copy).await?;
        self.replace(&fresh);
        self.inner.lock().unwrap().pace = GrabWatchPace::default();
        app.emit(Event::Requests);
        self.keep_watching(app);
        Ok(fresh)
    }

    pub async fn retry(&self, app: &Arc<App>, request: &GrabRequest) -> Result<(), SonicError> {
        write_gate()?;
        let fresh = app.sonic.client(app).retry(&request.id).await?;
        self.replace(&fresh);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.over.remove(&request.id);
            inner.pace = GrabWatchPace::default();
        }
        app.emit(Event::Requests);
        self.keep_watching(app);
        Ok(())
    }

    pub async fn cancel(&self, app: &Arc<App>, request: &GrabRequest) -> Result<(), SonicError> {
        write_gate()?;
        let fresh = app.sonic.client(app).cancel(&request.id).await?;
        self.replace(&fresh);
        self.inner.lock().unwrap().over.insert(request.id.clone());
        app.emit(Event::Requests);
        Ok(())
    }

    pub async fn refresh_monitor(&self, app: &Arc<App>) {
        let fresh = app.sonic.client(app).slskd_monitor().await.ok().flatten();
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            let failed = fresh.is_none();
            let mut changed = false;
            if inner.monitor_failed != failed {
                inner.monitor_failed = failed;
                changed = true;
                app.log(
                    "requests",
                    if failed {
                        "the Soulseek monitor got no answer from the request service"
                    } else {
                        "the Soulseek monitor is answering again"
                    },
                );
            }
            // Only a change redraws: the same answer every four seconds would redraw the
            // whole list each time.
            if let Some(fresh) = &fresh
                && inner.monitor.as_ref() != Some(fresh)
            {
                inner.monitor = Some(fresh.clone());
                changed = true;
            }
            changed
        };
        if changed {
            app.emit(Event::Requests);
        }
    }

    /// The Requests screen and the copy picker watch closely while they are open.
    pub fn begin_watching_closely(&self, app: &Arc<App>) {
        self.inner.lock().unwrap().close_watchers += 1;
        self.keep_watching(app);
    }

    pub fn end_watching_closely(&self) {
        self.inner.lock().unwrap().close_watchers = self.inner.lock().unwrap().close_watchers.saturating_sub(1);
    }

    /// The Soulseek monitor and the summary on Requests watch slskd while they are open.
    pub fn begin_monitoring(&self, app: &Arc<App>) {
        self.inner.lock().unwrap().monitor_watchers += 1;
        self.keep_monitoring(app);
    }

    pub fn end_monitoring(&self) {
        self.inner.lock().unwrap().monitor_watchers = self.inner.lock().unwrap().monitor_watchers.saturating_sub(1);
    }

    /// The window hidden or shown. A screen of requests left open stays open in the
    /// background, and its few-second looks went on under a locked screen; now every look
    /// stops there and starts again on return, where a forced refresh looks once at once.
    pub fn set_in_front(&self, app: &Arc<App>, front: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.in_front == front {
                return;
            }
            inner.in_front = front;
        }
        if front {
            self.keep_watching(app);
            self.keep_monitoring(app);
        }
        // Going to the back: the loops see the flag and end themselves.
    }

    fn note(&self, app: &Arc<App>, request: &GrabRequest) {
        // Swift awaits the diagnostics write; here it is a plain record.
        let name = format!(
            "\"{}\" by {}",
            request.title.as_deref().unwrap_or(""),
            request.artist.as_deref().unwrap_or("")
        );
        match request.state {
            GrabState::Done => {
                self.inner.lock().unwrap().landed = Some(request.clone());
                app.log("requests", &format!("{name}: {}", request.detail().to_lowercase()));
                app.emit(Event::Requests);
            }
            GrabState::Failed => {
                app.log("requests", &format!("{name}: {}", request.detail().to_lowercase()));
            }
            _ => {}
        }
    }

    fn replace(&self, request: &GrabRequest) {
        let mut inner = self.inner.lock().unwrap();
        match inner.requests.iter().position(|r| r.id == request.id) {
            Some(index) => inner.requests[index] = request.clone(),
            None => inner.requests.insert(0, request.clone()),
        }
    }

    fn watch_state(&self) -> (bool, bool, bool) {
        let inner = self.inner.lock().unwrap();
        (
            inner.in_front,
            inner.close_watchers > 0,
            inner.requests.iter().any(|r| r.state.is_active()),
        )
    }

    fn pace_wait(&self) -> f64 {
        self.inner.lock().unwrap().pace.wait()
    }

    fn in_front(&self) -> bool {
        self.inner.lock().unwrap().in_front
    }

    fn monitor_ok(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.in_front && inner.monitor_watchers > 0
    }

    fn watch_done(&self, generation: u64) {
        if self.watch_generation.load(Ordering::SeqCst) == generation {
            self.watching.store(false, Ordering::SeqCst);
        }
    }

    fn monitor_done(&self, generation: u64) {
        if self.monitor_generation.load(Ordering::SeqCst) == generation {
            self.monitoring.store(false, Ordering::SeqCst);
        }
    }

    fn keep_watching(&self, app: &Arc<App>) {
        let (front, close, active) = self.watch_state();
        if !front || !(close || active) || self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let generation = self.watch_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            loop {
                let (front, close, active) = app.grab.watch_state();
                if !front || !(close || active) {
                    break;
                }
                let wait = if close { 3.0 } else { app.grab.pace_wait() };
                if !paced_sleep(&app.grab, wait).await {
                    break;
                }
                app.grab.refresh(&app).await;
            }
            app.grab.watch_done(generation);
        });
    }

    fn keep_monitoring(&self, app: &Arc<App>) {
        if !self.monitor_ok() || self.monitoring.swap(true, Ordering::SeqCst) {
            return;
        }
        let generation = self.monitor_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            while app.grab.monitor_ok() {
                app.grab.refresh_monitor(&app).await;
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
            app.grab.monitor_done(generation);
        });
    }
}

fn kind_of(ask: &GrabAsk) -> &'static str {
    match ask.kind {
        music_core::grab::Kind::Song => "song",
        music_core::grab::Kind::Album => "album",
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: &str, state: GrabState) -> GrabRequest {
        GrabRequest {
            id: id.into(),
            created: None,
            library: Library::Music,
            kind: Some("song".into()),
            artist: Some("Test Artist".into()),
            title: Some("Song A".into()),
            choose: false,
            state,
            targets: Vec::new(),
            progress: None,
        }
    }

    #[test]
    fn a_landing_is_noted_once() {
        let service = GrabService::default();
        // Asked for and under way: nothing to note yet.
        let (notes, _) = service.apply_look(vec![request("a", GrabState::Searching)]);
        assert!(notes.is_empty());
        // It lands: noted, once.
        let (notes, _) = service.apply_look(vec![request("a", GrabState::Done)]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, "a");
        // The same answer again: not noted a second time.
        let (notes, _) = service.apply_look(vec![request("a", GrabState::Done)]);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_landing_before_the_first_look_is_never_noted() {
        let service = GrabService::default();
        // The app comes up after the request finished: the first look notes nothing, and
        // the request is known over from then on.
        let (notes, _) = service.apply_look(vec![request("a", GrabState::Done)]);
        assert!(notes.is_empty());
        let (notes, _) = service.apply_look(vec![request("a", GrabState::Done)]);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_new_request_goes_first_and_a_known_one_is_replaced() {
        let service = GrabService::default();
        service.replace(&request("a", GrabState::Downloading));
        assert_eq!(service.view().requests.len(), 1);
        service.replace(&request("a", GrabState::Done));
        let view = service.view();
        assert_eq!(view.requests[0].state, GrabState::Done);
        service.replace(&request("b", GrabState::Failed));
        let view = service.view();
        assert_eq!(view.requests[0].id, "b");
        assert_eq!(view.requests.len(), 2);
    }

    #[test]
    fn open_counts_under_way_and_choosing() {
        let service = GrabService::default();
        service.replace(&request("a", GrabState::Downloading));
        service.replace(&request("b", GrabState::Choosing));
        service.replace(&request("c", GrabState::Done));
        service.replace(&request("d", GrabState::Failed));
        assert_eq!(service.view().open_count, 2);
    }

    #[test]
    fn a_test_copy_does_not_write() {
        assert!(write_gate().is_ok());
        unsafe { std::env::set_var("MUSIC_TEST_COPY", "1") };
        let error = write_gate().unwrap_err();
        assert_eq!(error.to_string(), "A test copy doesn't write to the server.");
        unsafe { std::env::remove_var("MUSIC_TEST_COPY") };
        assert!(write_gate().is_ok());
    }
}
