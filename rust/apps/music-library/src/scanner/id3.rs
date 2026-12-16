//! What symphonia does not give about an MP3: from its ID3 tag, the MusicBrainz recording id and
//! which comments have no description; from its first frame, a constant-bitrate length.

use std::fs::File;
use std::path::Path;

/// What symphonia does not give from an ID3 tag: the MusicBrainz recording id in its `UFID`
/// frame, and which comment frames have no description.
pub struct Frames {
    pub recording_id: Option<String>,
    pub comments: Vec<String>,
    /// The lyrics frames: each one's language and text, line breaks kept.
    pub lyrics: Vec<(String, String)>,
}

/// Text in one of ID3's four encodings, and where it ends.
fn text(encoding: u8, bytes: &[u8]) -> (String, usize) {
    let wide = matches!(encoding, 1 | 2);
    let end = if wide {
        (0..bytes.len() / 2)
            .map(|i| i * 2)
            .find(|&i| bytes[i] == 0 && bytes[i + 1] == 0)
            .unwrap_or(bytes.len() & !1)
    } else {
        bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())
    };
    let body = &bytes[..end];
    let text = match encoding {
        0 => body.iter().map(|b| *b as char).collect(),
        3 => String::from_utf8_lossy(body).into_owned(),
        _ => {
            let (big, start) = match body {
                [0xFF, 0xFE, ..] => (false, 2),
                [0xFE, 0xFF, ..] => (true, 2),
                _ => (encoding == 2, 0),
            };
            let units: Vec<u16> = body[start..]
                .chunks(2)
                .filter(|c| c.len() == 2)
                .map(|c| {
                    if big {
                        u16::from_be_bytes([c[0], c[1]])
                    } else {
                        u16::from_le_bytes([c[0], c[1]])
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
    };
    (text, (end + if wide { 2 } else { 1 }).min(bytes.len()))
}

pub fn frames(path: &Path) -> Option<Frames> {
    use std::io::Read as _;
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; 10];
    file.read_exact(&mut header).ok()?;
    if &header[..3] != b"ID3" || header[3] < 3 {
        return None;
    }
    let syncsafe = |b: &[u8]| b.iter().fold(0usize, |n, byte| (n << 7) | (*byte as usize & 0x7f));
    let mut tag = vec![0u8; syncsafe(&header[6..10])];
    file.read_exact(&mut tag).ok()?;
    let mut at = 0;
    if header[5] & 0x40 != 0 {
        let size = tag.get(..4).map(|b| {
            if header[3] >= 4 {
                syncsafe(b)
            } else {
                u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize + 4
            }
        })?;
        at = size;
    }
    let mut found = Frames {
        recording_id: None,
        comments: Vec::new(),
        lyrics: Vec::new(),
    };
    while at + 10 <= tag.len() {
        let id = &tag[at..at + 4];
        if id[0] == 0 {
            break;
        }
        let length = if header[3] >= 4 {
            syncsafe(&tag[at + 4..at + 8])
        } else {
            u32::from_be_bytes([tag[at + 4], tag[at + 5], tag[at + 6], tag[at + 7]]) as usize
        };
        let flags = tag[at + 9];
        let body = tag.get(at + 10..at + 10 + length)?;
        // Compressed, encrypted or unsynchronised frames are left to symphonia.
        let plain = flags & if header[3] >= 4 { 0x0F } else { 0xC0 } == 0;
        if plain && id == b"UFID" {
            let split = body.iter().position(|b| *b == 0)?;
            if &body[..split] == b"http://musicbrainz.org" {
                found.recording_id = std::str::from_utf8(&body[split + 1..])
                    .ok()
                    .map(|s| s.trim_end_matches('\0').to_string());
            }
        }
        if plain && id == b"COMM" && body.len() > 4 {
            let (description, used) = text(body[0], &body[4..]);
            if description.is_empty() {
                let (comment, _) = text(body[0], &body[4 + used..]);
                if !comment.is_empty() {
                    found.comments.push(comment);
                }
            }
        }
        if plain && id == b"USLT" && body.len() > 4 {
            let (_, used) = text(body[0], &body[4..]);
            let (lyrics, _) = text(body[0], &body[4 + used..]);
            let language = String::from_utf8_lossy(&body[1..4]).to_lowercase();
            let language = if language.chars().all(|c| c.is_ascii_lowercase()) {
                language
            } else {
                "xxx".into()
            };
            if !lyrics.trim().is_empty() {
                found.lyrics.push((language, lyrics));
            }
        }
        at += 10 + length;
    }
    Some(found)
}

/// Kilobits per second by bitrate index: MPEG-1 layers I, II and III, then MPEG-2 and 2.5 layer
/// I, then their layers II and III.
const BITRATES: [[u16; 15]; 5] = [
    [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

/// The length in bytes of the MPEG audio frame this header starts.
fn frame_length(header: &[u8]) -> Option<u64> {
    let kbps = frame_bitrate(header)? as u64;
    let (rate, samples) = frame_timing(header);
    let padded = ((header[2] >> 1) & 1) as u64;
    let layer_one = (header[1] >> 1) & 3 == 3;
    Some(samples / 8 * kbps * 1000 / rate + if layer_one { padded * 4 } else { padded })
}

/// The bitrate in an MPEG audio frame header, when the four bytes are one.
fn frame_bitrate(header: &[u8]) -> Option<u16> {
    let [a, b, c, _] = header else { return None };
    let (version, layer, index) = ((b >> 3) & 3, (b >> 1) & 3, (c >> 4) as usize);
    if *a != 0xFF
        || *b == 0xFF
        || b & 0xE0 != 0xE0
        || version == 1
        || layer == 0
        || index == 0
        || index == 15
        || (c >> 2) & 3 == 3
    {
        return None;
    }
    let table = match (version == 3, layer) {
        (true, 3) => 0,
        (true, 2) => 1,
        (true, _) => 2,
        (false, 3) => 3,
        (false, _) => 4,
    };
    Some(BITRATES[table][index])
}

/// The sample rate and samples per frame in an MPEG audio frame header.
fn frame_timing(header: &[u8]) -> (u64, u64) {
    let (version, layer) = ((header[1] >> 3) & 3, (header[1] >> 1) & 3);
    let rates = match version {
        3 => [44100, 48000, 32000],
        2 => [22050, 24000, 16000],
        _ => [11025, 12000, 8000],
    };
    let samples = match layer {
        3 => 384,
        1 if version != 3 => 576,
        _ => 1152,
    };
    (rates[((header[2] >> 2) & 3) as usize], samples)
}

fn be32(bytes: &[u8], at: usize) -> u64 {
    bytes
        .get(at..at + 4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64)
}

/// An MP3's length in milliseconds and its bitrate, as TagLib reads them: from a Xing, Info or
/// VBRI header's frame and byte counts, else as constant bitrate from the size of the audio up
/// to its last whole frame and the first frame's bitrate.
pub fn length(path: &Path) -> Option<(i64, i64)> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len() as usize;
    let mut header = [0u8; 10];
    file.read_exact(&mut header).ok()?;
    let syncsafe = |b: &[u8]| b.iter().fold(0usize, |n, byte| (n << 7) | (*byte as usize & 0x7f));
    let start = if &header[..3] == b"ID3" {
        10 + syncsafe(&header[6..10]) + if header[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    };
    let mut head = vec![0u8; 1 << 16];
    file.seek(SeekFrom::Start(start as u64)).ok()?;
    let read = file.read(&mut head).ok()?;
    head.truncate(read);
    let offset = (0..head.len().saturating_sub(4)).find(|&i| frame_bitrate(&head[i..i + 4]).is_some())?;
    let kbps = frame_bitrate(&head[offset..offset + 4])? as i64;
    let (rate, samples) = frame_timing(&head[offset..offset + 4]);
    let frame = &head[offset..head.len().min(offset + 200)];
    let counted = |frames: u64, bytes: u64| {
        let length = (samples * 1000) as f64 / rate as f64 * frames as f64;
        (frames > 0 && bytes > 0).then(|| (length.round() as i64, (bytes as f64 * 8.0 / length).round() as i64))
    };
    if let Some(at) =
        (4..frame.len().min(64).saturating_sub(4)).find(|&i| matches!(&frame[i..i + 4], b"Xing" | b"Info"))
    {
        let flags = be32(frame, at + 4);
        let frames = if flags & 1 != 0 { be32(frame, at + 8) } else { 0 };
        let bytes = if flags & 2 != 0 {
            be32(frame, at + 8 + 4 * (flags & 1) as usize)
        } else {
            0
        };
        if let Some(found) = counted(frames, bytes) {
            return Some(found);
        }
    } else if frame.get(36..40) == Some(b"VBRI")
        && let Some(found) = counted(be32(frame, 50), be32(frame, 46))
    {
        return Some(found);
    }
    let mut tail = [0u8; 160];
    if size < tail.len() {
        return None;
    }
    file.seek(SeekFrom::Start((size - tail.len()) as u64)).ok()?;
    file.read_exact(&mut tail).ok()?;
    let (mut end, mut at) = (size, tail.len());
    if &tail[at - 128..at - 125] == b"TAG" {
        (end, at) = (end - 128, at - 128);
    }
    if &tail[at - 32..at - 24] == b"APETAGEX" {
        let footer = &tail[at - 20..at - 16];
        end = end.saturating_sub(u32::from_le_bytes([footer[0], footer[1], footer[2], footer[3]]) as usize + 32);
    }
    // The last frame is the one a whole frame of the same kind comes before.
    let first = start + offset;
    let span = end.saturating_sub(first).min(1 << 17);
    let mut last = vec![0u8; span];
    file.seek(SeekFrom::Start((end - span) as u64)).ok()?;
    file.read_exact(&mut last).ok()?;
    let same = |a: &[u8], b: &[u8]| (a[1] >> 1) & 0x0F == (b[1] >> 1) & 0x0F && (a[2] >> 2) & 3 == (b[2] >> 2) & 3;
    let audio_end = (0..span.saturating_sub(3))
        .rev()
        .find_map(|i| {
            let next = i + frame_length(&last[i..i + 4])? as usize;
            let header = last.get(next..next + 4)?;
            let length = frame_length(header)?;
            same(&last[i..i + 4], header).then_some((end - span + next) as u64 + length)
        })
        .unwrap_or(end as u64);
    let length = audio_end.checked_sub(first as u64)? as f64;
    Some(((length * 8.0 / kbps as f64).round() as i64, kbps))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_without_a_description_and_lyrics_with_their_line_breaks_are_read() {
        let frame = |id: &[u8], body: &[u8]| -> Vec<u8> {
            let mut bytes = id.to_vec();
            bytes.extend((body.len() as u32).to_be_bytes());
            bytes.extend([0, 0]);
            bytes.extend(body);
            bytes
        };
        let mut frames = frame(b"COMM", b"\0engID3v1 Comment\0Short");
        frames.extend(frame(b"COMM", b"\0eng\0Comment A"));
        frames.extend(frame(b"USLT", b"\0eng\0Line A\r\nLine B"));
        let size = frames.len();
        let mut tag = b"ID3\x03\0\0".to_vec();
        tag.extend([
            (size >> 21) as u8 & 0x7f,
            (size >> 14) as u8 & 0x7f,
            (size >> 7) as u8 & 0x7f,
            size as u8 & 0x7f,
        ]);
        tag.extend(frames);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("song.mp3");
        std::fs::write(&path, &tag).unwrap();
        let found = frames_of(&path);
        assert_eq!(found.comments, ["Comment A"]);
        assert_eq!(found.lyrics, [("eng".to_string(), "Line A\r\nLine B".to_string())]);
    }

    fn frames_of(path: &Path) -> Frames {
        frames(path).unwrap()
    }

    #[test]
    fn an_mp3_length_comes_from_its_vbr_header_else_its_size_and_first_frame() {
        assert_eq!(frame_bitrate(&[0xFF, 0xFB, 0x90, 0x64]), Some(128));
        assert_eq!(frame_bitrate(&[0xFF, 0xFB, 0xF0, 0x64]), None);
        let folder = tempfile::tempdir().unwrap();
        let mut audio = vec![b'I', b'D', b'3', 3, 0, 0, 0, 0, 0, 10];
        audio.extend([0u8; 10]);
        // 40 frames of 1044 bytes at 320 kbps, then bytes that are not audio.
        let mut stream = Vec::new();
        for _ in 0..40 {
            let mut frame = vec![0xFF, 0xFB, 0xE0, 0x00];
            frame.resize(1044, 0);
            stream.extend(frame);
        }
        stream.extend([0u8; 500]);
        audio.extend(&stream);
        audio.extend(b"TAG");
        audio.extend([0u8; 125]);
        let plain = folder.path().join("song.mp3");
        std::fs::write(&plain, &audio).unwrap();
        assert_eq!(length(&plain), Some((1044, 320)));
        // An Info header counting 40 frames and their bytes.
        stream[40..44].copy_from_slice(b"Info");
        stream[44..48].copy_from_slice(&3u32.to_be_bytes());
        stream[48..52].copy_from_slice(&40u32.to_be_bytes());
        stream[52..56].copy_from_slice(&41_760u32.to_be_bytes());
        let tagged = folder.path().join("info.mp3");
        std::fs::write(&tagged, [&audio[..20], &stream[..]].concat()).unwrap();
        assert_eq!(length(&tagged), Some((1045, 320)));
    }
}
