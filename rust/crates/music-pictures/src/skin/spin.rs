use std::f32::consts::TAU;

use tiny_skia::{Pixmap, PremultipliedColorU8};

type Colour = [f32; 4];

/// Unrolled into turns by radius, a blur round the middle is a running sum along a row; 48 turned copies laid
/// over each other took 300 ms for a phone's screen.
pub fn spun(art: &Pixmap, across: u32, degrees: f32) -> Option<Pixmap> {
    let mut made = Pixmap::new(across, across)?;
    let radius = across as f32 / 2.0;
    let turns = (radius * TAU) as usize + 1;
    let rows = radius as usize + 2;
    let blur = ((degrees / 360.0 * turns as f32) as usize).clamp(1, turns);
    let scale = (art.width().min(art.height())) as f32 / across as f32;
    let middle = (art.width() as f32 / 2.0, art.height() as f32 / 2.0);
    let ways: Vec<(f32, f32)> = (0..turns)
        .map(|turn| (turn as f32 / turns as f32 * TAU).sin_cos())
        .collect();
    let mut unrolled = Vec::with_capacity(rows * turns);
    for row in 0..rows {
        let out = row as f32 * scale;
        let raw: Vec<Colour> = ways
            .iter()
            .map(|(sin, cos)| from_art(art, middle.0 + cos * out, middle.1 + sin * out))
            .collect();
        blurred_round(&raw, blur, &mut unrolled);
    }
    let at = |row: usize, turn: usize| unrolled[row.min(rows - 1) * turns + turn % turns];
    let width = across as usize;
    for (index, pixel) in made.pixels_mut().iter_mut().enumerate() {
        let x = (index % width) as f32 + 0.5 - radius;
        let y = (index / width) as f32 + 0.5 - radius;
        let out = x.hypot(y);
        if out > radius + 1.0 {
            continue;
        }
        let turn = (y.atan2(x) / TAU).rem_euclid(1.0) * turns as f32;
        let (row, column) = (out as usize, turn as usize);
        let inner = between(at(row, column), at(row, column + 1), turn.fract());
        let outer = between(at(row + 1, column), at(row + 1, column + 1), turn.fract());
        *pixel = packed(between(inner, outer, out.fract()));
    }
    Some(made)
}

fn blurred_round(raw: &[Colour], blur: usize, into: &mut Vec<Colour>) {
    let turns = raw.len();
    let mut sum = [0.0f32; 4];
    for colour in &raw[..blur] {
        (0..4).for_each(|part| sum[part] += colour[part]);
    }
    let start = into.len();
    into.resize(start + turns, [0.0; 4]);
    for turn in 0..turns {
        into[start + (turn + blur / 2) % turns] = sum.map(|part| part / blur as f32);
        let (comes, goes) = (raw[(turn + blur) % turns], raw[turn]);
        (0..4).for_each(|part| sum[part] += comes[part] - goes[part]);
    }
}

fn from_art(art: &Pixmap, x: f32, y: f32) -> Colour {
    let (x, y) = ((x - 0.5).max(0.0), (y - 0.5).max(0.0));
    let at = |x: u32, y: u32| {
        let pixel = art.pixel(x.min(art.width() - 1), y.min(art.height() - 1));
        pixel.map_or([0.0; 4], |p| [p.red(), p.green(), p.blue(), p.alpha()].map(f32::from))
    };
    let (left, top) = (x as u32, y as u32);
    let upper = between(at(left, top), at(left + 1, top), x.fract());
    let lower = between(at(left, top + 1), at(left + 1, top + 1), x.fract());
    between(upper, lower, y.fract())
}

fn between(a: Colour, b: Colour, part: f32) -> Colour {
    [0, 1, 2, 3].map(|index| a[index] + (b[index] - a[index]) * part)
}

fn packed(colour: Colour) -> PremultipliedColorU8 {
    let [red, green, blue, alpha] = colour.map(|part| part.round().clamp(0.0, 255.0) as u8);
    let part = |value: u8| value.min(alpha);
    PremultipliedColorU8::from_rgba(part(red), part(green), part(blue), alpha)
        .unwrap_or(PremultipliedColorU8::TRANSPARENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spin_smears_round_the_middle_and_not_away_from_it() {
        let mut art = Pixmap::new(100, 100).unwrap();
        art.fill(tiny_skia::Color::BLACK);
        let white = tiny_skia::ColorU8::from_rgba(255, 255, 255, 255).premultiply();
        for y in 45..55 {
            (80..90).for_each(|x| art.pixels_mut()[y * 100 + x] = white);
        }
        let spun = spun(&art, 100, 60.0).unwrap();
        let light = |degrees: f32, out: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            spun.pixel((50.0 + cos * out) as u32, (50.0 + sin * out) as u32)
                .unwrap()
                .red()
        };
        assert!(light(20.0, 35.0) > 30 && light(-20.0, 35.0) > 30);
        assert!(light(60.0, 35.0) < 5 && light(0.0, 20.0) < 5);
    }
}
