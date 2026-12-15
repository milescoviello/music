//! Key and chords, from the chroma folded at the track's own tuning.
//!
//! The key is the Krumhansl-Kessler profile, of the 24 major and minor keys, that best
//! correlates with the track's chroma. Chords are major and minor triads matched against
//! the chroma of each beat (or each half second without beats), smoothed by a Viterbi
//! pass that charges for every change, so a passing note does not make a chord.

use crate::document::{Chord, Key};

pub const NAMES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// What a change of chord costs against how well the chords fit, per beat.
const CHANGE_COST: f64 = 0.15;
/// Below this fit to every triad, no chord is heard.
const NO_CHORD: f64 = 0.55;
/// A span this much quieter than the track's typical one is heard as no chord at all.
const QUIET: f64 = 0.1;

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        num += (x - ma) * (y - mb);
        da += (x - ma).powi(2);
        db += (y - mb).powi(2);
    }
    if da <= 0.0 || db <= 0.0 {
        0.0
    } else {
        num / (da * db).sqrt()
    }
}

pub fn key(chroma: &[f64; 12]) -> Option<Key> {
    if chroma.iter().sum::<f64>() <= 0.0 {
        return None;
    }
    let mut best = (f64::MIN, 0usize, "major");
    for tonic in 0..12 {
        for (profile, scale) in [(&MAJOR, "major"), (&MINOR, "minor")] {
            let rotated: Vec<f64> = (0..12).map(|i| profile[(i + 12 - tonic) % 12]).collect();
            let r = pearson(chroma, &rotated);
            if r > best.0 {
                best = (r, tonic, scale);
            }
        }
    }
    Some(Key {
        tonic: NAMES[best.1].to_string(),
        scale: best.2.to_string(),
        strength: best.0.clamp(0.0, 1.0),
    })
}

fn triads() -> Vec<(String, [f64; 12])> {
    let mut out = Vec::with_capacity(24);
    for root in 0..12 {
        for (suffix, third) in [("", 4), ("m", 3)] {
            let mut template = [0.0f64; 12];
            for interval in [0, third, 7] {
                template[(root + interval) % 12] = 1.0;
            }
            out.push((format!("{}{suffix}", NAMES[root]), template));
        }
    }
    out
}

fn cosine(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let (na, nb) = (
        a.iter().map(|x| x * x).sum::<f64>().sqrt(),
        b.iter().map(|x| x * x).sum::<f64>().sqrt(),
    );
    if na <= 0.0 || nb <= 0.0 { 0.0 } else { dot / (na * nb) }
}

/// One chord per span (`spans[i]` = start and end seconds, `chroma[i]` its chroma),
/// smoothed, with neighbours of the same chord joined.
pub fn chords(spans: &[(f32, f32)], chroma: &[[f64; 12]]) -> Vec<Chord> {
    let states = triads();
    let n_states = states.len() + 1;
    let totals: Vec<f64> = chroma.iter().map(|c| c.iter().sum()).collect();
    let mut sorted = totals.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let typical = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let fit = |i: usize, s: usize| -> f64 {
        if s == states.len() {
            if totals[i] < QUIET * typical { 1.0 } else { NO_CHORD }
        } else {
            cosine(&chroma[i], &states[s].1)
        }
    };
    let n = spans.len().min(chroma.len());
    if n == 0 {
        return Vec::new();
    }
    let mut score: Vec<f64> = (0..n_states).map(|s| fit(0, s)).collect();
    let mut back = vec![vec![0usize; n_states]; n];
    for i in 1..n {
        let best_previous = (0..n_states)
            .max_by(|a, b| score[*a].total_cmp(&score[*b]))
            .unwrap_or(0);
        let mut next = vec![0.0f64; n_states];
        for s in 0..n_states {
            let stay = score[s];
            let switch = score[best_previous] - CHANGE_COST;
            let (from, value) = if stay >= switch {
                (s, stay)
            } else {
                (best_previous, switch)
            };
            back[i][s] = from;
            next[s] = value + fit(i, s);
        }
        score = next;
    }
    let mut path = vec![0usize; n];
    path[n - 1] = (0..n_states)
        .max_by(|a, b| score[*a].total_cmp(&score[*b]))
        .unwrap_or(0);
    for i in (1..n).rev() {
        path[i - 1] = back[i][path[i]];
    }
    let label = |s: usize| {
        if s == states.len() {
            "N".to_string()
        } else {
            states[s].0.clone()
        }
    };
    let mut out: Vec<Chord> = Vec::new();
    for i in 0..n {
        let name = label(path[i]);
        match out.last_mut() {
            Some(last) if last.label == name => last.end = spans[i].1,
            _ => out.push(Chord {
                start: spans[i].0,
                end: spans[i].1,
                label: name,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord_chroma(notes: &[usize]) -> [f64; 12] {
        let mut c = [0.05f64; 12];
        for n in notes {
            c[*n] = 1.0;
        }
        c
    }

    #[test]
    fn a_c_major_scale_weighted_like_music_is_in_c_major_and_its_relative_minor_is_not() {
        // Tonic, fifth and third weighted most, the other scale notes less.
        let mut c = [0.0f64; 12];
        for (note, weight) in [(0, 5.0), (2, 2.0), (4, 3.5), (5, 2.5), (7, 4.5), (9, 2.0), (11, 1.5)] {
            c[note] = weight;
        }
        let found = key(&c).unwrap();
        assert_eq!((found.tonic.as_str(), found.scale.as_str()), ("C", "major"));
        let mut a_minor = [0.0f64; 12];
        for (note, weight) in [(9, 5.0), (0, 3.5), (4, 4.5), (2, 2.0), (5, 2.0), (7, 2.0), (11, 2.0)] {
            a_minor[note] = weight;
        }
        let found = key(&a_minor).unwrap();
        assert_eq!((found.tonic.as_str(), found.scale.as_str()), ("A", "minor"));
    }

    #[test]
    fn a_progression_is_read_back_and_a_passing_note_does_not_make_a_chord() {
        // C, Am, F, G, two beats each, then a beat of near silence.
        let progression = [vec![0, 4, 7], vec![9, 0, 4], vec![5, 9, 0], vec![7, 11, 2]];
        let mut chroma: Vec<[f64; 12]> = Vec::new();
        for notes in &progression {
            chroma.push(chord_chroma(notes));
            chroma.push(chord_chroma(notes));
        }
        // A beat of C with a passing D on top stays C.
        chroma.insert(1, chord_chroma(&[0, 4, 7, 2]));
        chroma.push([0.01; 12]);
        let spans: Vec<(f32, f32)> = (0..chroma.len())
            .map(|i| (i as f32 * 0.5, (i + 1) as f32 * 0.5))
            .collect();
        let labels: Vec<String> = chords(&spans, &chroma).into_iter().map(|c| c.label).collect();
        assert_eq!(labels, vec!["C", "Am", "F", "G", "N"]);
    }
}
