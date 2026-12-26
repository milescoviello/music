use std::path::PathBuf;

use music_core::models::Song;

use super::*;
use crate::beatmatch::Plan;
use crate::track::MediaLocation;

const RATE: u32 = 48_000;

fn source(name: &str, seconds: u32, hertz: f32) -> Arc<TrackSource> {
    let path: PathBuf = std::env::temp_dir().join(format!("clip-{name}-{}.wav", std::process::id()));
    let data: Vec<u8> = (0..RATE * seconds)
        .flat_map(|i| {
            let value = (i as f32 * hertz * std::f32::consts::TAU / RATE as f32).sin();
            let bytes = ((value * 16_000.0) as i16).to_le_bytes();
            [bytes[0], bytes[1], bytes[0], bytes[1]]
        })
        .collect();
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + data.len() as u32).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(b"\x04\0\x10\0data");
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(&data);
    std::fs::write(&path, file).unwrap();
    let song = Song {
        id: name.into(),
        title: format!("Song {name}"),
        ..Default::default()
    };
    let location = MediaLocation {
        url: path.to_string_lossy().into_owned(),
        mime_type: None,
        is_local: true,
        fallback: None,
    };
    TrackSource::new(song, location, RATE, None)
}

fn at(levels: &[f32], seconds: f64) -> f32 {
    levels[(seconds * LEVELS_PER_SECOND as f64) as usize]
}

#[test]
fn a_fade_is_recorded_with_the_seconds_around_it() {
    let fade = Fade {
        overlap: 4.0,
        beats: None,
        plain_because: None,
    };
    let clip = record(source("a", 20, 440.0), source("b", 20, 660.0), Some(fade)).unwrap();
    assert_eq!((clip.seconds(), clip.overlap), (18.0, (7.0, 11.0)));
    assert_eq!(clip.outgoing_levels.len(), 18 * LEVELS_PER_SECOND as usize);
    assert_eq!(clip.incoming_levels.len(), clip.outgoing_levels.len());
    let full = at(&clip.outgoing_levels, 5.0);
    assert!(full > 0.3 && at(&clip.incoming_levels, 5.0) == 0.0);
    let (leaving, arriving) = (at(&clip.outgoing_levels, 9.0), at(&clip.incoming_levels, 9.0));
    assert!((leaving - full * 0.707).abs() < 0.02 && (arriving - full * 0.707).abs() < 0.02);
    assert!(at(&clip.outgoing_levels, 13.0) == 0.0 && (at(&clip.incoming_levels, 13.0) - full).abs() < 0.01);
}

#[test]
fn a_beat_matched_one_starts_where_its_plan_says() {
    let beats = Plan {
        start: 10.0,
        outgoing_duration: 20.0,
        rate: 1.0,
        ease_out: 2.0,
        beats: 8,
        cut: 6.0,
        at_section_start: false,
        on_the_bar: true,
    };
    let fade = Fade {
        overlap: 5.0,
        beats: Some(beats),
        plain_because: None,
    };
    let clip = record(source("c", 20, 440.0), source("d", 20, 660.0), Some(fade)).unwrap();
    assert_eq!(clip.overlap, (7.0, 11.0));
    assert!(at(&clip.incoming_levels, 6.9) == 0.0 && at(&clip.incoming_levels, 8.0) > 0.0);
}

#[test]
fn two_tracks_that_join_have_no_gap_between_them() {
    let clip = record(source("e", 10, 480.0), source("f", 20, 480.0), None).unwrap();
    assert_eq!(clip.overlap, (7.0, 7.0));
    let join = 7 * RATE as usize;
    let around: Vec<f32> = clip.interleaved[(join - 200) * 2..(join + 200) * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[0])
        .collect();
    let steepest = around.windows(2).fold(0.0f32, |m, p| m.max((p[1] - p[0]).abs()));
    assert!(steepest < 0.035, "the sine goes on across the join: {steepest}");
}

#[test]
fn a_track_that_does_not_open_says_which() {
    let gone = TrackSource::new(
        Song {
            title: "Song G".into(),
            ..Default::default()
        },
        MediaLocation {
            url: "/nowhere/g.flac".into(),
            mime_type: None,
            is_local: true,
            fallback: None,
        },
        RATE,
        None,
    );
    let refused = record(source("h", 10, 440.0), gone, None).unwrap_err();
    assert!(refused.contains("Song G"), "{refused}");
}
