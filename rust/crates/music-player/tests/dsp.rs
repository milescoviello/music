use approx::assert_abs_diff_eq;
use music_core::models::ReplayGain;
use music_player::dsp::{self, Biquad, DspChain, DspStore, FREQUENCIES, LoudnessRamp, MomentaryLoudness};

fn none() -> ReplayGain {
    ReplayGain {
        track_gain: None,
        album_gain: None,
        track_peak: None,
        album_peak: None,
        base_gain: None,
    }
}

fn sine(frequency: f64, amplitude: f32, seconds: f64, sample_rate: f64) -> Vec<f32> {
    let count = (seconds * sample_rate) as usize;
    (0..count)
        .map(|index| amplitude * ((2.0 * std::f64::consts::PI * frequency * index as f64 / sample_rate).sin() as f32))
        .collect()
}

fn sine_at(frequency: f64, amplitude: f32, seconds: f64) -> Vec<f32> {
    sine(frequency, amplitude, seconds, 48_000.0)
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

fn run(chain: &mut DspChain, input: &[f32], buffer: usize) -> Vec<f32> {
    let mut samples = input.to_vec();
    let mut offset = 0;
    while offset < samples.len() {
        let frames = buffer.min(samples.len() - offset);
        {
            let channel = &mut samples[offset..offset + frames];
            let mut channels: [&mut [f32]; 1] = [channel];
            chain.process(&mut channels, frames);
        }
        offset += frames;
    }
    samples
}

fn run_default(chain: &mut DspChain, input: &[f32]) -> Vec<f32> {
    run(chain, input, 512)
}

#[test]
fn leveling_uses_album_gain_plus_preamp() {
    let gain = ReplayGain {
        track_gain: Some(-9.0),
        album_gain: Some(-7.0),
        track_peak: Some(1.0),
        album_peak: Some(1.0),
        base_gain: None,
    };
    let applied = dsp::leveling_gain(Some(&gain), true, 4.0, true);
    assert_eq!(applied, Some(-3.0));
}

#[test]
fn leveling_falls_back_to_track_gain_for_an_unanalysed_album() {
    let gain = ReplayGain {
        track_gain: Some(-9.0),
        ..none()
    };
    assert_eq!(dsp::leveling_gain(Some(&gain), true, 0.0, true), Some(-9.0));
}

#[test]
fn nothing_is_applied_without_gain_data_or_when_off() {
    assert_eq!(dsp::leveling_gain(None, true, 4.0, true), None);
    assert_eq!(dsp::leveling_gain(Some(&none()), true, 4.0, true), None);
    let gain = ReplayGain {
        album_gain: Some(-7.0),
        ..none()
    };
    assert_eq!(dsp::leveling_gain(Some(&gain), false, 4.0, true), None);
}

#[test]
fn without_the_limiter_the_gain_cannot_clip_the_tracks_own_peak() {
    // A quiet master: +6 wanted, but its peak is at -2 dBFS, so only +2 is safe.
    let gain = ReplayGain {
        album_gain: Some(2.0),
        album_peak: Some(dsp::decibels::linear_f64(-2.0)),
        ..none()
    };
    let applied = dsp::leveling_gain(Some(&gain), true, 4.0, false).unwrap_or(0.0);
    assert!((applied - 2.0).abs() < 0.001, "expected ~2, got {applied}");
    // With the limiter there to catch the peaks, the full gain goes through.
    assert_eq!(dsp::leveling_gain(Some(&gain), true, 4.0, true), Some(6.0));
}

#[test]
fn loudness_is_recovered_from_the_gain() {
    let gain = ReplayGain {
        track_gain: Some(-8.0),
        ..none()
    };
    assert_eq!(dsp::leveling_loudness(Some(&gain)), Some(-10.0));
}

#[test]
fn a_peaking_band_boosts_its_centre_by_its_gain_and_leaves_the_rest_alone() {
    let band = Biquad::peaking(1_000.0, 6.0, 1.0, 48_000.0);
    assert!(
        (band.response(1_000.0, 48_000.0) - 6.0).abs() < 0.05,
        "centre {}",
        band.response(1_000.0, 48_000.0)
    );
    assert!(band.response(50.0, 48_000.0).abs() < 0.3);
    assert!(band.response(15_000.0, 48_000.0).abs() < 0.3);
}

#[test]
fn an_octave_band_is_at_half_gain_an_octave_away() {
    let band = Biquad::peaking(1_000.0, 12.0, 1.0, 48_000.0);
    let at_half_octave = band.response(1_000.0 * 2f64.powf(0.5), 48_000.0);
    assert!((at_half_octave - 6.0).abs() < 0.6, "got {at_half_octave}");
}

#[test]
fn a_band_past_nyquist_is_dropped_not_built() {
    let band = Biquad::peaking(16_000.0, 6.0, 1.0, 32_000.0);
    assert!(band.is_identity());
    assert!(Biquad::peaking(1_000.0, 0.0, 1.0, 48_000.0).is_identity());
}

#[test]
fn a_flat_chain_with_no_gain_is_bit_transparent() {
    let settings = std::sync::Arc::new(DspStore::new());
    settings.update(|p| {
        p.loudness_leveling = false;
        p.limiter = false;
    });
    let mut chain = DspChain::new(None, settings);
    chain.prepare(48_000.0, 1);

    let input = sine_at(440.0, 0.5, 0.1);
    assert_eq!(run_default(&mut chain, &input), input);
}

#[test]
fn the_track_gain_is_applied() {
    let settings = std::sync::Arc::new(DspStore::new());
    settings.update(|p| {
        p.preamp = 0.0;
        p.limiter = false;
    });
    let mut chain = DspChain::new(
        Some(ReplayGain {
            album_gain: Some(-6.0),
            ..none()
        }),
        settings,
    );
    chain.prepare(48_000.0, 1);

    let output = run_default(&mut chain, &sine_at(440.0, 0.8, 0.2));
    // -6 dB is half amplitude, near enough.
    let expected = 0.8 * dsp::decibels::linear(-6.0);
    assert!(
        (peak(&output[4_800..]) - expected).abs() < 0.005,
        "got {} expected {expected}",
        peak(&output[4_800..])
    );
}

#[test]
fn an_eq_boost_raises_its_band() {
    let settings = std::sync::Arc::new(DspStore::new());
    settings.update(|p| {
        p.loudness_leveling = false;
        p.limiter = false;
        p.equalizer = true;
        p.bands[5] = 6.0;
    });
    let mut chain = DspChain::new(None, settings);
    chain.prepare(48_000.0, 1);

    let output = run_default(&mut chain, &sine_at(1_000.0, 0.25, 0.3));
    let gain = dsp::decibels::from_linear(peak(&output[9_600..]) as f64 / 0.25);
    assert!((gain - 6.0).abs() < 0.3, "got {gain}");
}

#[test]
fn a_sample_that_is_not_a_number_does_not_silence_the_equalizer_for_good() {
    let settings = std::sync::Arc::new(DspStore::new());
    settings.update(|p| {
        p.loudness_leveling = false;
        p.limiter = false;
        p.equalizer = true;
        p.bands[5] = 6.0;
    });
    let mut chain = DspChain::new(None, settings);
    chain.prepare(48_000.0, 1);

    let mut input = sine_at(1_000.0, 0.25, 0.3);
    input[100] = f32::NAN;
    let output = run_default(&mut chain, &input);
    let after = &output[1_024..];
    assert!(after.iter().all(|s| s.is_finite()), "the filters stayed broken");
    assert!(peak(after) > 0.25, "got {}", peak(after));
}

#[test]
fn the_limiter_never_lets_a_sample_out_above_its_ceiling() {
    let settings = std::sync::Arc::new(DspStore::new());
    settings.update(|p| {
        p.preamp = 0.0;
    });
    // +12 dB on a signal already at 0.9 would be 3.6x full scale without it.
    let mut chain = DspChain::new(
        Some(ReplayGain {
            album_gain: Some(12.0),
            ..none()
        }),
        settings,
    );
    chain.prepare(48_000.0, 1);

    let output = run_default(&mut chain, &sine_at(100.0, 0.9, 0.5));
    assert!(
        peak(&output) <= dsp::chain::LIMITER_CEILING + 0.0001,
        "peak {}",
        peak(&output)
    );
}

#[test]
fn a_settings_change_is_picked_up_mid_stream_and_ramped_not_stepped() {
    let settings = std::sync::Arc::new(DspStore::new());
    settings.update(|p| {
        p.preamp = 0.0;
        p.limiter = false;
    });
    let mut chain = DspChain::new(
        Some(ReplayGain {
            album_gain: Some(0.0),
            ..none()
        }),
        settings.clone(),
    );
    chain.prepare(48_000.0, 1);

    let input = vec![0.5f32; 512];
    let before = run_default(&mut chain, &input);
    assert!(before.iter().all(|s| (s - 0.5).abs() < 0.0001));

    settings.update(|p| {
        p.preamp = -6.0;
    });
    let during = run_default(&mut chain, &input);
    assert!(during[0] > 0.49, "first {}", during[0]);
    let expected = 0.5 * dsp::decibels::linear(-6.0);
    assert!(
        (during[511] - expected).abs() < 0.002,
        "last {} expected {expected}",
        during[511]
    );
}

#[test]
fn a_full_scale_sine_measures_about_minus_three_lufs() {
    // BS.1770's own calibration point: a 0 dBFS 997 Hz sine in one channel reads -3.01.
    let levels = dsp::momentary(&[&sine_at(997.0, 1.0, 2.0)], 48_000.0);
    let settled: Vec<f32> = levels
        .iter()
        .skip(5)
        .take(levels.len().saturating_sub(10))
        .copied()
        .collect();
    assert!(!settled.is_empty());
    assert!(
        settled.iter().all(|l| (l - -3.01).abs() < 0.3),
        "levels: {:?}",
        &settled[..settled.len().min(5)]
    );
}

#[test]
fn a_track_fed_in_blocks_measures_the_same_as_in_one_piece() {
    // Stereo, a length that is no multiple of the hop, and blocks that split windows and
    // hops anywhere: the readings must not depend on where the reads fell.
    let left: Vec<f32> = sine(997.0, 0.5, 3.37, 44_100.0)
        .iter()
        .enumerate()
        .map(|(i, s)| s * i as f32 / 150_000.0)
        .collect();
    let right = sine(220.0, 0.2, 3.37, 44_100.0);
    let whole = dsp::momentary(&[&left, &right], 44_100.0);

    let mut meter = MomentaryLoudness::new(44_100.0, 2).unwrap();
    let sizes = [1usize, 4_409, 4_411, 17_640, 1_000, 30_000];
    let mut start = 0;
    let mut block = 0;
    while start < left.len() {
        let end = left.len().min(start + sizes[block % sizes.len()]);
        let l: Vec<f32> = left[start..end].to_vec();
        let r: Vec<f32> = right[start..end].to_vec();
        meter.add(&[&l, &r]);
        start = end;
        block += 1;
    }
    assert_eq!(meter.finish(), whole);
    assert_eq!(whole.len(), ((left.len() as f64) / 4_410.0).ceil() as usize);
}

#[test]
fn nothing_to_measure_measures_nothing() {
    assert!(dsp::momentary(&[], 48_000.0).is_empty());
    let empty: Vec<f32> = Vec::new();
    assert!(dsp::momentary(&[&empty], 48_000.0).is_empty());
    assert!(dsp::momentary(&[&[0.5f32]], 0.0).is_empty());
}

#[test]
fn integrated_loudness_ignores_silence() {
    let mut samples = sine_at(997.0, 0.1, 3.0);
    samples.extend(std::iter::repeat_n(0.0, 48_000 * 3));
    let levels = dsp::momentary(&[&samples], 48_000.0);
    let integrated = dsp::integrated_loudness(&levels).unwrap_or(0.0);
    // -20 dBFS sine, -3 dB for being one channel's worth: about -23, silence or not.
    assert!((integrated - -23.0).abs() < 0.6, "got {integrated}");
}

#[test]
fn a_ramp_interpolates_between_measurements() {
    let ramp = LoudnessRamp::new(vec![-40.0, -30.0, -20.0, -10.0]);
    assert_abs_diff_eq!(ramp.time_to_reach(-25.0), 0.15, epsilon = 0.0001);
    assert_eq!(ramp.time_to_reach(-50.0), 0.0);
    // Never reached: no ramp, which means no overlap from this side.
    assert_eq!(ramp.time_to_reach(-5.0), 0.0);
}

#[test]
fn overlap_is_the_outros_tail_plus_the_intros_build() {
    // A fade-out: 4 s before the end it drops below loudness + 2. An intro that takes
    // 2 s to get there. Overlap 6 s, so the loud parts meet end to end.
    let outro = LoudnessRamp::new((0..150).map(|i| if i < 40 { -30.0 } else { -8.0 }).collect());
    let intro = LoudnessRamp::new((0..150).map(|i| if i < 20 { -30.0 } else { -8.0 }).collect());

    let overlap = dsp::sweet_fades_overlap(Some(&outro), Some(-10.0), Some(&intro), Some(-10.0));
    assert_abs_diff_eq!(overlap.unwrap_or(0.0), 6.0, epsilon = 0.001);
}

#[test]
fn two_abrupt_tracks_are_left_gapless() {
    let loud = LoudnessRamp::new(vec![-6.0; 150]);
    let overlap = dsp::sweet_fades_overlap(Some(&loud), Some(-10.0), Some(&loud), Some(-10.0));
    assert_eq!(overlap, None);
}

#[test]
fn the_overlap_is_capped_at_fifteen_seconds() {
    let ambient = LoudnessRamp::new((0..150).map(|i| if i < 140 { -40.0 } else { -8.0 }).collect());
    let overlap = dsp::sweet_fades_overlap(Some(&ambient), Some(-10.0), Some(&ambient), Some(-10.0));
    assert_eq!(overlap, Some(dsp::sweet_fades::MAXIMUM_OVERLAP));
}

#[test]
fn nothing_measured_means_no_computed_overlap() {
    let ramp = LoudnessRamp::new(vec![-8.0]);
    assert_eq!(
        dsp::sweet_fades_overlap(None, Some(-10.0), Some(&ramp), Some(-10.0)),
        None
    );
}

use music_core::models::Song;

fn song(id: &str, album: Option<&str>, disc: Option<i64>, track: Option<i64>) -> Song {
    Song {
        id: id.to_string(),
        title: id.to_string(),
        album: None,
        album_id: album.map(|a| a.to_string()),
        artist: None,
        artist_id: None,
        cover_art: None,
        duration: None,
        track,
        disc_number: disc,
        year: None,
        genre: None,
        size: None,
        suffix: None,
        content_type: None,
        bit_rate: None,
        bit_depth: None,
        sampling_rate: None,
        channel_count: None,
        starred: None,
        user_rating: None,
        play_count: None,
        replay_gain: None,
        played: None,
        created: None,
        bpm: None,
        comment: None,
        genres: None,
        moods: None,
        artists: None,
        album_artists: None,
        display_artist: None,
    }
}

#[test]
fn an_album_played_in_order_never_fades() {
    let one = song("1", Some("A"), Some(1), Some(1));
    let two = song("2", Some("A"), Some(1), Some(2));
    let four = song("4", Some("A"), Some(1), Some(4));
    let last_of_disc1 = song("9", Some("A"), Some(1), Some(9));
    let first_of_disc2 = song("10", Some("A"), Some(2), Some(1));
    let numbered_on_disc2 = song("11", Some("A"), Some(2), Some(10));
    let no_disc = song("n", Some("A"), None, Some(12));

    assert!(dsp::is_album_continuation(&one, &two));
    assert!(dsp::is_album_continuation(&two, &four));
    assert!(dsp::is_album_continuation(&last_of_disc1, &first_of_disc2));
    assert!(dsp::is_album_continuation(&last_of_disc1, &numbered_on_disc2));
    assert!(dsp::is_album_continuation(&no_disc, &one));
    assert!(dsp::is_album_continuation(
        &song("a", Some("A"), Some(1), None),
        &song("b", Some("A"), Some(1), None)
    ));
}

#[test]
fn going_back_on_an_album_or_to_another_album_fades() {
    let one = song("1", Some("A"), Some(1), Some(1));
    let two = song("2", Some("A"), Some(1), Some(2));
    let first_of_disc2 = song("10", Some("A"), Some(2), Some(1));

    assert!(!dsp::is_album_continuation(&two, &one));
    assert!(!dsp::is_album_continuation(&first_of_disc2, &two));
    assert!(!dsp::is_album_continuation(
        &one,
        &song("x", Some("B"), Some(1), Some(2))
    ));
    assert!(!dsp::is_album_continuation(&song("y", None, Some(1), Some(1)), &two));
}

#[test]
fn a_five_band_curve_carries_over_to_ten() {
    let old = [6.0f32, 3.0, 0.0, 0.0, 0.0];
    let new = dsp::resample(&old, &[60.0, 250.0, 1_000.0, 4_000.0, 12_000.0]);
    assert_eq!(new.len(), FREQUENCIES.len());
    assert_eq!(new[0], 6.0);
    // 62.5 Hz is just past the old 60 Hz band, so just under its value.
    assert!(new[1] > 5.8 && new[1] < 6.0, "got {}", new[1]);
    assert_eq!(new[5], 0.0);
    assert!(new[2] < 6.0 && new[2] > 3.0, "got {}", new[2]);
}

#[test]
fn a_flat_curve_stays_flat_and_garbage_becomes_flat() {
    assert!(
        dsp::resample(&[0.0; 5], &[60.0, 250.0, 1_000.0, 4_000.0, 12_000.0])
            .iter()
            .all(|g| *g == 0.0)
    );
    assert!(dsp::resample(&[1.0, 2.0], &[60.0]).iter().all(|g| *g == 0.0));
}
