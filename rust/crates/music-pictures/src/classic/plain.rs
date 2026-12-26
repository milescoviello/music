use std::collections::HashMap;

use super::bitmap::{Area, Bitmap, area};
use super::letters;
use super::sheets::{PlaylistColours, Sheet, Sheets};

type Colour = [u8; 4];

const FACE: Colour = [52, 50, 68, 255];
const LIGHT: Colour = [104, 100, 134, 255];
const DARK: Colour = [18, 17, 26, 255];
const GLASS: Colour = [9, 8, 14, 255];
const LIT: Colour = [196, 176, 255, 255];
const DIM: Colour = [84, 76, 112, 255];
const INK: Colour = [226, 222, 240, 255];

pub fn sheets() -> Sheets {
    let mut text = Bitmap::new(155, 18, GLASS);
    write_letters(&mut text, LIT);
    let mut label = Bitmap::new(155, 18, FACE);
    write_letters(&mut label, INK);
    let bitmaps = HashMap::from([
        (Sheet::Main, main_window(&label)),
        (Sheet::TitleBar, title_bar(&label)),
        (Sheet::Buttons, buttons()),
        (Sheet::Numbers, numbers()),
        (Sheet::Text, text),
        (Sheet::Position, position()),
        (Sheet::Volume, slider(68, 0, false)),
        (Sheet::Balance, slider(38, 9, true)),
        (Sheet::Stereo, stereo()),
        (Sheet::PlayState, play_state()),
        (Sheet::Toggles, toggles(&label)),
        (Sheet::Playlist, playlist(&label)),
    ]);
    Sheets {
        bitmaps,
        visualiser: visualiser(),
        playlist: PlaylistColours {
            normal: LIT,
            current: [255, 255, 255, 255],
            behind: GLASS,
            behind_chosen: [66, 54, 110, 255],
        },
    }
}

fn mixed(from: Colour, to: Colour, part: f32) -> Colour {
    let at = |index: usize| (from[index] as f32 + (to[index] as f32 - from[index] as f32) * part) as u8;
    [at(0), at(1), at(2), 255]
}

fn edged(canvas: &mut Bitmap, place: Area, face: Colour, above: Colour, below: Colour) {
    let Area { x, y, width, height } = place;
    canvas.fill(place, face);
    canvas.fill(area(x, y, width, 1), above);
    canvas.fill(area(x, y, 1, height), above);
    canvas.fill(area(x, y + height - 1, width, 1), below);
    canvas.fill(area(x + width - 1, y, 1, height), below);
}

fn raised(canvas: &mut Bitmap, place: Area) {
    edged(canvas, place, FACE, LIGHT, DARK);
}

fn pressed(canvas: &mut Bitmap, place: Area) {
    edged(canvas, place, mixed(FACE, DARK, 0.45), DARK, LIGHT);
}

fn sunken(canvas: &mut Bitmap, place: Area) {
    edged(canvas, place, GLASS, DARK, LIGHT);
}

fn picture(canvas: &mut Bitmap, x: i32, y: i32, colour: Colour, rows: &[&str]) {
    for (row, line) in rows.iter().enumerate() {
        for (column, dot) in line.chars().enumerate() {
            if dot == '#' {
                canvas.set(x + column as i32, y + row as i32, colour);
            }
        }
    }
}

fn ink(canvas: &mut Bitmap, label: &Bitmap, text: &str, x: i32, y: i32, step: i32) {
    for (index, letter) in text.chars().enumerate() {
        let Some(from) = letters::place(letter) else { continue };
        for row in 0..from.height {
            for column in 0..from.width {
                if label.get(from.x + column, from.y + row) == Some(INK) {
                    canvas.set(x + index as i32 * step + column, y + row, INK);
                }
            }
        }
    }
}

fn write_letters(sheet: &mut Bitmap, colour: Colour) {
    for (letter, rows) in GLYPHS {
        let Some(place) = letters::place(*letter) else {
            continue;
        };
        let lines: Vec<&str> = rows.split(' ').collect();
        picture(sheet, place.x, place.y, colour, &lines);
    }
}

fn main_window(label: &Bitmap) -> Bitmap {
    let mut made = Bitmap::new(275, 116, FACE);
    for y in 0..116 {
        let shade = mixed(mixed(FACE, LIGHT, 0.22), mixed(FACE, DARK, 0.35), y as f32 / 115.0);
        made.fill(area(0, y, 275, 1), shade);
    }
    made.fill(area(0, 0, 1, 116), LIGHT);
    made.fill(area(274, 0, 1, 116), DARK);
    made.fill(area(0, 115, 275, 1), DARK);
    sunken(&mut made, area(14, 21, 92, 43));
    sunken(&mut made, area(108, 23, 159, 14));
    sunken(&mut made, area(108, 40, 21, 12));
    sunken(&mut made, area(153, 40, 16, 12));
    letters::write(&mut made, label, "KBPS", 131, 43);
    letters::write(&mut made, label, "KHZ", 171, 43);
    made
}

fn title_bar(label: &Bitmap) -> Bitmap {
    let mut made = Bitmap::new(302, 57, FACE);
    for (top, colour) in [(0, mixed(FACE, LIT, 0.35)), (15, FACE)] {
        edged(&mut made, area(27, top, 275, 14), colour, LIGHT, DARK);
        for line in [4, 6, 8] {
            let stripe = mixed(colour, INK, 0.3);
            made.fill(area(27 + 19, top + line, 96, 1), stripe);
            made.fill(area(27 + 158, top + line, 82, 1), stripe);
        }
        ink(&mut made, label, "SONIC", 27 + 120, top + 4, 7);
    }
    let icons: [(i32, i32, [&str; 5]); 4] = [
        (0, 0, ["#####", ".....", "#####", ".....", "#####"]),
        (9, 0, [".....", ".....", ".....", ".....", "#####"]),
        (18, 0, ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"]),
        (0, 18, ["#####", "#...#", "#...#", "#...#", "#####"]),
    ];
    for (x, y, icon) in icons {
        let is_shade = y == 18;
        let below = if is_shade { (9, 0) } else { (0, 9) };
        raised(&mut made, area(x, y, 9, 9));
        picture(&mut made, x + 2, y + 2, INK, &icon);
        pressed(&mut made, area(x + below.0, y + below.1, 9, 9));
        picture(&mut made, x + below.0 + 2, y + below.1 + 2, LIT, &icon);
    }
    made
}

fn buttons() -> Bitmap {
    let mut made = Bitmap::new(136, 36, FACE);
    let icons: [(i32, i32, i32, [&str; 7]); 6] = [
        (
            0,
            23,
            18,
            ["#...#.", "#..##.", "#.###.", "#####.", "#.###.", "#..##.", "#...#."],
        ),
        (
            23,
            23,
            18,
            ["##....", "####..", "#####.", "######", "#####.", "####..", "##...."],
        ),
        (
            46,
            23,
            18,
            ["##..##", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##"],
        ),
        (
            69,
            23,
            18,
            ["######", "######", "######", "######", "######", "######", "######"],
        ),
        (
            92,
            22,
            18,
            [".#...#", ".##..#", ".###.#", ".#####", ".###.#", ".##..#", ".#...#"],
        ),
        (
            114,
            22,
            16,
            ["..##..", ".####.", "######", "......", "######", "######", "......"],
        ),
    ];
    for (x, width, height, icon) in icons {
        for (y, is_pressed) in [(0, false), (height, true)] {
            let place = area(x, y, width, height);
            let ink = if is_pressed { LIT } else { INK };
            if is_pressed {
                pressed(&mut made, place)
            } else {
                raised(&mut made, place)
            };
            let nudge = i32::from(is_pressed);
            picture(
                &mut made,
                x + (width - 6) / 2 + nudge,
                y + (height - 7) / 2 + nudge,
                ink,
                &icon,
            );
        }
    }
    made
}

fn numbers() -> Bitmap {
    const TOP: u8 = 1;
    const TOP_LEFT: u8 = 2;
    const TOP_RIGHT: u8 = 4;
    const MIDDLE: u8 = 8;
    const LOW_LEFT: u8 = 16;
    const LOW_RIGHT: u8 = 32;
    const LOW: u8 = 64;
    let lit: [u8; 10] = [119, 36, 93, 109, 46, 107, 123, 37, 127, 111];
    let parts = [
        (TOP, area(2, 0, 5, 1)),
        (TOP_LEFT, area(1, 1, 1, 5)),
        (TOP_RIGHT, area(7, 1, 1, 5)),
        (MIDDLE, area(2, 6, 5, 1)),
        (LOW_LEFT, area(1, 7, 1, 5)),
        (LOW_RIGHT, area(7, 7, 1, 5)),
        (LOW, area(2, 12, 5, 1)),
    ];
    let mut made = Bitmap::new(99, 13, GLASS);
    for (digit, lit) in lit.iter().enumerate() {
        for (part, place) in parts {
            let colour = if lit & part != 0 { LIT } else { mixed(GLASS, DIM, 0.3) };
            made.fill(
                area(place.x + digit as i32 * 9, place.y, place.width, place.height),
                colour,
            );
        }
    }
    made
}

fn position() -> Bitmap {
    let mut made = Bitmap::new(307, 10, FACE);
    sunken(&mut made, area(0, 2, 248, 6));
    for (x, is_held) in [(248, false), (278, true)] {
        let place = area(x, 0, 29, 10);
        if is_held {
            pressed(&mut made, place)
        } else {
            raised(&mut made, place)
        };
        for line in [11, 14, 17] {
            made.fill(area(x + line, 3, 1, 4), if is_held { LIT } else { INK });
        }
    }
    made
}

fn slider(width: i32, left: i32, is_from_the_middle: bool) -> Bitmap {
    let mut made = Bitmap::new(68, 433, FACE);
    for step in 0..28 {
        let top = step * 15;
        sunken(&mut made, area(left, top + 4, width, 5));
        let part = step as f32 / 27.0;
        let long = ((width - 2) as f32 * part) as i32;
        let from = if is_from_the_middle {
            left + (width - long) / 2
        } else {
            left + 1
        };
        made.fill(area(from, top + 5, long, 3), mixed(DIM, LIT, part));
    }
    for (x, is_held) in [(15, false), (0, true)] {
        let place = area(x, 422, 14, 11);
        if is_held {
            pressed(&mut made, place)
        } else {
            raised(&mut made, place)
        };
        made.fill(area(x + 6, 425, 2, 5), if is_held { LIT } else { INK });
    }
    made
}

fn stereo() -> Bitmap {
    let mut made = Bitmap::new(56, 24, FACE);
    for (top, colour) in [(0, LIT), (12, DIM)] {
        let mut letters = Bitmap::new(155, 18, FACE);
        write_letters(&mut letters, colour);
        letters::write(&mut made, &letters, "STEREO", 0, top + 3);
        letters::write(&mut made, &letters, "MONO", 32, top + 3);
    }
    made
}

fn play_state() -> Bitmap {
    let mut made = Bitmap::new(42, 9, GLASS);
    picture(
        &mut made,
        1,
        1,
        LIT,
        &["#....", "###..", "#####", "#####", "###..", "#...."],
    );
    picture(
        &mut made,
        10,
        1,
        LIT,
        &["##.##", "##.##", "##.##", "##.##", "##.##", "##.##"],
    );
    picture(&mut made, 19, 2, DIM, &["#####", "#####", "#####", "#####", "#####"]);
    made
}

fn toggles(label: &Bitmap) -> Bitmap {
    let mut made = Bitmap::new(92, 85, FACE);
    let mut one = |place: Area, text: &str, is_on: bool, is_pressed: bool| {
        if is_pressed {
            pressed(&mut made, place)
        } else {
            raised(&mut made, place)
        };
        let long = text.chars().count() as i32 * letters::WIDE;
        let lamp = area(place.x + 3, place.y + place.height / 2 - 1, 3, 3);
        letters::write(
            &mut made,
            label,
            text,
            place.x + (place.width - long + 5) / 2,
            place.y + (place.height - 5) / 2,
        );
        made.fill(lamp, if is_on { LIT } else { DARK });
    };
    for (row, is_on, is_pressed) in [
        (0, false, false),
        (15, false, true),
        (30, true, false),
        (45, true, true),
    ] {
        one(area(0, row, 28, 15), "REP", is_on, is_pressed);
        one(area(28, row, 47, 15), "SHUFFLE", is_on, is_pressed);
    }
    for (row, is_on) in [(61, false), (73, true)] {
        one(area(0, row, 23, 12), "EQ", is_on, false);
        one(area(23, row, 23, 12), "PL", is_on, false);
        one(area(46, row, 23, 12), "EQ", is_on, true);
        one(area(69, row, 23, 12), "PL", is_on, true);
    }
    made
}

fn playlist(label: &Bitmap) -> Bitmap {
    let mut made = Bitmap::new(280, 186, FACE);
    for (top, colour) in [(0, mixed(FACE, LIT, 0.35)), (21, FACE)] {
        for (x, width) in [(0, 25), (26, 100), (127, 25), (153, 25)] {
            made.fill(area(x, top, width, 20), colour);
            made.fill(area(x, top, width, 1), LIGHT);
            made.fill(area(x, top + 19, width, 1), DARK);
        }
        ink(&mut made, label, "PLAYLIST", 26 + 26, top + 7, 6);
    }
    made.fill(area(0, 42, 12, 29), FACE);
    made.fill(area(0, 42, 1, 29), LIGHT);
    made.fill(area(11, 42, 1, 29), DARK);
    made.fill(area(31, 42, 20, 29), FACE);
    made.fill(area(31, 42, 1, 29), LIGHT);
    made.fill(area(36, 42, 8, 29), GLASS);
    made.fill(area(50, 42, 1, 29), DARK);
    for (x, width) in [(0, 125), (126, 150)] {
        for row in 0..38 {
            let shade = mixed(FACE, mixed(FACE, DARK, 0.35), row as f32 / 37.0);
            made.fill(area(x, 72 + row, width, 1), shade);
        }
        made.fill(area(x, 72, width, 1), DARK);
        made.fill(area(x, 109, width, 1), DARK);
    }
    let icons: [[&str; 5]; 6] = [
        ["#..#", "#.##", "####", "#.##", "#..#"],
        ["#...", "##..", "###.", "##..", "#..."],
        ["#.#.", "#.#.", "#.#.", "#.#.", "#.#."],
        ["####", "####", "####", "####", "####"],
        ["#..#", "##.#", "####", "##.#", "#..#"],
        [".#..", "###.", "....", "###.", "...."],
    ];
    for (icon, x) in icons.iter().zip([6, 15, 24, 33, 42, 51]) {
        picture(&mut made, 126 + x, 72 + 23, INK, icon);
    }
    raised(&mut made, area(52, 53, 8, 18));
    pressed(&mut made, area(61, 53, 8, 18));
    made
}

fn visualiser() -> Vec<Colour> {
    let mut made = vec![GLASS, mixed(GLASS, DIM, 0.35)];
    made.extend((0..16).map(|step| mixed([255, 138, 196, 255], [120, 132, 255, 255], step as f32 / 15.0)));
    made.extend((0..5).map(|step| mixed([255, 255, 255, 255], LIT, step as f32 / 4.0)));
    made.push(INK);
    made
}

const GLYPHS: &[(char, &str)] = &[
    ('A', ".##. #..# #### #..# #..#"),
    ('B', "###. #..# ###. #..# ###."),
    ('C', ".### #... #... #... .###"),
    ('D', "###. #..# #..# #..# ###."),
    ('E', "#### #... ###. #... ####"),
    ('F', "#### #... ###. #... #..."),
    ('G', ".### #... #.## #..# .###"),
    ('H', "#..# #..# #### #..# #..#"),
    ('I', "###. .#.. .#.. .#.. ###."),
    ('J', "..## ...# ...# #..# .##."),
    ('K', "#..# #.#. ##.. #.#. #..#"),
    ('L', "#... #... #... #... ####"),
    ('M', "#..# #### #### #..# #..#"),
    ('N', "#..# ##.# #.## #..# #..#"),
    ('O', ".##. #..# #..# #..# .##."),
    ('P', "###. #..# ###. #... #..."),
    ('Q', ".##. #..# #..# #.#. .#.#"),
    ('R', "###. #..# ###. #.#. #..#"),
    ('S', ".### #... .##. ...# ###."),
    ('T', "###. .#.. .#.. .#.. .#.."),
    ('U', "#..# #..# #..# #..# .##."),
    ('V', "#..# #..# #..# .##. .##."),
    ('W', "#..# #..# #### #### #..#"),
    ('X', "#..# .##. .##. #..# #..#"),
    ('Y', "#.#. #.#. .#.. .#.. .#.."),
    ('Z', "#### ..#. .#.. #... ####"),
    ('0', ".##. #.## ##.# #..# .##."),
    ('1', ".#.. ##.. .#.. .#.. ###."),
    ('2', "###. ...# .##. #... ####"),
    ('3', "###. ...# .##. ...# ###."),
    ('4', "#..# #..# #### ...# ...#"),
    ('5', "#### #... ###. ...# ###."),
    ('6', ".##. #... ###. #..# .##."),
    ('7', "#### ...# ..#. .#.. .#.."),
    ('8', ".##. #..# .##. #..# .##."),
    ('9', ".##. #..# .### ...# .##."),
    ('"', "#.#. #.#. .... .... ...."),
    ('@', ".##. #.## #.## #... .##."),
    ('\u{2026}', ".... .... .... .... #.#.#"),
    ('.', ".... .... .... .... .#.."),
    (':', ".... .#.. .... .#.. ...."),
    ('(', "..#. .#.. .#.. .#.. ..#."),
    (')', ".#.. ..#. ..#. ..#. .#.."),
    ('-', ".... .... ###. .... ...."),
    ('\'', ".#.. .#.. .... .... ...."),
    ('!', ".#.. .#.. .#.. .... .#.."),
    ('_', ".... .... .... .... ####"),
    ('+', ".... .#.. ###. .#.. ...."),
    ('\\', "#... .#.. .#.. ..#. ...#"),
    ('/', "...# ..#. .#.. .#.. #..."),
    ('[', ".##. .#.. .#.. .#.. .##."),
    (']', ".##. ..#. ..#. ..#. .##."),
    ('^', ".#.. #.#. .... .... ...."),
    ('&', ".#.. #.#. .#.. #.## .##."),
    ('%', "#..# ..#. .#.. #..# ...."),
    (',', ".... .... .... .#.. #..."),
    ('=', ".... ###. .... ###. ...."),
    ('$', ".### #.#. .##. .#.# ###."),
    ('#', "#.#. #### #.#. #### #.#."),
    ('\u{c5}', ".##. .##. #..# #### #..#"),
    ('\u{d6}', "#..# .##. #..# #..# .##."),
    ('\u{c4}', "#..# .##. #..# #### #..#"),
    ('?', "###. ...# .##. .... .#.."),
    ('*', "#.#. .#.. #.#. .... ...."),
];
