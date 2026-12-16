//! A FLAC file's metadata blocks, read as TagLib reads them: the stream's properties, the Vorbis
//! comments and the pictures, and where the audio starts. Only the blocks are read, not the
//! audio, and a damaged block after the comments does not stop the rest being read.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Default)]
pub struct Flac {
    pub sample_rate: i64,
    pub channels: i64,
    pub bits_per_sample: i64,
    pub samples: u64,
    /// The comments' keys and values, in order.
    pub comments: Vec<(String, String)>,
    /// The front cover, else the first picture, when one could be read.
    pub picture: Option<Vec<u8>>,
    /// Whether the file has a picture block at all.
    pub has_picture: bool,
    /// The bytes of audio: from the end of the blocks to the end of the file, less an ID3v1 tag.
    pub stream_length: u64,
}

fn be(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |n, b| (n << 8) | *b as u64)
}

fn le32(bytes: &[u8], at: usize) -> Option<usize> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

fn comments(body: &[u8]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let Some(vendor) = le32(body, 0) else { return found };
    let mut at = 4 + vendor;
    let Some(count) = le32(body, at) else { return found };
    at += 4;
    for _ in 0..count {
        let Some(length) = le32(body, at) else { break };
        let Some(entry) = body.get(at + 4..at + 4 + length) else {
            break;
        };
        at += 4 + length;
        let text = String::from_utf8_lossy(entry);
        if let Some((key, value)) = text.split_once('=') {
            found.push((key.to_string(), value.to_string()));
        }
    }
    found
}

/// The picture's type and bytes, when the block is whole.
fn picture(body: &[u8]) -> Option<(u64, Vec<u8>)> {
    let kind = be(body.get(0..4)?);
    let mime = be(body.get(4..8)?) as usize;
    let at = 8 + mime;
    let description = be(body.get(at..at + 4)?) as usize;
    let at = at + 4 + description + 16;
    let length = be(body.get(at..at + 4)?) as usize;
    Some((kind, body.get(at + 4..at + 4 + length)?.to_vec()))
}

/// The file's blocks, or nothing when it is not a FLAC file.
pub fn read(path: &Path) -> Option<Flac> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut head = [0u8; 10];
    file.read_exact(&mut head).ok()?;
    let mut start = 0u64;
    if &head[..3] == b"ID3" {
        let syncsafe = head[6..10].iter().fold(0u64, |n, b| (n << 7) | (*b as u64 & 0x7f));
        start = 10 + syncsafe + if head[5] & 0x10 != 0 { 10 } else { 0 };
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).ok()?;
    if &magic != b"fLaC" {
        return None;
    }
    let mut found = Flac::default();
    let mut front = None;
    let mut at = start + 4;
    loop {
        let mut header = [0u8; 4];
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let (last, kind, length) = (header[0] & 0x80 != 0, header[0] & 0x7f, be(&header[1..4]));
        at += 4 + length;
        // Only the blocks read here are loaded; the rest are passed over.
        if matches!(kind, 0 | 4 | 6) && length > 0 {
            let mut body = vec![0u8; length as usize];
            if file.read_exact(&mut body).is_err() {
                break;
            }
            match kind {
                0 if body.len() >= 18 => {
                    found.sample_rate = (be(&body[10..13]) >> 4) as i64;
                    found.channels = ((body[12] >> 1) & 7) as i64 + 1;
                    found.bits_per_sample = ((((body[12] & 1) << 4) | (body[13] >> 4)) + 1) as i64;
                    found.samples = be(&body[13..18]) & 0xF_FFFF_FFFF;
                }
                4 => found.comments.extend(comments(&body)),
                6 => {
                    found.has_picture = true;
                    if let Some((kind, bytes)) = picture(&body) {
                        if kind == 3 {
                            front = Some(bytes);
                        } else if found.picture.is_none() {
                            found.picture = Some(bytes);
                        }
                    }
                }
                _ => {}
            }
        } else if file.seek(SeekFrom::Start(at)).is_err() {
            break;
        }
        if last || at >= size {
            break;
        }
    }
    if front.is_some() {
        found.picture = front;
    }
    let mut end = size;
    let mut tail = [0u8; 3];
    if size >= 128
        && file.seek(SeekFrom::Start(size - 128)).is_ok()
        && file.read_exact(&mut tail).is_ok()
        && &tail == b"TAG"
    {
        end -= 128;
    }
    found.stream_length = end.saturating_sub(at);
    (found.sample_rate > 0).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(kind: u8, last: bool, body: &[u8]) -> Vec<u8> {
        let length = body.len() as u32;
        let mut bytes = vec![kind | if last { 0x80 } else { 0 }];
        bytes.extend(&length.to_be_bytes()[1..]);
        bytes.extend(body);
        bytes
    }

    #[test]
    fn the_blocks_give_the_stream_the_comments_and_the_picture() {
        let mut info = vec![0u8; 34];
        // 44100 Hz, 2 channels, 16 bits, 441000 samples.
        info[10..14].copy_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]);
        info[14..18].copy_from_slice(&441_000u32.to_be_bytes());
        let mut vorbis = Vec::new();
        vorbis.extend(4u32.to_le_bytes());
        vorbis.extend(b"test");
        vorbis.extend(2u32.to_le_bytes());
        for entry in ["TITLE=Song A", "artist=Test Artist"] {
            vorbis.extend((entry.len() as u32).to_le_bytes());
            vorbis.extend(entry.as_bytes());
        }
        let mut cover = Vec::new();
        cover.extend(3u32.to_be_bytes());
        cover.extend(9u32.to_be_bytes());
        cover.extend(b"image/png");
        cover.extend(0u32.to_be_bytes());
        cover.extend([0u8; 16]);
        cover.extend(3u32.to_be_bytes());
        cover.extend([1, 2, 3]);
        let mut bytes = b"fLaC".to_vec();
        bytes.extend(block(0, false, &info));
        bytes.extend(block(4, false, &vorbis));
        bytes.extend(block(6, true, &cover));
        let audio_start = bytes.len();
        bytes.extend([0u8; 1000]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("song.flac");
        std::fs::write(&path, &bytes).unwrap();
        let flac = read(&path).unwrap();
        assert_eq!(
            (flac.sample_rate, flac.channels, flac.bits_per_sample, flac.samples),
            (44100, 2, 16, 441_000)
        );
        assert_eq!(
            flac.comments,
            [
                ("TITLE".into(), "Song A".into()),
                ("artist".into(), "Test Artist".into())
            ]
        );
        assert_eq!(flac.picture, Some(vec![1, 2, 3]));
        assert_eq!(flac.stream_length, (bytes.len() - audio_start) as u64);
    }
}
