use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use serde_json::value::RawValue;

use crate::config::Config;
use crate::spectrograms::packed;
use crate::store::{Analysed, Job};

pub const NO_ANSWER: &str = r#"{"error": "no answer from the worker"}"#;

fn started(config: &Config, arguments: &[&str]) -> std::io::Result<Child> {
    Command::new("nice")
        .args(["-n", "19"])
        .arg(&config.analyser)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
}

pub fn each_line(
    config: &Config,
    arguments: &[&str],
    lines: impl Iterator<Item = String> + Send,
    mut take: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut child = started(config, arguments).map_err(|e| format!("the analyser did not start: {e}"))?;
    let mut input = child.stdin.take().ok_or("the analyser has no input")?;
    let output = child.stdout.take().ok_or("the analyser has no output")?;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for line in lines {
                if writeln!(input, "{line}").is_err() {
                    break;
                }
            }
        });
        for line in BufReader::new(output).lines() {
            take(&line.map_err(|e| e.to_string())?)?;
        }
        Ok::<(), String>(())
    })?;
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("the analyser stopped: {status}")),
        Err(error) => Err(error.to_string()),
    }
}

pub fn asked(
    config: &Config,
    arguments: &[&str],
    name: &str,
    tracks: &[(String, String)],
) -> Result<Vec<(String, String)>, String> {
    let lines = tracks
        .iter()
        .map(|(id, path)| json!({"id": id, "path": path}).to_string());
    let mut found: HashMap<String, String> = HashMap::new();
    each_line(config, arguments, lines, |line| {
        if let Some((id, answer)) = answered(line, name) {
            found.insert(id, answer);
        }
        Ok(())
    })?;
    Ok(tracks
        .iter()
        .map(|(id, _)| (id.clone(), found.remove(id).unwrap_or_else(|| NO_ANSWER.to_string())))
        .collect())
}

fn answered(line: &str, name: &str) -> Option<(String, String)> {
    let answer: HashMap<String, Box<RawValue>> = serde_json::from_str(line).ok()?;
    let id: String = serde_json::from_str(answer.get("id")?.get()).ok()?;
    let found = answer
        .get(name)
        .map(|found| found.get())
        .filter(|found| found.starts_with('{'));
    let kept = match found {
        Some(found) => found.to_string(),
        None => {
            let why = answer
                .get("error")
                .and_then(|why| serde_json::from_str::<String>(why.get()).ok());
            json!({"error": why.unwrap_or_else(|| "None".into())}).to_string()
        }
    };
    Some((id, kept))
}

#[derive(Deserialize)]
struct Line {
    id: Option<String>,
    error: Option<String>,
    vector: Option<String>,
    levels: Option<String>,
    loudness: Option<f64>,
    lra: Option<f64>,
    duration: Option<f64>,
    bpm: Option<f64>,
    beat_confidence: Option<f64>,
    beats: Option<String>,
    key: Option<String>,
    scale: Option<String>,
    key_strength: Option<f64>,
    analysis: Option<Box<RawValue>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Kept {
    vocals: Option<Value>,
    fingerprint: Option<Value>,
    bandwidth: Option<Value>,
}

impl Kept {
    pub fn read(document: &[u8]) -> Result<Kept, String> {
        serde_json::from_slice(document).map_err(|e| e.to_string())
    }

    pub fn voice(&self) -> (Option<f64>, Option<i64>) {
        let Some(vocals) = self.vocals.as_ref() else {
            return (None, None);
        };
        match vocals["instrumental"].as_bool() {
            Some(instrumental) => (vocals["share"].as_f64(), Some(i64::from(instrumental))),
            None => (None, None),
        }
    }

    pub fn print(&self) -> Vec<u8> {
        let data = self.fingerprint.as_ref().and_then(|print| print["data"].as_str());
        data.and_then(|data| STANDARD.decode(data).ok()).unwrap_or_default()
    }

    fn bandwidth(&self) -> Option<String> {
        self.bandwidth
            .as_ref()
            .filter(|check| check.is_object())
            .map(Value::to_string)
    }
}

pub enum Outcome {
    Found(String, Box<Analysed>),
    Failed(String, String),
    Remark(String),
}

pub fn outcome(line: &str) -> Result<Outcome, String> {
    let line: Line = serde_json::from_str(line).map_err(|e| format!("the analyser's line would not read: {e}"))?;
    let (id, error) = match (line.id, line.error) {
        (Some(id), None) => (id, None),
        (Some(id), Some(error)) => (id, Some(error)),
        (None, error) => return Ok(Outcome::Remark(error.unwrap_or_default())),
    };
    if let Some(error) = error {
        return Ok(Outcome::Failed(id, error));
    }
    let bytes = |text: Option<String>| -> Result<Option<Vec<u8>>, String> {
        text.map(|text| STANDARD.decode(text).map_err(|e| e.to_string()))
            .transpose()
    };
    let mut found = Analysed {
        vector: bytes(line.vector)?,
        levels: bytes(line.levels)?,
        beats: bytes(line.beats)?,
        loudness: line.loudness,
        range: line.lra,
        heard: line.duration,
        bpm: line.bpm,
        confidence: line.beat_confidence,
        key: line.key,
        scale: line.scale,
        key_strength: line.key_strength,
        ..Analysed::default()
    };
    if let Some(document) = line.analysis {
        let kept = Kept::read(document.get().as_bytes())?;
        (found.voice, found.instrumental) = kept.voice();
        found.print = Some(kept.print());
        found.bandwidth = kept.bandwidth();
        found.document = Some(packed(document.get().as_bytes()).map_err(|e| e.to_string())?);
    }
    Ok(Outcome::Found(id, Box::new(found)))
}

pub fn job_line(job: &Job) -> String {
    json!({"id": job.id, "path": job.path, "duration": job.duration}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spectrograms::unpacked;

    #[test]
    fn a_finished_track_becomes_the_stores_columns() {
        let line = json!({
            "id": "a", "vector": STANDARD.encode([1, 2]), "levels": STANDARD.encode([3]), "loudness": -9.5, "lra": 4.0,
            "duration": 12.5, "bpm": 120.0, "beat_confidence": 3.1, "beats": null, "key": "A", "scale": "minor",
            "key_strength": 0.7,
            "analysis": {"vocals": {"instrumental": true, "share": 0.1}, "fingerprint": {"data": STANDARD.encode([9, 9])},
                         "bandwidth": {"reach": {"kind": "full"}}},
        });
        let Ok(Outcome::Found(id, found)) = outcome(&line.to_string()) else {
            panic!("a finished track");
        };
        assert_eq!((id.as_str(), found.vector.as_deref()), ("a", Some(&[1u8, 2][..])));
        assert_eq!((found.voice, found.instrumental), (Some(0.1), Some(1)));
        assert_eq!(found.print.as_deref(), Some(&[9u8, 9][..]));
        assert_eq!(found.bandwidth.as_deref(), Some(r#"{"reach":{"kind":"full"}}"#));
        let document: Value = serde_json::from_slice(&unpacked(&found.document.unwrap()).unwrap()).unwrap();
        assert_eq!(document, line["analysis"]);
    }

    #[test]
    fn a_failure_and_a_remark_are_told_apart() {
        assert!(
            matches!(outcome(r#"{"id":"a","error":"no audio"}"#), Ok(Outcome::Failed(id, why)) if id == "a" && why == "no audio")
        );
        assert!(
            matches!(outcome(r#"{"error":"unreadable job"}"#), Ok(Outcome::Remark(why)) if why == "unreadable job")
        );
        assert!(outcome("not json").is_err());
    }

    #[test]
    fn a_check_is_kept_as_the_worker_wrote_it_or_with_its_error() {
        let check = |line: &str| answered(line, "bandwidth");
        assert_eq!(
            check(r#"{"id":"a","bandwidth":{"reach":{"cutoff_hz":16000.0}}}"#),
            Some(("a".into(), r#"{"reach":{"cutoff_hz":16000.0}}"#.into()))
        );
        assert_eq!(
            check(r#"{"id":"b","error":"unreadable"}"#),
            Some(("b".into(), r#"{"error":"unreadable"}"#.into()))
        );
        assert_eq!(check("not json"), None);
        assert_eq!(check(r#"{"error":"unreadable job"}"#), None);
    }
}
