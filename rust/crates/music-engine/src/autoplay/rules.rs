//! Plexamp's Autoplay rules, apart from the fetching so they are tested.

use super::*;

/// Autoplay is only offered with fewer than this many tracks up next.
pub const MAXIMUM_UP_NEXT: usize = 30;

/// Repeat off, a short enough queue, and not something that keeps itself going: a
/// station or a mix extends on its own and must not be capped by a carousel.
pub fn is_active(repeat: RepeatMode, up_next: usize, self_extending: bool) -> bool {
    repeat == RepeatMode::Off && up_next < MAXIMUM_UP_NEXT && !self_extending
}

fn tail(queue: &PlaybackQueue) -> Vec<&Song> {
    let start = queue.order.len().saturating_sub(2);
    queue.order[start..]
        .iter()
        .filter_map(|i| queue.tracks.get(*i))
        .collect()
}

/// Plexamp's test for "the queue ends with an album": its last two tracks share one.
pub fn ends_with_album(queue: &PlaybackQueue) -> bool {
    let tail = tail(queue);
    tail.len() == 2 && tail[0].album_id.is_some() && tail[1].album_id == tail[0].album_id
}

/// The end of the queue, which the options are worked out for: its last two song ids.
pub fn queue_key(queue: &PlaybackQueue) -> String {
    tail(queue).iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join("-")
}

/// The carousel, in Plexamp's order. After an album there are album-shaped things to
/// go to next -- the next album or the previous one, whichever Album Direction says;
/// otherwise only the mixes.
pub fn choices(ended_with_album: bool, direction: AutoplayChoice) -> Vec<AutoplayChoice> {
    use AutoplayChoice::*;
    let neighbour = if direction == PreviousAlbum {
        PreviousAlbum
    } else {
        NextAlbum
    };
    if ended_with_album {
        vec![
            Silence,
            neighbour,
            SimilarAlbum,
            ArtistMix,
            ArtistRadio,
            TrackRadio,
            PlaylistRadio,
            SimilarArtists,
            Decade,
            LibraryRadio,
        ]
    } else {
        vec![Silence, PlaylistRadio, SimilarArtists, TrackRadio, Decade, LibraryRadio]
    }
}

/// Plexamp's defaults: the album in the chosen direction after an album, similar
/// artists otherwise.
pub fn default_choice(ended_with_album: bool, direction: AutoplayChoice) -> AutoplayChoice {
    if !ended_with_album {
        AutoplayChoice::SimilarArtists
    } else if direction == AutoplayChoice::PreviousAlbum {
        AutoplayChoice::PreviousAlbum
    } else {
        AutoplayChoice::NextAlbum
    }
}

/// The remembered choice if it is on offer, else the first that is not silence, so a
/// choice that cannot be made here (no next album) does not quietly turn into stopping.
/// Playlist Radio, not on offer for a queue of a song or two, falls back to Track Radio.
pub fn selection(preferred: AutoplayChoice, available: &[AutoplayChoice]) -> Option<AutoplayChoice> {
    if available.contains(&preferred) {
        return Some(preferred);
    }
    if preferred == AutoplayChoice::PlaylistRadio && available.contains(&AutoplayChoice::TrackRadio) {
        return Some(AutoplayChoice::TrackRadio);
    }
    available.iter().copied().find(|c| *c != AutoplayChoice::Silence)
}

/// What an option's songs add: those not already queued and not skipped early lately
/// -- unless it is an album, kept whole -- up to its count. `recent`, what Autoplay
/// added lately, goes last rather than not at all. With `queued_recordings`, a song
/// queued under one library's id is queued, and its copy in the other is not added.
pub fn fresh(
    songs: &[Song],
    queued: &HashSet<String>,
    avoided: &HashSet<String>,
    recent: &HashSet<String>,
    queued_recordings: Option<&HashSet<String>>,
    limit: usize,
) -> Vec<Song> {
    let mut seen = queued.clone();
    let mut seen_recordings = queued_recordings.cloned().unwrap_or_default();
    let mut kept = Vec::new();
    let mut held_back = Vec::new();
    for song in songs {
        if kept.len() >= limit {
            break;
        }
        let identity = song_identity(song);
        if avoided.contains(&identity) {
            continue;
        }
        if !seen.insert(song.id.clone()) {
            continue;
        }
        if queued_recordings.is_some() && !seen_recordings.insert(identity.clone()) {
            continue;
        }
        if recent.contains(&identity) {
            held_back.push(song.clone());
        } else {
            kept.push(song.clone());
        }
    }
    let room = limit.saturating_sub(kept.len());
    kept.extend(held_back.into_iter().take(room));
    kept
}

/// What to try, in order, when the queue runs out: the selection, then every other
/// choice on offer, then Library Radio, which always has something. Silence, chosen,
/// is the one way to stop, and is honoured.
pub fn attempts(selected: Option<AutoplayChoice>, available: &[AutoplayChoice]) -> Vec<AutoplayChoice> {
    if selected == Some(AutoplayChoice::Silence) {
        return Vec::new();
    }
    let mut order = Vec::new();
    for choice in selected
        .into_iter()
        .chain(available.iter().copied())
        .chain([AutoplayChoice::LibraryRadio])
    {
        if choice != AutoplayChoice::Silence && !order.contains(&choice) {
            order.push(choice);
        }
    }
    order
}

/// The album after (or before) `album_id` in an artist's discography, oldest first by
/// year then name. None at either end.
pub fn neighbour(album_id: &str, albums: &[Album], direction: AutoplayChoice) -> Option<Album> {
    let mut ordered: Vec<&Album> = albums.iter().collect();
    ordered.sort_by(|a, b| {
        (a.year.unwrap_or(0), a.name.to_lowercase()).cmp(&(b.year.unwrap_or(0), b.name.to_lowercase()))
    });
    let index = ordered.iter().position(|a| a.id == album_id)?;
    let target = if direction == AutoplayChoice::PreviousAlbum {
        index.checked_sub(1)?
    } else {
        index + 1
    };
    ordered.get(target).map(|a| (*a).clone())
}

/// 1994 -> 1990.
pub fn decade_start(year: i64) -> i64 {
    year - year.rem_euclid(10)
}
