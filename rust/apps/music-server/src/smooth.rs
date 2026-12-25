use crate::index::Index;
use crate::python_random::PythonRandom;
use crate::store::Features;

const WINDOW: usize = 40;
const SURE_BEATS: f64 = 1.5;
/// Off a pair the apps can beat-match, which is most of what makes a change seamless.
const MATCHABLE_BONUS: f64 = 0.5;
const TEMPO: f64 = 1.0;
const KEY: f64 = 0.6;
const LOUDNESS: f64 = 0.5;
const SOUND: f64 = 1.2;

#[derive(Debug, Clone)]
pub struct Song {
    pub id: String,
    pub features: Features,
    pub artist: Option<String>,
}

fn same_tempo() -> f64 {
    1.08f64.log2()
}

fn pitch(key: &str) -> Option<i64> {
    Some(match key {
        "C" => 0,
        "C#" | "Db" => 1,
        "D" => 2,
        "D#" | "Eb" => 3,
        "E" => 4,
        "F" => 5,
        "F#" | "Gb" => 6,
        "G" => 7,
        "G#" | "Ab" => 8,
        "A" => 9,
        "A#" | "Bb" => 10,
        "B" => 11,
        _ => return None,
    })
}

fn camelot(features: &Features) -> Option<(i64, char)> {
    let pitch = pitch(features.key.as_deref()?)?;
    match features.scale.as_deref()? {
        "major" => Some(((pitch * 7 % 12 + 7) % 12 + 1, 'B')),
        "minor" => Some((((pitch + 3) % 12 * 7 % 12 + 7) % 12 + 1, 'A')),
        _ => None,
    }
}

fn key_steps(a: &Features, b: &Features) -> Option<i64> {
    let (first, second) = (camelot(a)?, camelot(b)?);
    let around = (first.0 - second.0).abs();
    Some(around.min(12 - around) + i64::from(first.1 != second.1))
}

fn tempo_gap(a: &Features, b: &Features) -> Option<f64> {
    let (a, b) = (a.bpm.filter(|bpm| *bpm > 0.0)?, b.bpm.filter(|bpm| *bpm > 0.0)?);
    let gap = (b / a).log2().abs() % 1.0;
    Some(gap.min(1.0 - gap))
}

fn cost(a: &Song, b: &Song, recent: &[Option<&str>], closeness: Option<f32>) -> f64 {
    let (from, to) = (&a.features, &b.features);
    let mut total = 0.0;

    let gap = tempo_gap(from, to);
    total += TEMPO
        * match gap {
            None => 0.6,
            Some(gap) if gap <= same_tempo() => 0.0,
            Some(gap) => ((gap - same_tempo()) / 0.2).min(1.0),
        };
    let sure = |features: &Features| features.confidence.unwrap_or(0.0) >= SURE_BEATS;
    if gap.is_some_and(|gap| gap <= same_tempo()) && sure(from) && sure(to) {
        total -= MATCHABLE_BONUS;
    }

    total += KEY
        * match key_steps(from, to) {
            None => 0.5,
            Some(0) => 0.0,
            Some(1) => 0.25,
            Some(2) => 0.6,
            Some(_) => 1.0,
        };

    total += LOUDNESS
        * match (from.loudness, to.loudness) {
            (Some(a), Some(b)) if a > -40.0 && b > -40.0 => ((a - b).abs() / 8.0).min(1.0),
            _ => 0.5,
        };

    total += SOUND
        * match closeness {
            Some(closeness) => ((1.0 - closeness as f64) / 0.4).min(1.5),
            None => 0.75,
        };

    if let Some(artist) = b.artist.as_deref().filter(|artist| !artist.is_empty()) {
        if recent.last() == Some(&Some(artist)) {
            total += 3.0;
        } else if recent.contains(&Some(artist)) {
            total += 0.7;
        }
    }
    total
}

pub fn order(
    songs: Vec<Song>,
    unknown: Vec<String>,
    start: Option<&str>,
    index: &Index,
    mut rng: PythonRandom,
) -> Vec<String> {
    let mut pool = songs;
    rng.shuffle(&mut pool);
    if let Some(first) = start.and_then(|start| pool.iter().position(|song| song.id == start)) {
        pool[..=first].rotate_right(1);
    }
    let mut ordered: Vec<Song> = Vec::with_capacity(pool.len());
    if !pool.is_empty() {
        ordered.push(pool.remove(0));
    }
    while let (Some(previous), false) = (ordered.last(), pool.is_empty()) {
        let recent: Vec<Option<&str>> = ordered
            .iter()
            .skip(ordered.len().saturating_sub(3))
            .map(|song| song.artist.as_deref())
            .collect();
        let mut best = (0, f64::INFINITY);
        for (at, song) in pool.iter().take(WINDOW).enumerate() {
            let closeness = index.closeness(&previous.id, &song.id);
            // A little noise, so the same list does not come out the same way twice.
            let rough = cost(previous, song, &recent, closeness) + rng.uniform(0.0, 0.15);
            if rough < best.1 {
                best = (at, rough);
            }
        }
        ordered.push(pool.remove(best.0));
    }

    let mut result: Vec<String> = ordered.into_iter().map(|song| song.id).collect();
    for id in unknown {
        let at = rng.between(usize::from(!result.is_empty()), result.len());
        result.insert(at, id);
    }
    if let Some(at) = start.and_then(|start| result.iter().position(|id| id == start)) {
        result[..=at].rotate_right(1);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, bpm: f64, key: &str, artist: &str) -> Song {
        Song {
            id: id.into(),
            features: Features {
                bpm: Some(bpm),
                key: Some(key.into()),
                scale: Some("major".into()),
                loudness: Some(-10.0),
                confidence: Some(3.0),
            },
            artist: Some(artist.into()),
        }
    }

    #[test]
    fn keys_are_placed_on_the_wheel() {
        let on = |key: &str, scale: &str| {
            camelot(&Features {
                key: Some(key.into()),
                scale: Some(scale.into()),
                ..Default::default()
            })
        };
        assert_eq!(on("C", "major"), Some((8, 'B')));
        assert_eq!(on("A", "minor"), Some((8, 'A')));
        assert_eq!(on("Eb", "major"), on("D#", "major"));
        assert_eq!(on("H", "major"), None);
    }

    #[test]
    fn half_and_double_the_tempo_count_as_the_same() {
        let gap =
            |a: f64, b: f64| tempo_gap(&song("a", a, "C", "x").features, &song("b", b, "C", "x").features).unwrap();
        assert!(gap(70.0, 140.0) < 1e-9 && gap(140.0, 70.0) < 1e-9);
        assert!(gap(100.0, 105.0) < same_tempo() && gap(100.0, 120.0) > same_tempo());
    }

    #[test]
    fn a_change_the_ear_would_notice_costs_more() {
        let from = song("a", 120.0, "C", "x");
        let close = cost(&from, &song("b", 122.0, "G", "y"), &[Some("x")], None);
        let far = cost(&from, &song("c", 95.0, "F#", "y"), &[Some("x")], None);
        let same_artist = cost(&from, &song("d", 122.0, "G", "x"), &[Some("x")], None);
        assert!(close < far && close < same_artist);
    }

    #[test]
    fn every_song_comes_once_with_the_start_first() {
        let songs: Vec<Song> = (0..80)
            .map(|i| song(&format!("s{i}"), 80.0 + i as f64, "C", &format!("artist {}", i % 9)))
            .collect();
        let unknown: Vec<String> = (0..5).map(|i| format!("u{i}")).collect();
        let index = Index::default();
        let once = |start: Option<&str>| order(songs.clone(), unknown.clone(), start, &index, PythonRandom::seeded(3));
        let mut all = once(Some("s40"));
        assert_eq!(all[0], "s40");
        assert_eq!(all, once(Some("s40")));
        assert_eq!(once(Some("u2"))[0], "u2");
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 85);
        assert!(order(Vec::new(), vec!["only".into()], None, &index, PythonRandom::seeded(1)) == ["only"]);
    }
}
