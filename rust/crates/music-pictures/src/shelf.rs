use std::fs;
use std::path::{Path, PathBuf};

use crate::face::Face;
use crate::skin::{BUILT_IN, Skin};

pub const EXTENSION: &str = "sonicskin";
const OWN: &str = "own/";
const LARGEST: u64 = 2 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub by: String,
    pub is_own: bool,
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
                let skin = read(&file.path()).ok()?;
                Some(entry(format!("{OWN}{name}"), skin))
            })
            .collect();
        own.sort_by_key(|entry| entry.name.to_lowercase());
        built_in.chain(own).collect()
    }

    pub fn open(&self, id: &str) -> Result<Box<dyn Face>, String> {
        if let Some((_, text)) = BUILT_IN.iter().find(|(known, _)| *known == id) {
            return Ok(Box::new(Skin::read(text)?));
        }
        Ok(Box::new(read(&self.path_of(id)?)?))
    }

    /// One already there by that file name gives way to it.
    pub fn add(&self, file: &Path) -> Result<String, String> {
        read(file)?;
        let stem = file.file_stem().ok_or("the skin's file has no name")?;
        let name = format!("{}.{EXTENSION}", stem.to_string_lossy());
        fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        fs::copy(file, self.folder.join(&name)).map_err(|e| e.to_string())?;
        Ok(format!("{OWN}{name}"))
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

fn read(file: &Path) -> Result<Skin, String> {
    let size = fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size > LARGEST {
        return Err("this file is too large to be a skin".into());
    }
    let bytes = fs::read(file).map_err(|e| e.to_string())?;
    Skin::read(std::str::from_utf8(&bytes).map_err(|_| "this is not a skin")?)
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
        let id = shelf.add(&file).unwrap();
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
