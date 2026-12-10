//! Every page the app can show. (Swift: `Pages`.)

use gtk4 as gtk;

use crate::env::{Destination, Env};
use crate::page::{self, Page, PageOptions};
use crate::sidebar::Section;

pub mod album;
pub mod artist;
pub mod devices;
pub mod downloads;
pub mod home;
pub mod library;
pub mod mixes;
pub mod opinions;
pub mod playlist;
pub mod rank;
pub mod recap;
pub mod requests;
pub mod search;
pub mod settings;
pub mod setup;
pub mod stats;
pub mod video;
pub mod your_ratings;

/// A section's first page.
pub fn root(section: Section, env: &Env) -> Page {
    use stats::ChartKind;
    match section {
        Section::Search => search::make(env),
        Section::Home => home::make(env),
        Section::Downloads => downloads::make(env),
        Section::Settings => settings::root(env),
        Section::Artists => library::artist_list(env),
        Section::Albums => library::album_list(env, "alphabeticalByName", None, None),
        Section::Compilations => library::facet_page(env, "compilations"),
        Section::Soundtracks => library::facet_page(env, "soundtracks"),
        Section::Tracks => library::tracks_page(env),
        Section::Favourites => library::favorites(env),
        Section::Playlists => library::playlist_list(env),
        Section::Genres => library::genre_list(env),
        Section::Moods => library::facet_page(env, "moods"),
        Section::Labels => library::facet_page(env, "labels"),
        Section::Live => library::facet_page(env, "live"),
        Section::Singles => library::facet_page(env, "singles"),
        Section::Stations => mixes::stations_page(env),
        Section::Folders => library::folder_page(env, None),
        Section::TopTracks => stats::charts_page(env, ChartKind::Tracks),
        Section::TopAlbums => stats::charts_page(env, ChartKind::Albums),
        Section::TopArtists => stats::charts_page(env, ChartKind::Artists),
        Section::Stats => stats::stats_page(env),
        Section::Ratings => your_ratings::page(env),
        Section::Rank => rank::compare_page(env, opinions::RankScope::from_raw("all")),
    }
}

/// A page opened from another.
pub fn make(destination: &Destination, env: &Env) -> Page {
    match destination {
        Destination::Album {
            id,
            name,
            artist,
            cover_art,
        } => {
            return album::make(
                env,
                album::AlbumRef {
                    id: id.clone(),
                    name: name.clone(),
                    artist: artist.clone(),
                    cover_art: cover_art.clone(),
                },
            );
        }
        Destination::Artist { id, name, cover_art } => {
            return artist::make(
                env,
                artist::ArtistRef {
                    id: id.clone(),
                    name: name.clone(),
                    cover_art: cover_art.clone(),
                },
            );
        }
        Destination::Playlist { id, name, cover_art } => {
            return playlist::make(
                env,
                playlist::PlaylistRef {
                    id: id.clone(),
                    name: name.clone(),
                    cover_art: cover_art.clone(),
                },
            );
        }
        Destination::YourRatings => return your_ratings::page(env),
        Destination::Rank(scope) => {
            return rank::compare_page(env, opinions::RankScope::from_raw(scope));
        }
        Destination::Listening(subject) => return stats::listening_page(env, (**subject).clone()),
        Destination::ListeningDay(at) => {
            return stats::day_page(
                env,
                chrono::DateTime::from_timestamp(*at, 0)
                    .map(|d| d.date_naive())
                    .unwrap_or_default(),
            );
        }
        Destination::Recap(year) => return recap::make(env, *year as i32),
        Destination::Downloads => return downloads::make(env),
        Destination::DownloadFolder(id) => return downloads::folder_page(env, id),
        Destination::StreamingSettings => return settings::streaming(env),
        Destination::AudioSettings => return settings::playback(env),
        Destination::SonicSettings => return settings::sonic(env),
        Destination::OfflineSettings => return settings::offline(env),
        Destination::ExperienceSettings => return settings::experience(env),
        Destination::Diagnostics => return settings::diagnostics(env),
        Destination::Equalizer => return settings::equalizer(env),
        Destination::RemoteControl => return devices::remote_control(env),
        Destination::ServerApi => return devices::server_api(env),
        Destination::Requests => return requests::requests_page(env),
        Destination::GrabRequest(id) => return requests::request_page(env, id),
        Destination::Soulseek => return requests::soulseek_page(env),
        Destination::Albums(sort) => return library::album_list(env, sort, None, None),
        Destination::Decade(start) => {
            return library::album_list(env, "newest", None, Some(*start));
        }
        Destination::Genre(name) => return library::genre_page(env, name),
        Destination::Favorites => return library::favorites(env),
        Destination::Folder(folder) => return library::folder_page(env, folder.clone()),
        Destination::AlbumCollection { title, albums } => {
            return library::album_collection(env, title, albums);
        }
        Destination::DailyMixes => return mixes::list_page(env),
        Destination::DailyMix(id) => return mixes::mix_page(env, id),
        Destination::Stations => return mixes::stations_page(env),
        Destination::SonicAdventure(song) => return mixes::adventure_page(env, song),
        _ => {}
    }
    let title = match destination {
        Destination::Album { name, .. } | Destination::Artist { name, .. } | Destination::Playlist { name, .. } => {
            name.clone()
        }
        other => format!("{other:?}"),
    };
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page::make(&title, &content, PageOptions::default())
}
