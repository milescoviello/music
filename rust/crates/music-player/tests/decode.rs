//! The decoder against generated audio: exact lengths, gapless joins, exact seeks, and the
//! same bytes over HTTP. Fixtures are made with ffmpeg at test time (synthetic tones only);
//! without ffmpeg the tests say so and pass.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use music_player::decode::Decoder;
use music_player::track::MediaLocation;

fn have_ffmpeg() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("music-player-decode-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ffmpeg(args: &[&str]) {
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .status()
        .unwrap();
    assert!(ok.success(), "ffmpeg {args:?}");
}

fn local(path: &Path) -> MediaLocation {
    MediaLocation {
        url: path.to_string_lossy().into_owned(),
        mime_type: None,
        is_local: true,
        fallback: None,
    }
}

/// Every frame of a track, planar.
fn decode_all(location: &MediaLocation, rate: u32) -> (Vec<f32>, Vec<f32>) {
    let mut d = Decoder::open(location, rate, Arc::new(AtomicBool::new(false))).expect("opens");
    let (mut l, mut r) = (Vec::new(), Vec::new());
    while let Some(chunk) = d.next_chunk().expect("decodes") {
        l.extend_from_slice(chunk.left);
        r.extend_from_slice(chunk.right);
    }
    (l, r)
}

#[test]
fn a_track_comes_out_at_exactly_its_length_after_resampling() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    let flac = d.join("one-second.flac");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100:duration=1",
        "-ac",
        "2",
        flac.to_str().unwrap(),
    ]);
    let (l, r) = decode_all(&local(&flac), 48_000);
    assert_eq!(l.len(), 48_000);
    assert_eq!(r.len(), 48_000);
    // Not silence, not clipped.
    let peak = l.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.05 && peak <= 1.0, "peak {peak}");
}

#[test]
fn a_high_rate_alac_track_plays_at_its_own_rate_whatever_its_header_says() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    let made = d.join("high-rate.m4a");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=1000:sample_rate=96000:duration=1",
        "-c:a",
        "alac",
        "-sample_fmt",
        "s32p",
        made.to_str().unwrap(),
    ]);
    // The sample entry's rate is 16.16 fixed point, 28 bytes into the entry: ffmpeg writes
    // 0 above 65,535 Hz, other writers 1.0.
    let bytes = std::fs::read(&made).unwrap();
    let find = |from: usize, what: &[u8]| from + bytes[from..].windows(4).position(|w| w == what).unwrap();
    let field = find(find(0, b"stsd"), b"alac") + 28;
    for (name, header) in [("zero", 0u32), ("one", 0x0001_0000)] {
        let mut copy = bytes.clone();
        copy[field..field + 4].copy_from_slice(&header.to_be_bytes());
        let path = d.join(format!("high-rate-{name}.m4a"));
        std::fs::write(&path, copy).unwrap();
        let opened = Decoder::open(&local(&path), 48_000, Arc::new(AtomicBool::new(false))).expect("opens");
        assert_eq!(opened.source_rate(), 96_000, "{name}");
        let (l, _) = decode_all(&local(&path), 48_000);
        assert!(l.len().abs_diff(48_000) <= 4096, "{name}: {} frames", l.len());
    }
}

#[test]
fn an_album_split_at_an_odd_sample_joins_without_a_gap_or_a_click() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    let whole = d.join("whole.wav");
    // One continuous tone, cut into two tracks at a sample that is no packet boundary.
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:sample_rate=48000:duration=3",
        "-ac",
        "2",
        whole.to_str().unwrap(),
    ]);
    let a = d.join("a.flac");
    let b = d.join("b.flac");
    ffmpeg(&[
        "-i",
        whole.to_str().unwrap(),
        "-af",
        "atrim=end_sample=70001",
        a.to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-i",
        whole.to_str().unwrap(),
        "-af",
        "atrim=start_sample=70001",
        b.to_str().unwrap(),
    ]);

    // At the file's own rate the join is bit-exact.
    let (wl, _) = decode_all(&local(&whole), 48_000);
    let (al, _) = decode_all(&local(&a), 48_000);
    let (bl, _) = decode_all(&local(&b), 48_000);
    assert_eq!(al.len(), 70_001);
    assert_eq!(al.len() + bl.len(), wl.len());
    let joined: Vec<f32> = al.iter().chain(bl.iter()).copied().collect();
    let worst = joined
        .iter()
        .zip(wl.iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0f32, f32::max);
    assert!(worst < 1e-4, "joined differs from whole by {worst}");

    // Resampled to 44.1 kHz, the join has no step bigger than the tone's own.
    let (al, _) = decode_all(&local(&a), 44_100);
    let (bl, _) = decode_all(&local(&b), 44_100);
    assert_eq!(al.len(), (70_001f64 * 44_100.0 / 48_000.0).round() as usize);
    let max_step_in_tone = 2.0 * std::f32::consts::PI * 330.0 / 44_100.0 * 0.6; // amplitude ~0.5
    let join_step = (bl[0] - al[al.len() - 1]).abs();
    assert!(
        join_step < max_step_in_tone * 1.5,
        "step at the join {join_step} vs tone {max_step_in_tone}"
    );
}

#[test]
fn mp3_encoder_delay_and_padding_are_trimmed() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    let mp3 = d.join("two-seconds.mp3");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=500:sample_rate=44100:duration=2",
        "-ac",
        "2",
        "-c:a",
        "libmp3lame",
        "-b:a",
        "192k",
        mp3.to_str().unwrap(),
    ]);
    let (l, _) = decode_all(&local(&mp3), 44_100);
    // Untrimmed, an MP3 is ~1105 frames longer (encoder delay + decoder delay + padding).
    let off = (l.len() as i64 - 88_200).abs();
    assert!(off <= 50, "two seconds came out as {} frames", l.len());
}

#[test]
fn every_format_in_the_library_decodes() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    for (name, codec) in [
        ("t.flac", "flac"),
        ("t.mp3", "libmp3lame"),
        ("t.m4a", "aac"),
        ("t.ogg", "libvorbis"),
        ("t.wav", "pcm_s16le"),
        ("t-alac.m4a", "alac"),
    ] {
        let path = d.join(name);
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100:duration=1",
            "-ac",
            "2",
            "-c:a",
            codec,
            path.to_str().unwrap(),
        ]);
        let (l, _) = decode_all(&local(&path), 48_000);
        assert!((l.len() as i64 - 48_000).abs() < 2_500, "{name}: {} frames", l.len());
    }
    // A mono file plays in both channels, at the same level.
    let mono = d.join("mono.flac");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=1",
        "-ac",
        "1",
        mono.to_str().unwrap(),
    ]);
    let (l, r) = decode_all(&local(&mono), 48_000);
    assert_eq!(l, r);
}

/// A WAV of silence with one full-scale click at `at` seconds.
fn click_file(path: &Path, rate: u32, seconds: f64, at: f64) {
    let frames = (rate as f64 * seconds) as usize;
    let click = (rate as f64 * at) as usize;
    let mut data = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let v: i16 = if i == click { i16::MAX } else { 0 };
        data.extend_from_slice(&v.to_le_bytes());
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut f = std::fs::File::create(path).unwrap();
    let byte_rate = rate * 4;
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + data.len() as u32).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&rate.to_le_bytes()).unwrap();
    f.write_all(&byte_rate.to_le_bytes()).unwrap();
    f.write_all(&4u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
    f.write_all(&data).unwrap();
}

fn first_click(samples: &[f32]) -> Option<usize> {
    samples.iter().position(|v| v.abs() > 0.5)
}

#[test]
fn a_seek_lands_on_the_exact_sample() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    let wav = d.join("click.wav");
    click_file(&wav, 48_000, 4.0, 2.5);
    let flac = d.join("click.flac");
    ffmpeg(&["-i", wav.to_str().unwrap(), flac.to_str().unwrap()]);
    for path in [&wav, &flac] {
        let mut dec = Decoder::open(&local(path), 48_000, Arc::new(AtomicBool::new(false))).unwrap();
        assert!(dec.seek(1.0));
        let mut l = Vec::new();
        while let Some(c) = dec.next_chunk().unwrap() {
            l.extend_from_slice(c.left);
            if l.len() > 96_000 {
                break;
            }
        }
        assert_eq!(first_click(&l), Some(72_000), "{}", path.display());
    }
}

/// A tiny HTTP server that answers ranges, the way Navidrome's `download.view` does.
fn serve(bytes: Vec<u8>, mime: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let bytes = Arc::new(bytes);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let bytes = bytes.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range: Option<u64> = None;
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    return;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 {
                        return;
                    }
                    if h == "\r\n" {
                        break;
                    }
                    let lower = h.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("range: bytes=") {
                        range = v.trim().trim_end_matches('-').parse().ok();
                    }
                }
                let total = bytes.len() as u64;
                let from = range.unwrap_or(0).min(total);
                let body = &bytes[from as usize..];
                let head = if range.is_some() {
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                        body.len(),
                        total.saturating_sub(1)
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                };
                if stream.write_all(head.as_bytes()).is_err() || stream.write_all(body).is_err() {
                    return;
                }
                let _ = stream.flush();
                let _ = reader.read(&mut []);
            });
        }
    });
    format!("http://127.0.0.1:{port}/rest/stream.view?id=x")
}

#[test]
fn a_stream_decodes_like_the_file_and_seeks_by_range() {
    if !have_ffmpeg() {
        eprintln!("no ffmpeg: skipped");
        return;
    }
    let d = dir();
    let wav = d.join("click-http.wav");
    click_file(&wav, 44_100, 4.0, 3.0);
    let flac = d.join("click-http.flac");
    ffmpeg(&["-i", wav.to_str().unwrap(), flac.to_str().unwrap()]);
    let url = serve(std::fs::read(&flac).unwrap(), "audio/flac");
    let remote = MediaLocation {
        url,
        mime_type: Some("audio/flac".into()),
        is_local: false,
        fallback: None,
    };

    let (from_file, _) = decode_all(&local(&flac), 48_000);
    let (from_stream, _) = decode_all(&remote, 48_000);
    assert_eq!(from_file.len(), from_stream.len());
    assert_eq!(first_click(&from_file), first_click(&from_stream));

    let mut dec = Decoder::open(&remote, 44_100, Arc::new(AtomicBool::new(false))).unwrap();
    assert!(dec.seek(2.0), "the stream takes ranges, so it seeks");
    let mut l = Vec::new();
    while let Some(c) = dec.next_chunk().unwrap() {
        l.extend_from_slice(c.left);
    }
    assert_eq!(first_click(&l), Some(44_100));
}

#[test]
fn a_server_that_does_not_answer_is_unreachable_not_broken() {
    // A port nothing listens on.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let remote = MediaLocation {
        url: format!("http://127.0.0.1:{port}/rest/stream.view?id=x"),
        mime_type: None,
        is_local: false,
        fallback: None,
    };
    let failure = Decoder::open(&remote, 48_000, Arc::new(AtomicBool::new(false)))
        .err()
        .expect("fails");
    assert!(failure.is_unreachable(), "{failure:?}");
}
