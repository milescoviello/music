use std::io::{BufRead, Write};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::sync::mpsc;

use music_analysis::document::{Bandwidth, encode, f32_bytes, levels_f16};
use music_analysis::end_beats::{EndBeats, Network, end_beats_of_file, end_beats_of_samples};
use music_analysis::{
    Failure, MAX_SECONDS, Model, Outcome, analyse_file, analyse_samples, detail_file, detail_samples,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

const FALLBACK_RATE: u32 = 48_000;
const THREAD_STACK: usize = 16 << 20;

#[derive(Deserialize)]
struct Job {
    id: String,
    path: String,
    #[serde(default)]
    duration: f64,
}

const USAGE: &str = "usage: music-analyse serve MODEL.onnx [THREADS] | end-beats NETWORK.onnx [THREADS] | \
     bandwidth [THREADS] | duplicates [THREADS] | detail FILE | checksum FILE";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let threads = |at: usize| {
        args.get(at)
            .and_then(|t| t.parse().ok())
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
            .max(1)
    };
    match args.get(1).map(String::as_str) {
        Some("serve") if args.len() >= 3 => serve(Path::new(&args[2]), threads(3)),
        Some("end-beats") if args.len() >= 3 => end_beats(Path::new(&args[2]), threads(3)),
        Some("bandwidth") => answer_each_job(threads(2), checked),
        Some("duplicates") => duplicates(threads(2)),
        Some("detail") if args.len() == 3 => match detail(Path::new(&args[2])) {
            Ok(picture) => {
                println!("{picture}");
                ExitCode::SUCCESS
            }
            Err(why) => {
                eprintln!("music-analyse: {why}");
                ExitCode::FAILURE
            }
        },
        Some("checksum") if args.len() == 3 => match checksum(Path::new(&args[2])) {
            Ok(digest) => {
                println!("{digest}");
                ExitCode::SUCCESS
            }
            Err(why) => {
                eprintln!("music-analyse: {why}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn serve(model_path: &Path, threads: usize) -> ExitCode {
    match Model::load(model_path) {
        Ok(model) => answer_each_job(threads, |job| result(job, Some(&model))),
        Err(why) => stopped(&why),
    }
}

fn end_beats(network_path: &Path, threads: usize) -> ExitCode {
    match Network::load(network_path) {
        Ok(network) => answer_each_job(threads, |job| found_end_beats(job, &network)),
        Err(why) => stopped(&why),
    }
}

fn stopped(why: &str) -> ExitCode {
    eprintln!("music-analyse: {why}");
    ExitCode::FAILURE
}

fn answer_each_job(threads: usize, answer: impl Fn(&Job) -> Value + Sync) -> ExitCode {
    let (sender, receiver) = mpsc::channel::<Job>();
    let (receiver, out) = (Mutex::new(receiver), Mutex::new(std::io::stdout()));
    let say = |line: Value| {
        let mut out = out.lock().unwrap();
        writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
    };
    let work = || {
        loop {
            let job = receiver.lock().unwrap().recv();
            let Ok(job) = job else { break };
            if !say(answer(&job)) {
                break;
            }
        }
    };
    std::thread::scope(|scope| {
        let started = (0..threads)
            .filter(|n| {
                std::thread::Builder::new()
                    .name(format!("worker {n}"))
                    .stack_size(THREAD_STACK)
                    .spawn_scoped(scope, work)
                    .inspect_err(|why| eprintln!("music-analyse: thread {n} did not start: {why}"))
                    .is_ok()
            })
            .count();
        if started == 0 {
            return ExitCode::FAILURE;
        }
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Job>(&line) {
                Ok(job) => {
                    if sender.send(job).is_err() {
                        break;
                    }
                }
                Err(why) => {
                    say(json!({ "error": format!("unreadable job: {why}") }));
                }
            }
        }
        drop(sender);
        ExitCode::SUCCESS
    })
}

fn found_end_beats(job: &Job, network: &Network) -> Value {
    let path = Path::new(&job.path);
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<EndBeats, Failure> {
        end_beats_of_file(path, network).or_else(|failure| match failure {
            Failure::Unreadable(why) => {
                let (left, right) = ffmpeg_stereo(path).map_err(|_| Failure::Unreadable(why))?;
                end_beats_of_samples(&left, &right, FALLBACK_RATE, network)
            }
            other => Err(other),
        })
    }));
    match found {
        Ok(Ok(beats)) => json!({ "id": job.id, "endBeats": beats }),
        Ok(Err(failure)) => json!({ "id": job.id, "error": failure.to_string() }),
        Err(_) => json!({ "id": job.id, "error": "finding the beats failed" }),
    }
}

fn checked(job: &Job) -> Value {
    let outcome = std::panic::catch_unwind(|| music_analysis::bandwidth::reach_of_file(Path::new(&job.path)));
    match outcome {
        Ok(Ok(reach)) => json!({ "id": job.id, "bandwidth": Bandwidth { reach } }),
        Ok(Err(failure)) => json!({ "id": job.id, "error": failure.to_string() }),
        Err(_) => json!({ "id": job.id, "error": "the spectrum check failed" }),
    }
}

fn result(job: &Job, model: Option<&Model>) -> Value {
    if job.duration > MAX_SECONDS {
        return json!({ "id": job.id, "error": Failure::TooLong.to_string() });
    }
    let path = Path::new(&job.path);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        analyse_file(path, model).or_else(|failure| match failure {
            Failure::Unreadable(why) => through_ffmpeg(path, model).map_err(|_| Failure::Unreadable(why)),
            other => Err(other),
        })
    }));
    match outcome {
        Ok(Ok(found)) => stored(&job.id, &found),
        Ok(Err(failure)) => json!({ "id": job.id, "error": failure.to_string() }),
        Err(panic) => {
            let why = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            json!({ "id": job.id, "error": format!("the analysis failed: {why}") })
        }
    }
}

fn detail(path: &Path) -> Result<Value, Failure> {
    let picture = detail_file(path).or_else(|failure| match failure {
        Failure::Unreadable(why) => {
            let (left, right) = ffmpeg_stereo(path).map_err(|_| Failure::Unreadable(why))?;
            detail_samples(&left, &right, FALLBACK_RATE)
        }
        other => Err(other),
    })?;
    serde_json::to_value(picture).map_err(|e| Failure::Unreadable(e.to_string()))
}

fn through_ffmpeg(path: &Path, model: Option<&Model>) -> Result<Outcome, Failure> {
    let (left, right) = ffmpeg_stereo(path)?;
    analyse_samples(&left, &right, FALLBACK_RATE, model)
}

fn ffmpeg_stereo(path: &Path) -> Result<(Vec<f32>, Vec<f32>), Failure> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-ac", "2", "-ar", &FALLBACK_RATE.to_string(), "-"])
        .output()
        .map_err(|e| Failure::Unreadable(format!("ffmpeg: {e}")))?;
    if !output.status.success() {
        return Err(Failure::Unreadable(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let samples: Vec<f32> = output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    if samples.len() as f64 / 2.0 / FALLBACK_RATE as f64 > MAX_SECONDS {
        return Err(Failure::TooLong);
    }
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    let right: Vec<f32> = samples.iter().skip(1).step_by(2).copied().collect();
    Ok((left, right))
}

fn stored(id: &str, found: &Outcome) -> Value {
    let a = &found.analysis;
    json!({
        "id": id,
        "vector": found.vector.as_ref().map(|v| encode(&f32_bytes(v))),
        "levels": encode(&levels_f16(&a.levels)),
        "loudness": a.loudness.integrated,
        "lra": a.loudness.range,
        "duration": a.duration,
        "bpm": a.tempo.as_ref().map(|t| t.bpm),
        "beat_confidence": a.tempo.as_ref().map(|t| t.confidence),
        "beats": a.tempo.as_ref().map(|t| encode(&f32_bytes(&t.beats))),
        "key": a.key.as_ref().map(|k| k.tonic.clone()),
        "scale": a.key.as_ref().map(|k| k.scale.clone()),
        "key_strength": a.key.as_ref().map(|k| k.strength),
        "analysis": a,
    })
}

fn checksum(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .map(|t| t.id)
        .ok_or_else(|| format!("{}: no audio track", path.display()))?;
    let mut digest = Sha256::new();
    loop {
        match format.next_packet() {
            Ok(packet) if packet.track_id() == track => digest.update(&packet.data),
            Ok(_) => {}
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Ok(digest.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Deserialize)]
struct Listed {
    id: String,
    seconds: f64,
    fingerprint: String,
}

fn duplicates(threads: usize) -> ExitCode {
    let mut tracks = Vec::new();
    for (number, line) in std::io::stdin().lock().lines().enumerate() {
        let parsed = line
            .map_err(|e| e.to_string())
            .and_then(|l| serde_json::from_str::<Listed>(&l).map_err(|e| e.to_string()));
        match parsed {
            Ok(listed) => tracks.push(music_analysis::duplicates::Track {
                words: music_analysis::document::decode_u32(&listed.fingerprint),
                id: listed.id,
                seconds: listed.seconds,
            }),
            Err(why) => {
                eprintln!("music-analyse: line {}: {why}", number + 1);
                return ExitCode::FAILURE;
            }
        }
    }
    let groups: Vec<Vec<&str>> = music_analysis::duplicates::groups(&tracks, threads)
        .into_iter()
        .map(|g| g.into_iter().map(|i| tracks[i].id.as_str()).collect())
        .collect();
    println!("{}", json!({ "groups": groups }));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(path: &Path, seconds: f32) {
        let rate = 44_100u32;
        let n = (seconds * rate as f32) as usize;
        let mut data = Vec::with_capacity(n * 4);
        for i in 0..n {
            let v = ((i as f32 * 0.03).sin() * 8000.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data.len() as u32).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        for v in [
            16u32.to_le_bytes(),
            [1, 0, 2, 0],
            rate.to_le_bytes(),
            (rate * 4).to_le_bytes(),
            [4, 0, 16, 0],
        ] {
            f.write_all(&v).unwrap();
        }
        f.write_all(b"data").unwrap();
        f.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        f.write_all(&data).unwrap();
    }

    #[test]
    fn the_checksum_follows_the_audio_and_not_the_file_around_it() {
        let dir = std::env::temp_dir().join(format!("music-analyse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        wav(&a, 1.0);
        wav(&b, 1.5);
        let first = checksum(&a).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(checksum(&a).unwrap(), first);
        assert_ne!(checksum(&b).unwrap(), first);
        assert!(checksum(&dir.join("missing.wav")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_result_carries_the_stores_columns_and_the_document() {
        let dir = std::env::temp_dir().join(format!("music-analyse-job-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.wav");
        wav(&file, 3.0);
        let job = |path: &Path, duration: f64| Job {
            id: "t1".into(),
            path: path.to_string_lossy().into_owned(),
            duration,
        };
        let line = result(&job(&file, 3.0), None);
        assert_eq!(line["id"], "t1");
        assert!(line["vector"].is_null(), "no network, no vector");
        assert!((line["duration"].as_f64().unwrap() - 3.0).abs() < 1e-6);
        let levels = line["levels"].as_str().unwrap();
        assert_eq!(base64_len(levels), 30 * 2, "thirty half floats");
        assert_eq!(line["analysis"]["version"], music_analysis::VERSION);
        let missing = result(&job(&dir.join("missing.wav"), 3.0), None);
        assert!(
            missing["error"].as_str().unwrap().starts_with("could not read it"),
            "{missing}"
        );
        let long = result(&job(&file, MAX_SECONDS + 1.0), None);
        assert_eq!(long["error"], "too long to analyse");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn base64_len(text: &str) -> usize {
        text.len() / 4 * 3 - text.chars().rev().take_while(|c| *c == '=').count()
    }
}
