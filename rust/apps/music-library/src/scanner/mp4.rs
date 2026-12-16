//! An MP4 file's atoms, read as TagLib reads them: the audio track's length, bitrate, rate,
//! channels and depth from `mdhd` and the sample entry, and the `ilst` items (`mp4_tags.rs`).
//! Only the atoms are read, not the audio.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::mp4_tags;

const CONTAINERS: &[&[u8; 4]] = &[
    b"moov", b"udta", b"mdia", b"meta", b"ilst", b"stbl", b"minf", b"moof", b"traf", b"trak", b"stsd",
];
/// What follows a `meta` that is not a full atom (no version and flags of its own).
const META_CHILDREN: &[&[u8; 4]] = &[b"hdlr", b"ilst", b"mhdr", b"ctry", b"lang"];
#[derive(Debug, Default)]
pub struct Mp4 {
    /// In milliseconds.
    pub length: i64,
    /// In kbit/s.
    pub bitrate: i64,
    pub sample_rate: i64,
    pub channels: i64,
    pub bits_per_sample: i64,
    /// `AAC`, `ALAC`, or empty for another codec.
    pub codec: &'static str,
    /// Each tag's values by its lowercased name, as Navidrome receives them.
    pub tags: BTreeMap<String, Vec<String>>,
    /// The first cover.
    pub picture: Option<Vec<u8>>,
}

struct Atom {
    name: [u8; 4],
    offset: u64,
    length: u64,
    children: Vec<Atom>,
}

impl Atom {
    /// The first child of each name in turn, as TagLib finds a path.
    fn find(&self, path: &[&[u8; 4]]) -> Option<&Atom> {
        let (first, rest) = path.split_first()?;
        let child = self.children.iter().find(|c| &c.name == *first)?;
        if rest.is_empty() { Some(child) } else { child.find(rest) }
    }

    fn whole(&self) -> bool {
        self.length != 0 && self.children.iter().all(Atom::whole)
    }
}

/// A big-endian number from up to `width` bytes at `at`, as TagLib reads one near the end.
pub(super) fn number(bytes: &[u8], at: usize, width: usize) -> u64 {
    let end = (at + width).min(bytes.len());
    bytes
        .get(at..end)
        .unwrap_or(&[])
        .iter()
        .fold(0, |n, b| (n << 8) | *b as u64)
}

pub(super) fn short(bytes: &[u8], at: usize) -> i64 {
    number(bytes, at, 2) as u16 as i16 as i64
}

pub(super) fn at(bytes: &[u8], at: usize) -> u8 {
    bytes.get(at).copied().unwrap_or(0)
}

fn contains_at(bytes: &[u8], pattern: &[u8], at: usize) -> bool {
    bytes.get(at..at + pattern.len()) == Some(pattern)
}

/// TagLib's limits on a file's atoms: in all, beside each other, and nested.
const MOST_ATOMS: usize = 50_000;
const DEEPEST: usize = 64;

struct Reader {
    file: File,
    size: u64,
    /// The atoms read so far.
    count: usize,
}

impl Reader {
    fn tell(&mut self) -> u64 {
        self.file.stream_position().unwrap_or(self.size)
    }

    fn seek(&mut self, to: u64) {
        let _ = self.file.seek(SeekFrom::Start(to));
    }

    /// Up to `length` bytes from `offset`: fewer at the end of the file.
    fn bytes(&mut self, offset: u64, length: u64) -> Vec<u8> {
        self.seek(offset);
        let mut read = Vec::new();
        let _ = (&mut self.file).take(length).read_to_end(&mut read);
        read
    }

    fn atom(&mut self, depth: usize) -> Atom {
        let offset = self.tell();
        let mut atom = Atom {
            name: [0; 4],
            offset,
            length: 0,
            children: Vec::new(),
        };
        self.count += 1;
        if self.count > MOST_ATOMS {
            self.seek(self.size);
            return atom;
        }
        let header = self.bytes(offset, 8);
        let mut length = number(&header, 0, 4);
        if header.len() == 8 && length == 0 {
            length = self.size - offset;
        } else if header.len() == 8 && length == 1 {
            length = number(&self.bytes(offset + 8, 8), 0, 8);
        }
        if header.len() != 8 || length < 8 || length > self.size - offset || length > i64::MAX as u64 {
            self.seek(self.size);
            return atom;
        }
        atom.name.copy_from_slice(&header[4..8]);
        atom.length = length;
        if !CONTAINERS.contains(&&atom.name) {
            self.seek(offset + length);
            return atom;
        }
        if &atom.name == b"meta" {
            let after = self.tell();
            let next = self.bytes(after, 8);
            let full = !META_CHILDREN.iter().any(|c| contains_at(&next, *c, 4));
            self.seek(after + if full { 4 } else { 0 });
        } else if &atom.name == b"stsd" {
            let here = self.tell();
            self.seek(here + 8);
        }
        // Past the deepest level the children are not read, and reading goes on from here.
        if depth > DEEPEST {
            return atom;
        }
        while self.tell() < offset + length {
            if atom.children.len() >= MOST_ATOMS {
                atom.children.clear();
                atom.length = 0;
                self.seek(self.size);
                return atom;
            }
            let child = self.atom(depth + 1);
            let last = child.length == 0;
            atom.children.push(child);
            if last {
                break;
            }
        }
        atom
    }
}

/// The file's atoms, or nothing when it is not an MP4 file TagLib reads.
pub fn read(path: &Path) -> Option<Mp4> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut head = [0u8; 8];
    file.read_exact(&mut head).ok()?;
    if &head[4..8] != b"ftyp" {
        return None;
    }
    let mut reader = Reader { file, size, count: 0 };
    reader.seek(0);
    let root = root_atoms(&mut reader)?;
    let moov = root.find(&[b"moov"])?;
    let mut mp4 = Mp4::default();
    properties(&mut reader, &root, moov, &mut mp4);
    let children = moov
        .find(&[b"udta", b"meta", b"ilst"])
        .map(|ilst| {
            ilst.children
                .iter()
                .map(|c| {
                    (
                        c.name.iter().map(|b| *b as char).collect(),
                        reader.bytes(c.offset + 8, c.length.saturating_sub(8)),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    (mp4.tags, mp4.picture) = mp4_tags::tags(children);
    Some(mp4)
}

/// The atoms at the top, as a parent with them as its children; nothing when one before a whole
/// `moov` is damaged. Damaged atoms after it are trailing garbage, left out.
fn root_atoms(reader: &mut Reader) -> Option<Atom> {
    let mut atoms = Vec::new();
    while reader.tell() < reader.size {
        let atom = reader.atom(0);
        let last = atom.length == 0;
        atoms.push(atom);
        if atoms.len() > MOST_ATOMS {
            return None;
        }
        if last {
            break;
        }
    }
    let mut moov = false;
    if let Some(bad) = atoms.iter().position(|a| {
        let whole = a.whole();
        moov |= whole && &a.name == b"moov";
        !whole
    }) {
        if !moov || &atoms[bad].name == b"moof" {
            return None;
        }
        atoms.truncate(bad);
    }
    Some(Atom {
        name: [0; 4],
        offset: 0,
        length: reader.size,
        children: atoms,
    })
}

/// The bytes of every `mdat`, as TagLib counts them for a bitrate the header does not give.
fn mdat_length(atoms: &[Atom]) -> u64 {
    let mut total = 0;
    for atom in atoms {
        if atom.length == 0 {
            return 0;
        }
        if &atom.name == b"mdat" {
            total += atom.length;
        }
        total += mdat_length(&atom.children);
    }
    total
}

fn properties(reader: &mut Reader, root: &Atom, moov: &Atom, mp4: &mut Mp4) {
    let mut audio = None;
    for track in moov.children.iter().filter(|c| &c.name == b"trak") {
        let Some(hdlr) = track.find(&[b"mdia", b"hdlr"]) else {
            return;
        };
        if contains_at(&reader.bytes(hdlr.offset, hdlr.length), b"soun", 16) {
            audio = Some(track);
            break;
        }
    }
    let Some(track) = audio else { return };
    let Some(mdhd) = track.find(&[b"mdia", b"mdhd"]) else {
        return;
    };
    let data = reader.bytes(mdhd.offset, mdhd.length);
    let (mut unit, mut length) = match at(&data, 8) {
        1 if data.len() >= 44 => (number(&data, 28, 4), number(&data, 32, 8)),
        1 => return,
        _ if data.len() >= 32 => (number(&data, 20, 4), number(&data, 24, 4)),
        _ => return,
    };
    if length == 0
        && let Some(mvhd) = moov.find(&[b"mvhd"])
    {
        let data = reader.bytes(mvhd.offset, mvhd.length);
        if data.len() >= 28 {
            (unit, length) = (number(&data, 20, 4), number(&data, 24, 4));
        }
    }
    // A length past what an int holds (a version-1 duration over a small timescale) is left out.
    let milliseconds = length as i64 as f64 * 1000.0 / unit as f64;
    if unit > 0 && length > 0 && milliseconds > 0.0 && milliseconds < i32::MAX as f64 {
        mp4.length = (milliseconds + 0.5) as i64;
    }
    let Some(stsd) = track.find(&[b"mdia", b"minf", b"stbl", b"stsd"]) else {
        return;
    };
    let data = reader.bytes(stsd.offset, stsd.length);
    let mdat = mdat_length(&root.children) as i64;
    sample_entry(&data, stsd.length, mdat, mp4);
}

/// The codec, rate, channels, depth and bitrate from the track's first sample entry, as TagLib
/// reads them: AAC's bitrate from its `esds`, ALAC's all from its own config, FLAC's from its
/// STREAMINFO in `dfLa`, E-AC-3's from `dec3`, and a bitrate not given from the audio's bytes.
fn sample_entry(data: &[u8], stsd_length: u64, mdat: i64, mp4: &mut Mp4) {
    let from_mdat = |length: i64| mdat * 8 / length;
    let common = |mp4: &mut Mp4| {
        mp4.channels = short(data, 40);
        mp4.bits_per_sample = short(data, 42);
        mp4.sample_rate = number(data, 46, 4) as i64;
    };
    if contains_at(data, b"mp4a", 20) {
        mp4.codec = "AAC";
        common(mp4);
        if contains_at(data, b"esds", 56) && at(data, 64) == 0x03 {
            let mut pos = 65;
            if contains_at(data, b"\x80\x80\x80", pos) {
                pos += 3;
            }
            pos += 4;
            if at(data, pos) == 0x04 {
                pos += 1;
                if contains_at(data, b"\x80\x80\x80", pos) {
                    pos += 3;
                }
                pos += 10;
                let nominal = number(data, pos, 4);
                mp4.bitrate = if nominal != 0 || mp4.length <= 0 {
                    (nominal as f64 / 1000.0 + 0.5) as i64
                } else {
                    from_mdat(mp4.length)
                };
            }
        }
    } else if contains_at(data, b"alac", 20) {
        if stsd_length == 88 && contains_at(data, b"alac", 56) {
            mp4.codec = "ALAC";
            mp4.bits_per_sample = at(data, 69) as i64;
            mp4.channels = at(data, 73) as i64;
            mp4.bitrate = (number(data, 80, 4) as f64 / 1000.0 + 0.5) as i64;
            mp4.sample_rate = number(data, 84, 4) as i64;
            if mp4.bitrate == 0 && mp4.length > 0 {
                mp4.bitrate = from_mdat(mp4.length);
            }
        }
    } else if data.len() >= 50 {
        common(mp4);
        if contains_at(data, b"fLaC", 20)
            && let Some(dfla) = find(data, b"dfLa")
            && data.len() >= dfla + 26
            && at(data, dfla + 8) & 0x7f == 0
        {
            let info = number(data, dfla + 22, 4);
            if info >> 12 != 0 {
                mp4.sample_rate = (info >> 12) as i64;
            }
            mp4.channels = ((info >> 9) & 0x7) as i64 + 1;
            mp4.bits_per_sample = ((info >> 4) & 0x1f) as i64 + 1;
        } else if contains_at(data, b"ec-3", 20)
            && let Some(dec3) = find(data, b"dec3")
            && data.len() >= dec3 + 6
        {
            mp4.bitrate = (number(data, dec3 + 4, 2) >> 3) as i64;
        }
        if mp4.bitrate == 0 && mp4.length > 0 {
            mp4.bitrate = from_mdat(mp4.length);
        }
    }
}

fn find(data: &[u8], pattern: &[u8]) -> Option<usize> {
    data.windows(pattern.len()).position(|w| w == pattern)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTF8: u32 = 1;

    fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(8 + body.len() as u32).to_be_bytes()[..], name, body].concat()
    }

    fn data(kind: u32, value: &[u8]) -> Vec<u8> {
        atom(b"data", &[&kind.to_be_bytes()[..], &[0; 4], value].concat())
    }

    fn freeform(mean: &str, name: &str, value: &str) -> Vec<u8> {
        let body = [
            atom(b"mean", &[&[0u8; 4][..], mean.as_bytes()].concat()),
            atom(b"name", &[&[0u8; 4][..], name.as_bytes()].concat()),
            data(UTF8, value.as_bytes()),
        ]
        .concat();
        atom(b"----", &body)
    }

    /// An ALAC file at 96 kHz and 24 bits, which a sample entry's 16-bit rate cannot hold, with
    /// a six-byte disc number, a date, freeform tags and a cover.
    fn file() -> Vec<u8> {
        let hdlr = atom(b"hdlr", &[&[0u8; 8][..], b"soun", &[0; 12]].concat());
        let mdhd = atom(
            b"mdhd",
            &[
                &[0u8; 12][..],
                &96_000u32.to_be_bytes(),
                &(96_000u32 * 259).to_be_bytes(),
                &[0; 4],
            ]
            .concat(),
        );
        let config = [
            &[0u8; 4][..],
            &4096u32.to_be_bytes(),
            &[0, 24, 40, 10, 14, 2],
            &[0, 255],
            &[0; 4],
            &4_608_000u32.to_be_bytes(),
            &96_000u32.to_be_bytes(),
        ]
        .concat();
        let entry = atom(
            b"alac",
            &[
                &[0u8; 6][..],
                &[0, 1],
                &[0; 8],
                &[0, 2],
                &[0, 24],
                &[0; 4],
                &[0; 4],
                &atom(b"alac", &config),
            ]
            .concat(),
        );
        let stsd = atom(b"stsd", &[&[0u8; 4][..], &1u32.to_be_bytes(), &entry].concat());
        let trak = atom(
            b"trak",
            &atom(b"mdia", &[hdlr, mdhd, atom(b"minf", &atom(b"stbl", &stsd))].concat()),
        );
        let ilst = atom(
            b"ilst",
            &[
                atom(b"\xa9nam", &data(UTF8, b"Song A")),
                atom(b"\xa9day", &data(UTF8, b"2001-02-03")),
                atom(b"trkn", &data(0, &[0, 0, 0, 3, 0, 12, 0, 0])),
                atom(b"disk", &data(0, &[0, 0, 0, 1, 0, 2])),
                atom(b"cpil", &data(21, &[1])),
                atom(b"\xa9nam", &data(UTF8, b"Second Title")),
                freeform(
                    "com.apple.iTunes",
                    "MusicBrainz Track Id",
                    "0000000a-0000-0000-0000-00000000000b",
                ),
                freeform("com.apple.iTunes", "MEDIA", "CD"),
                freeform("org.example", "mood", "Calm"),
                atom(b"covr", &data(13, b"jpeg bytes")),
            ]
            .concat(),
        );
        let meta = atom(b"meta", &[&[0u8; 4][..], &atom(b"hdlr", &[0; 25]), &ilst].concat());
        let moov = atom(b"moov", &[trak, atom(b"udta", &meta)].concat());
        [atom(b"ftyp", b"M4A \0\0\0\0"), moov, atom(b"mdat", &[0; 64])].concat()
    }

    fn read_bytes(bytes: &[u8]) -> Option<Mp4> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.m4a");
        std::fs::write(&path, bytes).unwrap();
        read(&path)
    }

    #[test]
    fn alac_properties_come_from_its_own_config() {
        let mp4 = read_bytes(&file()).unwrap();
        assert_eq!(
            (
                mp4.codec,
                mp4.sample_rate,
                mp4.channels,
                mp4.bits_per_sample,
                mp4.bitrate,
                mp4.length
            ),
            ("ALAC", 96_000, 2, 24, 4608, 259_000)
        );
        assert_eq!(mp4.picture.as_deref(), Some(&b"jpeg bytes"[..]));
    }

    #[test]
    fn tags_are_named_as_navidrome_receives_them() {
        let tags = read_bytes(&file()).unwrap().tags;
        let get = |k: &str| tags.get(k).cloned().unwrap_or_default();
        assert_eq!(get("title"), ["Song A"], "the first of two atoms of a name is kept");
        assert_eq!(get("date"), ["2001-02-03"]);
        assert_eq!(get("\u{a9}day"), ["2001-02-03"], "raw too, under the atom's own name");
        assert_eq!(
            (get("tracknumber"), get("tracktotal")),
            (vec!["3".to_string()], vec!["12".to_string()])
        );
        assert_eq!(
            (get("discnumber"), get("disctotal")),
            (vec!["1".to_string()], vec!["2".to_string()])
        );
        assert_eq!(get("compilation"), ["1"]);
        assert_eq!(get("musicbrainz_trackid"), ["0000000a-0000-0000-0000-00000000000b"]);
        assert_eq!(get("musicbrainz track id"), ["0000000a-0000-0000-0000-00000000000b"]);
        assert_eq!(get("media"), ["CD"]);
        assert_eq!(
            get("----:org.example:mood"),
            ["Calm"],
            "another freeform namespace stays raw only"
        );
        assert_eq!(get("trkn:num"), ["3"]);
        assert!(!tags.contains_key("mood"));
    }

    #[test]
    fn what_is_not_mp4_or_is_damaged_before_moov_is_not_read() {
        assert!(read_bytes(b"fLaC and more").is_none());
        let mut damaged = atom(b"ftyp", b"M4A \0\0\0\0");
        damaged.extend_from_slice(&[0, 0, 0, 4, b'b', b'a', b'd', b' ']);
        damaged.extend(file());
        assert!(read_bytes(&damaged).is_none());
    }

    #[test]
    fn an_aac_bitrate_comes_from_its_esds() {
        let esds = [
            &[0u8; 4][..],
            &[0x03, 0x80, 0x80, 0x80, 0x22, 0, 1, 0],
            &[0x04, 0x80, 0x80, 0x80, 0x14, 0x40, 0x15, 0, 0, 0],
            &256_000u32.to_be_bytes(),
            &255_999u32.to_be_bytes(),
        ]
        .concat();
        let entry = atom(
            b"mp4a",
            &[
                &[0u8; 6][..],
                &[0, 1],
                &[0; 8],
                &[0, 2],
                &[0, 16],
                &[0; 4],
                &[0xac, 0x44, 0, 0],
                &atom(b"esds", &esds),
            ]
            .concat(),
        );
        let stsd = atom(b"stsd", &[&[0u8; 4][..], &1u32.to_be_bytes(), &entry].concat());
        let hdlr = atom(b"hdlr", &[&[0u8; 8][..], b"soun", &[0; 12]].concat());
        let mdhd = atom(
            b"mdhd",
            &[
                &[0u8; 12][..],
                &44_100u32.to_be_bytes(),
                &441_000u32.to_be_bytes(),
                &[0; 4],
            ]
            .concat(),
        );
        let trak = atom(
            b"trak",
            &atom(b"mdia", &[hdlr, mdhd, atom(b"minf", &atom(b"stbl", &stsd))].concat()),
        );
        let mp4 = read_bytes(&[atom(b"ftyp", b"M4A \0\0\0\0"), atom(b"moov", &trak)].concat()).unwrap();
        assert_eq!(
            (
                mp4.codec,
                mp4.sample_rate,
                mp4.channels,
                mp4.bits_per_sample,
                mp4.length
            ),
            ("AAC", 44_100, 2, 16, 10_000)
        );
        assert_eq!(mp4.bitrate, 256);
    }
}
