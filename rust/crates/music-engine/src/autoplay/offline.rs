use super::*;

/// What Autoplay puts on when there is no server to ask: songs on this device, nearest the
/// last song first -- its artist, then its genre, then anything -- each group shuffled, one
/// copy of a recording, none already queued. Songs put on lately go last rather than out.
pub fn offline_picks(
    here: &[Song],
    last: Option<&Song>,
    queued: &HashSet<String>,
    recent: &HashSet<String>,
    limit: usize,
    rng: &mut impl Rng,
) -> Vec<Song> {
    let mut seen = HashSet::new();
    let candidates: Vec<&Song> = here
        .iter()
        .filter(|s| !queued.contains(&s.id) && seen.insert(song_identity(s)))
        .collect();
    let last_genre = last.and_then(music_core::genre::song_main_genre);
    let rank = |song: &Song| -> usize {
        // By recording, as the memory keeps it (Swift compared song ids with recordings
        // here, so nothing was ever held back offline).
        let late = if recent.contains(&song_identity(song)) { 3 } else { 0 };
        let Some(last) = last else { return late + 2 };
        if song.artist.is_some() && song.artist == last.artist {
            return late;
        }
        if let Some(genre) = music_core::genre::song_main_genre(song)
            && Some(&genre) == last_genre.as_ref()
        {
            return late + 1;
        }
        late + 2
    };
    let mut grouped: HashMap<usize, Vec<Song>> = HashMap::new();
    for song in candidates {
        grouped.entry(rank(song)).or_default().push(song.clone());
    }
    let mut tiers: Vec<usize> = grouped.keys().copied().collect();
    tiers.sort();
    let mut picked = Vec::new();
    for tier in tiers {
        let mut group = grouped.remove(&tier).unwrap_or_default();
        group.shuffle(rng);
        picked.extend(group);
        if picked.len() >= limit {
            break;
        }
    }
    picked.truncate(limit);
    picked
}
