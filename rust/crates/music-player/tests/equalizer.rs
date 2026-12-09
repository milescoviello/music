//! Ports of `EqualizerProfilesTests`: per-output curves, and reading curves from text.

use music_player::import;
use music_player::profiles::{Entry, EqualizerCurve, OutputDevice, Profiles};

fn cans() -> OutputDevice {
    OutputDevice {
        id: "bt-1".into(),
        name: "Studio Cans".into(),
    }
}

fn bassy() -> OutputDevice {
    OutputDevice {
        id: "bt-2".into(),
        name: "Bass Cans".into(),
    }
}

fn punch() -> EqualizerCurve {
    EqualizerCurve {
        is_on: true,
        bands: vec![3.0, 5.0, 4.0, 0.0, -1.0, -1.0, 0.0, 2.0, 3.0, 0.0],
        preamp: -2.0,
        preset_name: "Punch".into(),
    }
}

#[test]
fn the_first_output_keeps_what_was_set_and_a_new_one_starts_off() {
    let mut profiles = Profiles::default();
    let (first, is_new) = profiles.switching(None, &punch(), &cans());
    assert_eq!(first, punch());
    assert!(is_new);

    let (second, is_new) = profiles.switching(Some(&cans()), &punch(), &bassy());
    assert_eq!(second, EqualizerCurve::off());
    assert!(is_new);

    let (back, is_new) = profiles.switching(Some(&bassy()), &EqualizerCurve::off(), &cans());
    assert_eq!(back, punch());
    assert!(!is_new);
}

#[test]
fn what_is_set_while_an_output_plays_is_its_own() {
    let mut profiles = Profiles::default();
    let _ = profiles.switching(None, &EqualizerCurve::off(), &cans());
    profiles.remember(&punch(), &cans());
    let _ = profiles.switching(Some(&cans()), &punch(), &bassy());
    assert_eq!(
        profiles.switching(Some(&bassy()), &EqualizerCurve::off(), &cans()).0,
        punch()
    );
    let entries = profiles.all();
    let names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
    assert_eq!(names, ["Bass Cans", "Studio Cans"]);
}

#[test]
fn a_ten_band_file_is_taken_as_it_is() {
    let text = "Preamp: -4.2 dB
Filter 1: ON PK Fc 31 Hz Gain -4.1 dB Q 1.41
Filter 2: ON PK Fc 62 Hz Gain -0.9 dB Q 1.41
Filter 3: ON PK Fc 125 Hz Gain -1.6 dB Q 1.41
Filter 4: ON PK Fc 250 Hz Gain -2.1 dB Q 1.41
Filter 5: ON PK Fc 500 Hz Gain -0.4 dB Q 1.41
Filter 6: ON PK Fc 1000 Hz Gain -2.9 dB Q 1.41
Filter 7: ON PK Fc 2000 Hz Gain 1.6 dB Q 1.41
Filter 8: ON PK Fc 4000 Hz Gain 2.9 dB Q 1.41
Filter 9: ON PK Fc 8000 Hz Gain 4.3 dB Q 1.41
Filter 10: ON PK Fc 16000 Hz Gain -10.6 dB Q 1.41
";
    let curve = import::parse(text).expect("a curve");
    assert_eq!(
        curve.bands,
        [-4.1, -0.9, -1.6, -2.1, -0.4, -2.9, 1.6, 2.9, 4.3, -10.6],
        "bands: {:?}",
        curve.bands
    );
    assert_eq!(curve.preamp, Some(-4.2));
}

#[test]
fn an_export_reads_back_the_same() {
    let bands = [3.0f32, 5.0, 4.0, 0.0, -1.0, -1.0, 0.0, 2.0, 3.0, 0.0];
    let curve = import::parse(&import::text(&bands, -2.5)).expect("a curve");
    assert_eq!(curve.bands, bands);
    assert_eq!(curve.preamp, Some(-2.5));
}

#[test]
fn a_parametric_curve_is_matched_at_each_band() {
    let text = "Preamp: -6.0 dB
Filter 1: ON LSC Fc 105 Hz Gain 6.0 dB Q 0.70
Filter 2: ON PK Fc 3000 Hz Gain 3.0 dB Q 2.00
Filter 3: OFF PK Fc 500 Hz Gain 9.0 dB Q 1.00
";
    let curve = import::parse(text).expect("a curve");
    assert_eq!(curve.preamp, Some(-6.0));
    assert!(curve.format.starts_with("parametric"), "format: {}", curve.format);
    // The EQ's own response at each band comes out where the file's does.
    let rate = 48_000.0f64;
    let eq = |frequency: f64| -> f64 {
        music_player::dsp::FREQUENCIES
            .iter()
            .zip(curve.bands.iter())
            .map(|(&band_frequency, &gain)| {
                music_player::dsp::Biquad::peaking(band_frequency, gain as f64, 1.0, rate).response(frequency, rate)
            })
            .sum::<f64>()
    };
    let file = |frequency: f64| -> f64 {
        music_player::dsp::Biquad::low_shelf(105.0, 6.0, 0.7, rate).response(frequency, rate)
            + music_player::dsp::Biquad::peaking(
                3_000.0,
                3.0,
                2.0 / std::f64::consts::LN_2 * (1.0f64 / 4.0).asinh(),
                rate,
            )
            .response(frequency, rate)
    };
    for &frequency in music_player::dsp::FREQUENCIES.iter() {
        assert!((eq(frequency) - file(frequency)).abs() < 0.5, "at {} Hz", frequency);
    }
    // The filter switched off is left out: nothing near +9 at 500 Hz.
    assert!((eq(500.0) - file(500.0)).abs() < 0.5);
}

#[test]
fn a_graphic_eq_is_matched_at_each_band() {
    let curve = import::parse("GraphicEQ: 20 -3; 1000 -3; 20000 -3").expect("a curve");
    let rate = 48_000.0f64;
    for &frequency in &music_player::dsp::FREQUENCIES[..9] {
        let response: f64 = music_player::dsp::FREQUENCIES
            .iter()
            .zip(curve.bands.iter())
            .map(|(&band_frequency, &gain)| {
                music_player::dsp::Biquad::peaking(band_frequency, gain as f64, 1.0, rate).response(frequency, rate)
            })
            .sum();
        assert!((response + 3.0).abs() < 0.5, "at {} Hz: {}", frequency, response);
    }
}

#[test]
fn ten_numbers_are_one_per_band() {
    let curve = import::parse("5, 4, 2, 0, -1, -1, 0, 2, 3, 4").expect("a curve");
    assert_eq!(curve.bands, [5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0]);
    assert_eq!(curve.preamp, None);
    let with_preamp = import::parse("Preamp: -3 dB\n5 4 2 0 -1 -1 0 2 3 20").expect("a curve");
    assert_eq!(with_preamp.preamp, Some(-3.0));
    // Past the EQ's reach, held at its end.
    assert_eq!(*with_preamp.bands.last().unwrap(), 12.0);
}

#[test]
fn text_with_no_curve_is_nothing() {
    assert!(import::parse("").is_none());
    assert!(import::parse("just some words, 3 of them").is_none());
}

#[test]
fn a_file_is_named_for_its_headphones() {
    assert_eq!(import::name_from_file("Studio Cans FixedBandEQ.txt"), "Studio Cans");
    assert_eq!(import::name_from_file("Studio Cans ParametricEQ.txt"), "Studio Cans");
    assert_eq!(import::name_from_file("my curve.txt"), "my curve");
}

#[test]
fn entries_are_listed_by_name() {
    let mut profiles = Profiles::default();
    let curve = EqualizerCurve::off();
    profiles.remember(
        &curve,
        &OutputDevice {
            id: "a".into(),
            name: "zeta".into(),
        },
    );
    profiles.remember(
        &curve,
        &OutputDevice {
            id: "b".into(),
            name: "Alpha".into(),
        },
    );
    let entries = profiles.all();
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "zeta"]);
}

#[allow(dead_code)]
fn _uses_entry(_: &Entry) {}
