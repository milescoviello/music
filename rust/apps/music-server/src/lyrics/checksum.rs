use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

use sha2::{Digest, Sha256};

use super::flac;

const ID3V1: u64 = 128;
const APE_FOOTER: u64 = 32;
const APE_HAS_HEADER: u32 = 0x8000_0000;

pub fn filled<const N: usize>(file: &mut File, at: u64) -> std::io::Result<Option<[u8; N]>> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(at))?;
    match file.read_exact(&mut bytes) {
        Ok(()) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn after_id3(file: &mut File) -> std::io::Result<u64> {
    let Some(header) = filled::<10>(file, 0)?.filter(|header| header.starts_with(b"ID3")) else {
        return Ok(0);
    };
    let size = header[6..]
        .iter()
        .fold(0, |size, byte| (size << 7) | u64::from(byte & 0x7f));
    let footer = if header[5] & 0x10 != 0 { 10 } else { 0 };
    Ok(10 + size + footer)
}

fn after_metadata(file: &mut File, mark: u64) -> std::io::Result<Option<u64>> {
    let blocks = flac::metadata(file, mark)?;
    Ok(blocks.and_then(|blocks| blocks.last().map(flac::Block::end)))
}

pub fn audio_start(file: &mut File) -> std::io::Result<u64> {
    let start = after_id3(file)?;
    if filled::<4>(file, start)? == Some(flac::MARK) {
        return Ok(after_metadata(file, start)?.unwrap_or(start));
    }
    Ok(start)
}

fn tags_at_the_end(file: &mut File, size: u64) -> std::io::Result<u64> {
    let mut tags = 0;
    if size >= ID3V1 && filled::<3>(file, size - ID3V1)? == Some(*b"TAG") {
        tags = ID3V1;
    }
    if size - tags >= APE_FOOTER
        && let Some(footer) = filled::<32>(file, size - tags - APE_FOOTER)?
        && footer.starts_with(b"APETAGEX")
    {
        let number = |at: usize| u32::from_le_bytes([footer[at], footer[at + 1], footer[at + 2], footer[at + 3]]);
        tags += u64::from(number(12));
        if number(20) & APE_HAS_HEADER != 0 {
            tags += APE_FOOTER;
        }
    }
    Ok(tags)
}

/// What must not change when tags do. FLAC and MP3 keep their tags around the audio, so theirs is
/// the bytes between; an MP4 has them in the middle, so the worker reads its audio packets.
pub fn of_audio(path: &Path, worker: &Path) -> Result<String, String> {
    match of_frames(path).map_err(|e| e.to_string())? {
        Some(digest) => Ok(digest),
        None => of_packets(path, worker),
    }
}

fn of_frames(path: &Path) -> std::io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let tagged = after_id3(&mut file)?;
    let (start, end) = match filled::<4>(&mut file, tagged)? {
        Some(flac::MARK) => match after_metadata(&mut file, tagged)? {
            Some(start) => (start, size),
            None => return Ok(None),
        },
        Some([0xff, second, ..]) if second & 0xe0 == 0xe0 => (tagged, size - tags_at_the_end(&mut file, size)?),
        _ => return Ok(None),
    };
    file.seek(SeekFrom::Start(start))?;
    let mut digest = Sha256::new();
    std::io::copy(&mut file.take(end.saturating_sub(start)), &mut digest)?;
    Ok(Some(format!("{:x}", digest.finalize())))
}

fn of_packets(path: &Path, worker: &Path) -> Result<String, String> {
    let done = Command::new(worker)
        .arg("checksum")
        .arg(path)
        .output()
        .map_err(|e| format!("{}: {e}", worker.display()))?;
    if done.status.success() {
        Ok(String::from_utf8_lossy(&done.stdout).trim().to_string())
    } else {
        Err(format!(
            "the audio could not be read to check it: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        ))
    }
}
