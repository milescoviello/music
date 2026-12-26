use std::fs;
use std::path::{Path, PathBuf};

use crate::classic::Classic;
use crate::face::Face;
use crate::skin::{BUILT_IN, Skin};

pub const EXTENSION: &str = "sonicskin";
pub const CLASSIC_EXTENSION: &str = "wsz";
pub const PLAIN: &str = "plain";
const OWN: &str = "own/";
const ZIPPED: &[u8] = b"PK";
const LARGEST: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub by: String,
    pub is_own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub id: String,
    pub is_classic: bool,
}

pub struct Shelf {
    folder: PathBuf,
}

impl Shelf {
    pub fn new(folder: PathBuf) -> Shelf {
        Shelf { folder }
    }

    pub fn entries(&self) -> Vec<Entry> {
        let entry = |id: String, skin: Skin| Entry {
            is_own: id.starts_with(OWN),
            id,
            name: skin.name().to_string(),
            by: skin.by().to_string(),
        };
        let built_in = BUILT_IN
            .iter()
            .filter_map(|(id, text)| Some(entry(id.to_string(), Skin::read(text).ok()?)));
        let files = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut own: Vec<Entry> = files
            .filter_map(|file| {
                let name = file.file_name().into_string().ok()?;
                let skin = Skin::read(&text(&file.path()).ok()?).ok()?;
                Some(entry(format!("{OWN}{name}"), skin))
            })
            .collect();
        own.sort_by_key(|entry| entry.name.to_lowercase());
        built_in.chain(own).collect()
    }

    pub fn classics(&self) -> Vec<Entry> {
        let plain = Entry {
            id: PLAIN.into(),
            name: "Sonic".into(),
            by: "Sonic".into(),
            is_own: false,
        };
        let files = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut own: Vec<Entry> = files
            .filter(|file| file.path().extension().is_some_and(|known| known == CLASSIC_EXTENSION))
            .filter_map(|file| {
                let name = file.file_name().into_string().ok()?;
                Some(Entry {
                    id: format!("{OWN}{name}"),
                    name: file.path().file_stem()?.to_string_lossy().into_owned(),
                    by: String::new(),
                    is_own: true,
                })
            })
            .collect();
        own.sort_by_key(|entry| entry.name.to_lowercase());
        std::iter::once(plain).chain(own).collect()
    }

    pub fn open_classic(&self, id: &str) -> Result<Classic, String> {
        if id == PLAIN {
            return Ok(Classic::plain());
        }
        Classic::read(&bytes(&self.path_of(id)?)?)
    }

    pub fn open(&self, id: &str) -> Result<Box<dyn Face>, String> {
        if let Some((_, text)) = BUILT_IN.iter().find(|(known, _)| *known == id) {
            return Ok(Box::new(Skin::read(text)?));
        }
        Ok(Box::new(Skin::read(&text(&self.path_of(id)?)?)?))
    }

    /// One already there by that file name gives way to it.
    pub fn add(&self, file: &Path) -> Result<Added, String> {
        let content = bytes(file)?;
        let is_classic = content.starts_with(ZIPPED);
        if is_classic {
            Classic::read(&content)?;
        } else {
            Skin::read(&text(file)?)?;
        }
        let stem = file.file_stem().ok_or("the skin's file has no name")?;
        let extension = if is_classic { CLASSIC_EXTENSION } else { EXTENSION };
        let name = format!("{}.{extension}", stem.to_string_lossy());
        fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        fs::write(self.folder.join(&name), content).map_err(|e| e.to_string())?;
        Ok(Added {
            id: format!("{OWN}{name}"),
            is_classic,
        })
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        fs::remove_file(self.path_of(id)?).map_err(|e| e.to_string())
    }

    fn path_of(&self, id: &str) -> Result<PathBuf, String> {
        let name = id.strip_prefix(OWN).map(Path::new);
        let name = name.filter(|name| name.file_name() == Some(name.as_os_str()));
        name.map(|name| self.folder.join(name))
            .ok_or_else(|| format!("there is no skin called \u{201c}{id}\u{201d}"))
    }
}

fn bytes(file: &Path) -> Result<Vec<u8>, String> {
    let size = fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size > LARGEST {
        return Err("this file is too large to be a skin".into());
    }
    fs::read(file).map_err(|e| e.to_string())
}

fn text(file: &Path) -> Result<String, String> {
    String::from_utf8(bytes(file)?).map_err(|_| "this is not a skin".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OF_ONES_OWN: &str =
        r##"{"name":"Plain","by":"Test Maker","size":[9,9],"layers":[{"rect":[0,0,9,9],"fill":"#ffffff"}]}"##;

    #[test]
    fn a_skin_added_is_listed_opened_and_taken_away() {
        let folder = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(folder.path().join("Skins"));
        assert_eq!(shelf.entries().len(), BUILT_IN.len());
        let file = folder.path().join("plain.json");
        fs::write(&file, OF_ONES_OWN).unwrap();
        let added = shelf.add(&file).unwrap();
        assert!(!added.is_classic);
        let id = added.id;
        assert_eq!(shelf.classics().len(), 1);
        let last = shelf.entries().pop().unwrap();
        assert_eq!((last.id.as_str(), last.name.as_str()), (id.as_str(), "Plain"));
        assert!(last.is_own);
        assert_eq!(shelf.open(&id).unwrap().size(), (9.0, 9.0));
        shelf.remove(&id).unwrap();
        assert!(shelf.open(&id).is_err());
        assert_eq!(shelf.entries().len(), BUILT_IN.len());
    }

    #[test]
    fn what_is_not_a_skin_is_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(folder.path().join("Skins"));
        let file = folder.path().join("notes.txt");
        fs::write(&file, "not one").unwrap();
        assert!(shelf.add(&file).unwrap_err().contains("not a skin"));
        assert!(!folder.path().join("Skins").exists());
        assert!(shelf.open("own/../notes.txt").is_err());
        assert!(shelf.remove("own/../notes.txt").is_err());
        assert!(shelf.remove("cassette").is_err());
        assert!(file.exists());
    }
}
