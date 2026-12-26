use tiny_skia::{Color, Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

use super::file::Grain;

pub fn blur(picture: &mut Pixmap, radius: f32) {
    if boxes(radius) == 0 {
        return;
    }
    let width = picture.width() as usize;
    for channel in 0..4 {
        let mut plane: Vec<u8> = picture.data().iter().skip(channel).step_by(4).copied().collect();
        blur_plane(&mut plane, width, radius);
        let into = picture.data_mut().iter_mut().skip(channel).step_by(4);
        into.zip(plane).for_each(|(into, blurred)| *into = blurred);
    }
}

/// Three boxes in a row are within 3% of a Gaussian, at a cost that does not grow with the radius.
fn boxes(radius: f32) -> usize {
    (radius / 1.75).round() as usize
}

fn blur_plane(plane: &mut [u8], width: usize, radius: f32) {
    let reach = boxes(radius);
    if reach == 0 {
        return;
    }
    let mut spare = vec![0; plane.len()];
    for _ in 0..3 {
        for (from, to) in plane.chunks(width).zip(spare.chunks_mut(width)) {
            blur_across(from, to, reach);
        }
        blur_down(&spare, plane, width, reach);
    }
}

fn blur_across(from: &[u8], to: &mut [u8], reach: usize) {
    let share = Share::of(reach);
    let mut sum: u32 = from.iter().take(reach).map(|value| *value as u32).sum();
    for (index, blurred) in to.iter_mut().enumerate() {
        sum += from.get(index + reach).copied().unwrap_or(0) as u32;
        *blurred = share.part(sum);
        sum -= index.checked_sub(reach).map_or(0, |gone| from[gone] as u32);
    }
}

fn blur_down(from: &[u8], to: &mut [u8], width: usize, reach: usize) {
    let share = Share::of(reach);
    let mut sums = vec![0u32; width];
    let row = |index: usize| from.get(index * width..(index + 1) * width);
    for above in (0..reach).filter_map(row) {
        sums.iter_mut()
            .zip(above)
            .for_each(|(sum, value)| *sum += *value as u32);
    }
    for (index, line) in to.chunks_mut(width).enumerate() {
        if let Some(comes) = row(index + reach) {
            sums.iter_mut()
                .zip(comes)
                .for_each(|(sum, value)| *sum += *value as u32);
        }
        line.iter_mut()
            .zip(&sums)
            .for_each(|(blurred, sum)| *blurred = share.part(*sum));
        if let Some(goes) = index.checked_sub(reach).and_then(row) {
            sums.iter_mut().zip(goes).for_each(|(sum, value)| *sum -= *value as u32);
        }
    }
}

#[derive(Clone, Copy)]
struct Share(u32);

impl Share {
    fn of(reach: usize) -> Share {
        Share((1 << 16) / (2 * reach as u32 + 1))
    }

    fn part(self, sum: u32) -> u8 {
        ((sum * self.0 + (1 << 15)) >> 16) as u8
    }
}

pub fn shadow(picture: &Pixmap, by: (f32, f32), radius: f32, colour: Color) -> Option<Pixmap> {
    let shape = blurred_alpha(picture, by, radius, |alpha| alpha)?;
    let mut made = Pixmap::new(picture.width(), picture.height())?;
    let whole = colour.premultiply().to_color_u8();
    for (pixel, alpha) in made.pixels_mut().iter_mut().zip(shape) {
        *pixel = thinned(whole, alpha);
    }
    Some(made)
}

pub fn inner_shadow(picture: &Pixmap, by: (f32, f32), radius: f32, colour: Color) -> Option<Pixmap> {
    let around = blurred_alpha(picture, by, radius, |alpha| 255 - alpha)?;
    let mut made = Pixmap::new(picture.width(), picture.height())?;
    let whole = colour.premultiply().to_color_u8();
    let within = made.pixels_mut().iter_mut().zip(around).zip(picture.pixels());
    for ((pixel, alpha), shape) in within {
        *pixel = thinned(thinned(whole, alpha), shape.alpha());
    }
    Some(made)
}

fn blurred_alpha(picture: &Pixmap, by: (f32, f32), radius: f32, alpha: impl Fn(u8) -> u8) -> Option<Vec<u8>> {
    let mut moved = Pixmap::new(picture.width(), picture.height())?;
    let place = Transform::from_translate(by.0, by.1);
    moved.draw_pixmap(0, 0, picture.as_ref(), &PixmapPaint::default(), place, None);
    let mut plane: Vec<u8> = moved.pixels().iter().map(|pixel| alpha(pixel.alpha())).collect();
    blur_plane(&mut plane, picture.width() as usize, radius);
    Some(plane)
}

fn thinned(pixel: PremultipliedColorU8, alpha: u8) -> PremultipliedColorU8 {
    let part = |value: u8| (value as u32 * alpha as u32 / 255) as u8;
    PremultipliedColorU8::from_rgba(
        part(pixel.red()),
        part(pixel.green()),
        part(pixel.blue()),
        part(pixel.alpha()),
    )
    .unwrap_or(pixel)
}

/// Always the same grain, so a skin does not shimmer when it is drawn again.
pub fn grain(picture: &mut Pixmap, grain: Grain, scale: f32) {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let along = (grain.along * scale) as usize;
    let thick = (grain.thick * scale).max(1.0);
    let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
    let mut next_streak = || {
        let mut row: Vec<f32> = (0..width).map(|_| noise.next()).collect();
        if along > 1 {
            brush(&mut row, along);
        }
        row
    };
    let mut streaks = (0, next_streak(), next_streak());
    for (y, line) in picture.pixels_mut().chunks_mut(width).take(height).enumerate() {
        let down = y as f32 / thick;
        while streaks.0 < down as usize {
            streaks = (streaks.0 + 1, streaks.2, next_streak());
        }
        let part = down.fract();
        let part = part * part * (3.0 - 2.0 * part);
        let row = streaks.1.iter().zip(&streaks.2).map(|(a, b)| a + (b - a) * part);
        for (pixel, value) in line.iter_mut().zip(row) {
            let most = pixel.alpha();
            let by = value * grain.amount * most as f32;
            let part = |colour: u8| (colour as f32 + by).clamp(0.0, most as f32) as u8;
            let made =
                PremultipliedColorU8::from_rgba(part(pixel.red()), part(pixel.green()), part(pixel.blue()), most);
            *pixel = made.unwrap_or(*pixel);
        }
    }
}

fn brush(row: &mut [f32], along: usize) {
    let raw = row.to_vec();
    let louder = (along as f32).sqrt();
    let mut sum: f32 = raw.iter().take(along).sum();
    for (index, value) in row.iter_mut().enumerate() {
        *value = sum / along as f32 * louder;
        sum += raw[(index + along) % raw.len()] - raw[index];
    }
}

struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(colour: Color) -> Pixmap {
        let mut made = Pixmap::new(60, 60).unwrap();
        let area = tiny_skia::Rect::from_xywh(20.0, 20.0, 20.0, 20.0).unwrap();
        let paint = tiny_skia::Paint {
            shader: tiny_skia::Shader::SolidColor(colour),
            ..Default::default()
        };
        made.fill_rect(area, &paint, Transform::identity(), None);
        made
    }

    fn alpha(picture: &Pixmap, x: u32, y: u32) -> u8 {
        picture.pixel(x, y).unwrap().alpha()
    }

    #[test]
    fn a_blur_spreads_and_keeps_what_there_was() {
        let before = square(Color::WHITE);
        let mut after = before.clone();
        blur(&mut after, 6.0);
        let whole = |picture: &Pixmap| picture.pixels().iter().map(|p| p.alpha() as u32).sum::<u32>();
        assert!((whole(&after) as f32 / whole(&before) as f32 - 1.0).abs() < 0.03);
        assert!(alpha(&after, 16, 30) > 0 && alpha(&after, 23, 30) < 255);
        assert_eq!(alpha(&after, 2, 2), 0);
    }

    #[test]
    fn a_shadow_falls_outside_and_an_inner_one_within() {
        let picture = square(Color::WHITE);
        let outer = shadow(&picture, (0.0, 8.0), 3.0, Color::BLACK).unwrap();
        assert!(alpha(&outer, 30, 44) > 150 && alpha(&outer, 30, 15) == 0);
        let inner = inner_shadow(&picture, (0.0, 5.0), 3.0, Color::BLACK).unwrap();
        assert!(alpha(&inner, 30, 21) > 120 && alpha(&inner, 30, 36) < 40);
        assert_eq!(alpha(&inner, 30, 10), 0);
    }

    #[test]
    fn grain_is_the_same_each_time_and_stays_in_the_shape() {
        let brushed = Grain {
            amount: 0.1,
            along: 20.0,
            thick: 3.0,
        };
        let grey = Color::from_rgba8(120, 120, 120, 255);
        let (mut a, mut b) = (square(grey), square(grey));
        let plain = a.clone();
        grain(&mut a, brushed, 1.0);
        grain(&mut b, brushed, 1.0);
        assert_eq!(a.data(), b.data());
        assert_ne!(a.data(), plain.data());
        assert_eq!(alpha(&a, 5, 5), 0);
    }
}
