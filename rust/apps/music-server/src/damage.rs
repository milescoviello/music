use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Instant;

use serde_json::json;

use crate::config::Config;
use crate::kept::replace;
use crate::library::{self, Snapshot};
use crate::lyrics::checksum::audio_start;
use crate::numbers::rounded;
use crate::times::now;

const BLOCK: usize = 1 << 16;
const BLOCKS_IN_A_RUN: u64 = 16;

#[derive(Debug, PartialEq)]
struct Zeros {
    from: u64,
    bytes: u64,
}

/// Real audio never holds a megabyte of zeros, as silence still encodes as frames with headers, but a
/// copy that stopped and was padded out does. What is before the audio can be zeros by design.
fn zeros(path: &Path) -> std::io::Result<Option<Zeros>> {
    let mut file = File::open(path)?;
    let start = audio_start(&mut file)?;
    let mut at = start - start % BLOCK as u64;
    file.seek(SeekFrom::Start(at))?;
    let mut block = Vec::with_capacity(BLOCK);
    let mut found: Option<Zeros> = None;
    let mut run = 0;
    loop {
        block.clear();
        let read = (&mut file).take(BLOCK as u64).read_to_end(&mut block)? as u64;
        if read == 0 {
            return Ok(found);
        }
        run = if block.len() == BLOCK && at >= start && block.iter().all(|byte| *byte == 0) {
            run + 1
        } else {
            0
        };
        if run == BLOCKS_IN_A_RUN {
            let bytes = BLOCKS_IN_A_RUN * BLOCK as u64;
            let from = at + BLOCK as u64 - bytes;
            found.get_or_insert(Zeros { from, bytes: 0 }).bytes += bytes;
        } else if run > BLOCKS_IN_A_RUN
            && let Some(found) = &mut found
        {
            found.bytes += BLOCK as u64;
        }
        at += read;
    }
}

pub fn scan(config: &Config) -> Result<(), String> {
    let tracks = {
        let snapshot = Snapshot::of(&config.library_db)?;
        library::read(&snapshot.connection, config).map_err(|e| e.to_string())?
    };
    let started = Instant::now();
    let (mut damaged, mut unreadable) = (Vec::new(), Vec::new());
    for (at, track) in tracks.iter().enumerate() {
        let path = Path::new(&track.path);
        match zeros(path).and_then(|zeros| Ok((zeros, path.metadata()?.len()))) {
            Ok((Some(zeros), size)) => {
                println!("damaged: {} ({} MB of zeros)", track.path, zeros.bytes >> 20);
                damaged.push(
                    json!({"id": track.id, "path": track.path, "artist": track.artist, "title": track.title,
                    "zerosFrom": zeros.from, "zeroBytes": zeros.bytes, "size": size,
                    "share": rounded(zeros.bytes as f64 / size as f64, 3)}),
                );
            }
            Ok(_) => {}
            Err(error) => {
                unreadable.push(json!({"id": track.id, "path": track.path, "error": error.to_string()}));
            }
        }
        if (at + 1) % 1000 == 0 {
            println!("{} of {} read, {} damaged", at + 1, tracks.len(), damaged.len());
        }
    }
    println!(
        "done: {} read, {} damaged, {} unreadable",
        tracks.len(),
        damaged.len(),
        unreadable.len()
    );
    let hours = rounded(started.elapsed().as_secs_f64() / 3600.0, 2);
    let report = json!({"read": tracks.len(), "damaged": damaged, "unreadable": unreadable, "hours": hours,
        "finished": now()});
    let path = config.data.join("damage-report.json");
    let text = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    replace(&path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEGABYTE: usize = 1 << 20;

    fn flac(folder: &Path, padding: usize, audio: &[u8]) -> Option<Zeros> {
        let path = folder.join("song.flac");
        let mut bytes = b"fLaC\x00\x00\x00\x22".to_vec();
        bytes.extend([0; 34]);
        bytes.push(0x81);
        bytes.extend(&(padding as u32).to_be_bytes()[1..]);
        bytes.extend(vec![0; padding]);
        bytes.extend(audio);
        std::fs::write(&path, bytes).unwrap();
        zeros(&path).unwrap()
    }

    #[test]
    fn only_long_zeros_where_the_audio_should_be_are_damage() {
        let folder = tempfile::tempdir().unwrap();
        let sound = b"\xff\xf8audio".repeat(50_000);
        let cut = [&sound[..], &vec![0; 3 * MEGABYTE], &sound].concat();
        let found = flac(folder.path(), 4096, &cut).unwrap();
        assert!(found.from >= sound.len() as u64 && found.bytes >= 2 * MEGABYTE as u64);
        assert_eq!(flac(folder.path(), 3 * MEGABYTE, &sound), None);
        let quiet = [&b"\xff\xf8"[..], &vec![0; 3 * BLOCK]].concat().repeat(20);
        assert_eq!(flac(folder.path(), 100, &quiet), None);
    }
}
