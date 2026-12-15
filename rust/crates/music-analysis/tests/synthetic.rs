//! The whole pass on made-up music with known answers: a kick on every beat at 120 BPM
//! under a chord progression, a change of section halfway, a second of silence at either
//! end, and copies of it that differ only in level and noise.

use music_analysis::{Analysis, analyse_samples, likeness};

const RATE: u32 = 44_100;

fn midi(note: f32) -> f32 {
    440.0 * 2f32.powf((note - 69.0) / 12.0)
}

/// `seconds` of a chord: each note with `harmonics` overtones, softly decaying.
fn chord(notes: &[f32], seconds: f32, harmonics: usize, level: f32, out: &mut Vec<f32>) {
    let n = (seconds * RATE as f32) as usize;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let mut v = 0.0;
        for note in notes {
            let f = midi(*note);
            for h in 1..=harmonics {
                v += (2.0 * std::f32::consts::PI * f * h as f32 * t).sin() / h as f32;
            }
        }
        out.push(level * v * (-t * 0.7).exp() / notes.len() as f32);
    }
}

/// A song: one second of silence, `bars` bars of each part's progression, one of silence.
fn song(bpm: f32, parts: &[(&[[f32; 3]], usize, f32)]) -> Vec<f32> {
    let beat = 60.0 / bpm;
    let mut music = Vec::new();
    for (progression, harmonics, level) in parts {
        for _ in 0..4 {
            for notes in progression.iter() {
                chord(notes, beat * 4.0, *harmonics, *level, &mut music);
            }
        }
    }
    let step = (beat * RATE as f32) as usize;
    for start in (0..music.len()).step_by(step) {
        for i in 0..(0.12 * RATE as f32) as usize {
            if start + i >= music.len() {
                break;
            }
            let t = i as f32 / RATE as f32;
            music[start + i] += 0.6 * (2.0 * std::f32::consts::PI * 60.0 * t).sin() * (-t / 0.04).exp();
        }
    }
    let silence = vec![0.0f32; RATE as usize];
    [silence.clone(), music, silence].concat()
}

const C: [f32; 3] = [60.0, 64.0, 67.0];
const G: [f32; 3] = [55.0, 59.0, 62.0];
const A_MINOR: [f32; 3] = [57.0, 60.0, 64.0];
const F: [f32; 3] = [53.0, 57.0, 60.0];

fn analyse(signal: &[f32]) -> Analysis {
    analyse_samples(signal, signal, RATE, None).expect("analysed").analysis
}

#[test]
fn a_made_up_song_gives_back_its_tempo_key_chords_sections_and_silence() {
    let signal = song(120.0, &[(&[C, G, A_MINOR, F], 3, 0.3), (&[F, G, C, C], 8, 0.6)]);
    let a = analyse(&signal);
    let duration = signal.len() as f64 / RATE as f64;
    assert!((a.duration - duration).abs() < 1e-6);
    assert_eq!(a.levels.len(), (duration * 10.0).floor() as usize);

    let tempo = a.tempo.as_ref().expect("a tempo");
    assert!((tempo.bpm - 120.0).abs() < 2.0, "bpm {}", tempo.bpm);
    assert!(tempo.confidence >= 1.5, "confidence {}", tempo.confidence);
    assert_eq!(tempo.meter, 4);
    let first = tempo.beats.first().copied().unwrap_or(0.0);
    assert!((first - 1.0).abs() < 0.1, "first beat {first}");

    let key = a.key.as_ref().expect("a key");
    assert_eq!((key.tonic.as_str(), key.scale.as_str()), ("C", "major"));
    let labels: Vec<&str> = a.chords.iter().map(|c| c.label.as_str()).collect();
    for wanted in ["C", "G", "Am", "F"] {
        assert!(labels.contains(&wanted), "{wanted} not in {labels:?}");
    }

    // The second part starts after 1 s of silence and 16 bars of 2 s.
    let change = 1.0 + 32.0;
    assert!(
        a.sections.iter().any(|s| (s.start - change).abs() < 2.5),
        "no section starts near {change}: {:?}",
        a.sections
    );
    assert!(
        (a.summary.silence_at_start - 1.0).abs() < 0.1,
        "{}",
        a.summary.silence_at_start
    );
    assert!(
        (a.summary.silence_at_end - 1.0).abs() < 0.15,
        "{}",
        a.summary.silence_at_end
    );
    let columns = a.spectrogram.cells().len() / a.spectrogram.bands as usize;
    assert!((columns as f64 - duration * 4.0).abs() <= 2.0, "{columns} columns");
    assert!(a.loudness.integrated.is_some());
    assert!(
        a.vocals.is_none() && a.tags.is_empty(),
        "nothing the network hears without it"
    );
}

#[test]
fn copies_of_one_recording_match_and_another_song_does_not() {
    let original = song(120.0, &[(&[C, G, A_MINOR, F], 3, 0.3), (&[F, G, C, C], 8, 0.6)]);
    let mut state = 7u64;
    let copy: Vec<f32> = original
        .iter()
        .map(|v| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let noise = ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.003;
            v * 0.5 + noise
        })
        .collect();
    let other = song(96.0, &[(&[A_MINOR, F, C, G], 5, 0.4), (&[G, A_MINOR, F, F], 6, 0.5)]);
    let (a, b, c) = (analyse(&original), analyse(&copy), analyse(&other));
    let same = likeness(&a.fingerprint, &b.fingerprint).expect("comparable");
    let different = likeness(&a.fingerprint, &c.fingerprint).expect("comparable");
    assert!(same >= music_analysis::SAME_RECORDING, "copy agreed on {same}");
    assert!(
        different < music_analysis::SAME_RECORDING,
        "another song agreed on {different}"
    );
}
