use crate::japanese::sound;

const INITIALS: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h",
];
const VOWELS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu",
    "ui", "i",
];
const FINALS: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng", "t",
    "t", "k", "t", "p", "t",
];
const FIRST_HANGUL: u32 = 0xac00;

const LETTERS: [(&str, &[&str]); 2] = [
    (
        "абвгдеёжзийклмнопрстуфхцчшщъыьэюяієїґ",
        &[
            "a", "b", "v", "g", "d", "e", "e", "zh", "z", "i", "i", "k", "l", "m", "n", "o", "p", "r", "s", "t", "u",
            "f", "kh", "ts", "ch", "sh", "shch", "", "y", "", "e", "iu", "ia", "i", "ie", "i", "g",
        ],
    ),
    (
        "αβγδεζηθικλμνξοπρσςτυφχψω",
        &[
            "a", "v", "g", "d", "e", "z", "i", "th", "i", "k", "l", "m", "n", "x", "o", "p", "r", "s", "s", "t", "y",
            "f", "ch", "ps", "o",
        ],
    ),
];

fn hiragana(letter: char) -> char {
    match letter {
        'ァ'..='ヶ' => char::from_u32(letter as u32 - 0x60).unwrap_or(letter),
        _ => letter,
    }
}

fn kana(letter: char) -> Option<&'static str> {
    match letter {
        'を' => Some("o"),
        'ゃ' | 'ゅ' | 'ょ' | 'っ' | 'ゎ' | 'ゐ' | 'ゑ' => None,
        'ぁ'..='ん' | 'ゔ' => sound(letter),
        _ => None,
    }
}

fn small_y(letter: char) -> Option<&'static str> {
    match letter {
        'ゃ' => Some("a"),
        'ゅ' => Some("u"),
        'ょ' => Some("o"),
        _ => None,
    }
}

fn joined_with_y(sound: &str, vowel: &str) -> String {
    let stem = sound.strip_suffix('i').unwrap_or(sound);
    let y = if ["sh", "ch", "j"].contains(&stem) { "" } else { "y" };
    format!("{stem}{y}{vowel}")
}

fn spelt_kana(text: &str) -> String {
    let letters: Vec<char> = text.chars().map(hiragana).collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(letter) = letters.get(at).copied() {
        let next = letters.get(at + 1).copied();
        at += 1;
        match (letter, kana(letter)) {
            ('っ', _) => {
                let follows = next.map(|next| kana(next).map_or_else(|| next.to_string(), String::from));
                let doubled = follows.and_then(|sound| sound.chars().next());
                out.extend(doubled.filter(|sound| !"aiueon".contains(*sound) && *sound != 'っ' && *sound != 'ー'));
            }
            ('ー', _) => out.extend(out.chars().next_back()),
            (_, Some(sound)) => match next.and_then(small_y) {
                Some(vowel) => {
                    out.push_str(&joined_with_y(sound, vowel));
                    at += 1;
                }
                None => out.push_str(sound),
            },
            _ => out.push(letter),
        }
    }
    out
}

fn hangul(letter: char) -> Option<String> {
    let place = (letter as u32).checked_sub(FIRST_HANGUL)? as usize;
    let initial = INITIALS.get(place / 588)?;
    Some(format!("{initial}{}{}", VOWELS[place % 588 / 28], FINALS[place % 28]))
}

pub fn latin(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for letter in spelt_kana(text).chars() {
        let known = LETTERS.iter().find_map(|(letters, sounds)| {
            let at = letters.chars().position(|other| other == letter)?;
            Some(sounds[at])
        });
        match (known, hangul(letter)) {
            (Some(sound), _) => out.push_str(sound),
            (None, Some(sounds)) => out.push_str(&sounds),
            (None, None) => out.push(letter),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_spelt_in_latin_letters() {
        for (name, expected) in [
            ("そよかぜの港", "soyokazeno港"),
            ("キャット", "kyatto"),
            ("しょうねん", "shounen"),
            ("ジュース", "juusu"),
            ("ひを", "hio"),
            ("гавань", "gavan"),
            ("щи", "shchi"),
            ("θάλασσα", "thάlassa"),
            ("한국", "hanguk"),
            ("plain é", "plain é"),
        ] {
            assert_eq!(latin(name), expected, "{name}");
        }
    }
}
