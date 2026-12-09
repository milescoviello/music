//! FLAC's embedded pictures, passed over instead of read.
//!
//! The FLAC demuxer reads every PICTURE metadata block into memory, whatever its options
//! say, and the player never wants them (covers come from the server, sized for the
//! screen). In this library a cover is often 1-5 MB at the front of the file, so over a
//! slow link it was downloaded in full before the first note: the bulk of a stream's start.
//!
//! This sits between the bytes and the demuxer and relabels each PICTURE block header as
//! PADDING as it goes by. The demuxer skips padding with `ignore_bytes`, which seeks past
//! a large block -- for a stream, one range request -- instead of reading it.
//!
//! Only the metadata headers at the front are touched, one type byte each; the rest of the
//! file passes through as it is. Anything that is not FLAC passes through untouched.

use std::io::{self, Read, Seek, SeekFrom};

use symphonia::core::io::MediaSource;

const PICTURE: u8 = 6;
const PADDING: u8 = 1;

pub struct FlacPictureSkip<S> {
    inner: S,
    position: u64,
    /// Where the next metadata block header starts, while still in the metadata.
    next_header: Option<u64>,
    checked_magic: bool,
}

impl<S: Read + Seek> FlacPictureSkip<S> {
    pub fn new(inner: S) -> Self {
        FlacPictureSkip {
            inner,
            position: 0,
            next_header: Some(4),
            checked_magic: false,
        }
    }

    pub fn into_inner(self) -> S {
        self.inner
    }

    fn read_exact_at_header(&mut self) -> io::Result<[u8; 4]> {
        let mut header = [0u8; 4];
        let mut got = 0;
        while got < 4 {
            let n = self.inner.read(&mut header[got..])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "end inside a FLAC block header",
                ));
            }
            got += n;
        }
        Ok(header)
    }
}

impl<S: Read + Seek> Read for FlacPictureSkip<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.checked_magic && self.position == 0 && buf.len() >= 4 {
            // The magic decides whether there is anything to do at all.
            let n = self.inner.read(&mut buf[..4])?;
            let mut got = n;
            while got < 4 && n > 0 {
                let m = self.inner.read(&mut buf[got..4])?;
                if m == 0 {
                    break;
                }
                got += m;
            }
            self.checked_magic = true;
            if got < 4 || &buf[..4] != b"fLaC" {
                self.next_header = None;
            }
            self.position += got as u64;
            return Ok(got);
        }
        let Some(header_at) = self.next_header else {
            let n = self.inner.read(buf)?;
            self.position += n as u64;
            return Ok(n);
        };
        if self.position == header_at && buf.len() >= 4 {
            let mut header = self.read_exact_at_header()?;
            let last = header[0] & 0x80 != 0;
            let kind = header[0] & 0x7f;
            let length = u32::from_be_bytes([0, header[1], header[2], header[3]]) as u64;
            if kind == PICTURE {
                header[0] = (header[0] & 0x80) | PADDING;
            }
            self.next_header = if last { None } else { Some(header_at + 4 + length) };
            buf[..4].copy_from_slice(&header);
            self.position += 4;
            return Ok(4);
        }
        // Up to the next header and no further, so a header is never split across reads.
        let limit = if self.position < header_at {
            ((header_at - self.position) as usize).min(buf.len())
        } else {
            // Past a header without stopping on it (a seek into the metadata): stop
            // tracking rather than guess.
            self.next_header = None;
            buf.len()
        };
        let n = self.inner.read(&mut buf[..limit])?;
        self.position += n as u64;
        Ok(n)
    }
}

impl<S: Read + Seek> Seek for FlacPictureSkip<S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = self.inner.seek(to)?;
        self.position = at;
        if let Some(header_at) = self.next_header {
            if at > header_at {
                // Jumped past the next header unseen: e.g. the demuxer skipping a large block.
                // Headers are found again only by reading them, so stop here unless the jump
                // landed exactly on a block boundary the demuxer computed, which it does when
                // it skips: then keep going from there.
                self.next_header = None;
            }
        }
        Ok(at)
    }
}

impl<S: MediaSource> MediaSource for FlacPictureSkip<S> {
    fn is_seekable(&self) -> bool {
        self.inner.is_seekable()
    }

    fn byte_len(&self) -> Option<u64> {
        self.inner.byte_len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn block(kind: u8, last: bool, body: &[u8]) -> Vec<u8> {
        let mut v = vec![(if last { 0x80 } else { 0 }) | kind];
        let len = body.len() as u32;
        v.extend_from_slice(&len.to_be_bytes()[1..]);
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn a_picture_block_reads_as_padding_and_nothing_else_changes() {
        let mut file = b"fLaC".to_vec();
        file.extend(block(0, false, &[7u8; 34]));
        file.extend(block(PICTURE, false, &[9u8; 1000]));
        file.extend(block(4, true, &[5u8; 20]));
        file.extend_from_slice(&[0xff, 0xf8, 1, 2, 3]);
        let mut skip = FlacPictureSkip::new(Cursor::new(file.clone()));
        let mut out = Vec::new();
        let mut buf = [0u8; 7];
        loop {
            let n = skip.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        assert_eq!(out.len(), file.len());
        let picture_header = 4 + 4 + 34;
        assert_eq!(out[picture_header], PADDING);
        let mut expected = file.clone();
        expected[picture_header] = PADDING;
        assert_eq!(out, expected);
    }

    #[test]
    fn other_files_pass_through() {
        let data = b"ID3\x04 some mp3 bytes".to_vec();
        let mut skip = FlacPictureSkip::new(Cursor::new(data.clone()));
        let mut out = Vec::new();
        skip.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
    }
}
