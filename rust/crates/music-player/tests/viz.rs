//! Ports of `VisualizerHostTests.swift`: the frame-by-frame host state, the crossfade,
//! the loudness texels, the palette picker and ColorCube.

use music_player::palette::{self, Rgb};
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
    let loudest: f32 = 40.909088 / 50.0;
    let last = texels[viz::LOUDNESS_TEXELS - 1];
    assert!((last - loudest).abs() < 1e-6);
}

#[test]
fn interpolation_keeps_both_ends() {
    let out = viz::interpolate(&[0.0, 1.0], 5);
    assert_eq!(out, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
}

// MARK: - The palette

#[test]
fn hsl_matches_color_convert() {
    let red = music_player::palette::Hsl::from_rgb(Rgb::new(255.0, 0.0, 0.0));
    assert_eq!(red.h, 0.0);
    assert_eq!(red.s, 100.0);
    assert_eq!(red.l, 50.0);
    let teal = music_player::palette::Hsl::from_rgb(Rgb::new(0.0, 128.0, 128.0));
    assert!((teal.h - 180.0).abs() < 1e-9);
    let back = teal.to_rgb().rounded();
    assert_eq!(back, Rgb::new(0.0, 128.0, 128.0));
}

#[test]
fn four_picks_all_at_plexamps_lightness() {
    let input: Vec<Rgb> = (0..20)
        .map(|index| {
            let step = index as f64;
            Rgb::new(step * 12.0, 255.0 - step * 12.0, 80.0 + step * 5.0)
        })
        .collect();
    let picked = palette::pick_circular_gradient_colours(&input);
    assert_eq!(picked.len(), 4);
    for colour in &picked {
        let lightness = music_player::palette::Hsl::from_rgb(*colour).l;
        // 30 or 33, give or take the stretch apart and rounding to bytes.
        assert!(lightness > 18.0 && lightness < 45.0, "lightness {lightness}");
    }
}

#[test]
fn the_gradient_is_thirty_two_from_the_four_reversed() {
    let palette = vec![Rgb::new(40.0, 120.0, 200.0); 20];
    let gradient = palette::gradient(&palette);
    assert_eq!(gradient.len(), palette::SIZE);
    // One colour four times is too samey, so each pair is pushed 10 points apart in
    // lightness: the ends differ, though the hue is the same throughout.
    assert_ne!(gradient.first(), gradient.last());
    assert!(gradient.iter().all(|c| c.b > c.g && c.g > c.r));
}

#[test]
fn interpolation_truncates_like_the_original() {
    let out = palette::interpolate(&[Rgb::new(0.0, 0.0, 0.0), Rgb::new(255.0, 255.0, 255.0)], 3);
    assert_eq!(out.len(), 3);
    assert_eq!(out[0], Rgb::new(0.0, 0.0, 0.0));
    assert_eq!(out[1].r, 127.0);
    assert_eq!(out[2], Rgb::new(255.0, 255.0, 255.0));
}

#[test]
fn color_cube_finds_each_corners_colour() {
    let width = 20;
    let height = 20;
    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let offset = (y * width + x) * 4;
            let colour: (u8, u8, u8) = match (x < width / 2, y < height / 2) {
                (true, true) => (200, 40, 40),
                (false, true) => (40, 200, 40),
                (false, false) => (40, 40, 200),
                (true, false) => (200, 200, 40),
            };
            pixels[offset] = colour.0;
            pixels[offset + 1] = colour.1;
            pixels[offset + 2] = colour.2;
            pixels[offset + 3] = 255;
        }
    }

    let colours = palette::quadrant_colours(&pixels, width, height, 5);
    assert_eq!(colours.len(), 20);
    // Clockwise from the top left, five each, a lone colour repeated.
    assert_eq!(colours[0], Rgb::new(200.0, 40.0, 40.0));
    assert_eq!(colours[4], Rgb::new(200.0, 40.0, 40.0));
    assert_eq!(colours[5], Rgb::new(40.0, 200.0, 40.0));
    assert_eq!(colours[10], Rgb::new(40.0, 40.0, 200.0));
    assert_eq!(colours[15], Rgb::new(200.0, 200.0, 40.0));
}

#[test]
fn a_black_corner_falls_back_to_unfiltered() {
    let pixels = vec![0u8; 10 * 10 * 4];
    let colours = palette::quadrant_colours(&pixels, 10, 10, 5);
    assert_eq!(colours.len(), 20);
    assert!(colours.iter().all(|c| *c == Rgb::new(0.0, 0.0, 0.0)));
}
