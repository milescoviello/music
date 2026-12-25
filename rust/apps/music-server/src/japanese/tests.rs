use std::path::Path;

use super::*;

const NAMES: [&str; 8] = [
    "DEFAULT", "SPACE", "KANJI", "SYMBOL", "NUMERIC", "ALPHA", "HIRAGANA", "KATAKANA",
];
const GROUPED: u32 = 1 << 30;
const GUESSED: u32 = 1 << 31;

struct Entry {
    surface: &'static str,
    left: u16,
    right: u16,
    cost: i16,
    features: String,
}

fn word(surface: &'static str, kind: &str, said: &str, kana: &str, cost: i16) -> Entry {
    let mut columns = vec!["*"; 26];
    (columns[0], columns[7], columns[9], columns[17]) = (kind, "\"a,b\"", said, kana);
    Entry {
        surface,
        left: 1,
        right: 1,
        cost,
        features: columns.join(","),
    }
}

#[derive(Default)]
struct Trie {
    units: Vec<(i32, u32)>,
    bases: std::collections::HashSet<usize>,
}

impl Trie {
    fn place(&mut self, words: &[(&[u8], i32)], depth: usize) -> i32 {
        let label = |word: &[u8]| word.get(depth).map_or(0, |byte| usize::from(*byte) + 1);
        let mut labels: Vec<usize> = words.iter().map(|(word, _)| label(word)).collect();
        labels.dedup();
        let base = (1..)
            .filter(|base| !self.bases.contains(base))
            .find(|base| {
                labels
                    .iter()
                    .all(|label| self.units.get(base + label).is_none_or(|unit| unit.1 == 0))
            })
            .unwrap();
        self.bases.insert(base);
        self.units.resize(self.units.len().max(base + 300), (0, 0));
        for label in &labels {
            self.units[base + label].1 = base as u32;
        }
        for wanted in labels {
            let under: Vec<_> = words
                .iter()
                .filter(|(word, _)| label(word) == wanted)
                .copied()
                .collect();
            self.units[base + wanted].0 = match wanted {
                0 => -under[0].1 - 1,
                _ => self.place(&under, depth + 1),
            };
        }
        base as i32
    }
}

fn dictionary(path: &Path, mut entries: Vec<Entry>) {
    entries.sort_by(|a, b| a.surface.as_bytes().cmp(b.surface.as_bytes()));
    let (mut tokens, mut features, mut places) = (Vec::new(), Vec::new(), Vec::<(&[u8], i32)>::new());
    for (at, entry) in entries.iter().enumerate() {
        match places.last_mut() {
            Some((surface, place)) if *surface == entry.surface.as_bytes() => *place += 1,
            _ => places.push((entry.surface.as_bytes(), (at as i32) << 8 | 1)),
        }
        for number in [entry.left, entry.right, 0, entry.cost as u16] {
            tokens.extend(number.to_le_bytes());
        }
        tokens.extend((features.len() as u32).to_le_bytes());
        tokens.extend([0; 4]);
        features.extend(entry.features.as_bytes());
        features.push(0);
    }
    let mut trie = Trie {
        units: vec![(0, 0); 300],
        ..Trie::default()
    };
    trie.units[0].0 = trie.place(&places, 0);
    let units: Vec<u8> = trie
        .units
        .iter()
        .flat_map(|(base, check)| [base.to_le_bytes(), check.to_le_bytes()].concat())
        .collect();
    let size = 72 + units.len() + tokens.len() + features.len();
    let mut file = Vec::new();
    for number in [size as u32 ^ 0xef71_8f77, 102, 0, 0, 2, 2] {
        file.extend(number.to_le_bytes());
    }
    for part in [&units, &tokens, &features] {
        file.extend((part.len() as u32).to_le_bytes());
    }
    file.resize(72, 0);
    file.extend([units, tokens, features].concat());
    std::fs::write(path, file).unwrap();
}

fn characters(path: &Path) {
    let info = |category: u32, flags: u32| (1 << category) | (category << 18) | flags;
    let mut file = (NAMES.len() as u32).to_le_bytes().to_vec();
    for name in NAMES {
        let mut padded = name.as_bytes().to_vec();
        padded.resize(32, 0);
        file.extend(padded);
    }
    for letter in 0..0xffff_u32 {
        let kind = match char::from_u32(letter).unwrap_or('\0') {
            ' ' => info(1, 0),
            '0'..='9' => info(4, GROUPED | GUESSED),
            'a'..='z' | 'A'..='Z' => info(5, GROUPED | GUESSED),
            'ぁ'..='ゟ' => info(6, GROUPED),
            'ァ'..='ー' | 'ｦ'..='ﾟ' => info(7, GROUPED | GUESSED),
            '\u{4e00}'..='\u{9fff}' => info(2, 2 << 26),
            _ => info(0, GROUPED),
        };
        file.extend(kind.to_le_bytes());
    }
    std::fs::write(path, file).unwrap();
}

fn readings() -> (tempfile::TempDir, Readings) {
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    dictionary(
        &at("sys.dic"),
        vec![
            word("夜", "名詞", "ヨル", "ヨル", 100),
            word("夜", "接尾辞", "ヤ", "ヤ", 900),
            word("は", "助詞", "ワ", "ハ", 10),
            word("は", "名詞", "ハ", "ハ", 500),
            word("歯", "名詞", "ハ", "ハ", 100),
            word("東京", "名詞", "トーキョー", "トウキョウ", 100),
            word("東", "名詞", "ヒガシ", "ヒガシ", 100),
            word("乗っ", "動詞", "ノッ", "ノッ", 100),
            word("〇", "名詞", "レイ", "レイ", 100),
            word("！", "補助記号", "", "", 100),
        ],
    );
    let guesses = NAMES.iter().map(|name| word(name, "名詞", "", "", 1000)).collect();
    dictionary(&at("unk.dic"), guesses);
    characters(&at("char.bin"));
    let sizes = [2u16, 2].map(u16::to_le_bytes).concat();
    let costs = [0i16, 0, 0, 5].map(i16::to_le_bytes).concat();
    std::fs::write(at("matrix.bin"), [sizes, costs].concat()).unwrap();
    let readings = Readings::open(folder.path()).unwrap();
    (folder, readings)
}

fn read(readings: &Readings, line: &str) -> Vec<(String, String)> {
    let tokens = readings.tokens(line).unwrap();
    assert_eq!(
        tokens.iter().map(|token| token.text.as_str()).collect::<String>(),
        line.trim_end()
    );
    tokens
        .into_iter()
        .map(|token| (token.text, token.reading.unwrap_or_default()))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(text, reading)| (text.to_string(), reading.to_string()))
        .collect()
}

#[test]
fn words_are_split_and_read_with_particles_as_they_are_said() {
    let (_folder, readings) = readings();
    assert_eq!(read(&readings, "夜は"), pairs(&[("夜", "yoru"), ("は", "wa")]));
    assert_eq!(
        read(&readings, "東京は東！"),
        pairs(&[("東京", "tokyo"), ("は", "wa"), ("東", "higashi"), ("！", "!")])
    );
    assert_eq!(read(&readings, "〇は"), pairs(&[("〇", "rei"), ("は", "wa")]));
    assert_eq!(read(&readings, "乗っ"), pairs(&[("乗っ", "noっ")]));
}

#[test]
fn unknown_words_are_grouped_by_their_letters() {
    let (_folder, readings) = readings();
    assert_eq!(
        read(&readings, "ダンス  Goodbye 12夜 "),
        pairs(&[
            ("ダンス", "dansu"),
            ("  ", ""),
            ("Goodbye", ""),
            (" ", ""),
            ("12", ""),
            ("夜", "yoru")
        ])
    );
    assert_eq!(read(&readings, "ﾀﾞﾝｽ"), pairs(&[("ﾀﾞﾝｽ", "dansu")]));
    assert_eq!(read(&readings, "привет"), pairs(&[("привет", "??????")]));
    assert_eq!(read(&readings, "海夜は"), pairs(&[("海夜", "??"), ("は", "wa")]));
    assert_eq!((read(&readings, ""), read(&readings, "  ").len()), (vec![], 0));
}

#[test]
fn a_folder_without_the_dictionary_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    assert!(
        Readings::open(folder.path())
            .err()
            .unwrap()
            .contains("Japanese dictionary")
    );
    let (whole, _) = readings();
    std::fs::write(whole.path().join("sys.dic"), [0; 100]).unwrap();
    assert!(Readings::open(whole.path()).err().unwrap().contains("not a dictionary"));
}
