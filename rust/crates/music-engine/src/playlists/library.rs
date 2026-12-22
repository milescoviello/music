use super::*;
use crate::library_filter::LibraryFilter;

impl PlaylistStore {
    pub fn shown(&self) -> Vec<Playlist> {
        let playlists = self.playlists();
        match &*self.held.lock().unwrap() {
            None => playlists,
            Some(held) => playlists.into_iter().filter(|p| held.contains(&p.id)).collect(),
        }
    }

    pub fn await_library(&self, app: &App) {
        use std::sync::atomic::Ordering::SeqCst;
        self.cut_generation.fetch_add(1, SeqCst);
        *self.held.lock().unwrap() = Some(HashSet::new());
        self.awaiting_library.store(true, SeqCst);
        app.emit(Event::Playlists);
    }

    fn known(&self, app: &App, playlist: &Playlist, library: &str) -> Option<bool> {
        let mut holding = self.holding.lock().unwrap();
        holding
            .get_or_insert_with(|| PlaylistHolding::saved(&app.settings))
            .holds(playlist, library)
    }

    fn remember(&self, app: &App, holds: bool, playlist: &Playlist, library: &str) {
        let mut holding = self.holding.lock().unwrap();
        let holding = holding.get_or_insert_with(|| PlaylistHolding::saved(&app.settings));
        holding.record(holds, playlist, library);
        holding.save(&app.settings);
    }

    pub async fn cut(&self, app: &Arc<App>, filter: Option<Arc<LibraryFilter>>, afresh: bool) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let generation = self.cut_generation.fetch_add(1, SeqCst) + 1;
        self.awaiting_library.store(false, SeqCst);
        let Some(filter) = filter else {
            *self.held.lock().unwrap() = None;
            app.emit(Event::Playlists);
            return true;
        };
        let library = filter.fingerprint();
        if afresh {
            let known: HashSet<String> = self
                .playlists()
                .into_iter()
                .filter(|p| self.known(app, p, &library) == Some(true))
                .map(|p| p.id)
                .collect();
            *self.held.lock().unwrap() = Some(known);
            app.emit(Event::Playlists);
        }
        let mut kept = HashSet::new();
        for playlist in self.playlists() {
            if let Some(holds) = self.known(app, &playlist, &library) {
                if holds {
                    kept.insert(playlist.id);
                }
                continue;
            }
            let (detail, _) = app.playlist(&playlist.id).await;
            if let Some(songs) = detail.map(|d| d.entry.unwrap_or_default()) {
                self.remember(app, filter.holds_playlist_of(&songs), &playlist, &library);
            }
            if self.cut_generation.load(SeqCst) != generation {
                return false;
            }
            if self.known(app, &playlist, &library) == Some(true) {
                kept.insert(playlist.id);
            }
        }
        *self.held.lock().unwrap() = Some(kept);
        app.emit(Event::Playlists);
        true
    }
}
