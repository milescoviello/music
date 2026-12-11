//! Plexamp's Show Similar Tracks and the player's Related tab: Sonically Similar from the
//! sonic analysis, Related from Navidrome's agents, and Outside Your Comfort Zone. Only the
//! lists that have anything, in that order; never the song itself nor its copy in the other
//! library. (Swift: `SimilarKind`, `AppState.similarLists`.)

use music_core::models::Song;

use crate::app::App;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimilarKind {
    Sonic,
    Related,
    ComfortZone,
}

impl SimilarKind {
    pub const ALL: [SimilarKind; 3] = [SimilarKind::Sonic, SimilarKind::Related, SimilarKind::ComfortZone];

    pub fn raw(self) -> &'static str {
        match self {
            SimilarKind::Sonic => "Sonically Similar",
            SimilarKind::Related => "Related",
            SimilarKind::ComfortZone => "Outside Your Comfort Zone",
        }
    }

    pub fn heading(self) -> &'static str {
        match self {
            SimilarKind::Sonic => "Sonically Similar Tracks",
            SimilarKind::Related => "Related Tracks",
            SimilarKind::ComfortZone => "Outside Your Comfort Zone",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            SimilarKind::Sonic => "Similar",
            SimilarKind::Related => "Related",
            SimilarKind::ComfortZone => "Outside",
        }
    }

    pub fn footer(self, song: &Song) -> String {
        match self {
            SimilarKind::Sonic => {
                "Tracks that sound most like this one, from the sonic analysis of your library.".into()
            }
            SimilarKind::Related => format!(
                "Tracks by artists your server considers similar to {}.",
                song.artist.as_deref().unwrap_or("this one")
            ),
            SimilarKind::ComfortZone => {
                "Related in sound but not close, by other artists — the ones you haven't played first.".into()
            }
        }
    }
}

pub async fn lists(app: &App, song: &Song, limit: usize) -> Vec<(SimilarKind, Vec<Song>)> {
    let client = app.tasks_client();
    let (sonic, distant, related) = tokio::join!(
        app.sonic.similar_songs(app, song, limit as i64, false, None),
        app.sonic.distant_songs(app, song, limit as i64),
        client.similar_songs(&song.id, limit as i64)
    );
    // From the library chosen: none of the three answers keeps to one.
    let scope = app.library_scope();
    let (sonic, related, distant) = tokio::join!(
        crate::station_service::keeping(app, sonic.unwrap_or_default(), &scope),
        crate::station_service::keeping(app, related.unwrap_or_default(), &scope),
        crate::station_service::keeping(app, distant.unwrap_or_default(), &scope)
    );
    let found = |kind: SimilarKind| match kind {
        SimilarKind::Sonic => sonic.clone(),
        SimilarKind::Related => related.clone(),
        SimilarKind::ComfortZone => distant.clone(),
    };
    SimilarKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let songs: Vec<Song> = found(kind)
                .into_iter()
                .filter(|s| !crate::models::is_same_recording(s, song))
                .collect();
            (!songs.is_empty()).then_some((kind, songs))
        })
        .collect()
}
