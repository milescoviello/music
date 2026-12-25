mod dictionary;
mod names;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use self::dictionary::{Entry, gloss_words};
use self::names::{Name, meaning, pieces};
use crate::kept::replace;
use crate::times::now;

const REFRESH_AFTER: f64 = 30.0 * 86_400.0;
const ANSWER_KEPT: f64 = 600.0;
const MOST_GLOSSES: usize = 48;
/// A romanization that a gloss mentions now and then ("yoru") is not an English word.
const ENGLISH_AT_LEAST: u32 = 20;
const FIRST_LOOK: Duration = Duration::from_secs(300);
const BETWEEN_LOOKS: Duration = Duration::from_secs(6 * 3600);

type Lines = Box<dyn BufRead>;
type Download = Box<dyn Fn(&str) -> Result<Lines, String> + Send + Sync>;
pub type Glosses = HashMap<String, Vec<String>>;
pub type Answer = Arc<BTreeMap<String, [String; 1]>>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    asked: BTreeSet<String>,
    found: Glosses,
    downloaded: f64,
}

pub struct SearchMeanings {
    folder: PathBuf,
    translations: PathBuf,
    library: PathBuf,
    download: Download,
    english_at_least: u32,
    kept: Mutex<Option<(f64, Answer)>>,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl SearchMeanings {
    pub fn new(data: &Path, library: PathBuf) -> SearchMeanings {
        SearchMeanings::with(data, library, Box::new(dictionary::download), ENGLISH_AT_LEAST)
    }

    fn with(data: &Path, library: PathBuf, download: Download, english_at_least: u32) -> SearchMeanings {
        SearchMeanings {
            folder: data.join("meanings"),
            translations: data.join("song-translations"),
            library,
            download,
            english_at_least,
            kept: Mutex::default(),
        }
    }

    pub fn run_forever(&self) {
        std::thread::sleep(FIRST_LOOK);
        loop {
            if let Err(why) = self.look_up() {
                eprintln!("music-server: search meanings: {why}");
            }
            std::thread::sleep(BETWEEN_LOOKS);
        }
    }

    fn names(&self) -> Result<Vec<Name>, String> {
        let library = crate::library::live(&self.library).map_err(text)?;
        names::of_library(&library, &names::sung_in(&self.translations)).map_err(text)
    }

    fn read<T: Default + for<'a> Deserialize<'a>>(&self, name: &str) -> Result<T, String> {
        let path = self.folder.join(format!("{name}.json"));
        match std::fs::read(&path) {
            Ok(kept) => serde_json::from_slice(&kept).map_err(|e| format!("{}: {e}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    fn keep(&self, name: &str, kept: &impl Serialize) -> Result<(), String> {
        let kept = serde_json::to_vec(kept).map_err(text)?;
        replace(&self.folder.join(format!("{name}.json")), &kept).map_err(text)
    }

    fn english(&self, counts: &HashMap<String, u32>) -> HashSet<String> {
        let often = counts.iter().filter(|(_, count)| **count >= self.english_at_least);
        often.map(|(word, _)| word.clone()).collect()
    }

    fn dictionary(&self, language: &str, kept: &mut Kept) -> Result<PathBuf, String> {
        let folder = self.folder.join("dictionaries");
        let path = folder.join(format!("{language}.jsonl.gz"));
        if path.exists() && now() - kept.downloaded < REFRESH_AFTER {
            return Ok(path);
        }
        std::fs::create_dir_all(&folder).map_err(text)?;
        let partial = folder.join(format!("{language}.jsonl.part"));
        let mut lines = (self.download)(language)?;
        let file = BufWriter::new(std::fs::File::create(&partial).map_err(text)?);
        let mut out = GzEncoder::new(file, Compression::fast());
        std::io::copy(&mut lines, &mut out).map_err(text)?;
        out.finish().and_then(|mut file| file.flush()).map_err(text)?;
        std::fs::rename(&partial, &path).map_err(text)?;
        *kept = Kept {
            downloaded: now(),
            ..Kept::default()
        };
        Ok(path)
    }

    fn look_up_in(
        &self,
        language: &str,
        words: &HashSet<String>,
        counts: &mut HashMap<String, u32>,
    ) -> Result<usize, String> {
        let mut kept: Kept = self.read(language)?;
        let path = self.dictionary(language, &mut kept)?;
        let new: HashSet<&String> = words.iter().filter(|word| !kept.asked.contains(*word)).collect();
        if new.is_empty() {
            return Ok(0);
        }
        let mut seen = counts.clone();
        for line in BufReader::new(GzDecoder::new(std::fs::File::open(path).map_err(text)?)).lines() {
            let entry: Entry = serde_json::from_str(&line.map_err(text)?).map_err(text)?;
            let glosses = entry.glosses();
            if glosses.is_empty() {
                continue;
            }
            for word in gloss_words(&glosses).into_iter().filter(|word| word.len() > 2) {
                *seen.entry(word).or_default() += 1;
            }
            for key in entry.keys().into_iter().filter(|key| new.contains(key)) {
                let known = kept.found.entry(key).or_default();
                for gloss in &glosses {
                    if known.len() < MOST_GLOSSES && !known.contains(gloss) {
                        known.push(gloss.clone());
                    }
                }
            }
        }
        let count = new.len();
        kept.asked.extend(new.into_iter().cloned());
        self.keep(language, &kept)?;
        *counts = seen;
        self.keep("english", counts)?;
        eprintln!(
            "music-server: search meanings: {count} words looked up in {language}, {} known",
            kept.found.len()
        );
        Ok(count)
    }

    pub fn look_up(&self) -> Result<usize, String> {
        std::fs::create_dir_all(&self.folder).map_err(text)?;
        let mut counts: HashMap<String, u32> = self.read("english")?;
        let english = self.english(&counts);
        let mut wanted: HashMap<&str, HashSet<String>> = HashMap::new();
        let names = self.names()?;
        for name in &names {
            let pieces = pieces(&name.text, &english);
            for language in &name.languages {
                wanted.entry(language).or_default().extend(pieces.iter().cloned());
            }
        }
        let mut wanted: Vec<_> = wanted.into_iter().collect();
        wanted.sort_by_key(|(language, words)| (std::cmp::Reverse(words.len()), *language));
        let mut asked = 0;
        for (language, words) in wanted {
            match self.look_up_in(language, &words, &mut counts) {
                Ok(count) => asked += count,
                Err(why) => eprintln!("music-server: search meanings: the {language} dictionary: {why}"),
            }
        }
        *self.kept.lock().unwrap_or_else(|p| p.into_inner()) = None;
        Ok(asked)
    }

    fn by_id(&self) -> Result<Answer, String> {
        let english = self.english(&self.read("english")?);
        let names = self.names()?;
        let mut found: HashMap<&str, Glosses> = HashMap::new();
        for language in names.iter().flat_map(|name| &name.languages) {
            if !found.contains_key(language) {
                found.insert(language, self.read::<Kept>(language)?.found);
            }
        }
        let mut answer = BTreeMap::new();
        for name in names {
            let words = meaning(&name, &found, &english);
            if !words.is_empty() {
                let words = words.join(" ");
                answer.extend(name.ids.into_iter().map(|id| (id, [words.clone()])));
            }
        }
        Ok(Arc::new(answer))
    }

    pub fn answer(&self) -> Result<Answer, String> {
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, answer)) = &*kept
            && now() - at < ANSWER_KEPT
        {
            return Ok(answer.clone());
        }
        let answer = self.by_id()?;
        *kept = Some((now(), answer.clone()));
        Ok(answer)
    }
}

#[cfg(test)]
mod tests;
