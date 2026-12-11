//! The one-tap starts: the launcher's right-click menu and `music --action=NAME` on the
//! desktop (Siri and Shortcuts on the phone stay Swift's). Here once, so both say and do
//! the same. (Swift: `QuickPlay`, `SongAction`, `QuickCommand` and `AppState.run`.)

use std::sync::Arc;
use std::time::Duration;

use music_core::facets::LibraryFacets;
use music_core::models::Song;

use crate::app::App;
use crate::stations::Station;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickPlay {
    HeavyRotation,
    MadeForYou,
    MostPlayed,
    ShuffleLibrary,
    Favourites,
    Resume,
}

impl QuickPlay {
    pub const ALL: [QuickPlay; 6] = [
        QuickPlay::HeavyRotation,
        QuickPlay::MadeForYou,
        QuickPlay::MostPlayed,
        QuickPlay::ShuffleLibrary,
        QuickPlay::Favourites,
        QuickPlay::Resume,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            QuickPlay::HeavyRotation => "play-heavy-rotation",
            QuickPlay::MadeForYou => "play-made-for-you",
            QuickPlay::MostPlayed => "shuffle-most-played",
            QuickPlay::ShuffleLibrary => "shuffle-library",
            QuickPlay::Favourites => "play-favourites",
            QuickPlay::Resume => "resume",
        }
    }

    pub fn from_raw(raw: &str) -> Option<QuickPlay> {
        Self::ALL.into_iter().find(|q| q.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            QuickPlay::HeavyRotation => "Play Heavy Rotation",
            QuickPlay::MadeForYou => "Play Made for You",
            QuickPlay::MostPlayed => "Shuffle Most Played",
            QuickPlay::ShuffleLibrary => "Shuffle Library",
            QuickPlay::Favourites => "Play Favourites",
            QuickPlay::Resume => "Resume",
        }
    }
}

/// What can be done to the song playing, from the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongAction {
    Love,
    Radio,
    AddToPlaylist,
}

impl SongAction {
    fn raw(self) -> &'static str {
        match self {
            SongAction::Love => "love",
            SongAction::Radio => "radio",
            SongAction::AddToPlaylist => "add-to-playlist",
        }
    }

    fn from_raw(raw: &str) -> Option<SongAction> {
        [SongAction::Love, SongAction::Radio, SongAction::AddToPlaylist]
            .into_iter()
            .find(|a| a.raw() == raw)
    }
}

/// A start with something to say: which mix, which playlist. What a second launch of the
/// desktop app hands the one already running, as one string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickCommand {
    Play(QuickPlay, i64),
    Playlist {
        name: String,
        shuffled: bool,
    },
    Artist {
        name: String,
        shuffled: bool,
    },
    Album {
        name: String,
        shuffled: bool,
    },
    /// `playlist`: the name of the one to add to, for `AddToPlaylist`.
    Song(SongAction, Option<String>),
}

const SEPARATOR: char = '\u{1F}';

impl QuickCommand {
    pub fn encoded(&self) -> String {
        let s = SEPARATOR;
        match self {
            QuickCommand::Play(what, mix) => format!("play{s}{}{s}{mix}", what.raw()),
            QuickCommand::Playlist { name, shuffled } => {
                format!("playlist{s}{}{s}{name}", *shuffled as u8)
            }
            QuickCommand::Artist { name, shuffled } => {
                format!("artist{s}{}{s}{name}", *shuffled as u8)
            }
            QuickCommand::Album { name, shuffled } => {
                format!("album{s}{}{s}{name}", *shuffled as u8)
            }
            QuickCommand::Song(action, playlist) => {
                format!("song{s}{}{s}{}", action.raw(), playlist.clone().unwrap_or_default())
            }
        }
    }

    pub fn decode(text: &str) -> Option<QuickCommand> {
        let parts: Vec<&str> = text.splitn(3, SEPARATOR).collect();
        if parts.len() != 3 {
            return None;
        }
        Some(match parts[0] {
            "play" => QuickCommand::Play(QuickPlay::from_raw(parts[1])?, parts[2].parse().unwrap_or(1)),
            "playlist" => QuickCommand::Playlist {
                name: parts[2].into(),
                shuffled: parts[1] == "1",
            },
            "artist" => QuickCommand::Artist {
                name: parts[2].into(),
                shuffled: parts[1] == "1",
            },
            "album" => QuickCommand::Album {
                name: parts[2].into(),
                shuffled: parts[1] == "1",
            },
            "song" => QuickCommand::Song(
                SongAction::from_raw(parts[1])?,
                Some(parts[2].to_string()).filter(|p| !p.is_empty()),
            ),
            _ => return None,
        })
    }

    pub fn title(&self) -> String {
        match self {
            QuickCommand::Play(what, _) => what.title().into(),
            QuickCommand::Playlist { name, .. } => format!("Play Playlist {name}"),
            QuickCommand::Artist { name, .. } => format!("Play Artist {name}"),
            QuickCommand::Album { name, .. } => format!("Play Album {name}"),
            QuickCommand::Song(SongAction::Love, _) => "Love This Song".into(),
            QuickCommand::Song(SongAction::Radio, _) => "Start a Radio from This Song".into(),
            QuickCommand::Song(SongAction::AddToPlaylist, name) => format!(
                "Add This Song to {}",
                name.clone().unwrap_or_else(|| "a Playlist".into())
            ),
        }
    }
}

fn play(app: &Arc<App>, songs: Vec<Song>, source: &str, shuffled: bool, station: Option<Station>) {
    let source = source.to_string();
    app.engine_send(move |e| e.playback.play_songs(songs, 0, &source, shuffled, 0.0, station));
}

async fn mixes_ready(app: &Arc<App>) -> Vec<crate::daily_mixes::Mix> {
    if app.mixes.mixes().is_empty() {
        crate::daily_mixes::DailyMixes::load(app, app.scope.mix_scope());
    }
    for _ in 0..240 {
        if !app.mixes.is_building() && !app.mixes.mixes().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    app.mixes.mixes()
}

/// Starts it, and returns what to say. `mix` counts from 1, for Made for You.
pub async fn quick_play(app: &Arc<App>, what: QuickPlay, mix: i64) -> String {
    let client = app.tasks_client();
    match what {
        QuickPlay::HeavyRotation => {
            let all = mixes_ready(app).await;
            let Some(mix) = all.iter().find(|m| m.id == "heavy").or(all.first()).cloned() else {
                return "Today's mixes aren't ready. Is the server reachable?".into();
            };
            play(app, mix.songs, &mix.title, false, None);
            format!("Playing {}.", mix.title)
        }
        QuickPlay::MadeForYou => {
            let all = mixes_ready(app).await;
            if all.is_empty() {
                return "Today's mixes aren't ready. Is the server reachable?".into();
            }
            let index = (mix.max(1) as usize).min(all.len()) - 1;
            let chosen = all[index].clone();
            play(app, chosen.songs, &chosen.title, false, None);
            if mix as usize > all.len() {
                format!(
                    "There are {} mixes today, so here's the last: {}.",
                    all.len(),
                    chosen.title
                )
            } else {
                format!("Playing {}.", chosen.title)
            }
        }
        QuickPlay::MostPlayed => {
            // The downloaded ones, so it plays with no network at all.
            let songs: Vec<Song> = {
                let mut store = app.downloads.lock().unwrap();
                store
                    .catalog()
                    .entries
                    .values()
                    .filter(|e| e.is_member_of(crate::most_played::GROUP_ID))
                    .map(|e| e.song.clone())
                    .collect()
            };
            if songs.len() < 10 {
                let fallback = Box::pin(quick_play(app, QuickPlay::HeavyRotation, 1)).await;
                return format!("Your most played aren't downloaded yet. {fallback}");
            }
            let count = songs.len();
            play(app, songs, crate::most_played::GROUP_NAME, true, None);
            format!("Shuffling your {count} most played.")
        }
        QuickPlay::ShuffleLibrary => {
            let scope = app.library_scope();
            let songs = client
                .random_songs(100, None, None, None, &scope)
                .await
                .unwrap_or_default();
            if songs.is_empty() {
                return "I couldn't reach your library.".into();
            }
            play(app, songs, "Shuffle", false, None);
            "Shuffling your library.".into()
        }
        QuickPlay::Favourites => {
            let scope = app.library_scope();
            let Ok(starred) = client.starred(&scope).await else {
                return "I couldn't reach your library.".into();
            };
            let songs = starred.song.unwrap_or_default();
            if songs.is_empty() {
                return "You haven't starred anything yet.".into();
            }
            play(app, songs, "Favourites", true, None);
            "Playing your favourites.".into()
        }
        QuickPlay::Resume => {
            let snapshot = app.engine().map(|e| e.snapshot());
            if snapshot.as_ref().is_none_or(|s| s.count == 0) {
                return "There's nothing queued.".into();
            }
            app.engine_send(|e| e.playback.play(true));
            snapshot
                .and_then(|s| s.current)
                .map(|s| format!("Playing {}.", s.title))
                .unwrap_or_else(|| "Playing.".into())
        }
    }
}

pub async fn run(app: &Arc<App>, command: &QuickCommand) -> String {
    let client = app.tasks_client();
    match command {
        QuickCommand::Play(what, mix) => quick_play(app, *what, *mix).await,
        QuickCommand::Playlist { name, shuffled } => {
            app.playlist_store.load(app).await;
            let playlists = app.playlist_store.playlists();
            let Some(target) = LibraryFacets::named(name, &playlists, |p| p.name.clone()) else {
                return format!("I couldn't find a playlist called {name}.");
            };
            let Ok(detail) = client.playlist_detail(&target.id).await else {
                return format!("I couldn't reach your library for {}.", target.name);
            };
            let songs = detail.entry.unwrap_or_default();
            if songs.is_empty() {
                return format!("{} is empty.", target.name);
            }
            play(app, songs, &target.name, *shuffled, None);
            if *shuffled {
                format!("Shuffling {}.", target.name)
            } else {
                format!("Playing {}.", target.name)
            }
        }
        QuickCommand::Artist { name, shuffled } => {
            let found = client
                .search(name)
                .await
                .ok()
                .and_then(|r| r.artist)
                .unwrap_or_default();
            let Some(artist) = LibraryFacets::named(name, &found, |a| a.name.clone()) else {
                return format!("I couldn't find an artist called {name}.");
            };
            let chart = client.top_songs(&artist.name, 50).await.unwrap_or_default();
            let catalogue = client.artist_songs(&artist.id).await.unwrap_or_default();
            // An artist in both libraries: only the library chosen's songs of theirs.
            let scope = app.library_scope();
            let catalogue = crate::station_service::keeping(app, catalogue, &scope).await;
            let chart = crate::station_service::keeping(app, chart, &scope).await;
            let songs = LibraryFacets::popular(&chart, &catalogue);
            if songs.is_empty() {
                return format!("I couldn't reach your library for {}.", artist.name);
            }
            play(app, songs, &artist.name, *shuffled, None);
            if *shuffled {
                format!("Shuffling {}.", artist.name)
            } else {
                format!("Playing {}.", artist.name)
            }
        }
        QuickCommand::Album { name, shuffled } => {
            let mut found = client.search(name).await.ok().and_then(|r| r.album).unwrap_or_default();
            // Of an album held in both folders, the copy played more.
            found.sort_by_cached_key(|album| std::cmp::Reverse(crate::play_counts::album(album)));
            let Some(album) = LibraryFacets::named(name, &found, |a| a.name.clone()) else {
                return format!("I couldn't find an album called {name}.");
            };
            let Ok(detail) = client.album_detail(&album.id).await else {
                return format!("I couldn't reach your library for {}.", album.name);
            };
            let songs = detail.songs();
            if songs.is_empty() {
                return format!("{} is empty.", album.name);
            }
            play(app, songs, &detail.name, *shuffled, None);
            if *shuffled {
                format!("Shuffling {}.", detail.name)
            } else {
                format!("Playing {}.", detail.name)
            }
        }
        QuickCommand::Song(action, playlist) => {
            let Some(song) = app.engine().and_then(|e| e.snapshot().current) else {
                return "Nothing is playing.".into();
            };
            match action {
                SongAction::Love => {
                    if app.user_state.song_starred(&song) {
                        return format!("You already love {}.", song.title);
                    }
                    crate::user_state::UserStateStore::toggle_song(app, &song);
                    format!("Loved {}.", song.title)
                }
                SongAction::Radio => {
                    let title = format!("{} Radio", song.title);
                    let scope = app.library_scope();
                    let songs = crate::station_service::mix(app, &song, &scope, 50).await;
                    if songs.is_empty() {
                        return format!("I couldn't make a radio from {}.", song.title);
                    }
                    play(
                        app,
                        songs,
                        &title,
                        false,
                        Some(Station::radio(vec![song.id.clone()], &title)),
                    );
                    format!("Starting {title}.")
                }
                SongAction::AddToPlaylist => {
                    let Some(name) = playlist else {
                        return "Which playlist?".into();
                    };
                    app.playlist_store.load(app).await;
                    let playlists = app.playlist_store.playlists();
                    let Some(target) = LibraryFacets::named(name, &playlists, |p| p.name.clone()) else {
                        return format!("I couldn't find a playlist called {name}.");
                    };
                    app.playlist_store
                        .add(app, std::slice::from_ref(&song), std::slice::from_ref(&target))
                        .await;
                    format!("Added {} to {}.", song.title, target.name)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_round_trips_as_a_second_launch_sends_it() {
        for command in [
            QuickCommand::Play(QuickPlay::MadeForYou, 3),
            QuickCommand::Playlist {
                name: "Road Trip".into(),
                shuffled: true,
            },
            QuickCommand::Artist {
                name: "Test Artist".into(),
                shuffled: false,
            },
            QuickCommand::Album {
                name: "Album: With Colons".into(),
                shuffled: true,
            },
            QuickCommand::Song(SongAction::AddToPlaylist, Some("Mix A".into())),
            QuickCommand::Song(SongAction::Love, None),
        ] {
            assert_eq!(
                QuickCommand::decode(&command.encoded()),
                Some(command.clone()),
                "{command:?}"
            );
        }
        assert_eq!(
            QuickCommand::decode("play\u{1F}play-heavy-rotation\u{1F}1"),
            Some(QuickCommand::Play(QuickPlay::HeavyRotation, 1))
        );
        assert_eq!(QuickCommand::decode("nonsense"), None);
        assert_eq!(QuickPlay::from_raw("resume"), Some(QuickPlay::Resume));
        assert_eq!(
            QuickCommand::Song(SongAction::AddToPlaylist, None).title(),
            "Add This Song to a Playlist"
        );
    }
}
