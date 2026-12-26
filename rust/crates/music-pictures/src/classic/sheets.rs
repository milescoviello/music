use std::collections::HashMap;
use std::io::{Cursor, Read};

use image::ImageFormat;
use zip::ZipArchive;

use super::bitmap::Bitmap;
use super::plain;

const LARGEST_FILE: u64 = 8 << 20;
const LARGEST_SIDE: u32 = 4_096;
const VISUALISER_COLOURS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sheet {
    Main,
    TitleBar,
    Buttons,
    Numbers,
    NumbersWithMinus,
    Text,
    Position,
    Volume,
    Balance,
    Stereo,
    PlayState,
    Toggles,
    Playlist,
}

const FILES: [(&str, Sheet); 13] = [
    ("main.bmp", Sheet::Main),
    ("titlebar.bmp", Sheet::TitleBar),
    ("cbuttons.bmp", Sheet::Buttons),
    ("numbers.bmp", Sheet::Numbers),
    ("nums_ex.bmp", Sheet::NumbersWithMinus),
    ("text.bmp", Sheet::Text),
    ("posbar.bmp", Sheet::Position),
    ("volume.bmp", Sheet::Volume),
    ("balance.bmp", Sheet::Balance),
    ("monoster.bmp", Sheet::Stereo),
    ("playpaus.bmp", Sheet::PlayState),
    ("shufrep.bmp", Sheet::Toggles),
    ("pledit.bmp", Sheet::Playlist),
];

#[derive(Clone, Copy)]
pub struct PlaylistColours {
    pub normal: [u8; 4],
    pub current: [u8; 4],
    pub behind: [u8; 4],
    pub behind_chosen: [u8; 4],
}

pub struct Sheets {
    pub bitmaps: HashMap<Sheet, Bitmap>,
    pub visualiser: Vec<[u8; 4]>,
    pub playlist: PlaylistColours,
}

impl Sheets {
    /// What a skin leaves out is taken from the plain one, but for the sheets that stand in for others.
    pub fn read(bytes: &[u8]) -> Result<Sheets, String> {
        let not_one = |e: zip::result::ZipError| format!("this is not a classic skin: {e}");
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(not_one)?;
        let mut sheets = plain::sheets();
        let mut found = HashMap::new();
        for index in 0..zip.len() {
            let mut file = zip.by_index(index).map_err(not_one)?;
            let path = file.name().to_lowercase().replace('\\', "/");
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            let sheet = FILES.iter().find(|(known, _)| *known == name);
            if sheet.is_none() && name != "viscolor.txt" && name != "pledit.txt" {
                continue;
            }
            if file.size() > LARGEST_FILE {
                return Err(format!("its {name} is too large"));
            }
            let mut content = Vec::new();
            let read = file.by_ref().take(LARGEST_FILE).read_to_end(&mut content);
            read.map_err(|e| format!("its {name} cannot be read: {e}"))?;
            match sheet {
                Some((_, sheet)) => {
                    let bitmap = bitmap(&content).map_err(|why| format!("its {name} cannot be read: {why}"))?;
                    found.insert(*sheet, bitmap);
                }
                None if name == "viscolor.txt" => sheets.take_visualiser(&String::from_utf8_lossy(&content)),
                None => sheets.take_playlist(&String::from_utf8_lossy(&content)),
            }
        }
        if !found.contains_key(&Sheet::Main) {
            return Err("this is not a classic skin: it has no main.bmp".into());
        }
        if !found.contains_key(&Sheet::Balance)
            && let Some(volume) = found.get(&Sheet::Volume)
        {
            found.insert(Sheet::Balance, volume.clone());
        }
        if found.contains_key(&Sheet::Numbers) {
            sheets.bitmaps.remove(&Sheet::NumbersWithMinus);
        }
        sheets.bitmaps.extend(found);
        Ok(sheets)
    }

    fn take_visualiser(&mut self, text: &str) {
        let colours = text.lines().filter_map(|line| {
            let mut parts = line
                .split(|c: char| !c.is_ascii_digit())
                .filter(|part| !part.is_empty());
            let mut part = || parts.next()?.parse::<u8>().ok();
            Some([part()?, part()?, part()?, 255])
        });
        for (kept, colour) in self.visualiser.iter_mut().zip(colours.take(VISUALISER_COLOURS)) {
            *kept = colour;
        }
    }

    fn take_playlist(&mut self, text: &str) {
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let Some(colour) = from_hex(value.trim().trim_start_matches('#')) else {
                continue;
            };
            match name.trim().to_lowercase().as_str() {
                "normal" => self.playlist.normal = colour,
                "current" => self.playlist.current = colour,
                "normalbg" => self.playlist.behind = colour,
                "selectedbg" => self.playlist.behind_chosen = colour,
                _ => {}
            }
        }
    }
}

fn from_hex(hex: &str) -> Option<[u8; 4]> {
    let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    Some([part(0)?, part(2)?, part(4)?, 255])
}

fn bitmap(content: &[u8]) -> Result<Bitmap, String> {
    let picture = image::load_from_memory_with_format(content, ImageFormat::BMP).map_err(|e| e.to_string())?;
    let picture = picture.to_rgba();
    let (width, height) = picture.dimensions();
    if width > LARGEST_SIDE || height > LARGEST_SIDE {
        return Err("it is too large".into());
    }
    let mut pixels = picture.into_raw().as_chunks::<4>().0.to_vec();
    pixels.iter_mut().for_each(|pixel| pixel[3] = 255);
    Ok(Bitmap {
        width: width as i32,
        height: height as i32,
        pixels,
    })
}
