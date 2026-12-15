//! The Analysis pane's figures, as rows: rhythm and harmony, loudness, sound, voice and
//! tags, the file; and the sections, one row each, a click moving there.

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_core::analysis::Analysis;
use music_core::models::Song;

use crate::env::Env;
use crate::seek_bar::clock;

/// What the beat-matched fades trust: the stored scale's line.
const TRUSTED_BEATS: f64 = 1.5;
const STEADY_BEATS: f64 = 3.5;

fn row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.add_css_class("property");
    row.set_title(title);
    row.set_subtitle(value);
    row.set_subtitle_selectable(true);
    row
}

/// A titled group of the rows that have a value; `None` when none has.
fn group(title: &str, rows: Vec<(&str, Option<String>)>) -> Option<gtk::Widget> {
    let present: Vec<(&str, String)> = rows.into_iter().filter_map(|(t, v)| v.map(|v| (t, v))).collect();
    if present.is_empty() {
        return None;
    }
    let group = adw::PreferencesGroup::new();
    group.set_title(title);
    for (title, value) in present {
        group.add(&row(title, &value));
    }
    Some(group.upcast())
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
    let mut time: Vec<(String, f32)> = Vec::new();
    for chord in a.chords.iter().filter(|c| c.label != "N") {
        match time.iter_mut().find(|(l, _)| *l == chord.label) {
            Some((_, t)) => *t += chord.end - chord.start,
            None => time.push((chord.label.clone(), chord.end - chord.start)),
        }
    }
    time.sort_by(|a, b| b.1.total_cmp(&a.1));
    (!time.is_empty()).then(|| {
        time.iter()
            .take(count)
            .map(|(l, _)| l.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    })
}

pub fn groups(song: &Song, a: &Analysis) -> Vec<gtk::Widget> {
    let tempo = a.tempo.as_ref();
    let key = a.key.as_ref();
    let s = &a.summary;
    let l = &a.loudness;
    let rhythm = group(
        "Rhythm and Harmony",
        vec![
            ("Tempo", tempo.map(|t| format!("{:.1} BPM", t.bpm))),
            ("Meter", tempo.map(|t| format!("{}/4", t.meter))),
            (
                "Beat",
                tempo.map(|t| format!("{:.1} of 5.3, {}", t.confidence, beat_word(t.confidence))),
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
                s.energy.map(|v| format!("{:.0}% of the song", v * 100.0)),
            ),
        ],
    );
    let sound = group(
        "Sound",
        vec![
            ("Brightness", s.brightness.map(|v| format!("{v:.0} Hz"))),
            ("Stereo width", s.stereo_width.map(|v| format!("{:.0}%", v * 100.0))),
            ("Intro", s.intro.map(|v| clock(v as f64))),
            ("Outro", s.outro.map(|v| clock(v as f64))),
            ("Silence at the start", Some(format!("{:.1} s", s.silence_at_start))),
            ("Silence at the end", Some(format!("{:.1} s", s.silence_at_end))),
        ],
    );
    let voice = a.vocals.as_ref().map(|v| {
        if v.instrumental {
            format!("Instrumental (a voice in {:.0}%)", v.share * 100.0)
        } else {
            format!("In {:.0}% of the song", v.share * 100.0)
        }
    });
    let tags = (!a.tags.is_empty()).then(|| {
        a.tags
            .iter()
            .take(6)
            .map(|t| format!("{} {:.0}%", t.name, t.score * 100.0))
            .collect::<Vec<_>>()
            .join(", ")
    });
    let hearing = group("Voice and Tags", vec![("Voice", voice), ("Tags", tags)]);
    let file = group(
        "File",
        vec![
            ("Format", song.suffix.as_ref().map(|s| s.to_uppercase())),
            (
                "Bit rate",
                song.bit_rate.filter(|b| *b > 0).map(|b| format!("{b} kbps")),
            ),
            (
                "Sample rate",
                song.sampling_rate
                    .filter(|r| *r > 0)
                    .map(|r| format!("{:.1} kHz", r as f64 / 1000.0)),
            ),
            (
                "Bit depth",
                song.bit_depth.filter(|d| *d > 0).map(|d| format!("{d}-bit")),
            ),
            ("Channels", song.channel_count.filter(|c| *c > 0).map(|c| c.to_string())),
            (
                "Size",
                song.size
                    .filter(|s| *s > 0)
                    .map(|s| format!("{:.1} MB", s as f64 / 1_000_000.0)),
            ),
            ("Length heard", Some(clock(a.duration))),
        ],
    );
    [rhythm, loudness, sound, hearing, file].into_iter().flatten().collect()
}

/// The sections in order; a click moves the song there.
pub fn sections(env: &Env, a: &Analysis) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_title("Sections");
    group.set_description(Some("Parts that sound alike share a letter"));
    for section in &a.sections {
        let row = adw::ActionRow::new();
        let mut name = section.name.clone();
        if let Some(first) = name.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        row.set_title(&format!("{name} ({})", section.group));
        row.set_subtitle(&format!(
            "{} – {}",
            clock(section.start as f64),
            clock(section.end as f64)
        ));
        row.set_activatable(true);
        let (e, start) = (env.clone(), section.start as f64);
        row.connect_activated(move |_| e.command(move |p| p.seek(start)));
        group.add(&row);
    }
    group.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_camelot_codes() {
        assert_eq!(camelot("C", "major").as_deref(), Some("8B"));
        assert_eq!(camelot("A", "minor").as_deref(), Some("8A"));
        assert_eq!(camelot("F#", "minor").as_deref(), Some("11A"));
        assert_eq!(camelot("H", "major"), None);
    }
}
