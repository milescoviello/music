//! Port of `Tests/MusicLogicTests/BeatMatchTests.swift`.
//!
//! A beat-matched fade cannot be heard from CI either, so these pin where every incoming
//! beat lands: on an outgoing one, for the whole overlap, or no plan at all.

use music_player::beatmatch::{self, Grid, Plan, Rhythm};

fn rhythm(bpm: f64, first_beat: f64, duration: f64, confidence: f64, beats: Option<Vec<f64>>) -> Rhythm {
    let period = 60.0 / bpm;
    let count = ((duration - first_beat) / period) as i64 + 1;
    Rhythm {
        id: "song".to_string(),
        bpm: Some(bpm),
        confidence: Some(confidence),
        beats: beats.unwrap_or_else(|| (0..count).map(|i| first_beat + i as f64 * period).collect()),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(duration),
        loudness: None,
    }
}

fn steady(bpm: f64) -> Rhythm {
    rhythm(bpm, 0.4, 240.0, 3.0, None)
}

/// Where the incoming track's beats are heard, in outgoing seconds, for those that are
/// heard before the outgoing track ends.
fn heard(incoming: &Rhythm, plan: &Plan) -> Vec<f64> {
    incoming
        .beats
        .iter()
        .map(|b| plan.start + b / plan.rate)
        .filter(|t| *t <= plan.outgoing_duration)
        .collect()
}

/// The furthest any of `times` is from its nearest in `beats`.
fn worst_offset(times: &[f64], beats: &[f64]) -> f64 {
    let mut worst = f64::NEG_INFINITY;
    for t in times {
        let nearest = beats.iter().map(|b| (b - t).abs()).fold(f64::INFINITY, f64::min);
        worst = worst.max(nearest);
    }
    if times.is_empty() {
        f64::INFINITY
    } else {
        worst
    }
}

fn plan_of(outgoing: &Rhythm, incoming: &Rhythm, overlap: f64) -> Option<Plan> {
    beatmatch::plan(outgoing, incoming, overlap, None)
}

// MARK: - Matching

#[test]
fn two_steady_tracks_at_one_tempo_land_beat_on_beat() {
    let outgoing = rhythm(120.0, 0.25, 200.0, 3.0, None);
    let incoming = rhythm(120.0, 0.37, 240.0, 3.0, None);
    let plan = plan_of(&outgoing, &incoming, 6.0).expect("a plan");

    assert!((plan.rate - 1.0).abs() < 1e-9);
    // Six seconds at 120 is three bars.
    assert_eq!(plan.beats, 12);
    assert!((plan.overlap() - 6.0).abs() <= 0.5);
    let landed = heard(&incoming, &plan);
    eprintln!("plan: start={} rate={} beats={} overlap={} dur={}", plan.start, plan.rate, plan.beats, plan.overlap(), plan.outgoing_duration);
    eprintln!("landed: {:?}", &landed[..landed.len().min(6)]);
    assert!(landed.len() >= 11, "only {} landed", landed.len());
    eprintln!("landed count {} first {:?} last {:?}", landed.len(), landed.first(), landed.last());
    eprintln!("outgoing beats {} first {:?} last {:?}", outgoing.beats.len(), outgoing.beats.first(), outgoing.beats.last());
    let w = worst_offset(&landed, &outgoing.beats);
    eprintln!("worst offset: {w:e}");
    assert!(w < 1e-6);
}

#[test]
fn a_close_tempo_is_played_at_the_outgoing_one() {
    let outgoing = steady(124.0);
    let incoming = rhythm(120.0, 0.61, 240.0, 3.0, None);
    let plan = plan_of(&outgoing, &incoming, 8.0).expect("a plan");

    // Sped up from 120 to 124 through the overlap.
    assert!((plan.rate - 124.0 / 120.0).abs() < 1e-9);
    assert!(worst_offset(&heard(&incoming, &plan), &outgoing.beats) < 1e-6);
    // Back to its own tempo over the two bars after, at the tempo it was matched to.
    assert!((plan.ease_out - 8.0 * 60.0 / 124.0).abs() < 1e-9);
}

#[test]
fn tempi_too_far_apart_are_left_alone() {
    let outgoing = steady(120.0);
    assert!(plan_of(&outgoing, &steady(135.0), 6.0).is_none());
    assert!(plan_of(&outgoing, &steady(111.0), 6.0).is_none());
    assert!(plan_of(&outgoing, &steady(128.0), 6.0).is_some());
}

#[test]
fn half_and_double_time_still_match() {
    let outgoing = steady(140.0);

    // Heard at half the tempo: its beats fall on every other outgoing one.
    let half = rhythm(71.0, 0.9, 240.0, 3.0, None);
    let slow = plan_of(&outgoing, &half, 6.0).expect("a slow plan");
    assert!((slow.rate - 140.0 / 142.0).abs() < 1e-9);
    assert!(worst_offset(&heard(&half, &slow), &outgoing.beats) < 1e-6);

    // At double: on every outgoing beat, and between them.
    let double = rhythm(276.0, 0.2, 240.0, 3.0, None);
    let fast = plan_of(&outgoing, &double, 6.0).expect("a fast plan");
    let mut halves: Vec<f64> = Vec::new();
    for b in &outgoing.beats {
        halves.push(*b);
        halves.push(b + 30.0 / 140.0);
    }
    assert!(worst_offset(&heard(&double, &fast), &halves) < 1e-6);
}

// MARK: - The overlap

#[test]
fn the_overlap_is_whole_bars_near_sweet_fades() {
    let beats = |overlap: f64, bpm: f64| {
        plan_of(&steady(bpm), &steady(bpm), overlap)
            .map(|p| p.beats)
            .expect("a plan")
    };

    // Two bars at the least, however short the Sweet Fade.
    assert_eq!(beats(1.0, 120.0), 8);
    // 4.5 bars rounds to five.
    assert_eq!(beats(9.0, 120.0), 20);
    // Never past Sweet Fades' fifteen seconds: seven bars at 120.
    assert_eq!(beats(40.0, 120.0), 28);
    // At 90, five bars is the most that fits.
    assert_eq!(beats(15.0, 90.0), 20);
}

#[test]
fn the_overlap_never_runs_past_sweet_fades_cap() {
    // Seven bars at 113 is 14.9 seconds, so landing the incoming track's first beat on
    // the nearest outgoing one would often overrun; the plan lands it a beat later.
    let outgoing = steady(113.0);
    for k in 0..=6 {
        let first_beat = 0.1 + 0.2 * k as f64;
        let incoming = rhythm(113.0, first_beat, 240.0, 3.0, None);
        let plan = plan_of(&outgoing, &incoming, 40.0).expect("a plan");
        assert!(plan.overlap() <= 15.0);
        assert!(plan.overlap() > 15.0 - 60.0 / 113.0);
        assert!(worst_offset(&heard(&incoming, &plan), &outgoing.beats) < 1e-6);
    }
}

#[test]
fn the_players_duration_is_the_one_used() {
    let outgoing = rhythm(120.0, 0.4, 200.0, 3.0, None);
    let plan = beatmatch::plan(&outgoing, &steady(120.0), 6.0, Some(199.5)).expect("a plan");
    assert_eq!(plan.outgoing_duration, 199.5);
    assert!(plan.start < 199.5 - 4.0);
}

// MARK: - What is left alone

#[test]
fn untrusted_or_missing_beats_are_left_alone() {
    let steady = steady(120.0);
    assert!(plan_of(
        &rhythm(120.0, 0.4, 240.0, 1.2, None),
        &steady,
        6.0
    )
    .is_none());
    assert!(plan_of(
        &steady,
        &rhythm(120.0, 0.4, 240.0, 0.4, None),
        6.0
    )
    .is_none());
    assert!(plan_of(&steady, &rhythm(120.0, 0.4, 240.0, 3.0, Some(vec![])), 6.0).is_none());
    let no_tempo = Rhythm {
        id: "song".to_string(),
        bpm: None,
        confidence: None,
        beats: vec![],
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(200.0),
        loudness: None,
    };
    assert!(plan_of(&no_tempo, &steady, 6.0).is_none());
    assert!(plan_of(&steady, &no_tempo, 6.0).is_none());
}

#[test]
fn the_trackers_own_quantisation_is_tolerated() {
    // Every beat up to half a hop (5.8 ms) off, alternately early and late.
    let jitter = [0.0058f64, -0.0058, 0.003, -0.004];
    let out: Vec<f64> = steady(120.0)
        .beats
        .iter()
        .enumerate()
        .map(|(i, b)| b + jitter[i % jitter.len()])
        .collect();
    let into: Vec<f64> = steady(120.0)
        .beats
        .iter()
        .enumerate()
        .map(|(i, b)| b - jitter[i % jitter.len()])
        .collect();
    let outgoing = rhythm(120.0, 0.4, 240.0, 3.0, Some(out));
    let incoming = rhythm(120.0, 0.4, 240.0, 3.0, Some(into));
    let plan = plan_of(&outgoing, &incoming, 6.0).expect("a plan");
    assert!(worst_offset(&heard(&incoming, &plan), &outgoing.beats) < 0.015);
}

#[test]
fn a_drifting_beat_is_left_alone() {
    // A beat 50 ms off in every bar: a performance that is not on a grid.
    let drifting: Vec<f64> = steady(120.0)
        .beats
        .iter()
        .enumerate()
        .map(|(i, b)| if i % 4 == 2 { b + 0.05 } else { *b })
        .collect();
    assert!(plan_of(
        &rhythm(120.0, 0.4, 240.0, 3.0, Some(drifting.clone())),
        &steady(120.0),
        6.0
    )
    .is_none());
    assert!(plan_of(
        &steady(120.0),
        &rhythm(120.0, 0.4, 240.0, 3.0, Some(drifting)),
        6.0
    )
    .is_none());
}

#[test]
fn a_missed_beat_costs_nothing() {
    let outgoing = steady(120.0);
    let mut beats = outgoing.beats.clone();
    beats.remove(beats.len() - 4);
    let plan = plan_of(&rhythm(120.0, 0.4, 240.0, 3.0, Some(beats)), &steady(120.0), 6.0)
        .expect("a plan");
    assert!(worst_offset(&heard(&steady(120.0), &plan), &outgoing.beats) < 1e-6);
}

#[test]
fn an_outro_that_slows_is_left_alone() {
    // Steady at 120, then slowing by 3% a beat for its last twelve.
    let mut beats: Vec<f64> = rhythm(120.0, 0.4, 200.0, 3.0, None)
        .beats
        .iter()
        .copied()
        .filter(|b| *b < 190.0)
        .collect();
    let mut gap = 0.5;
    while let Some(&last) = beats.last() {
        if last + gap >= 199.8 {
            break;
        }
        gap *= 1.03;
        beats.push(last + gap);
    }
    assert!(plan_of(
        &rhythm(120.0, 0.4, 200.0, 3.0, Some(beats)),
        &steady(120.0),
        6.0
    )
    .is_none());
}

#[test]
fn a_long_intro_before_the_beat_is_left_alone() {
    // Nothing to match for the first six seconds.
    assert!(plan_of(
        &steady(120.0),
        &rhythm(120.0, 6.0, 240.0, 3.0, None),
        4.0
    )
    .is_none());
}

// MARK: - Real tracks

/// The last sixteen seconds of one track and the first sixteen of another, as the sonic
/// service measured them: tempos that wander by a few percent at the end, beats on an
/// 11.6 ms grid. The outgoing one is only steady over its last two bars.
#[test]
fn real_beats_from_the_service() {
    let outgoing = Rhythm {
        id: "outgoing-a".to_string(),
        bpm: Some(150.19),
        confidence: Some(2.48),
        beats: [
            114.695, 115.101, 115.496, 115.891, 116.286, 116.68, 117.087, 117.493, 117.888,
            118.282, 118.689, 119.095, 119.49, 119.885, 120.291, 120.686, 121.092, 121.498,
            121.928, 122.346, 122.764, 123.182, 123.623, 124.064, 124.505, 124.877, 125.248,
            125.62, 125.991, 126.409, 126.827, 127.245, 127.663, 128.081, 128.499, 128.917,
            129.347, 129.776,
        ]
        .to_vec(),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(130.31),
        loudness: None,
    };
    let incoming = Rhythm {
        id: "incoming-a".to_string(),
        bpm: Some(147.51),
        confidence: Some(1.623),
        beats: [
            0.395, 0.813, 1.231, 1.649, 2.067, 2.485, 2.902, 3.32, 3.738, 4.156, 4.574, 4.992,
            5.41, 5.828, 6.246, 6.653, 7.082, 7.512, 7.93, 8.359, 8.777, 9.195, 9.613, 10.031,
            10.449, 10.867, 11.285, 11.703, 12.132, 12.562, 13.003, 13.444, 13.886, 14.327,
            14.791, 15.244, 15.697,
        ]
        .to_vec(),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(128.92),
        loudness: None,
    };

    let plan = plan_of(&outgoing, &incoming, 6.0).expect("a plan");
    assert_eq!(plan.beats, 8);
    assert!((plan.rate - 1.0).abs() < 0.02);
    // Every incoming beat within the tracker's own precision of an outgoing one — up to
    // the outgoing track's last beat, half a second before its end.
    let landed: Vec<f64> = heard(&incoming, &plan)
        .into_iter()
        .filter(|t| *t <= 129.776 + 0.05)
        .collect();
    assert!(landed.len() >= 6, "only {} landed", landed.len());
    assert!(worst_offset(&landed, &outgoing.beats) < 0.012);
}

/// A real outro that slows from 115 to 101 over its last fifteen seconds and settles for
/// the last few: never matched to a track at the tempo it started at.
#[test]
fn a_real_ritardando_is_left_alone() {
    let outgoing = Rhythm {
        id: "outgoing-b".to_string(),
        bpm: Some(115.3),
        confidence: Some(3.285),
        beats: [
            333.88, 334.402, 334.925, 335.435, 335.946, 336.469, 336.991, 337.502, 338.024,
            338.547, 339.058, 339.58, 340.091, 340.602, 341.124, 341.635, 342.169, 342.692,
            343.237, 343.783, 344.34, 344.909, 345.49, 346.059, 346.639, 347.231, 347.823,
            348.415, 348.996,
        ]
        .to_vec(),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(349.59),
        loudness: None,
    };
    assert!(plan_of(&outgoing, &steady(115.0), 8.0).is_none());
}

// MARK: - The grid

#[test]
fn the_grid_is_fitted_through_a_missed_beat() {
    let beats = [10.0, 10.5, 11.0, 12.0, 12.5, 13.0];
    let grid = Grid::fit(&beats).expect("a grid");
    assert!((grid.period - 0.5).abs() < 1e-9);
    assert!((grid.origin - 10.0).abs() < 1e-9);
    assert_eq!(grid.count, 6);
    assert_eq!(grid.span, 7);
    assert!(grid.maximum_deviation < 1e-9);
    assert!(Grid::fit(&[1.0, 2.0, 3.0]).is_none());
}