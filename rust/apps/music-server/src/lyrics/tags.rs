use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufReader, Seek};
use std::path::Path;

use lofty::config::{GlobalOptions, ParseOptions, WriteOptions, apply_global_options};
use lofty::error::LoftyError;
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::{Frame, Id3v2Tag, Id3v2Version, UnsynchronizedTextFrame};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{Atom, AtomData, AtomIdent, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::ogg::{OpusFile, SpeexFile, VorbisComments, VorbisFile};
use lofty::probe::Probe;
use lofty::tag::TagExt;

use super::checksum::{after_id3, filled};
use super::flac;
use crate::reply::Refused;

const MP4_LYRICS: AtomIdent<'static> = AtomIdent::Fourcc(*b"\xa9lyr");

/// An MP4 is read whole to be written, past the 16 MB lofty allows itself.
const BIGGEST_SONG: usize = 2 << 30;

pub type Fix<'a> = &'a dyn Fn(&str) -> Option<String>;
type Changed = BTreeSet<String>;

fn unwritable() -> Refused {
    Refused::new(422, "Lyrics can't be written into this kind of file.")
}

fn failed(error: LoftyError) -> Refused {
    Refused::new(500, format!("Couldn't write the song's tags: {error}"))
}

pub fn is_lyrics(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("lyric") && !name.contains("lyricist")
}

fn fix_comments(comments: &mut VorbisComments, fix: Fix) -> Result<Changed, Refused> {
    let items: Vec<(String, String)> = comments.take_items().collect();
    let count = items.len();
    let mut changed = Changed::new();
    for (name, value) in items {
        let fixed = is_lyrics(&name).then(|| fix(&value)).flatten();
        if fixed.is_some() {
            changed.insert(name.to_uppercase());
        }
        comments.push(name, fixed.unwrap_or(value));
    }
    if comments.items().len() == count {
        Ok(changed)
    } else {
        Err(Refused::new(
            422,
            "The song has a tag that can't be written back, so nothing was saved.",
        ))
    }
}

fn fix_frames(tag: &mut Id3v2Tag, fix: Fix) -> Changed {
    let fixed: Vec<UnsynchronizedTextFrame<'static>> = tag
        .unsync_text()
        .filter_map(|frame| {
            let text = fix(&frame.content)?;
            Some(UnsynchronizedTextFrame::new(
                frame.encoding,
                frame.language,
                frame.description.clone(),
                text,
            ))
        })
        .collect();
    let named = |language: &[u8; 3]| format!("USLT:{}", String::from_utf8_lossy(language));
    let changed = fixed.iter().map(|frame| named(&frame.language)).collect();
    for frame in fixed {
        tag.insert(Frame::UnsynchronizedText(frame));
    }
    changed
}

/// Older players read ID3v2.3 only, so a tag stays the version it was.
fn save_frames(tag: Option<&mut Id3v2Tag>, file: &mut File, fix: Fix) -> Result<Changed, Refused> {
    let tag = tag.ok_or_else(unwritable)?;
    let changed = fix_frames(tag, fix);
    if !changed.is_empty() {
        let is_older = tag.original_version() == Id3v2Version::V3;
        file.rewind()?;
        tag.save_to(file, WriteOptions::new().use_id3v23(is_older))
            .map_err(failed)?;
    }
    Ok(changed)
}

fn save_mp4(file: &mut File, options: ParseOptions, fix: Fix) -> Result<Changed, Refused> {
    let mut song = Mp4File::read_from(file, options).map_err(failed)?;
    let tag = song.ilst_mut().ok_or_else(unwritable)?;
    let Some(lyrics) = tag.get(&MP4_LYRICS).cloned() else {
        return Ok(Changed::new());
    };
    let mut is_changed = false;
    let values = lyrics
        .into_data()
        .map(|value| match &value {
            AtomData::UTF8(text) | AtomData::UTF16(text) => fix(text).map_or(value, |fixed| {
                is_changed = true;
                AtomData::UTF8(fixed)
            }),
            _ => value,
        })
        .collect();
    let Some(atom) = Atom::from_collection(MP4_LYRICS, values).filter(|_| is_changed) else {
        return Ok(Changed::new());
    };
    tag.replace_atom(atom);
    file.rewind()?;
    tag.save_to(file, WriteOptions::new()).map_err(failed)?;
    Ok(["\u{a9}lyr".to_string()].into())
}

fn save_comments<Song: AudioFile>(
    file: &mut File,
    options: ParseOptions,
    comments: impl FnOnce(&mut Song) -> &mut VorbisComments,
    fix: Fix,
) -> Result<Changed, Refused> {
    let mut song = Song::read_from(file, options).map_err(failed)?;
    let changed = fix_comments(comments(&mut song), fix)?;
    if !changed.is_empty() {
        file.rewind()?;
        song.save_to(file, WriteOptions::new()).map_err(failed)?;
    }
    Ok(changed)
}

pub fn rewrite(song: &Path, copy: &Path, fix: Fix) -> Result<Changed, Refused> {
    let mut original = File::open(song)?;
    let mark = after_id3(&mut original)?;
    if filled::<4>(&mut original, mark)? == Some(flac::MARK) {
        return flac::rewrite(&mut original, mark, &mut File::create(copy)?, fix);
    }
    std::fs::copy(song, copy)?;
    apply_global_options(GlobalOptions::new().allocation_limit(BIGGEST_SONG));
    let mut file = File::options().read(true).write(true).open(copy)?;
    let kind = Probe::new(BufReader::new(&file)).guess_file_type()?.file_type();
    file.rewind()?;
    let options = ParseOptions::new().read_properties(false);
    let file = &mut file;
    match kind {
        Some(FileType::Opus) => save_comments(file, options, OpusFile::vorbis_comments_mut, fix),
        Some(FileType::Vorbis) => save_comments(file, options, VorbisFile::vorbis_comments_mut, fix),
        Some(FileType::Speex) => save_comments(file, options, SpeexFile::vorbis_comments_mut, fix),
        Some(FileType::Mpeg) => {
            let mut song = MpegFile::read_from(file, options).map_err(failed)?;
            save_frames(song.id3v2_mut(), file, fix)
        }
        Some(FileType::Wav) => {
            let mut song = WavFile::read_from(file, options).map_err(failed)?;
            save_frames(song.id3v2_mut(), file, fix)
        }
        Some(FileType::Aiff) => {
            let mut song = AiffFile::read_from(file, options).map_err(failed)?;
            save_frames(song.id3v2_mut(), file, fix)
        }
        Some(FileType::Mp4) => save_mp4(file, options, fix),
        _ => Err(unwritable()),
    }
}
