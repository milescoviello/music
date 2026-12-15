//! Where the voice is, from the network's own hearing: per three-second patch, how much
//! more its vocal tags ("female vocalists", "male vocalists", "female vocalist") say than
//! its "instrumental" tag. Estimated, three seconds at a time.

use crate::document::{Span, Vocals};
use crate::model::OUTPUTS;

const VOICE_TAGS: [usize; 3] = [5, 13, 31];
const INSTRUMENTAL_TAG: usize = 23;
/// Below this share of the track with a voice, it is called instrumental.
const INSTRUMENTAL_SHARE: f32 = 0.2;

pub fn vocals(predictions: &[[f32; OUTPUTS]], patch_seconds: f32) -> Option<Vocals> {
    if predictions.is_empty() {
        return None;
    }
    let voiced: Vec<bool> = predictions
        .iter()
        .map(|p| {
            let voice = VOICE_TAGS.iter().map(|t| p[*t]).fold(0.0f32, f32::max);
            voice > p[INSTRUMENTAL_TAG]
        })
        .collect();
    let mut spans: Vec<Span> = Vec::new();
    for (i, v) in voiced.iter().enumerate() {
        if !v {
            continue;
        }
        let (start, end) = (i as f32 * patch_seconds, (i + 1) as f32 * patch_seconds);
        match spans.last_mut() {
            Some(last) if (last.end - start).abs() < 1e-3 => last.end = end,
            _ => spans.push(Span { start, end }),
        }
    }
    let share = voiced.iter().filter(|v| **v).count() as f32 / voiced.len() as f32;
    Some(Vocals {
        share,
        spans,
        instrumental: share < INSTRUMENTAL_SHARE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(voice: f32, instrumental: f32) -> [f32; OUTPUTS] {
        let mut p = [0.01f32; OUTPUTS];
        p[13] = voice;
        p[INSTRUMENTAL_TAG] = instrumental;
        p
    }

    #[test]
    fn voiced_patches_join_into_spans_and_a_mostly_silent_voice_is_instrumental() {
        let song = [patch(0.1, 0.6), patch(0.7, 0.1), patch(0.6, 0.2), patch(0.1, 0.5)];
        let found = vocals(&song, 3.0).unwrap();
        assert_eq!(found.spans, vec![Span { start: 3.0, end: 9.0 }]);
        assert_eq!(found.share, 0.5);
        assert!(!found.instrumental);
        let piece = [patch(0.1, 0.8); 10];
        assert!(vocals(&piece, 3.0).unwrap().instrumental);
    }
}
