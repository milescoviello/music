use super::bitmap::{Area, Bitmap, area};

pub const WIDE: i32 = 5;
pub const TALL: i32 = 6;

const ROWS: [&str; 3] = [
    // Skins leave scraps in the two places before the space.
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ\"@\0\0 ",
    "0123456789\u{2026}.:()-'!_+\\/[]^&%,=$#",
    "\u{c5}\u{d6}\u{c4}?*",
];

pub fn place(letter: char) -> Option<Area> {
    let upper = letter.to_uppercase().next()?;
    let plain = match upper {
        '\u{2018}' | '\u{2019}' | '`' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{2013}' | '\u{2014}' | '~' => '-',
        '{' | '<' => '(',
        '}' | '>' => ')',
        ';' => ':',
        '|' => '/',
        other => unaccented(other),
    };
    ROWS.iter().enumerate().find_map(|(row, letters)| {
        let column = letters.chars().position(|known| known == plain)?;
        Some(area(column as i32 * WIDE, row as i32 * TALL, WIDE, TALL))
    })
}

fn unaccented(letter: char) -> char {
    match letter {
        '\u{c0}'..='\u{c3}' => 'A',
        '\u{c7}' => 'C',
        '\u{c8}'..='\u{cb}' => 'E',
        '\u{cc}'..='\u{cf}' => 'I',
        '\u{d1}' => 'N',
        '\u{d2}'..='\u{d5}' | '\u{d8}' => 'O',
        '\u{d9}'..='\u{dc}' => 'U',
        '\u{dd}' => 'Y',
        other => other,
    }
}

pub fn can_write(text: &str) -> bool {
    text.chars().all(|letter| place(letter).is_some())
}

pub fn write(canvas: &mut Bitmap, sheet: &Bitmap, text: &str, x: i32, y: i32) {
    for (index, letter) in text.chars().enumerate() {
        let from = place(letter).or_else(|| place('?'));
        if let Some(from) = from {
            canvas.copy(sheet, from, x + index as i32 * WIDE, y);
        }
    }
}
