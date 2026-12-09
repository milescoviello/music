//! Loves and ratings as the user set them, ahead of the server's copy: a heart tapped shows
//! at once everywhere, and is sent (or kept in the outbox until it can be). A song's other
//! copies, the same recording in the other library, follow. (Swift: `UserStateStore`.)

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use music_core::models::{Album, Artist, Song};
use music_core::outbox::Kind;
use music_core::subsonic::{StarKind, SubsonicClient};

use crate::app::{App, Event};
use crate::models::is_same_recording;

#[derive(Default)]
pub struct UserStateStore {
    star_overrides: Mutex<HashMap<String, bool>>,
    rating_overrides: Mutex<HashMap<String, i64>>,
    /// Loves the server has taken: Favourites loads again.
    pub stars_delivered: std::sync::atomic::AtomicU64,
}

fn api(app: &App) -> SubsonicClient {
    let client = app.client.read().unwrap();
    client.clone_for_tasks()
}

impl UserStateStore {
    pub fn reset(&self) {
        self.star_overrides.lock().unwrap().clear();
        self.rating_overrides.lock().unwrap().clear();
    }

    pub fn adopt_starred(&self, ids: &[String]) {
        let mut o = self.star_overrides.lock().unwrap();
        for id in ids {
            o.insert(id.clone(), true);
        }
    }

    pub fn is_starred_id(&self, id: &str, server: bool) -> bool {
        self.star_overrides.lock().unwrap().get(id).copied().unwrap_or(server)
    }

    pub fn song_starred(&self, song: &Song) -> bool {
        self.is_starred_id(&song.id, song.is_favorite())
    }

    pub fn album_starred(&self, album: &Album) -> bool {
        self.is_starred_id(&album.id, album.is_favorite())
    }

    pub fn artist_starred(&self, artist: &Artist) -> bool {
        self.is_starred_id(&artist.id, artist.starred.is_some())
    }

    pub fn rating_of(&self, id: &str, server: Option<i64>) -> i64 {
        self.rating_overrides
            .lock()
            .unwrap()
            .get(id)
            .copied()
            .or(server)
            .unwrap_or(0)
    }

    pub fn song_rating(&self, song: &Song) -> i64 {
        self.rating_of(&song.id, song.user_rating)
    }

    pub fn toggle_star_id(app: &Arc<App>, id: &str, kind: StarKind, currently: bool) {
        let wanted = !currently;
        app.user_state
            .star_overrides
            .lock()
            .unwrap()
            .insert(id.to_string(), wanted);
        app.emit(Event::UserState);
        let (app, id) = (app.clone(), id.to_string());
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            let client = api(&app);
            let result = if wanted {
                client.star(&id, kind).await
            } else {
                client.unstar(&id, kind).await
            };
            match result {
                Ok(()) => {
                    app.user_state
                        .stars_delivered
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    app.outbox.discard(&id, &[Kind::Star, Kind::Unstar]);
                    app.emit(Event::UserState);
                }
                Err(_) => app.outbox.enqueue_star(&id, kind.parameter_name(), wanted),
            }
        });
    }

    /// Loves or unloves a song and its other copies.
    pub fn toggle_song(app: &Arc<App>, song: &Song) {
        let wanted = !app.user_state.song_starred(song);
        Self::toggle_star_id(app, &song.id, StarKind::Song, !wanted);
        let (app, song) = (app.clone(), song.clone());
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            for copy in other_copies(&api(&app), &song).await {
                if app.user_state.song_starred(&copy) != wanted {
                    Self::toggle_star_id(&app, &copy.id, StarKind::Song, !wanted);
                }
            }
        });
    }

    pub fn toggle_album(app: &Arc<App>, album: &Album) {
        let now = app.user_state.album_starred(album);
        Self::toggle_star_id(app, &album.id, StarKind::Album, now);
    }

    pub fn toggle_artist(app: &Arc<App>, artist: &Artist) {
        let now = app.user_state.artist_starred(artist);
        Self::toggle_star_id(app, &artist.id, StarKind::Artist, now);
    }

    /// The rating, or none when it is the one already set; the other copies follow.
    pub fn set_song_rating(app: &Arc<App>, song: &Song, rating: i64, current: i64) {
        let wanted = if rating == current { 0 } else { rating };
        Self::set_rating_id(app, &song.id, rating, current);
        let (app, song) = (app.clone(), song.clone());
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            for copy in other_copies(&api(&app), &song).await {
                if app.user_state.song_rating(&copy) != wanted {
                    Self::set_rating_id(&app, &copy.id, wanted, -1);
                }
            }
        });
    }

    pub fn set_rating_id(app: &Arc<App>, id: &str, rating: i64, current: i64) {
        let wanted = if rating == current { 0 } else { rating };
        app.user_state
            .rating_overrides
            .lock()
            .unwrap()
            .insert(id.to_string(), wanted);
        app.emit(Event::UserState);
        let (app, id) = (app.clone(), id.to_string());
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            match api(&app).set_rating(&id, wanted).await {
                Ok(()) => app.outbox.discard(&id, &[Kind::Rating]),
                Err(_) => app.outbox.enqueue_rating(&id, wanted),
            }
        });
    }
}

/// The same recording elsewhere in the library (the other folder's copy).
pub async fn other_copies(client: &SubsonicClient, song: &Song) -> Vec<Song> {
    let Ok(found) = client
        .search_in(&song.title, 0, 0, 50, &music_core::cache::LibraryScope::All)
        .await
    else {
        return Vec::new();
    };
    found
        .song
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.id != song.id && is_same_recording(s, song))
        .collect()
}
