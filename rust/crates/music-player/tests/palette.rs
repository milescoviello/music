//! The visualiser palette: corner colours from a cover, one chosen per corner, spread to 32.
//! The same cases as `VisualizerPaletteTests` in `VisualizerHostTests.swift`.

use music_player::palette::{self, Hsl, Rgb};

/// An invented cover: each quarter one colour.
fn quarters(width: usize, height: usize, colours: [(u8, u8, u8); 4]) -> Vec<u8> {
    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let quarter = match (x < width / 2, y < height / 2) {
                (true, true) => 0,
                (false, true) => 1,
                (false, false) => 2,
                (true, false) => 3,
            };
            let (r, g, b) = colours[quarter];
            pixels[(y * width + x) * 4..][..4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    pixels
}

#[test]
fn hsl_round_trips() {
    let red = Hsl::from_rgb(Rgb::new(255.0, 0.0, 0.0));
    assert_eq!((red.h, red.s, red.l), (0.0, 100.0, 50.0));
    let teal = Hsl::from_rgb(Rgb::new(0.0, 128.0, 128.0));
    assert!((teal.h - 180.0).abs() < 1e-9);
    assert_eq!(teal.to_rgb().rounded(), Rgb::new(0.0, 128.0, 128.0));
}

#[test]
fn each_choice_is_darkened() {
    let colours: Vec<Rgb> = (0..20)
        .map(|index| {
            let step = index as f64;
            Rgb::new(step * 12.0, 255.0 - step * 12.0, 80.0 + step * 5.0)
        })
        .collect();
    let four = palette::choose_four(&colours);
    assert_eq!(four.len(), 4);
    for colour in &four {
        // 30 or 33, give or take a pair pushed apart and rounding to whole channels.
        let lightness = Hsl::from_rgb(*colour).l;
        assert!(lightness > 18.0 && lightness < 45.0, "lightness {lightness}");
    }
}

#[test]
fn the_first_corner_takes_its_first_colourful_colour() {
    // Two colourful colours lead the first corner and nothing comes before it, so the first
    // of them is chosen. The desktop used to skip both and take the blue.
    let red = Rgb::new(220.0, 30.0, 30.0);
    let blue = Rgb::new(30.0, 30.0, 220.0);
    let black = Rgb::new(0.0, 0.0, 0.0);
    let mut colours = vec![red, blue, black, black, black];
    colours.extend(vec![Rgb::new(30.0, 200.0, 30.0); 15]);
    let first = Hsl::from_rgb(palette::choose_four(&colours)[0]);
    assert!(first.h < 1.0 || first.h > 359.0, "hue {}", first.h);
}

#[test]
fn the_gradient_is_thirty_two_from_the_four_reversed() {
    let gradient = palette::gradient(&vec![Rgb::new(40.0, 120.0, 200.0); 20]);
    assert_eq!(gradient.len(), palette::SIZE);
    // One colour four times is too samey, so each pair is pushed 10 points apart in
    // lightness: the ends differ, though the hue is the same throughout.
    assert_ne!(gradient.first(), gradient.last());
    assert!(gradient.iter().all(|c| c.b > c.g && c.g > c.r));
}

#[test]
fn the_gradient_cuts_each_step_to_whole_numbers() {
    let gradient = palette::gradient(&vec![Rgb::new(200.0, 60.0, 140.0); 20]);
    assert!(
        gradient
            .iter()
            .all(|c| c.r.fract() == 0.0 && c.g.fract() == 0.0 && c.b.fract() == 0.0)
    );
}

#[test]
fn each_corner_gives_its_colour_five_times() {
    let pixels = quarters(20, 20, [(200, 40, 40), (40, 200, 40), (40, 40, 200), (200, 200, 40)]);
    let colours = palette::corner_colours(&pixels, 20, 20);
    assert_eq!(colours.len(), 20);
    // Clockwise from the top left, five each, a lone colour repeated.
    assert_eq!(colours[0], Rgb::new(200.0, 40.0, 40.0));
    assert_eq!(colours[4], Rgb::new(200.0, 40.0, 40.0));
    assert_eq!(colours[5], Rgb::new(40.0, 200.0, 40.0));
    assert_eq!(colours[10], Rgb::new(40.0, 40.0, 200.0));
    assert_eq!(colours[15], Rgb::new(200.0, 200.0, 40.0));
}

#[test]
fn a_black_corner_gives_black() {
    let colours = palette::corner_colours(&vec![0u8; 10 * 10 * 4], 10, 10);
    assert_eq!(colours.len(), 20);
    assert!(colours.iter().all(|c| *c == Rgb::new(0.0, 0.0, 0.0)));
}

#[test]
fn too_few_pixels_give_nothing() {
    assert!(palette::corner_colours(&[0u8; 12], 2, 2).is_empty());
    assert!(palette::corner_colours(&[], 0, 0).is_empty());
}
