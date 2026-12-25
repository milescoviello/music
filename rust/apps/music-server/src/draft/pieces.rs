use std::collections::HashMap;
use std::path::Path;

use super::{SPACE, UNKNOWN};

const PIECE: u64 = 1;
const NORMALIZER: u64 = 3;
const TEXT: u64 = 1;
const SCORE: u64 = 2;
const KIND: u64 = 3;
const RULES: u64 = 2;
const NORMAL: u64 = 1;
const GIVEN: u64 = 4;
const UNKNOWN_PENALTY: f32 = 10.0;

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Float(f32),
}

fn number(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        number |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}

fn fields(mut bytes: &[u8]) -> impl Iterator<Item = (u64, Field<'_>)> {
    std::iter::from_fn(move || {
        let key = number(&mut bytes)?;
        let field = match key & 7 {
            0 => Field::Number(number(&mut bytes)?),
            2 => {
                let size = number(&mut bytes)? as usize;
                let (value, rest) = bytes.split_at_checked(size)?;
                bytes = rest;
                Field::Bytes(value)
            }
            5 => {
                let (value, rest) = bytes.split_first_chunk::<4>()?;
                bytes = rest;
                Field::Float(f32::from_le_bytes(*value))
            }
            _ => return None,
        };
        Some((key >> 3, field))
    })
}

#[derive(Default)]
struct Rules {
    units: Vec<u32>,
    texts: Vec<u8>,
}

impl Rules {
    fn read(bytes: &[u8]) -> Option<Rules> {
        let (size, rest) = bytes.split_first_chunk::<4>()?;
        let (units, texts) = rest.split_at_checked(u32::from_le_bytes(*size) as usize)?;
        let (units, _) = units.as_chunks::<4>();
        Some(Rules {
            units: units.iter().map(|unit| u32::from_le_bytes(*unit)).collect(),
            texts: texts.to_vec(),
        })
    }

    fn longest(&self, text: &str) -> Option<(usize, &str)> {
        let next = |unit: u32| ((unit >> 10) << ((unit & 0x200) >> 6)) as usize;
        let mut at = next(*self.units.first()?);
        let mut found = None;
        for (length, byte) in text.bytes().enumerate() {
            at ^= usize::from(byte);
            let Some(unit) = self
                .units
                .get(at)
                .filter(|unit| **unit & 0x8000_00ff == u32::from(byte))
            else {
                break;
            };
            at ^= next(*unit);
            if unit >> 8 & 1 == 1 {
                found = self
                    .units
                    .get(at)
                    .map(|unit| (length + 1, (unit & 0x7fff_ffff) as usize));
            }
        }
        let (length, start) = found?;
        let written = self.texts.get(start..)?.split(|byte| *byte == 0).next()?;
        Some((length, std::str::from_utf8(written).ok()?))
    }

    fn applied(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(letter) = rest.chars().next() {
            let (length, written) = self
                .longest(rest)
                .filter(|(length, _)| rest.is_char_boundary(*length))
                .unwrap_or((letter.len_utf8(), &rest[..letter.len_utf8()]));
            out.push_str(written);
            rest = &rest[length..];
        }
        out
    }
}

pub struct Pieces {
    scores: HashMap<String, f32>,
    rules: Rules,
    longest: usize,
    unknown: f32,
}

impl Pieces {
    pub fn read(path: &Path) -> Result<Pieces, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Pieces::parsed(&bytes).ok_or_else(|| format!("{} is not a list of pieces", path.display()))
    }

    fn parsed(bytes: &[u8]) -> Option<Pieces> {
        let (mut scores, mut given, mut rules) = (HashMap::new(), Vec::new(), Rules::default());
        for (key, field) in fields(bytes) {
            match (key, field) {
                (PIECE, Field::Bytes(piece)) => {
                    let (mut text, mut score, mut kind) = (None, 0.0, NORMAL);
                    for (key, field) in fields(piece) {
                        match (key, field) {
                            (TEXT, Field::Bytes(bytes)) => text = std::str::from_utf8(bytes).ok(),
                            (SCORE, Field::Float(value)) => score = value,
                            (KIND, Field::Number(value)) => kind = value,
                            _ => {}
                        }
                    }
                    match kind {
                        NORMAL => _ = scores.insert(text?.to_string(), score),
                        GIVEN => given.push(text?.to_string()),
                        _ => {}
                    }
                }
                (NORMALIZER, Field::Bytes(normalizer)) => {
                    for (key, field) in fields(normalizer) {
                        if let (RULES, Field::Bytes(bytes)) = (key, field) {
                            rules = Rules::read(bytes)?;
                        }
                    }
                }
                _ => {}
            }
        }
        let worst = scores.values().copied().reduce(f32::min)?;
        let best = scores.values().copied().reduce(f32::max)?;
        for text in given {
            let score = text.chars().count() as f32 * best - 0.1;
            scores.insert(text, score);
        }
        Some(Pieces {
            longest: scores.keys().map(String::len).max()?,
            unknown: worst - UNKNOWN_PENALTY,
            scores,
            rules,
        })
    }

    fn written(&self, line: &str) -> String {
        let plain = self.rules.applied(line);
        let words = plain.split(' ').filter(|word| !word.is_empty());
        words.flat_map(|word| [SPACE.to_string(), word.to_string()]).collect()
    }

    pub fn split(&self, line: &str) -> Vec<String> {
        let text = self.written(line);
        let mut ways: Vec<Option<(f32, usize, bool)>> = vec![None; text.len() + 1];
        ways[0] = Some((0.0, 0, true));
        for (start, letter) in text.char_indices() {
            let Some((before, _, _)) = ways[start] else {
                continue;
            };
            let mut try_way = |end: usize, score: f32, is_known: bool| {
                if ways[end].is_none_or(|(other, _, _)| before + score > other) {
                    ways[end] = Some((before + score, start, is_known));
                }
            };
            let mut has_letter = false;
            let ends = text[start..].char_indices().map(|(at, letter)| at + letter.len_utf8());
            for length in ends.take_while(|length| *length <= self.longest) {
                if let Some(score) = self.scores.get(&text[start..start + length]) {
                    has_letter |= length == letter.len_utf8();
                    try_way(start + length, *score, true);
                }
            }
            if !has_letter {
                try_way(start + letter.len_utf8(), self.unknown, false);
            }
        }
        let mut pieces: Vec<String> = Vec::new();
        let (mut end, mut was_known) = (text.len(), true);
        while end > 0
            && let Some((_, start, is_known)) = ways[end]
        {
            if is_known {
                pieces.push(text[start..end].to_string());
            } else if was_known {
                pieces.push(UNKNOWN.to_string());
            }
            (end, was_known) = (start, is_known);
        }
        pieces.reverse();
        pieces
    }
}
