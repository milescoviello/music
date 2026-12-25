use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

use super::checksum::filled;
use super::tags::{Fix, is_lyrics};
use crate::reply::Refused;

pub const MARK: [u8; 4] = *b"fLaC";
const HEADER: u64 = 4;
const COMMENTS: u8 = 4;
const LAST: u8 = 0x80;
const MOST_BYTES: usize = 0xff_ffff;

pub struct Block {
    head: u8,
    at: u64,
    size: u64,
}

impl Block {
    pub fn end(&self) -> u64 {
        self.at + HEADER + self.size
    }
}

pub fn metadata(file: &mut File, mark: u64) -> std::io::Result<Option<Vec<Block>>> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut at = mark + MARK.len() as u64;
    while let Some([head, size @ ..]) = filled::<4>(file, at)? {
        let size = u64::from(u32::from_be_bytes([0, size[0], size[1], size[2]]));
        blocks.push(Block { head, at, size });
        if head & LAST != 0 {
            return Ok(Some(blocks));
        }
        at += HEADER + size;
    }
    Ok(None)
}

fn sized<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let size = number(bytes)?;
    let (item, rest) = bytes.split_at_checked(size)?;
    *bytes = rest;
    Some(item)
}

fn number(bytes: &mut &[u8]) -> Option<usize> {
    let (number, rest) = bytes.split_first_chunk::<4>()?;
    *bytes = rest;
    Some(u32::from_le_bytes(*number) as usize)
}

fn add(out: &mut Vec<u8>, item: &[u8]) {
    out.extend((item.len() as u32).to_le_bytes());
    out.extend(item);
}

fn fixed_comments(mut block: &[u8], fix: Fix) -> Option<(Vec<u8>, BTreeSet<String>)> {
    let mut out = Vec::with_capacity(block.len());
    let mut changed = BTreeSet::new();
    add(&mut out, sized(&mut block)?);
    let count = number(&mut block)?;
    out.extend((count as u32).to_le_bytes());
    for _ in 0..count {
        let comment = sized(&mut block)?;
        let text = String::from_utf8_lossy(comment);
        let fixed = text
            .split_once('=')
            .filter(|(name, _)| is_lyrics(name))
            .and_then(|(name, value)| Some((name, fix(value)?)));
        match fixed {
            Some((name, value)) => {
                changed.insert(name.to_uppercase());
                add(&mut out, format!("{name}={value}").as_bytes());
            }
            None => add(&mut out, comment),
        }
    }
    out.extend(block);
    Some((out, changed))
}

fn copy_bytes(from: &mut File, start: u64, end: u64, to: &mut File) -> std::io::Result<()> {
    from.seek(SeekFrom::Start(start))?;
    std::io::copy(&mut from.take(end.saturating_sub(start)), to)?;
    Ok(())
}

/// Lofty 0.22 spoils the header of a FLAC whose last block is not padding, so its other bytes are
/// copied here as they are.
pub fn rewrite(song: &mut File, mark: u64, copy: &mut File, fix: Fix) -> Result<BTreeSet<String>, Refused> {
    let unreadable = || Refused::new(422, "The song's tags can't be read, so nothing was saved.");
    let blocks = metadata(song, mark)?.ok_or_else(unreadable)?;
    let Some(comments) = blocks.iter().find(|block| block.head & !LAST == COMMENTS) else {
        return Ok(BTreeSet::new());
    };
    let mut old = Vec::new();
    song.seek(SeekFrom::Start(comments.at + HEADER))?;
    (&mut *song).take(comments.size).read_to_end(&mut old)?;
    let (new, changed) = fixed_comments(&old, fix).ok_or_else(unreadable)?;
    if changed.is_empty() {
        return Ok(changed);
    }
    if new.len() > MOST_BYTES {
        return Err(Refused::new(422, "The lyrics are too long for the song's file."));
    }
    let size = (new.len() as u32).to_be_bytes();
    let whole = song.metadata()?.len();
    copy_bytes(song, 0, comments.at, copy)?;
    copy.write_all(&[comments.head, size[1], size[2], size[3]])?;
    copy.write_all(&new)?;
    copy_bytes(song, comments.end(), whole, copy)?;
    Ok(changed)
}
