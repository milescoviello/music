use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::rc::Rc;

pub const PART_OF_SPEECH: usize = 0;
pub const SAID: usize = 9;
pub const KANA: usize = 17;

const MAGIC: u32 = 0xef71_8f77;
const VERSION: u32 = 102;
const HEAD: u64 = 72;
const UNIT: u64 = 8;
const TOKEN: usize = 16;
const NAME: usize = 32;
const PLANE: usize = 0xffff;
const MOST_GROUPED: usize = 24;
const LONGEST_FEATURES: usize = 1024;

const EDGE: u16 = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub surface: String,
    pub space_before: String,
    pub is_unknown: bool,
    pub category: u8,
    features: Vec<String>,
}

impl Word {
    pub fn feature(&self, at: usize) -> &str {
        self.features.get(at).map_or("", String::as_str)
    }
}

#[derive(Debug, Clone, Copy)]
struct Token {
    left: u16,
    right: u16,
    cost: i16,
    features: u32,
}

/// One of MeCab's compiled dictionaries, read where it lies: UniDic is 190 MB, and a line needs a few
/// hundred small reads of it, which the system keeps cached.
struct Dictionary {
    file: File,
    tokens_at: u64,
    features_at: u64,
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn unreadable(path: &Path) -> Error {
    Error::new(
        ErrorKind::InvalidData,
        format!("{} is not a dictionary this can read", path.display()),
    )
}

impl Dictionary {
    fn open(path: &Path) -> Result<Dictionary> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = [0; HEAD as usize];
        file.read_exact_at(&mut head, 0)?;
        if number(&head, 0) ^ MAGIC != size as u32 || number(&head, 4) != VERSION {
            return Err(unreadable(path));
        }
        let tokens_at = HEAD + u64::from(number(&head, 24));
        Ok(Dictionary {
            file,
            tokens_at,
            features_at: tokens_at + u64::from(number(&head, 28)),
        })
    }

    fn unit(&self, at: i64) -> Result<Option<(i32, u32)>> {
        let mut unit = [0; UNIT as usize];
        let at = HEAD + u64::try_from(at).unwrap_or(u64::MAX / UNIT - HEAD) * UNIT;
        if at + UNIT > self.tokens_at {
            return Ok(None);
        }
        self.file.read_exact_at(&mut unit, at)?;
        Ok(Some((number(&unit, 0) as i32, number(&unit, 4))))
    }

    fn prefixes(&self, text: &[u8]) -> Result<Vec<(usize, i32)>> {
        let mut found = Vec::new();
        let Some((mut base, _)) = self.unit(0)? else {
            return Ok(found);
        };
        for length in 0..=text.len() {
            if let Some((value, check)) = self.unit(i64::from(base))?
                && check == base as u32
                && value < 0
            {
                found.push((length, -value - 1));
            }
            let Some(byte) = text.get(length) else {
                break;
            };
            match self.unit(i64::from(base) + i64::from(*byte) + 1)? {
                Some((next, check)) if check == base as u32 => base = next,
                _ => break,
            }
        }
        Ok(found)
    }

    fn tokens(&self, place: i32) -> Result<Vec<Token>> {
        let (count, first) = ((place & 0xff) as usize, (place >> 8) as u64);
        let mut bytes = vec![0; count * TOKEN];
        self.file
            .read_exact_at(&mut bytes, self.tokens_at + first * TOKEN as u64)?;
        let (tokens, _) = bytes.as_chunks::<TOKEN>();
        Ok(tokens
            .iter()
            .map(|token| Token {
                left: half(token, 0),
                right: half(token, 2),
                cost: half(token, 6) as i16,
                features: number(token, 8),
            })
            .collect())
    }

    fn features(&self, token: Token) -> Result<Vec<String>> {
        let mut bytes = vec![0; LONGEST_FEATURES];
        let read = self
            .file
            .read_at(&mut bytes, self.features_at + u64::from(token.features))?;
        let end = bytes[..read].iter().position(|byte| *byte == 0).unwrap_or(read);
        Ok(columns(&String::from_utf8_lossy(&bytes[..end])))
    }
}

fn columns(line: &str) -> Vec<String> {
    let mut columns = vec![String::new()];
    let mut is_quoted = false;
    for letter in line.chars() {
        match letter {
            '"' => is_quoted = !is_quoted,
            ',' if !is_quoted => columns.push(String::new()),
            _ => columns.last_mut().into_iter().for_each(|column| column.push(letter)),
        }
    }
    columns
}

#[derive(Clone, Copy)]
struct Character(u32);

impl Character {
    fn is_like(self, other: Character) -> bool {
        (self.0 & other.0) & 0x3_ffff != 0
    }

    fn category(self) -> u8 {
        (self.0 >> 18) as u8
    }

    fn most_letters(self) -> usize {
        (self.0 >> 26 & 0xf) as usize
    }

    fn is_grouped(self) -> bool {
        self.0 >> 30 & 1 != 0
    }

    fn is_always_guessed(self) -> bool {
        self.0 >> 31 & 1 != 0
    }
}

struct Connections {
    file: File,
    left_size: usize,
}

struct Node {
    start: usize,
    end: usize,
    token: Token,
    category: u8,
    is_unknown: bool,
    cost: i64,
    before: Option<usize>,
}

pub struct Tagger {
    words: Dictionary,
    unknown: Dictionary,
    guesses: Vec<Vec<Token>>,
    characters: Vec<Character>,
    space: Character,
    connections: Connections,
}

impl Connections {
    fn costs_before(&self, left: u16) -> Result<Vec<i16>> {
        let mut bytes = vec![0; self.left_size * 2];
        let at = 4 + u64::from(left) * bytes.len() as u64;
        self.file.read_exact_at(&mut bytes, at)?;
        let (costs, _) = bytes.as_chunks::<2>();
        Ok(costs.iter().map(|cost| i16::from_le_bytes(*cost)).collect())
    }
}

type Rows = RefCell<HashMap<u16, Rc<Vec<i16>>>>;

impl Tagger {
    pub fn open(folder: &Path) -> std::result::Result<Tagger, String> {
        Tagger::read(folder).map_err(|error| format!("the Japanese dictionary at {}: {error}", folder.display()))
    }

    fn read(folder: &Path) -> Result<Tagger> {
        let unknown = Dictionary::open(&folder.join("unk.dic"))?;
        let path = folder.join("char.bin");
        let bytes = std::fs::read(&path)?;
        let count = bytes
            .first_chunk()
            .map_or(0, |count| u32::from_le_bytes(*count) as usize);
        let map_at = 4 + count * NAME;
        if bytes.len() != map_at + PLANE * 4 {
            return Err(unreadable(&path));
        }
        let guesses = bytes[4..map_at]
            .chunks(NAME)
            .map(|name| {
                let name = name.split(|byte| *byte == 0).next().unwrap_or_default();
                let found = unknown.prefixes(name)?;
                let whole = found.into_iter().find(|(length, _)| *length == name.len());
                whole.map_or(Ok(Vec::new()), |(_, place)| unknown.tokens(place))
            })
            .collect::<Result<_>>()?;
        let (map, _) = bytes[map_at..].as_chunks::<4>();
        let characters: Vec<Character> = map.iter().map(|info| Character(u32::from_le_bytes(*info))).collect();
        let file = File::open(folder.join("matrix.bin"))?;
        let mut size = [0; 4];
        file.read_exact_at(&mut size, 0)?;
        Ok(Tagger {
            words: Dictionary::open(&folder.join("sys.dic"))?,
            unknown,
            guesses,
            space: characters[' ' as usize],
            characters,
            connections: Connections {
                file,
                left_size: usize::from(half(&size, 0)),
            },
        })
    }

    fn character(&self, letter: char) -> Character {
        self.characters
            .get(letter as usize)
            .copied()
            .unwrap_or(self.characters[0])
    }

    fn alike(&self, text: &str, start: usize, mut like: Character) -> (usize, usize) {
        let (mut end, mut count) = (start, 0);
        for letter in text[start..].chars() {
            let character = self.character(letter);
            if !like.is_like(character) {
                break;
            }
            like = character;
            end += letter.len_utf8();
            count += 1;
        }
        (end, count)
    }

    /// In the order MeCab keeps them, the last found first, which decides between equal costs.
    fn starting(&self, text: &str, at: usize) -> Result<Vec<Node>> {
        let (start, _) = self.alike(text, at, self.space);
        let Some(first) = text[start..].chars().next() else {
            return Ok(Vec::new());
        };
        let character = self.character(first);
        let node = |end: usize, token: Token, is_unknown: bool| Node {
            start,
            end,
            token,
            category: character.category(),
            is_unknown,
            cost: 0,
            before: None,
        };
        let mut nodes = Vec::new();
        for (length, place) in self.words.prefixes(&text.as_bytes()[start..])? {
            let tokens = self.words.tokens(place)?;
            nodes.extend(tokens.into_iter().map(|token| node(start + length, token, false)));
        }
        if nodes.is_empty() || character.is_always_guessed() {
            for end in self.guessed_ends(text, start, first, character, nodes.is_empty()) {
                let guesses = self
                    .guesses
                    .get(usize::from(character.category()))
                    .into_iter()
                    .flatten();
                nodes.extend(guesses.map(|token| node(end, *token, true)));
            }
        }
        nodes.reverse();
        Ok(nodes)
    }

    fn guessed_ends(&self, text: &str, start: usize, first: char, character: Character, is_needed: bool) -> Vec<usize> {
        let mut end = start + first.len_utf8();
        let (mut ends, mut grouped) = (Vec::new(), None);
        if character.is_grouped() {
            let (group_end, count) = self.alike(text, end, character);
            if count <= MOST_GROUPED {
                ends.push(group_end);
            }
            grouped = Some(group_end);
        }
        for _ in 0..character.most_letters() {
            if grouped == Some(end) {
                continue;
            }
            ends.push(end);
            match text[end..].chars().next() {
                Some(next) if character.is_like(self.character(next)) => end += next.len_utf8(),
                _ => break,
            }
        }
        if ends.is_empty() && is_needed {
            ends.push(end);
        }
        ends
    }

    fn costs(&self, left: u16, rows: &Rows) -> Result<Rc<Vec<i16>>> {
        if let Some(row) = rows.borrow().get(&left) {
            return Ok(row.clone());
        }
        let row = Rc::new(self.connections.costs_before(left)?);
        rows.borrow_mut().insert(left, row.clone());
        Ok(row)
    }

    pub fn words(&self, text: &str) -> Result<Vec<Word>> {
        let rows = Rows::default();
        let mut nodes: Vec<Node> = Vec::new();
        let mut ending: Vec<Vec<usize>> = vec![Vec::new(); text.len() + 1];
        let cheapest = |nodes: &[Node], ending: &[Vec<usize>], at: usize, left: u16| -> Result<(i64, Option<usize>)> {
            let costs = self.costs(left, &rows)?;
            let cost = |right: u16| i64::from(costs.get(usize::from(right)).copied().unwrap_or(0));
            let before = ending[at].iter().rev();
            let best = before
                .map(|before| (nodes[*before].cost + cost(nodes[*before].token.right), Some(*before)))
                .min_by_key(|(cost, _)| *cost);
            Ok(best.unwrap_or((cost(EDGE), None)))
        };
        for at in 0..text.len() {
            if at > 0 && ending[at].is_empty() {
                continue;
            }
            for mut node in self.starting(text, at)? {
                let (cost, before) = cheapest(&nodes, &ending, at, node.token.left)?;
                node.cost = cost + i64::from(node.token.cost);
                node.before = before;
                ending[node.end].push(nodes.len());
                nodes.push(node);
            }
        }
        let end = (0..=text.len()).rev().find(|at| !ending[*at].is_empty()).unwrap_or(0);
        let (_, mut last) = cheapest(&nodes, &ending, end, EDGE)?;
        let mut path = Vec::new();
        while let Some(at) = last {
            path.push(&nodes[at]);
            last = nodes[at].before;
        }
        path.reverse();
        let mut said = 0;
        path.into_iter()
            .map(|node| {
                let space = text[said..node.start].to_string();
                said = node.end;
                self.word(text, node, space)
            })
            .collect()
    }

    fn word(&self, text: &str, node: &Node, space_before: String) -> Result<Word> {
        let dictionary = if node.is_unknown { &self.unknown } else { &self.words };
        Ok(Word {
            surface: text[node.start..node.end].to_string(),
            space_before,
            is_unknown: node.is_unknown,
            category: node.category,
            features: dictionary.features(node.token)?,
        })
    }
}
