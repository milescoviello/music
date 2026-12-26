use music_core::models::ReplayGain;
use music_player::beatmatch::Plan as BeatPlan;
use music_player::decode::SourceFormat;
use music_player::mixer::FadePlan;

use super::*;
use crate::context::Network;

fn song() -> Song {
    Song {
        id: "song-a".to_string(),
        title: "Song A".to_string(),
        bit_rate: Some(1411),
        ..Song::default()
    }
}

fn flac(rate: u32, bits: u32) -> PlayingFormat {
    PlayingFormat {
        source: SourceFormat {
            codec: "flac".to_string(),
            lossless: true,
            sample_rate: rate,
            bits: Some(bits),
            channels: 2,
        },
        converted: false,
        output_rate: rate,
        latency: 0.032,
        crossfading: false,
        fade_planned: None,
        speed: 1.0,
        volume: 1.0,
    }
}

fn untouched() -> DspParameters {
    DspParameters {
        loudness_leveling: false,
        limiter: false,
        equalizer: false,
        ..DspParameters::default()
    }
}

fn path(
    song: &Song,
    format: &PlayingFormat,
    dsp: &DspParameters,
    route: Option<&OutputRoute>,
    reach: Option<Reach>,
) -> SignalPath {
    build(&Inputs {
        song,
        format: Some(format),
        delivery: Some(Delivery::Download),
        dsp,
        equalizer_name: None,
        route,
        reach,
        checking: false,
    })
}

fn wired() -> OutputRoute {
    OutputRoute {
        name: "Headphones".to_string(),
        kind: OutputKind::Wired,
        rate: None,
        shared: None,
        bits: None,
        scales_samples: false,
    }
}

#[test]
fn nothing_touched_is_bit_perfect() {
    let made = path(
        &song(),
        &flac(44_100, 16),
        &untouched(),
        Some(&wired()),
        Some(Reach::Full),
    );
    assert_eq!(made.verdict, Verdict::BitPerfect);
    assert!(!made.high_resolution);
    let kinds: Vec<StepKind> = made.steps.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [
            StepKind::Source,
            StepKind::Delivery,
            StepKind::Decoder,
            StepKind::Output
        ]
    );
    assert_eq!(
        made.steps[0].detail.lines().next(),
        Some("FLAC · 1,411 kbps · 44.1 kHz / 16-bit / Stereo")
    );
    assert_eq!(made.steps[2].detail, "16-bit integer › 32-bit float");
    assert_eq!(made.steps[3].detail, "Headphones · 44.1 kHz / Stereo · 32 ms");
}

#[test]
fn high_resolution_kept_to_the_output() {
    let made = path(
        &song(),
        &flac(96_000, 24),
        &untouched(),
        Some(&wired()),
        Some(Reach::Full),
    );
    assert_eq!(made.verdict, Verdict::BitPerfect);
    assert!(made.high_resolution);
    let upsampled = path(
        &song(),
        &flac(96_000, 24),
        &untouched(),
        Some(&wired()),
        Some(Reach::Upsampled { cutoff_hz: 22_050.0 }),
    );
    assert!(!upsampled.high_resolution);
    assert!(
        upsampled.steps[0]
            .detail
            .contains("probably made from a 44.1 or 48 kHz master")
    );
}

#[test]
fn resampling_leveling_and_the_eq_leave_it_lossless_and_named() {
    let mut format = flac(44_100, 16);
    format.output_rate = 48_000;
    let song = Song {
        replay_gain: Some(ReplayGain {
            track_gain: None,
            album_gain: Some(-6.0),
            track_peak: None,
            album_peak: None,
            base_gain: None,
        }),
        ..song()
    };
    let mut dsp = DspParameters {
        equalizer: true,
        ..DspParameters::default()
    };
    dsp.bands[0] = 3.0;
    let made = build(&Inputs {
        song: &song,
        format: Some(&format),
        delivery: Some(Delivery::Download),
        dsp: &dsp,
        equalizer_name: Some("Bass Boost"),
        route: Some(&wired()),
        reach: Some(Reach::Full),
        checking: false,
    });
    assert_eq!(made.verdict, Verdict::Lossless);
    assert_eq!(
        made.summary,
        "Lossless, changed by resampler, volume leveling, equalizer and limiter"
    );
    let resampler = made.steps.iter().find(|s| s.kind == StepKind::Resampler).unwrap();
    assert_eq!(resampler.detail, "44.1 kHz › 48 kHz, the output's rate");
    let eq = made.steps.iter().find(|s| s.kind == StepKind::Equalizer).unwrap();
    assert_eq!(eq.detail, "Bass Boost");
}

#[test]
fn leveling_at_nothing_or_without_tags_keeps_the_samples() {
    let dsp = DspParameters {
        limiter: false,
        preamp: 0.0,
        ..DspParameters::default()
    };
    let no_tags = path(&song(), &flac(44_100, 16), &dsp, Some(&wired()), None);
    assert_eq!(no_tags.verdict, Verdict::BitPerfect);
    let leveling = no_tags.steps.iter().find(|s| s.kind == StepKind::Leveling).unwrap();
    assert_eq!(leveling.detail, "No ReplayGain in the file: left as it is");
}

#[test]
fn a_lossy_codec_bluetooth_or_a_conversion_is_lossy_and_says_why() {
    let mut mp3 = flac(44_100, 16);
    mp3.source = SourceFormat {
        codec: "mp3".to_string(),
        lossless: false,
        sample_rate: 44_100,
        bits: None,
        channels: 2,
    };
    let made = path(&song(), &mp3, &untouched(), Some(&wired()), None);
    assert_eq!(made.verdict, Verdict::Lossy);
    assert_eq!(made.summary, "Lossy: MP3 source");
    assert_eq!(made.steps[2].detail, "MP3 › 32-bit float");

    let earbuds = OutputRoute {
        name: "Earbuds".to_string(),
        kind: OutputKind::Bluetooth,
        rate: None,
        shared: None,
        bits: None,
        scales_samples: false,
    };
    let made = path(
        &song(),
        &flac(44_100, 16),
        &untouched(),
        Some(&earbuds),
        Some(Reach::Full),
    );
    assert_eq!(made.summary, "Lossy: Bluetooth");

    let made = build(&Inputs {
        song: &song(),
        format: Some(&mp3),
        delivery: Some(Delivery::Stream(Variant::Mp3, Network::Cellular)),
        dsp: &untouched(),
        equalizer_name: None,
        route: Some(&wired()),
        reach: None,
        checking: false,
    });
    let delivery = made.steps.iter().find(|s| s.kind == StepKind::Delivery).unwrap();
    assert_eq!(delivery.detail, "Converted to MP3 by the server, over cellular");
    assert_eq!(delivery.effect, Effect::Lossy);
}

#[test]
fn a_lossless_file_cut_like_a_lossy_one_says_so() {
    let made = path(
        &song(),
        &flac(44_100, 16),
        &untouched(),
        Some(&wired()),
        Some(Reach::LossySource { cutoff_hz: 16_597.0 }),
    );
    assert_eq!(made.verdict, Verdict::LossySource);
    assert!(made.steps[0].detail.contains("stops at 16.6 kHz"));
}

#[test]
fn airplay_keeps_cd_quality_and_changes_more() {
    let airplay = OutputRoute {
        name: "Speaker".to_string(),
        kind: OutputKind::AirPlay,
        rate: Some(44_100),
        shared: None,
        bits: None,
        scales_samples: false,
    };
    assert_eq!(
        path(
            &song(),
            &flac(44_100, 16),
            &untouched(),
            Some(&airplay),
            Some(Reach::Full)
        )
        .verdict,
        Verdict::BitPerfect
    );
    let made = path(
        &song(),
        &flac(96_000, 24),
        &untouched(),
        Some(&airplay),
        Some(Reach::Full),
    );
    assert_eq!(made.verdict, Verdict::Lossless);
    assert!(!made.high_resolution);
}

#[test]
fn nothing_open_is_not_playing() {
    let made = build(&Inputs {
        song: &song(),
        format: None,
        delivery: None,
        dsp: &untouched(),
        equalizer_name: None,
        route: None,
        reach: None,
        checking: false,
    });
    assert_eq!(made.verdict, Verdict::NotPlaying);
    assert!(made.steps.is_empty());
}

#[test]
fn a_sinks_name_says_what_kind_of_output_it_is() {
    assert_eq!(
        OutputRoute::from_sink("bluez_output.00_11.1", "Earbuds").kind,
        OutputKind::Bluetooth
    );
    assert_eq!(
        OutputRoute::from_sink("alsa_output.usb-Maker_DAC-00.analog-stereo", "DAC").kind,
        OutputKind::Usb
    );
    assert_eq!(
        OutputRoute::from_sink("alsa_output.pci-0000_00_1f.3.analog-stereo", "Speakers").kind,
        OutputKind::BuiltIn
    );
}

#[test]
fn a_sound_servers_sink_is_said_to_be_shared() {
    let speakers = OutputRoute::from_sink("alsa_output.pci-0000_00_1f.3.analog-stereo", "Speakers");
    assert_eq!(speakers.shared, Some(true));
    let made = path(
        &song(),
        &flac(44_100, 16),
        &untouched(),
        Some(&speakers),
        Some(Reach::Full),
    );
    assert_eq!(made.verdict, Verdict::BitPerfect);
    let output = made.steps.iter().find(|s| s.kind == StepKind::Output).unwrap();
    assert!(
        output
            .detail
            .contains("Shared: the sound server mixes in any other app's sound")
    );
    assert_eq!(output.effect, Effect::Keeps);
}

fn fade_detail(plan: FadePlan) -> String {
    let mut format = flac(44_100, 16);
    format.fade_planned = Some(plan);
    path(&song(), &format, &untouched(), None, None)
        .steps
        .into_iter()
        .find(|step| step.kind == StepKind::Fade)
        .map(|step| step.detail)
        .unwrap()
}

#[test]
fn a_planned_fade_says_whether_it_is_beat_matched_and_why_not() {
    let matched = FadePlan {
        outgoing_serial: 1,
        incoming_id: "song-b".to_string(),
        overlap: 8.0,
        beats: Some(BeatPlan {
            start: 192.0,
            outgoing_duration: 200.0,
            rate: 0.985,
            ease_out: 4.0,
            beats: 16,
            cut: 0.0,
            at_section_start: false,
            on_the_bar: false,
        }),
        plain_because: None,
    };
    assert_eq!(
        fade_detail(matched),
        "8 s into the next track, at the end, beat-matched: 16 beats at about 120 BPM, the next at 98.5% speed"
    );
    let early = FadePlan {
        outgoing_serial: 1,
        incoming_id: "song-b".to_string(),
        overlap: 8.0,
        beats: Some(BeatPlan {
            start: 184.0,
            outgoing_duration: 200.0,
            rate: 1.0,
            ease_out: 4.0,
            beats: 16,
            cut: 8.0,
            at_section_start: true,
            on_the_bar: true,
        }),
        plain_because: None,
    };
    assert_eq!(
        fade_detail(early),
        "8 s into the next track from a section change, ending 8 s early, beat-matched bar on bar: 16 beats at about 120 BPM"
    );
    let plain = FadePlan {
        outgoing_serial: 1,
        incoming_id: "song-b".to_string(),
        overlap: 6.0,
        beats: None,
        plain_because: Some("tempos too far apart: 75 and 108 BPM".to_string()),
    };
    assert_eq!(
        fade_detail(plain),
        "6 s into the next track, at the end, a plain fade: tempos too far apart: 75 and 108 BPM"
    );
}

#[test]
fn an_enhanced_sound_is_not_the_files_own() {
    let mut dsp = untouched();
    dsp.enhancement.on = true;
    (dsp.enhancement.room, dsp.enhancement.energy) = (0.0, 0.15);
    let made = path(&song(), &flac(44_100, 16), &dsp, Some(&wired()), None);
    let step = made.steps.iter().find(|s| s.kind == StepKind::Enhancement).unwrap();
    assert_eq!(step.detail, "Shimmer 40%, Stage 40%, Depth 40%, Energy 15%");
    assert_eq!(made.verdict, Verdict::Lossless);

    dsp.limiter = true;
    let limited = path(&song(), &flac(44_100, 16), &dsp, Some(&wired()), None);
    assert!(limited.steps.iter().any(|s| s.kind == StepKind::Limiter));

    dsp.enhancement.on = false;
    let off = path(&song(), &flac(44_100, 16), &dsp, Some(&wired()), None);
    assert_eq!(off.verdict, Verdict::BitPerfect);
}

#[test]
fn a_card_played_to_alone_is_bit_perfect_until_its_volume_is_in_the_samples() {
    let reading = |bits: u32, scales_samples: bool| DirectReading {
        bits: Some(bits),
        scales_samples,
        refused: None,
    };
    let to = |reading: &DirectReading| OutputRoute::alone("hw:CARD=DAC,DEV=0", "DAC", reading);
    let made = path(
        &song(),
        &flac(44_100, 24),
        &untouched(),
        Some(&to(&reading(32, false))),
        None,
    );
    assert_eq!(made.verdict, Verdict::BitPerfect);
    let output = made.steps.last().unwrap();
    assert!(
        output
            .detail
            .ends_with("Exclusive: no other app's sound is mixed in, 32-bit"),
        "{}",
        output.detail
    );
    for less in [reading(16, false), reading(32, true)] {
        let made = path(&song(), &flac(44_100, 24), &untouched(), Some(&to(&less)), None);
        assert_eq!(made.verdict, Verdict::Lossless, "{less:?}");
    }
}
