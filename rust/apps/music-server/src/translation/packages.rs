use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::draft;

const INDEX: &str = "https://raw.githubusercontent.com/argosopentech/argospm-index/main/index.json";
/// The host of the models refuses a client that does not name itself.
const AGENT: &str = "sonic/1";
const PATIENCE: Duration = Duration::from_secs(300);
const ASK_AGAIN: Duration = Duration::from_secs(6 * 3600);

#[derive(Deserialize)]
struct Listed {
    #[serde(default)]
    from_code: String,
    #[serde(default)]
    to_code: String,
    #[serde(default)]
    links: Vec<String>,
}

pub struct Packages {
    folder: PathBuf,
    missing: Mutex<HashMap<String, Instant>>,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// The archive's one folder is left off, and so is Stanza's model, which only longer text needs.
fn wanted(name: &Path) -> Option<PathBuf> {
    let inner: PathBuf = name.components().skip(1).collect();
    let is_plain = inner.components().all(|part| matches!(part, Component::Normal(_)));
    (is_plain && !inner.as_os_str().is_empty() && !inner.starts_with("stanza")).then_some(inner)
}

fn unpack(archive: impl Read + std::io::Seek, folder: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(archive).map_err(text)?;
    for at in 0..archive.len() {
        let mut file = archive.by_index(at).map_err(text)?;
        let Some(inner) = wanted(Path::new(file.name())).filter(|_| file.is_file()) else {
            continue;
        };
        let target = folder.join(inner);
        std::fs::create_dir_all(target.parent().unwrap_or(folder)).map_err(text)?;
        std::io::copy(&mut file, &mut std::fs::File::create(&target).map_err(text)?).map_err(text)?;
    }
    Ok(())
}

impl Packages {
    pub fn new(folder: PathBuf) -> Packages {
        Packages {
            folder,
            missing: Mutex::default(),
        }
    }

    pub fn translate(&self, language: &str, lines: &[String]) -> Result<Option<Vec<String>>, String> {
        let is_code = !language.is_empty() && language.bytes().all(|byte| byte.is_ascii_alphanumeric());
        let package = self.folder.join(format!("{language}_en"));
        if !is_code || !self.is_there(language, &package) {
            return Ok(None);
        }
        draft::translate(&package, lines).map(Some)
    }

    fn is_there(&self, language: &str, package: &Path) -> bool {
        let mut missing = self.missing.lock().unwrap_or_else(|p| p.into_inner());
        if package.join("model").exists() {
            return true;
        }
        if missing.get(language).is_some_and(|asked| asked.elapsed() < ASK_AGAIN) {
            return false;
        }
        let fetched = self.fetch(language, package).unwrap_or_else(|error| {
            eprintln!("music-server: could not fetch a translation model for {language}: {error}");
            false
        });
        if !fetched {
            missing.insert(language.to_string(), Instant::now());
        }
        fetched
    }

    fn fetch(&self, language: &str, package: &Path) -> Result<bool, String> {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(PATIENCE))
            .user_agent(AGENT);
        let agent: ureq::Agent = config.build().into();
        let listed = agent
            .get(INDEX)
            .call()
            .map_err(text)?
            .body_mut()
            .read_to_vec()
            .map_err(text)?;
        let listed: Vec<Listed> = serde_json::from_slice(&listed).map_err(text)?;
        let found = listed
            .iter()
            .find(|listed| listed.from_code == language && listed.to_code == "en");
        let Some(address) = found.and_then(|found| found.links.first()) else {
            return Ok(false);
        };
        let mut archive = tempfile::tempfile_in(&self.folder).map_err(text)?;
        let mut answer = agent.get(address).call().map_err(text)?;
        std::io::copy(&mut answer.body_mut().as_reader(), &mut archive).map_err(text)?;
        let partial = tempfile::tempdir_in(&self.folder).map_err(text)?;
        unpack(archive, partial.path())?;
        if !partial.path().join("model").exists() {
            return Ok(false);
        }
        std::fs::rename(partial.keep(), package).map_err(text)?;
        eprintln!("music-server: fetched the translation model for {language}");
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use zip::write::SimpleFileOptions;

    use super::*;

    #[test]
    fn a_package_is_unpacked_without_what_is_not_needed() {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in [
            "translate-xx_en/model/model.bin",
            "translate-xx_en/sentencepiece.model",
            "translate-xx_en/stanza/big.pt",
            "translate-xx_en/../../escaped",
        ] {
            archive.start_file(name, SimpleFileOptions::default()).unwrap();
            archive.write_all(b"x").unwrap();
        }
        let folder = tempfile::tempdir().unwrap();
        unpack(archive.finish().unwrap(), folder.path()).unwrap();
        assert!(folder.path().join("model/model.bin").exists());
        let mut names: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["model", "sentencepiece.model"]);
        assert!(!folder.path().join("../escaped").exists());
    }

    #[test]
    fn a_language_that_is_no_code_is_never_a_path() {
        let folder = tempfile::tempdir().unwrap();
        let packages = Packages::new(folder.path().into());
        for language in ["", "../ja", "a/b"] {
            assert_eq!(packages.translate(language, &["x".into()]), Ok(None));
        }
    }
}
