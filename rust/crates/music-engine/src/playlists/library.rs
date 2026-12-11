//! The chosen library's playlists (App/Core/PlaylistStore.swift's `shown` and `cut`).

use super::*;
use crate::library_filter::LibraryFilter;

impl PlaylistStore {
    /// The chosen library's playlists: the ones holding one of its songs, and empty ones
    /// (`LibraryFilter::holds_playlist_of`). Every one while every library is chosen.
    pub fn shown(&self) -> Vec<Playlist> {
        let playlists = self.playlists();
        match &*self.held.lock().unwrap() {
            None => playlists,
            Some(held) => playlists.into_iter().filter(|p| held.contains(&p.id)).collect(),
        }
    }

    /// Another library chosen, its albums not in yet: none of the playlists until `cut`.
    pub fn await_library(&self, app: &App) {
        use std::sync::atomic::Ordering::SeqCst;
        self.cut_generation.fetch_add(1, SeqCst);
        *self.held.lock().unwrap() = Some(HashSet::new());
        self.held_as_of.lock().unwrap().clear();
        self.awaiting_library.store(true, SeqCst);
        app.emit(Event::Playlists);
    }

    /// Works out the chosen library's playlists from each playlist's songs, read as a
    /// playlist page reads them. `afresh` for another library: nothing of the last one's
    /// shows meanwhile. A later call wins over one still under way; false when one did.
    pub async fn cut(&self, app: &Arc<App>, filter: Option<Arc<LibraryFilter>>, afresh: bool) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let generation = self.cut_generation.fetch_add(1, SeqCst) + 1;
        self.awaiting_library.store(false, SeqCst);
        let Some(filter) = filter else {
            *self.held.lock().unwrap() = None;
            app.emit(Event::Playlists);
            return true;
        };
        if afresh {
            *self.held.lock().unwrap() = Some(HashSet::new());
            self.held_as_of.lock().unwrap().clear();
            app.emit(Event::Playlists);
        }
        let mut kept = HashSet::new();
        for playlist in self.playlists() {
            let known = self.held_as_of.lock().unwrap().get(&playlist.id).cloned();
            if let Some((changed, songs, holds)) = known
                && changed == playlist.changed
                && songs == playlist.song_count
            {
                if holds {
                    kept.insert(playlist.id);
                }
                continue;
            }
            let (detail, _) = app.playlist(&playlist.id).await;
            if self.cut_generation.load(SeqCst) != generation {
                return false;
            }
            let Some(songs) = detail.map(|d| d.entry.unwrap_or_default()) else {
                continue;
            };
            let holds = filter.holds_playlist_of(&songs);
            self.held_as_of.lock().unwrap().insert(
                playlist.id.clone(),
                (playlist.changed.clone(), playlist.song_count, holds),
            );
            if holds {
                kept.insert(playlist.id);
            }
        }
        *self.held.lock().unwrap() = Some(kept);
        app.emit(Event::Playlists);
        true
    }
}
