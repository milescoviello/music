use music_player::sample_buffer::SampleBuffer;
use music_player::spectrum::{self, BIN_COUNT};

#[test]
fn silence_is_zero_everywhere() {
    let mut bands = vec![1.0f32; 64];
    spectrum::bands(&vec![0.0; BIN_COUNT], 44_100, &mut bands);
    assert!(bands.iter().all(|b| *b == 0.0));
}

#[test]
fn full_scale_is_pinned_where_the_plexamp_ceiling_is() {
    let mut bands = vec![0.0f32; 64];
    spectrum::bands(&vec![100.0; BIN_COUNT], 48_000, &mut bands);
    // 61 / 86 / 1.5: the most any band can read.
    assert!(bands.iter().all(|b| (b - 0.4728682).abs() < 1e-6));
}

#[test]
fn a_tone_lights_only_the_bands_around_it() {
    // Bin 20 at 44.1 kHz is about 1.7 kHz: well inside the 8 kHz the bands cover.
    let mut magnitudes = vec![0.0f32; BIN_COUNT];
    magnitudes[20] = 0.1;
    let mut bands = vec![0.0f32; 64];
    spectrum::bands(&magnitudes, 44_100, &mut bands);

    let lit: Vec<usize> = bands
        .iter()
        .enumerate()
        .filter(|(_, b)| **b > 0.0)
        .map(|(i, _)| i)
        .collect();
    assert!(!lit.is_empty());
    assert!(lit.len() < 6, "lit: {lit:?}");
    // 20·log10(w × 0.1 × 2.5) + 61, over 129, with w the 468 gain near 1.7 kHz.
    let expected = (20.0 * (spectrum::loudness_gain(1722) * 0.25).log10() + 61.0) / 129.0;
    assert!(
        lit.iter().any(|i| (bands[*i] - expected).abs() < 0.01),
        "expected {expected}, got {:?}",
        lit.iter().map(|i| bands[*i]).collect::<Vec<_>>()
    );
}

#[test]
fn the_468_curve_is_unity_at_one_kilohertz_and_peaks_near_six() {
    assert!((spectrum::loudness_gain(1000) - 1.0).abs() < 0.02);
    let peak = 20.0 * (spectrum::loudness_gain(6300) as f64).log10();
    assert!((peak - 12.2).abs() < 0.3, "peak {peak}");
    assert!(spectrum::loudness_gain(31) < spectrum::loudness_gain(1000));
}

#[test]
fn the_ring_keeps_the_newest_samples() {
    let mut ring = SampleBuffer::new();
    let mut values: Vec<f32> = (0..3000).map(|i| i as f32).collect();
    ring.write(&values);
    let mut snapshot = vec![0.0f32; 2048];
    ring.snapshot(&mut snapshot);
    assert_eq!(snapshot[0], 952.0);
    assert_eq!(snapshot[2047], 2999.0);
    assert!(ring.is_receiving());

    let mut ring = SampleBuffer::new();
    values.clear();
    values.extend((0..5000).map(|i| i as f32));
    ring.write(&values);
    let mut snapshot = vec![0.0f32; 2048];
    ring.snapshot(&mut snapshot);
    assert_eq!(snapshot[2047], 4999.0);

    ring.mark_stopped();
    assert!(!ring.is_receiving());
    ring.clear();
    assert_eq!(ring.newest_media_time(), -1.0);
}

#[test]
fn the_ring_notes_the_media_time() {
    let mut ring = SampleBuffer::new();
    ring.sample_rate = 48_000.0;
    ring.write(&[0.0; 10]);
    ring.note(12.5, 480);
    assert!((ring.newest_media_time() - 12.51).abs() < 1e-9);
}
#[test]
fn each_side_keeps_its_own_level() {
    let mut ring = SampleBuffer::new();
    let tone = |loud: f32| -> Vec<f32> {
        (0..480)
            .map(|n| loud * (n as f32 * std::f32::consts::TAU / 48.0).sin())
            .collect()
    };
    for _ in 0..50 {
        ring.write_stereo(&tone(0.8), &tone(0.2));
    }
    let [left, right] = ring.levels();
    assert!((left - 0.8 / 2f32.sqrt()).abs() < 0.01, "{left}");
    assert!((right - 0.2 / 2f32.sqrt()).abs() < 0.01, "{right}");
    ring.clear();
    assert_eq!(ring.levels(), [0.0; 2]);
}

#[test]
fn a_frame_from_afar_is_kept_a_moment_and_only_wanted_while_watched() {
    let mut ring = SampleBuffer::new();
    assert!(!ring.is_watched());
    assert_eq!(ring.watch(), None);
    assert!(ring.is_watched());
    let frame = music_player::sound_frame::SoundFrame {
        bands: [0.1; spectrum::BAND_COUNT],
        levels: [0.3, 0.2],
    };
    ring.hear_from_afar(frame.clone());
    assert_eq!(ring.watch(), Some(frame));
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(ring.watch(), None);
}
