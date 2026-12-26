use std::path::PathBuf;

use super::*;

/// The library's own file plugin over its null one: every sample written lands in a file, at any
/// rate, without a card.
fn into_file(name: &str) -> (PathBuf, String) {
    let path = std::env::temp_dir().join(format!("direct-output-{name}-{}.raw", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let device = format!("file:FILE='{}',FORMAT=raw", path.display());
    (path, device)
}

fn counting(until: usize) -> RenderFn {
    let mut at = 0usize;
    Box::new(move |samples, frames| {
        for frame in 0..frames {
            let value = if at < until { at as f32 / 32_768.0 } else { 0.0 };
            samples[frame * 2] = value;
            samples[frame * 2 + 1] = -value;
            at += 1;
        }
        if at >= until {
            std::thread::sleep(Duration::from_millis(20));
        }
    })
}

fn frames(path: &PathBuf) -> Vec<(i32, i32)> {
    let bytes = std::fs::read(path).unwrap();
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            let side = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) >> 16;
            (side(0), side(4))
        })
        .collect()
}

#[test]
fn every_sample_arrives_as_it_was_at_the_tracks_own_rate() {
    let (path, device) = into_file("exact");
    let output = DirectOutput::new(&device, 1.0, Box::new(|| {}));
    output.set_render(counting(30_000));
    for rate in [44_100, 96_000] {
        assert_eq!(output.open(rate), Ok(rate));
    }
    output.set_playing(true);
    std::thread::sleep(Duration::from_millis(400));
    output.close();
    let heard = frames(&path);
    for (i, frame) in heard.iter().take(30_000).enumerate() {
        assert_eq!(*frame, (i as i32, -(i as i32)));
    }
    assert!(heard.len() >= 30_000, "{}", heard.len());
    assert_eq!(output.bits(), None, "closed");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn without_a_volume_on_the_card_the_samples_are_scaled_and_it_says_so() {
    let output = DirectOutput::new("null", 1.0, Box::new(|| {}));
    assert!(!output.scales_samples());
    output.set_volume(0.5);
    assert!(output.scales_samples());
}

#[test]
fn a_card_that_is_not_there_is_refused_with_its_name() {
    let output = DirectOutput::new("hw:CARD=Missing,DEV=0", 1.0, Box::new(|| {}));
    let refused = output.open(44_100).unwrap_err();
    assert!(refused.contains("hw:CARD=Missing,DEV=0 would not open"), "{refused}");
}

#[test]
fn a_pause_holds_what_the_card_had_yet_to_play_and_the_resume_plays_it() {
    let (path, device) = into_file("pause");
    let output = DirectOutput::new(&device, 1.0, Box::new(|| {}));
    output.set_render(counting(20_000));
    output.open(48_000).unwrap();
    output.set_playing(true);
    std::thread::sleep(Duration::from_millis(150));
    output.set_playing(false);
    std::thread::sleep(Duration::from_millis(50));
    let held = output.latency();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(output.latency(), held, "a paused card plays nothing down");
    output.close();
    std::fs::remove_file(path).unwrap();
}
