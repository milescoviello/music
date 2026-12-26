use super::*;

const RATE: u32 = 48_000;

fn enhancer(change: impl Fn(&mut Enhancement)) -> (Arc<DspStore>, Enhancer) {
    let settings = Arc::new(DspStore::new());
    set(&settings, change);
    let enhancer = Enhancer::new(settings.clone(), RATE);
    (settings, enhancer)
}

fn set(settings: &DspStore, change: impl Fn(&mut Enhancement)) {
    settings.update(|p| {
        p.enhancement = Enhancement {
            on: true,
            shimmer: 0.0,
            room: 0.0,
            stage: 0.0,
            depth: 0.0,
            energy: 0.0,
        };
        change(&mut p.enhancement);
    });
}

fn tone(hertz: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
    (0..(seconds * RATE as f32) as usize)
        .map(|i| (i as f32 * hertz * std::f32::consts::TAU / RATE as f32).sin() * amplitude)
        .collect()
}

fn run(enhancer: &mut Enhancer, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (left.to_vec(), right.to_vec());
    for (l, r) in left.chunks_mut(1_024).zip(right.chunks_mut(1_024)) {
        enhancer.process(l, r);
    }
    (left, right)
}

fn loudest(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn settled(samples: &[f32]) -> &[f32] {
    &samples[samples.len() - RATE as usize / 2..]
}

fn decibels_over(after: &[f32], before: &[f32]) -> f32 {
    20.0 * (loudest(settled(after)) / loudest(settled(before))).log10()
}

#[test]
fn off_or_with_every_level_at_zero_no_bit_changes() {
    let noise: Vec<f32> = (0..9_000).map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5).collect();
    for change in [|e: &mut Enhancement| e.on = false, |_: &mut Enhancement| {}] {
        let (_, mut enhancer) = enhancer(change);
        assert_eq!(run(&mut enhancer, &noise, &noise), (noise.clone(), noise.clone()));
    }
    assert!(!Enhancement::default().is_heard());
}

#[test]
fn shimmer_lifts_the_top_and_depth_the_kick_drum() {
    for (hertz, shimmer, depth, wanted) in [
        (16_000.0, 1.0, 0.0, 6.0),
        (1_000.0, 1.0, 0.0, 0.0),
        (58.0, 0.0, 1.0, 6.0),
        (1_500.0, 0.0, 1.0, 0.0),
    ] {
        let (_, mut enhancer) = enhancer(|e| (e.shimmer, e.depth) = (shimmer, depth));
        let before = tone(hertz, 0.2, 2.0);
        let gained = decibels_over(&run(&mut enhancer, &before, &before).0, &before);
        assert!((gained - wanted).abs() < 0.6, "{hertz} Hz: {gained} dB");
    }
}

#[test]
fn stage_widens_what_differs_between_the_ears_but_not_the_bass() {
    for (hertz, wanted) in [(2_000.0, 1.8), (50.0, 1.0)] {
        let (_, mut enhancer) = enhancer(|e| e.stage = 1.0);
        let left = tone(hertz, 0.2, 2.0);
        let right: Vec<f32> = left.iter().map(|v| -v).collect();
        let wider = loudest(settled(&run(&mut enhancer, &left, &right).0)) / 0.2;
        assert!((wider - wanted).abs() < 0.05, "{hertz} Hz: {wider}");
        let (left_after, right_after) = run(&mut enhancer, &left, &left);
        assert_eq!(
            settled(&left_after),
            settled(&right_after),
            "the same in both ears stays so"
        );
    }
}

#[test]
fn energy_lifts_the_quiet_and_leaves_the_loud_and_the_silent() {
    for (amplitude, least, most) in [(0.03, 3.0, 6.0), (0.5, -0.1, 0.1), (0.0002, -0.1, 0.1)] {
        let (_, mut enhancer) = enhancer(|e| e.energy = 1.0);
        let before = tone(500.0, amplitude, 3.0);
        let gained = decibels_over(&run(&mut enhancer, &before, &before).0, &before);
        assert!((least..=most).contains(&gained), "{amplitude}: {gained} dB");
    }
}

#[test]
fn a_room_goes_on_after_the_sound_and_then_stops() {
    let (_, mut enhancer) = enhancer(|e| e.room = 1.0);
    let sound = tone(500.0, 0.5, 0.5);
    run(&mut enhancer, &sound, &sound);
    let silence = vec![0.0; RATE as usize * 3];
    let (after, _) = run(&mut enhancer, &silence, &silence);
    assert!(loudest(&after[..4_800]) > 0.01);
    assert!(loudest(settled(&after)) < 1e-5);
}

#[test]
fn with_everything_up_no_peak_passes_the_limiter() {
    let (settings, mut enhancer) = enhancer(|e| {
        (e.shimmer, e.room, e.stage, e.depth, e.energy) = (1.0, 1.0, 1.0, 1.0, 1.0);
    });
    let loud: Vec<f32> = tone(58.0, 0.5, 1.0)
        .iter()
        .zip(tone(9_000.0, 0.4, 1.0))
        .map(|(a, b)| a + b)
        .collect();
    let ceiling = crate::dsp::chain::LIMITER_CEILING + 1e-6;
    assert!(loudest(&run(&mut enhancer, &loud, &loud).0) <= ceiling);
    settings.update(|p| p.limiter = false);
    assert!(loudest(&run(&mut enhancer, &loud, &loud).0) > 1.0);
}

#[test]
fn switching_it_is_no_click_and_leaves_nothing_behind() {
    let (settings, mut enhancer) = enhancer(|_| {});
    let sound = tone(100.0, 0.3, 2.0);
    let steepest = |x: &[f32]| x.windows(2).fold(0.0f32, |m, p| m.max((p[1] - p[0]).abs()));
    let before = steepest(&sound);
    run(&mut enhancer, &sound, &sound);
    set(&settings, |e| (e.depth, e.energy, e.stage) = (1.0, 1.0, 1.0));
    let (on, _) = run(&mut enhancer, &sound, &sound);
    settings.update(|p| p.enhancement.on = false);
    let (off, _) = run(&mut enhancer, &sound, &sound);
    assert!(steepest(&on) < before * 2.5 && steepest(&off) < before * 2.5);
    assert_eq!(settled(&off), settled(&sound));
}
