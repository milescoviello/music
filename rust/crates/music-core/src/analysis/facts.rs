//! An analysis's figures as the players list them: titled groups of named values, in the
//! same words on the desktop and the phone. A figure the analysis does not have is left out,
//! and so is a group left empty.

use super::Analysis;
use crate::log_report::LogReport;

/// What the beat-matched fades trust, on the stored scale.
const TRUSTED_BEATS: f64 = 1.5;
const STEADY_BEATS: f64 = 3.5;
/// The top of the beat-confidence scale.
const MOST_CONFIDENT: f64 = 5.32;

#[derive(Debug, Clone, PartialEq)]
pub struct FactGroup {
    pub title: &'static str,
    pub rows: Vec<Fact>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub title: &'static str,
    pub value: String,
}

fn group(title: &'static str, rows: Vec<(&'static str, Option<String>)>) -> Option<FactGroup> {
    let rows: Vec<Fact> = rows
        .into_iter()
        .filter_map(|(title, value)| value.map(|value| Fact { title, value }))
        .collect();
    (!rows.is_empty()).then_some(FactGroup { title, rows })
}

/// The Camelot wheel's code for a key, as DJs name keys that mix.
pub fn camelot(tonic: &str, scale: &str) -> Option<String> {
    const MAJOR: [&str; 12] = ["B", "F#", "C#", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E"];
    const MINOR: [&str; 12] = ["Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#"];
    let (wheel, letter) = if scale == "minor" { (MINOR, "A") } else { (MAJOR, "B") };
    wheel
        .iter()
        .position(|k| *k == tonic)
        .map(|i| format!("{}{letter}", i + 1))
}

/// Whether two keys mix, on the Camelot wheel: the same code, a step either way with the same
/// letter, or the relative key (the same number). `None` when either is off the wheel.
pub fn keys_mix(a: (&str, &str), b: (&str, &str)) -> Option<bool> {
    let parse = |(tonic, scale): (&str, &str)| -> Option<(u32, char)> {
        let code = camelot(tonic, scale)?;
        let letter = code.chars().last()?;
        Some((code[..code.len() - 1].parse().ok()?, letter))
    };
    let ((na, la), (nb, lb)) = (parse(a)?, parse(b)?);
    let steps = (na + 12 - nb) % 12;
    Some(na == nb || (la == lb && (steps == 1 || steps == 11)))
}

fn beat_word(confidence: f64) -> &'static str {
    if confidence >= STEADY_BEATS {
        "steady"
    } else if confidence >= TRUSTED_BEATS {
        "clear enough for beat-matched fades"
    } else {
        "too unclear for beat-matched fades"
    }
}

/// The chords heard longest, most first.
fn main_chords(a: &Analysis, count: usize) -> Option<String> {
    let mut time: Vec<(&str, f32)> = Vec::new();
    for chord in a.chords.iter().filter(|c| c.label != "N") {
        match time.iter_mut().find(|(l, _)| *l == chord.label) {
            Some((_, t)) => *t += chord.end - chord.start,
            None => time.push((&chord.label, chord.end - chord.start)),
        }
    }
    time.sort_by(|a, b| b.1.total_cmp(&a.1));
    (!time.is_empty()).then(|| time.iter().take(count).map(|(l, _)| *l).collect::<Vec<_>>().join(", "))
}

/// Loudness below the library's average by this much is flagged: a level normalization would
/// have to make up a lot of.
const WELL_BELOW_LU: f64 = 6.0;

/// How the track's loudness stands against the library's average.
fn against_library(a: &Analysis) -> Option<String> {
    let average = a.library.as_ref()?.loudness_average?;
    let difference = a.loudness.integrated? - average;
    Some(if difference <= -WELL_BELOW_LU {
        format!(
            "{:.1} LU below the library's average: well below its level",
            -difference
        )
    } else if difference < 0.0 {
        format!("{:.1} LU below the library's average", -difference)
    } else {
        format!("{difference:.1} LU above the library's average")
    })
}

/// The fingerprint and the other copies of the recording it found in the library.
fn recording(a: &Analysis) -> Option<FactGroup> {
    let words = super::decode_u32(&a.fingerprint.data).len();
    let fingerprint = (words > 0 && a.fingerprint.rate > 0.0).then(|| {
        format!(
            "{:.0} s of the audio, {words} frames",
            words as f32 / a.fingerprint.rate
        )
    });
    let mut rows = vec![("Fingerprint", fingerprint)];
    for copy in a.library.iter().flat_map(|l| &l.copies) {
        rows.push((
            "Another copy",
            Some(format!("{} \u{2014} {}, {}", copy.title, copy.album, copy.format)),
        ));
    }
    group("Recording", rows)
}

fn percent(share: f32) -> String {
    format!("{:.0}%", share * 100.0)
}

pub fn facts(a: &Analysis) -> Vec<FactGroup> {
    let (tempo, key, s, l) = (a.tempo.as_ref(), a.key.as_ref(), &a.summary, &a.loudness);
    let rhythm = group(
        "Rhythm and Harmony",
        vec![
            ("Tempo", tempo.map(|t| format!("{:.1} BPM", t.bpm))),
            ("Meter", tempo.map(|t| format!("{}/4", t.meter))),
            (
                "Beat",
                tempo.map(|t| {
                    format!(
                        "{:.1} of {MOST_CONFIDENT:.1}, {}",
                        t.confidence,
                        beat_word(t.confidence)
                    )
                }),
            ),
            ("Bars", tempo.map(|t| t.downbeats.len().to_string())),
            (
                "Key",
                key.map(|k| match camelot(&k.tonic, &k.scale) {
                    Some(code) => format!("{} {} ({code})", k.tonic, k.scale),
                    None => format!("{} {}", k.tonic, k.scale),
                }),
            ),
            ("Key certainty", key.map(|k| format!("{:.0}%", k.strength * 100.0))),
            ("Main chords", main_chords(a, 5)),
            ("Tuning", s.tuning.map(|t| format!("{t:+.0} cents from A = 440 Hz"))),
        ],
    );
    let loudness = group(
        "Loudness",
        vec![
            ("Loudness", l.integrated.map(|v| format!("{v:.1} LUFS"))),
            ("Range", l.range.map(|v| format!("{v:.1} LU"))),
            ("True peak", l.true_peak.map(|v| format!("{v:.1} dBTP"))),
            ("RMS", l.rms.map(|v| format!("{v:.1} dBFS"))),
            ("Peak over RMS", s.crest.map(|v| format!("{v:.1} dB"))),
            ("Peak over loudness", s.peak_to_loudness.map(|v| format!("{v:.1} dB"))),
            (
                "Louder than its average",
                s.energy.map(|v| format!("{} of the song", percent(v))),
            ),
            ("Against the library", against_library(a)),
        ],
    );
    let sound = group(
        "Sound",
        vec![
            ("Brightness", s.brightness.map(|v| format!("{v:.0} Hz"))),
            ("Stereo width", s.stereo_width.map(percent)),
            ("Intro", s.intro.map(|v| LogReport::clock(v.into()))),
            ("Outro", s.outro.map(|v| LogReport::clock(v.into()))),
            ("Silence at the start", Some(format!("{:.1} s", s.silence_at_start))),
            ("Silence at the end", Some(format!("{:.1} s", s.silence_at_end))),
            ("Length heard", Some(LogReport::clock(a.duration))),
        ],
    );
    let voice = a.vocals.as_ref().map(|v| {
        if v.instrumental {
            format!("Instrumental (a voice in {})", percent(v.share))
        } else {
            format!("In {} of the song", percent(v.share))
        }
    });
    let tags = (!a.tags.is_empty()).then(|| {
        a.tags
            .iter()
            .take(6)
            .map(|t| format!("{} {}", t.name, percent(t.score)))
            .collect::<Vec<_>>()
            .join(", ")
    });
    let hearing = group("Voice and Tags", vec![("Voice", voice), ("Tags", tags)]);
    [rhythm, loudness, sound, hearing, recording(a)]
        .into_iter()
        .flatten()
        .collect()
}

/// A section's name as a row's title: "Chorus (C)".
pub fn section_title(name: &str, group: &str) -> String {
    let mut chars = name.chars();
    let capital: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    format!("{capital} ({group})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tests::sample;

    #[test]
    fn keys_have_their_camelot_codes() {
        assert_eq!(camelot("C", "major").as_deref(), Some("8B"));
        assert_eq!(camelot("A", "minor").as_deref(), Some("8A"));
        assert_eq!(camelot("F#", "minor").as_deref(), Some("11A"));
        assert_eq!(camelot("H", "major"), None);
    }

    #[test]
    fn figures_are_worded_and_missing_ones_left_out() {
        let mut a = sample();
        a.summary.intro = None;
        let groups = facts(&a);
        let find = |title: &str| {
            groups
                .iter()
                .flat_map(|g| &g.rows)
                .find(|f| f.title == title)
                .map(|f| f.value.as_str())
        };
        assert_eq!(find("Tempo"), Some("120.0 BPM"));
        assert_eq!(find("Beat"), Some("3.9 of 5.3, steady"));
        assert_eq!(find("Key"), Some("A minor (8A)"));
        assert_eq!(find("Main chords"), Some("Am"));
        assert_eq!(find("Tags"), Some("rock 40%"));
        assert_eq!(find("Intro"), None);
        a.tempo = None;
        a.key = None;
        a.chords.clear();
        a.summary.tuning = None;
        assert!(facts(&a).iter().all(|g| g.title != "Rhythm and Harmony"));
    }

    #[test]
    fn keys_mix_as_the_camelot_wheel_says() {
        assert_eq!(keys_mix(("C", "major"), ("C", "major")), Some(true));
        assert_eq!(keys_mix(("C", "major"), ("G", "major")), Some(true));
        assert_eq!(keys_mix(("C", "major"), ("F", "major")), Some(true));
        assert_eq!(keys_mix(("C", "major"), ("A", "minor")), Some(true));
        assert_eq!(keys_mix(("C", "major"), ("F#", "minor")), Some(false));
        assert_eq!(keys_mix(("B", "major"), ("E", "major")), Some(true));
        assert_eq!(keys_mix(("C", "major"), ("H", "major")), None);
    }

    #[test]
    fn the_library_around_a_track_is_worded() {
        let mut a = sample();
        let find = |a: &Analysis, title: &str| {
            facts(a)
                .into_iter()
                .flat_map(|g| g.rows)
                .find(|f| f.title == title)
                .map(|f| f.value)
        };
        assert_eq!(find(&a, "Against the library"), None);
        a.library = Some(crate::analysis::InLibrary {
            loudness_average: Some(-3.0),
            copies: vec![crate::analysis::Copy {
                id: "song-b".into(),
                title: "Song A".into(),
                artist: "Test Artist".into(),
                album: "Album B".into(),
                format: "MP3".into(),
            }],
        });
        assert_eq!(
            find(&a, "Against the library").as_deref(),
            Some("6.5 LU below the library's average: well below its level")
        );
        assert_eq!(
            find(&a, "Another copy").as_deref(),
            Some("Song A \u{2014} Album B, MP3")
        );
        assert!(find(&a, "Fingerprint").is_some());
    }

    #[test]
    fn section_titles_are_capitalised() {
        assert_eq!(section_title("chorus", "C"), "Chorus (C)");
    }
}
