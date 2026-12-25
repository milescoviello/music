use std::collections::HashMap;

use serde::Serialize;

use crate::index::Hit;
use crate::numbers::rounded;
use crate::store::Features;

const MAJOR: [&str; 12] = ["B", "F#", "C#", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E"];
const MINOR: [&str; 12] = ["Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#"];
const TEMPO_WEIGHT: f64 = 0.04;
const KEY_WEIGHT: f64 = 0.04;
const TEMPO_SLACK: f64 = 0.04;

#[derive(Debug, PartialEq, Serialize)]
pub struct Alike {
    pub id: String,
    pub distance: f64,
    pub why: Vec<&'static str>,
}

fn camelot(features: &Features) -> Option<(usize, char)> {
    let (wheel, letter) = if features.scale.as_deref() == Some("minor") {
        (&MINOR, 'A')
    } else {
        (&MAJOR, 'B')
    };
    let tonic = features.key.as_deref()?;
    Some((wheel.iter().position(|key| *key == tonic)? + 1, letter))
}

fn keys_mix(a: &Features, b: &Features) -> Option<&'static str> {
    let (a, b) = (camelot(a)?, camelot(b)?);
    if a == b {
        return Some("the same key");
    }
    if a.1 == b.1 && matches!((a.0 + 12 - b.0) % 12, 1 | 11) {
        return Some("a neighbouring key");
    }
    (a.0 == b.0).then_some("the relative key")
}

fn tempo_match(a: &Features, b: &Features) -> Option<&'static str> {
    let (a, b) = (a.bpm.filter(|bpm| *bpm > 0.0)?, b.bpm.filter(|bpm| *bpm > 0.0)?);
    [
        (1.0, "the same tempo"),
        (2.0, "half the tempo"),
        (0.5, "double the tempo"),
    ]
    .into_iter()
    .find(|(factor, _)| (b * factor / a).ln().abs() <= TEMPO_SLACK)
    .map(|(_, words)| words)
}

pub fn ordered(track: &Features, near: Vec<Hit>, features: &HashMap<String, Features>, limit: usize) -> Vec<Alike> {
    let mut scored: Vec<(f64, Alike)> = near
        .into_iter()
        .map(|hit| {
            let mut why = vec!["a similar sound"];
            let mut score = hit.distance;
            if let Some(theirs) = features.get(&hit.id) {
                if let Some(tempo) = tempo_match(track, theirs) {
                    why.push(tempo);
                    score -= TEMPO_WEIGHT;
                }
                if let Some(mix) = keys_mix(track, theirs) {
                    why.push(mix);
                    score -= KEY_WEIGHT;
                }
            }
            let distance = rounded(hit.distance, 5);
            (
                score,
                Alike {
                    id: hit.id,
                    distance,
                    why,
                },
            )
        })
        .collect();
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    scored.into_iter().take(limit).map(|(_, alike)| alike).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features(bpm: f64, key: &str, scale: &str) -> Features {
        Features {
            bpm: Some(bpm),
            key: Some(key.into()),
            scale: Some(scale.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_matching_tempo_and_key_move_a_track_up_and_say_why() {
        let near = |id: &str, distance: f64| Hit {
            id: id.into(),
            distance,
        };
        let known = HashMap::from([
            ("far".to_string(), features(87.0, "F#", "major")),
            ("fits".to_string(), features(60.5, "A", "minor")),
        ]);
        let found = ordered(
            &features(120.0, "C", "major"),
            vec![near("far", 0.10), near("fits", 0.15), near("unknown", 0.12)],
            &known,
            2,
        );
        assert_eq!(found[0].id, "fits");
        assert_eq!(found[0].why, ["a similar sound", "half the tempo", "the relative key"]);
        assert_eq!((found[1].id.as_str(), found[1].why.len()), ("far", 1));
    }

    #[test]
    fn keys_a_step_apart_are_neighbours_round_the_wheel() {
        let mix = |a: &str, b: &str| keys_mix(&features(1.0, a, "major"), &features(1.0, b, "major"));
        assert_eq!(mix("B", "E"), Some("a neighbouring key"));
        assert_eq!(mix("C", "G"), Some("a neighbouring key"));
        assert_eq!(mix("C", "C"), Some("the same key"));
        assert_eq!(mix("C", "D"), None);
    }
}
