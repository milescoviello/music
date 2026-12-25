mod beam;
mod pieces;
mod transformer;
mod weights;

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use self::pieces::Pieces;
use self::transformer::Transformer;
use self::weights::Weights;

const THREADS: usize = 8;
pub const COMMAND: &str = "draft";
const UNKNOWN: &str = "<unk>";
const START: &str = "<s>";
const END: &str = "</s>";
const SPACE: char = '\u{2581}';

struct Vocabulary {
    words: Vec<String>,
    places: HashMap<String, usize>,
    unknown: usize,
}

impl Vocabulary {
    fn read(folder: &Path) -> Result<Vocabulary, String> {
        let listed = folder.join("shared_vocabulary.json");
        let mut words: Vec<String> = if listed.exists() {
            let text = std::fs::read(&listed).map_err(|e| format!("{}: {e}", listed.display()))?;
            serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", listed.display()))?
        } else {
            let path = folder.join("shared_vocabulary.txt");
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            text.trim_end_matches('\n').split('\n').map(String::from).collect()
        };
        let unknown = words.iter().position(|word| word == UNKNOWN).unwrap_or(words.len());
        if unknown == words.len() {
            words.push(UNKNOWN.into());
        }
        let places: HashMap<String, usize> = words.iter().enumerate().map(|(at, word)| (word.clone(), at)).collect();
        Ok(Vocabulary { words, places, unknown })
    }

    fn place(&self, word: &str) -> usize {
        self.places.get(word).copied().unwrap_or(self.unknown)
    }

    fn text(&self, places: &[usize]) -> String {
        let known = places.iter().filter(|place| **place != self.unknown);
        let joined: String = known.map(|place| self.words[*place].as_str()).collect();
        joined.replace(SPACE, " ").trim().to_string()
    }
}

fn ends_the_source(folder: &Path) -> bool {
    std::fs::read(folder.join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .is_some_and(|config| config["add_source_eos"] == true)
}

/// A model holds over 100 MB and a language comes up once in a while, so it is run in a process of its
/// own, whose end gives all of it back.
pub fn translate(package: &Path, lines: &[String]) -> Result<Vec<String>, String> {
    let failed = |error: std::io::Error| format!("could not run the translation model: {error}");
    let mut child = Command::new(std::env::current_exe().map_err(failed)?)
        .arg(COMMAND)
        .arg(package)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut given) = child.stdin.take() {
        serde_json::to_writer(&mut given, lines).map_err(|e| failed(e.into()))?;
    }
    let done = child.wait_with_output().map_err(failed)?;
    if !done.status.success() {
        return Err(format!("the translation model stopped: {}", done.status));
    }
    serde_json::from_slice(&done.stdout).map_err(|e| failed(e.into()))
}

pub fn run(package: &Path) -> Result<(), String> {
    let lines: Vec<String> = serde_json::from_reader(std::io::stdin()).map_err(|e| e.to_string())?;
    let english = translated(package, &lines)?;
    serde_json::to_writer(std::io::stdout(), &english).map_err(|e| e.to_string())
}

fn translated(package: &Path, lines: &[String]) -> Result<Vec<String>, String> {
    let folder = package.join("model");
    let pieces = Pieces::read(&package.join("sentencepiece.model"))?;
    let vocabulary = Vocabulary::read(&folder)?;
    let model = Transformer::new(Weights::read(&folder.join("model.bin"))?)?;
    let is_ended = ends_the_source(&folder);
    let (start, end) = (vocabulary.place(START), vocabulary.place(END));
    let one = |line: &String| {
        let mut source: Vec<usize> = pieces.split(line).iter().map(|piece| vocabulary.place(piece)).collect();
        if source.is_empty() {
            return String::new();
        }
        if is_ended {
            source.push(end);
        }
        vocabulary.text(&beam::best(&model, &source, start, end))
    };
    let share = lines.len().div_ceil(THREADS).max(1);
    let english = std::thread::scope(|scope| {
        let working: Vec<_> = lines
            .chunks(share)
            .map(|lines| scope.spawn(move || lines.iter().map(one).collect::<Vec<String>>()))
            .collect();
        working
            .into_iter()
            .map(|work| work.join())
            .collect::<Result<Vec<_>, _>>()
    });
    english
        .map(|english| english.concat())
        .map_err(|_| "the draft translation stopped".to_string())
}

#[cfg(test)]
mod tests;
