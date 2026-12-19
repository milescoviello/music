//! Ports of `VisualizerHostTests.swift`: the frame-by-frame host state, the crossfade and
//! the loudness texels.

use music_player::viz::{self, Crossfade, HostState, VisualizerData};

fn all_data() -> VisualizerData {
    VisualizerData {
        frequency_history: true,
        frequency: true,
        peaks: true,
        alpha: 0.3,
    }
}

fn flat(value: f32) -> Vec<f32> {
    vec![value; 64]
}

#[test]
fn a_rise_is_smoothed_by_alpha() {
    let mut host = HostState::default();
    let data = all_data();
    host.tick(&flat(0.4), &data);
    assert!((host.frequency_texels[0] - 0.12).abs() < 1e-6);
    host.tick(&flat(0.4), &data);
    assert!((host.frequency_texels[0] - (0.12 + (0.4 - 0.12) * 0.3)).abs() < 1e-5);
}

#[test]
fn a_drop_holds_for_the_frame_after_a_rise_then_falls() {
    let mut host = HostState::default();
    let data = all_data();
    host.tick(&flat(0.4), &data);
    let risen = host.frequency_texels[0];

    // The frame after a high subtracts 0² × 0.4: the level holds at 0.4, so the smoothed
    // value keeps climbing towards it.
    host.tick(&flat(0.0), &data);
    let held = host.frequency_texels[0];
    assert!(held > risen);

    // The next subtracts 0.4, which takes any level to the floor, and the smoothed value
    // starts to decay.
    host.tick(&flat(0.0), &data);
    assert!((host.frequency_texels[0] - held * 0.7).abs() < 1e-6);
}

#[test]
fn a_level_unbeaten_for_a_hundred_frames_stops_falling() {
    let mut host = HostState::default();
    let no_peaks = VisualizerData {
        frequency: true,
        alpha: 1.0,
        ..Default::default()
    };
    host.tick(&flat(0.4), &no_peaks);
    for _ in 0..100 {
        host.tick(&flat(0.4), &no_peaks);
    }
    // The hold ran out while the music sat exactly at the level: nothing pulls it down
    // now, not even silence.
    host.tick(&flat(0.0), &no_peaks);
    assert!((host.frequency_texels[0] - 0.4).abs() < 1e-6);
}

#[test]
fn peaks_stay_above_the_amplitude_and_fall_slowly() {
    let mut host = HostState::default();
    let data = all_data();
    for _ in 0..40 {
        host.tick(&flat(0.4), &data);
    }
    for _ in 0..10 {
        host.tick(&flat(0.0), &data);
    }

    let amplitude = host.frequency_texels[0];
    let peak = host.frequency_texels[64];
    assert!(peak > amplitude);
    assert!(peak > 0.35);
}

#[test]
fn peaks_are_left_alone_for_programs_without() {
    let mut host = HostState::default();
    let mut without_peaks = all_data();
    without_peaks.peaks = false;
    host.tick(&flat(0.4), &without_peaks);
    assert_eq!(host.frequency_texels[64], 0.0);
}

#[test]
fn history_advances_every_second_frame_and_wraps() {
    let mut host = HostState::default();
    let data = all_data();
    assert_eq!(host.history_index, -1);
    host.tick(&flat(0.4), &data);
    assert_eq!(host.history_index, 0);
    host.tick(&flat(0.4), &data);
    assert_eq!(host.history_index, 0);
    host.tick(&flat(0.4), &data);
    assert_eq!(host.history_index, 1);

    for _ in 0..(32 * 2) {
        host.tick(&flat(0.4), &data);
    }
    assert_eq!(host.history_index, 1);
}

#[test]
fn choosing_a_program_without_history_clears_it() {
    let mut host = HostState::default();
    host.tick(&flat(0.4), &all_data());
    host.select(&VisualizerData::default());
    assert_eq!(host.history_index, -1);
    assert!(host.history_texels.iter().all(|t| *t == 0.0));
}

#[test]
fn the_crossfade_runs_sixty_frames_then_settles() {
    let mut fade = Crossfade::default();
    assert_eq!(fade.value(), 1.0);
    fade.start();
    assert_eq!(fade.value(), 0.0);
    for _ in 0..30 {
        fade.advance();
    }
    assert!((fade.value() - 0.5).abs() < 1e-6);
    fade.start();
    assert!((fade.value() - 0.5).abs() < 1e-6);
    for _ in 0..31 {
        fade.advance();
    }
    assert_eq!(fade.value(), 1.0);
}

#[test]
fn quiet_is_silence_and_the_loudest_is_normalised() {
    let texels = viz::loudness_texels(&[-60.0, -20.0, -40.0, -10.0]);
    assert_eq!(texels.len(), viz::LOUDNESS_TEXELS);
    assert_eq!(texels[0], 0.0);
    // Both ends survive the resampling exactly, and the loudest is the last.
    let loudest: f32 = 40.909_09 / 50.0;
    let last = texels[viz::LOUDNESS_TEXELS - 1];
    assert!((last - loudest).abs() < 1e-6);
}

#[test]
fn interpolation_keeps_both_ends() {
    let out = viz::interpolate(&[0.0, 1.0], 5);
    assert_eq!(out, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
}
