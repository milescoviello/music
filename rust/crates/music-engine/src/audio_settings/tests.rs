use super::*;

fn song(id: &str, album: &str, track: i64) -> Song {
    Song {
        id: id.into(),
        title: id.into(),
        album_id: Some(album.into()),
        track: Some(track),
        ..Default::default()
    }
}

#[test]
fn sweet_fades_follow_swift() {
    let (a, b, c) = (song("a", "x", 1), song("b", "x", 2), song("c", "y", 1));
    assert_eq!(overlap(&a, &b, true, None, None), None, "an album in order is gapless");
    assert_eq!(overlap(&a, &c, false, None, None), None, "the setting off is gapless");
    assert_eq!(
        overlap(&a, &c, true, None, None),
        Some(sweet_fades::FALLBACK_OVERLAP),
        "unknown shapes are a guess"
    );
    let quiet_end: Vec<f32> = (0..150).map(|i| if i < 140 { -10.0 } else { -40.0 }).collect();
    let shape = TrackShape::from_levels(&quiet_end, 0.1).unwrap();
    assert_eq!(shape.intro.levels.len(), 150);
    let expected = sweet_fades::overlap(
        Some(&shape.outro),
        shape.measured_loudness,
        Some(&shape.intro),
        shape.measured_loudness,
    );
    assert_eq!(
        overlap(&a, &c, true, Some(&shape), Some(&shape)),
        expected,
        "the shapes decide, gapless included"
    );
}

#[test]
fn settings_read_swift_values() {
    let s = Settings::memory();
    s.set(
        "audio.eq.custom",
        music_core::settings::Value::Data(br#"[{"gains":[-4,0,4,1,-1,0,-1,-2,2,3],"name":"maybe"}]"#.to_vec()),
    );
    s.set("audio.eq.profiles", music_core::settings::Value::Data(br#"{"entries":{"x":{"name":"Phones","curve":{"isOn":false,"bands":[0,0,0,0,0,0,0,0,0,0],"preamp":0,"presetName":"Flat"}}}}"#.to_vec()));
    let audio = AudioSettings::new(&s);
    let state = audio.state();
    assert!(state.loudness_leveling && state.limiter && state.sweet_fades && !state.equalizer);
    assert_eq!(state.preamp, leveling::DEFAULT_PREAMP);
    assert_eq!(state.custom_presets[0].name, "maybe");
    assert_eq!(audio.profiles()[0].name, "Phones");
}

#[test]
fn a_failed_fetch_is_asked_again_until_its_attempts_run_out() {
    let mut failures = HashMap::new();
    assert!(worth_asking(&failures, "s1"));
    for attempt in 1..FETCH_ATTEMPTS {
        assert_eq!(failed(&mut failures, "s1"), attempt);
        assert!(worth_asking(&failures, "s1"));
    }
    assert_eq!(failed(&mut failures, "s1"), FETCH_ATTEMPTS);
    assert!(!worth_asking(&failures, "s1"));
    assert!(worth_asking(&failures, "s2"));
}

#[test]
fn the_service_coming_back_forgets_failed_fetches() {
    let audio = AudioSettings::new(&Settings::memory());
    {
        let mut t = audio.transitions.lock().unwrap();
        for _ in 0..FETCH_ATTEMPTS {
            failed(&mut t.rhythm_failures, "s1");
            failed(&mut t.shape_failures, "s1");
        }
    }
    audio.forget_failed_fetches();
    let t = audio.transitions.lock().unwrap();
    assert!(worth_asking(&t.rhythm_failures, "s1") && worth_asking(&t.shape_failures, "s1"));
}

#[test]
fn a_song_that_ran_out_of_tries_is_asked_for_again_once_the_server_answers_at_the_same_address() {
    let dir = std::env::temp_dir().join(format!("dead-spot-{}", uuid::Uuid::new_v4()));
    let app = App::with(
        music_core::paths::Paths::new(Some(dir.clone()), Some(dir.clone())),
        Settings::memory(),
    );
    app.server_went_silent();
    for _ in 0..FETCH_ATTEMPTS {
        let mut t = app.audio.transitions.lock().unwrap();
        failed(&mut t.rhythm_failures, "s1");
        failed(&mut t.shape_failures, "s1");
    }
    app.server_answered();
    let t = app.audio.transitions.lock().unwrap();
    assert!(worth_asking(&t.rhythm_failures, "s1") && worth_asking(&t.shape_failures, "s1"));
    drop(t);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_fade_is_planned_for_the_length_the_track_really_has() {
    let from = Song {
        duration: Some(255),
        ..song("a", "x", 1)
    };
    let rhythm = |duration: Option<f64>| Rhythm {
        id: "a".into(),
        bpm: Some(120.0),
        confidence: Some(3.0),
        beats: (0..511).map(|i| 0.4 + i as f64 * 0.5).collect(),
        key: None,
        scale: None,
        key_strength: None,
        duration,
        loudness: None,
        section_starts: Vec::new(),
        start_beats: None,
        end_beats: None,
        start_downbeats: Vec::new(),
        end_downbeats: Vec::new(),
    };
    let planned = |outgoing: &Rhythm| plan_beats(&from, outgoing, &rhythm(None), 8.0).expect("a plan");
    assert_eq!(planned(&rhythm(Some(255.6))).outgoing_duration, 255.6);
    assert_eq!(planned(&rhythm(None)).outgoing_duration, 255.0);
}

#[test]
fn a_setting_the_phone_wrote_is_heard_at_once() {
    let settings = Settings::memory();
    let paths = music_core::paths::Paths::new(Some(std::env::temp_dir().join("sound-settings-test")), None);
    let app = App::with(paths, settings.clone());
    let before = app.audio.dsp.current();
    AudioSettings::reload(&app);
    assert_eq!(app.audio.dsp.current(), before, "nothing changed, nothing published");

    settings.set("audio.eq.enabled", true);
    settings.set("audio.leveling", false);
    settings.set("audio.beatMatchedFades", true);
    settings.set(
        "audio.eq.bands",
        music_core::settings::Value::Array(vec![music_core::settings::Value::Real(3.0); BAND_COUNT]),
    );
    settings.set("audio.enhance.enabled", true);
    settings.set("audio.enhance.depth", 0.75);
    AudioSettings::reload(&app);
    let heard = app.audio.dsp.current();
    assert!(heard.equalizer && !heard.loudness_leveling);
    assert_eq!(heard.bands[..BAND_COUNT], [3.0; BAND_COUNT]);
    assert!(heard.enhancement.on);
    assert_eq!((heard.enhancement.depth, heard.enhancement.room), (0.75, 0.25));
    assert_ne!(heard.generation, before.generation);
    assert!(app.audio.beat_matched_fades());
}
