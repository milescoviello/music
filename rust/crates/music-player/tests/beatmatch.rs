use music_player::beatmatch::{self, Grid, MAXIMUM_CUT, Plan, Rhythm};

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
        section_starts: Vec::new(),
        start_beats: None,
        end_beats: None,
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
    }
}

fn steady(bpm: f64) -> Rhythm {
    rhythm(bpm, 0.4, 240.0, 3.0, None)
}

fn heard(incoming: &Rhythm, plan: &Plan) -> Vec<f64> {
    incoming
        .beats
        .iter()
        .map(|b| plan.start + b / plan.rate)
        .filter(|t| *t <= plan.outgoing_duration - plan.cut)
        .collect()
}

fn lands_on_the_beat(outgoing: &Rhythm, plan: &Plan, incoming: &Rhythm, within: f64) {
    assert!(plan.cut <= MAXIMUM_CUT, "cut {}", plan.cut);
    let end = plan.outgoing_duration - plan.cut;
    let last = outgoing
        .beats
        .iter()
        .copied()
        .filter(|b| *b <= end)
        .fold(f64::NEG_INFINITY, f64::max);
    let landed: Vec<f64> = heard(incoming, plan)
        .into_iter()
        .filter(|t| *t <= last + 0.05)
        .collect();
    assert!(landed.len() >= 6, "only {} landed", landed.len());
    assert!(worst_offset(&landed, &outgoing.beats) < within, "{plan:?}");
}

fn worst_offset(times: &[f64], beats: &[f64]) -> f64 {
    let mut worst = f64::NEG_INFINITY;
    for t in times {
        let nearest = beats.iter().map(|b| (b - t).abs()).fold(f64::INFINITY, f64::min);
        worst = worst.max(nearest);
    }
    if times.is_empty() { f64::INFINITY } else { worst }
}

fn plan_of(outgoing: &Rhythm, incoming: &Rhythm, overlap: f64) -> Option<Plan> {
    beatmatch::plan(outgoing, incoming, overlap, None)
}

#[test]
fn two_steady_tracks_at_one_tempo_land_beat_on_beat() {
    let outgoing = rhythm(120.0, 0.25, 200.0, 3.0, None);
    let incoming = rhythm(120.0, 0.37, 240.0, 3.0, None);
    let plan = plan_of(&outgoing, &incoming, 6.0).expect("a plan");

    assert!((plan.rate - 1.0).abs() < 1e-9);
    assert_eq!(plan.beats, 12);
    assert!((plan.overlap() - 6.0).abs() <= 0.5);
    let landed = heard(&incoming, &plan);
    eprintln!(
        "plan: start={} rate={} beats={} overlap={} dur={}",
        plan.start,
        plan.rate,
        plan.beats,
        plan.overlap(),
        plan.outgoing_duration
    );
    eprintln!("landed: {:?}", &landed[..landed.len().min(6)]);
    assert!(landed.len() >= 11, "only {} landed", landed.len());
    eprintln!(
        "landed count {} first {:?} last {:?}",
        landed.len(),
        landed.first(),
        landed.last()
    );
    eprintln!(
        "outgoing beats {} first {:?} last {:?}",
        outgoing.beats.len(),
        outgoing.beats.first(),
        outgoing.beats.last()
    );
    let w = worst_offset(&landed, &outgoing.beats);
    eprintln!("worst offset: {w:e}");
    assert!(w < 1e-6);
}

#[test]
fn a_close_tempo_is_played_at_the_outgoing_one() {
    let outgoing = steady(124.0);
    let incoming = rhythm(120.0, 0.61, 240.0, 3.0, None);
    let plan = plan_of(&outgoing, &incoming, 8.0).expect("a plan");

    assert!((plan.rate - 124.0 / 120.0).abs() < 1e-9);
    assert!(worst_offset(&heard(&incoming, &plan), &outgoing.beats) < 1e-6);
    assert!((plan.ease_out - 8.0 * 60.0 / 124.0).abs() < 1e-9);
}

#[test]
fn tempi_too_far_apart_are_left_alone() {
    let outgoing = steady(120.0);
    assert!(plan_of(&outgoing, &steady(140.0), 6.0).is_none());
    assert!(plan_of(&outgoing, &steady(100.0), 6.0).is_none());
    assert!(plan_of(&outgoing, &steady(135.0), 6.0).is_some());
    assert!(plan_of(&outgoing, &steady(108.0), 6.0).is_some());
}

#[test]
fn half_and_double_time_still_match() {
    let outgoing = steady(140.0);

    let half = rhythm(71.0, 0.9, 240.0, 3.0, None);
    let slow = plan_of(&outgoing, &half, 6.0).expect("a slow plan");
    assert!((slow.rate - 140.0 / 142.0).abs() < 1e-9);
    assert!(worst_offset(&heard(&half, &slow), &outgoing.beats) < 1e-6);

    let double = rhythm(276.0, 0.2, 240.0, 3.0, None);
    let fast = plan_of(&outgoing, &double, 6.0).expect("a fast plan");
    let mut halves: Vec<f64> = Vec::new();
    for b in &outgoing.beats {
        halves.push(*b);
        halves.push(b + 30.0 / 140.0);
    }
    assert!(worst_offset(&heard(&double, &fast), &halves) < 1e-6);
}

#[test]
fn the_overlap_is_whole_bars_near_sweet_fades() {
    let beats = |overlap: f64, bpm: f64| {
        plan_of(&steady(bpm), &steady(bpm), overlap)
            .map(|p| p.beats)
            .expect("a plan")
    };

    assert_eq!(beats(1.0, 120.0), 8);
    assert_eq!(beats(9.0, 120.0), 20);
    assert_eq!(beats(40.0, 120.0), 28);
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

#[test]
fn untrusted_or_missing_beats_are_left_alone() {
    let steady = steady(120.0);
    assert!(plan_of(&rhythm(120.0, 0.4, 240.0, 0.8, None), &steady, 6.0).is_none());
    assert!(plan_of(&steady, &rhythm(120.0, 0.4, 240.0, 0.4, None), 6.0).is_none());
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
        section_starts: Vec::new(),
        start_beats: None,
        end_beats: None,
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
    };
    assert!(plan_of(&no_tempo, &steady, 6.0).is_none());
    assert!(plan_of(&steady, &no_tempo, 6.0).is_none());
}

#[test]
fn the_trackers_own_quantisation_is_tolerated() {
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

fn off_in_every_bar(by: f64) -> Vec<f64> {
    steady(120.0)
        .beats
        .iter()
        .enumerate()
        .map(|(i, b)| if i % 4 == 2 { b + by } else { *b })
        .collect()
}

#[test]
fn a_beat_a_little_off_in_every_bar_is_still_matched() {
    let loose = rhythm(120.0, 0.4, 240.0, 3.0, Some(off_in_every_bar(0.05)));
    assert!(plan_of(&loose, &steady(120.0), 6.0).is_some());
    assert!(plan_of(&steady(120.0), &loose, 6.0).is_some());
}

#[test]
fn a_drifting_beat_is_left_alone() {
    let drifting = off_in_every_bar(0.15);
    assert!(
        plan_of(
            &rhythm(120.0, 0.4, 240.0, 3.0, Some(drifting.clone())),
            &steady(120.0),
            6.0
        )
        .is_none()
    );
    assert!(plan_of(&steady(120.0), &rhythm(120.0, 0.4, 240.0, 3.0, Some(drifting)), 6.0).is_none());
}

#[test]
fn a_missed_beat_costs_nothing() {
    let outgoing = steady(120.0);
    let mut beats = outgoing.beats.clone();
    beats.remove(beats.len() - 4);
    let plan = plan_of(&rhythm(120.0, 0.4, 240.0, 3.0, Some(beats)), &steady(120.0), 6.0).expect("a plan");
    assert!(worst_offset(&heard(&steady(120.0), &plan), &outgoing.beats) < 1e-6);
}

#[test]
fn an_outro_that_slows_is_mixed_before_it_slows() {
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
    let outgoing = rhythm(120.0, 0.4, 200.0, 3.0, Some(beats));
    let plan = plan_of(&outgoing, &steady(120.0), 6.0).expect("a plan ending before the slowing");
    assert!(plan.cut > 0.0, "{plan:?}");
    lands_on_the_beat(&outgoing, &plan, &steady(120.0), 0.03);
}

#[test]
fn a_long_intro_before_the_beat_is_left_alone() {
    assert!(plan_of(&steady(120.0), &rhythm(120.0, 6.0, 240.0, 3.0, None), 4.0).is_none());
}

#[test]
fn real_beats_from_the_service() {
    let outgoing = Rhythm {
        id: "outgoing-a".to_string(),
        bpm: Some(150.19),
        confidence: Some(2.48),
        beats: [
            114.695, 115.101, 115.496, 115.891, 116.286, 116.68, 117.087, 117.493, 117.888, 118.282, 118.689, 119.095,
            119.49, 119.885, 120.291, 120.686, 121.092, 121.498, 121.928, 122.346, 122.764, 123.182, 123.623, 124.064,
            124.505, 124.877, 125.248, 125.62, 125.991, 126.409, 126.827, 127.245, 127.663, 128.081, 128.499, 128.917,
            129.347, 129.776,
        ]
        .to_vec(),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(130.31),
        loudness: None,
        section_starts: Vec::new(),
        start_beats: None,
        end_beats: None,
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
    };
    let incoming = Rhythm {
        id: "incoming-a".to_string(),
        bpm: Some(147.51),
        confidence: Some(1.623),
        beats: [
            0.395, 0.813, 1.231, 1.649, 2.067, 2.485, 2.902, 3.32, 3.738, 4.156, 4.574, 4.992, 5.41, 5.828, 6.246,
            6.653, 7.082, 7.512, 7.93, 8.359, 8.777, 9.195, 9.613, 10.031, 10.449, 10.867, 11.285, 11.703, 12.132,
            12.562, 13.003, 13.444, 13.886, 14.327, 14.791, 15.244, 15.697,
        ]
        .to_vec(),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(128.92),
        loudness: None,
        section_starts: Vec::new(),
        start_beats: None,
        end_beats: None,
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
    };

    let plan = plan_of(&outgoing, &incoming, 6.0).expect("a plan");
    assert_eq!(plan.beats, 8);
    assert!((plan.rate - 1.0).abs() < 0.02);
    let landed: Vec<f64> = heard(&incoming, &plan)
        .into_iter()
        .filter(|t| *t <= 129.776 + 0.05)
        .collect();
    assert!(landed.len() >= 6, "only {} landed", landed.len());
    assert!(worst_offset(&landed, &outgoing.beats) < 0.012);
}

#[test]
fn a_real_ritardando_is_matched_where_it_settles() {
    let outgoing = Rhythm {
        id: "outgoing-b".to_string(),
        bpm: Some(115.3),
        confidence: Some(3.285),
        beats: [
            333.88, 334.402, 334.925, 335.435, 335.946, 336.469, 336.991, 337.502, 338.024, 338.547, 339.058, 339.58,
            340.091, 340.602, 341.124, 341.635, 342.169, 342.692, 343.237, 343.783, 344.34, 344.909, 345.49, 346.059,
            346.639, 347.231, 347.823, 348.415, 348.996,
        ]
        .to_vec(),
        key: None,
        scale: None,
        key_strength: None,
        duration: Some(349.59),
        loudness: None,
        section_starts: Vec::new(),
        start_beats: None,
        end_beats: None,
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
    };
    let plan = plan_of(&outgoing, &steady(115.0), 8.0).expect("a plan where the tempo settles");
    lands_on_the_beat(&outgoing, &plan, &steady(115.0), 0.03);
}

#[test]
fn a_fade_never_leaves_out_more_than_ten_seconds() {
    let slowing_for_long: Vec<f64> = {
        let mut beats: Vec<f64> = rhythm(120.0, 0.4, 240.0, 3.0, None)
            .beats
            .iter()
            .copied()
            .filter(|b| *b < 215.0)
            .collect();
        let mut gap = 0.5;
        while let Some(&last) = beats.last() {
            if last + gap >= 239.8 {
                break;
            }
            gap *= 1.01;
            beats.push(last + gap);
        }
        beats
    };
    assert!(
        plan_of(
            &rhythm(120.0, 0.4, 240.0, 3.0, Some(slowing_for_long)),
            &steady(120.0),
            6.0
        )
        .is_none()
    );
}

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

fn with_sections(track: Rhythm, starts: &[f64]) -> Rhythm {
    Rhythm {
        section_starts: starts.to_vec(),
        ..track
    }
}

fn first_beat_lands_at(plan: &Plan, incoming: &Rhythm) -> f64 {
    plan.start + incoming.beats[0] / plan.rate
}

#[test]
fn a_fade_starts_where_a_section_does() {
    let outgoing = with_sections(steady(120.0), &[60.0, 228.4]);
    let incoming = steady(124.0);
    let plan = plan_of(&outgoing, &incoming, 8.0).expect("a plan");
    assert!(plan.at_section_start);
    assert!((first_beat_lands_at(&plan, &incoming) - 228.4).abs() < 0.03, "{plan:?}");
    lands_on_the_beat(&outgoing, &plan, &incoming, 0.03);
}

#[test]
fn a_section_that_starts_early_ends_the_fade_early_and_no_more_than_ten_seconds() {
    let incoming = steady(120.0);
    let within = plan_of(&with_sections(steady(120.0), &[224.4]), &incoming, 8.0).expect("a plan");
    assert!(
        within.at_section_start && within.cut > 0.0 && within.cut <= MAXIMUM_CUT,
        "{within:?}"
    );

    let too_early = with_sections(steady(120.0), &[212.4]);
    assert_eq!(
        plan_of(&too_early, &incoming, 8.0),
        plan_of(&steady(120.0), &incoming, 8.0),
        "a section out of reach changes nothing"
    );
}

fn every(period: f64, from: f64, to: f64) -> Vec<f64> {
    (0..)
        .map(|i| from + i as f64 * period)
        .take_while(|t| *t <= to)
        .collect()
}

#[test]
fn beats_found_at_the_ends_are_used_instead_of_the_whole_tracks() {
    let off_the_beat = rhythm(120.0, 0.65, 240.0, 5.0, None);
    let outgoing = Rhythm {
        end_beats: Some(every(0.5, 210.4, 239.9)),
        ..off_the_beat.clone()
    };
    let incoming = Rhythm {
        start_beats: Some(every(0.5, 0.4, 29.9)),
        ..off_the_beat
    };
    let plan = plan_of(&outgoing, &incoming, 8.0).expect("a plan");
    let on_the_beat = steady(120.0);
    let landed = heard(&on_the_beat, &plan);
    assert!(worst_offset(&landed[..16], &on_the_beat.beats) < 0.01, "{plan:?}");
}

#[test]
fn beats_found_at_the_ends_need_no_confidence_in_the_whole_track() {
    let doubtful = rhythm(120.0, 0.4, 240.0, 0.0, None);
    let outgoing = Rhythm {
        end_beats: Some(every(0.5, 210.4, 239.9)),
        ..doubtful.clone()
    };
    let incoming = Rhythm {
        start_beats: Some(every(0.5, 0.4, 29.9)),
        ..doubtful.clone()
    };
    assert!(plan_of(&outgoing, &incoming, 8.0).is_some());
    assert!(plan_of(&outgoing, &doubtful, 8.0).is_none());
    assert!(plan_of(&doubtful, &incoming, 8.0).is_none());
}

#[test]
fn an_end_without_a_beat_is_not_matched_however_sure_the_whole_track_is() {
    let sure = steady(120.0);
    let fades_away = Rhythm {
        end_beats: Some(vec![]),
        ..sure.clone()
    };
    let comes_in_slowly = Rhythm {
        start_beats: Some(vec![]),
        ..sure.clone()
    };
    assert!(plan_of(&sure, &sure, 8.0).is_some());
    assert!(plan_of(&fades_away, &sure, 8.0).is_none());
    assert!(plan_of(&sure, &comes_in_slowly, 8.0).is_none());
}

fn with_ends(bpm: f64, first_beat: f64, bar_starts_on: usize) -> Rhythm {
    let track = rhythm(bpm, first_beat, 240.0, 0.0, None);
    let within = |from: f64, to: f64, step: usize| -> Vec<f64> {
        let beats = track.beats.iter().skip(if step == 4 { bar_starts_on } else { 0 });
        beats
            .step_by(step)
            .copied()
            .filter(|t| (from..=to).contains(t))
            .collect()
    };
    Rhythm {
        start_beats: Some(within(0.0, 30.0, 1)),
        end_beats: Some(within(210.0, 240.0, 1)),
        start_downbeats: within(0.0, 30.0, 4),
        end_downbeats: within(210.0, 240.0, 4),
        ..track.clone()
    }
}

fn worst_bar(outgoing: &Rhythm, incoming: &Rhythm, plan: &Plan) -> f64 {
    let landed: Vec<f64> = incoming
        .start_downbeats
        .iter()
        .map(|b| plan.start + b / plan.rate)
        .filter(|t| *t <= outgoing.end_downbeats[outgoing.end_downbeats.len() - 1] + 0.05)
        .collect();
    assert!(landed.len() >= 2, "{landed:?}");
    worst_offset(&landed, &outgoing.end_downbeats)
}

#[test]
fn bars_land_on_bars_whichever_beat_each_track_starts_on() {
    for (out_bar, in_bar) in [(0, 0), (1, 0), (0, 3), (2, 1), (3, 2)] {
        let (outgoing, incoming) = (with_ends(120.0, 0.4, out_bar), with_ends(124.0, 0.3, in_bar));
        let plan = plan_of(&outgoing, &incoming, 8.0).expect("a plan");
        assert!(plan.on_the_bar);
        assert!(
            worst_bar(&outgoing, &incoming, &plan) < 0.03,
            "{out_bar} {in_bar}: {plan:?}"
        );
        lands_on_the_beat(&outgoing, &plan, &incoming, 0.03);
        assert!((plan.overlap() - 8.0).abs() < 1.6, "{plan:?}");
        assert!(
            (60.0 * plan.beats as f64 / plan.overlap() - 120.0).abs() < 8.0,
            "{plan:?}"
        );
    }
}

#[test]
fn a_track_at_half_the_tempo_lands_its_bars_on_every_second_one() {
    let (outgoing, incoming) = (with_ends(140.0, 0.4, 2), with_ends(70.0, 0.3, 1));
    let plan = plan_of(&outgoing, &incoming, 10.0).expect("a plan");
    assert!(plan.on_the_bar);
    assert!(worst_bar(&outgoing, &incoming, &plan) < 0.03, "{plan:?}");
}

#[test]
fn downbeats_that_disagree_or_are_missing_change_nothing() {
    let (outgoing, incoming) = (with_ends(120.0, 0.4, 2), with_ends(124.0, 0.3, 1));
    let without = |track: &Rhythm| Rhythm {
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
        ..track.clone()
    };
    let beats_only = plan_of(&without(&outgoing), &without(&incoming), 8.0).expect("a plan");
    assert!(!beats_only.on_the_bar);
    assert_eq!(plan_of(&outgoing, &without(&incoming), 8.0).as_ref(), Some(&beats_only));
    assert_eq!(plan_of(&without(&outgoing), &incoming, 8.0).as_ref(), Some(&beats_only));
    let scattered = Rhythm {
        end_downbeats: outgoing.end_beats.clone().unwrap().into_iter().step_by(5).collect(),
        ..outgoing
    };
    assert_eq!(plan_of(&scattered, &incoming, 8.0).as_ref(), Some(&beats_only));
}

#[test]
fn a_track_that_starts_within_a_bar_has_its_first_full_bar_on_the_section() {
    let incoming = with_ends(120.0, 0.3, 2);
    let outgoing = with_ends(120.0, 0.4, 0);
    let section = outgoing.end_downbeats[outgoing.end_downbeats.len() - 5];
    let plan = plan_of(&with_sections(outgoing.clone(), &[section]), &incoming, 8.0).expect("a plan");
    assert!(plan.at_section_start && plan.on_the_bar, "{plan:?}");
    let first_full_bar = plan.start + incoming.start_downbeats[0] / plan.rate;
    assert!(
        (first_full_bar - section).abs() < 0.03,
        "{first_full_bar} and {section}: {plan:?}"
    );
}
