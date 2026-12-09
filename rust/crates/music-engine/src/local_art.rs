//! A cover as RGB pixels, `size` square, for the terminal to draw in half blocks: the
//! cover fetched, scaled down by averaging, so the terminal decodes nothing. (Swift:
//! `LocalArt`.) The newest sixty-four are kept by `cover/size`; the rest are fetched
//! again.

use std::sync::{Mutex, OnceLock};

use crate::app::App;

struct Cache {
    made: std::collections::HashMap<String, Vec<u8>>,
    order: Vec<String>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(Cache {
            made: std::collections::HashMap::new(),
            order: Vec::new(),
        })
    })
}

/// The cover's pixels, `size` square, RGB: a square from the middle, each pixel the
/// average of the block it stands for. The decoded cover's alpha is straight, so a
/// transparent corner reads as its colour over nothing, not black -- the un-multiplying
/// Swift does for its premultiplied texture is already done here.
pub fn scale(bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?;
    let rgba = image.to_rgba();
    let (width, height) = (rgba.width() as usize, rgba.height() as usize);
    if width == 0 || height == 0 || size == 0 {
        return None;
    }
    let source = rgba.into_raw();
    // A square from the middle, as the window's covers fill their frame.
    let side = width.min(height);
    let left = (width - side) / 2;
    let top = (height - side) / 2;
    let mut out = vec![0u8; size * size * 3];
    for y in 0..size {
        let y0 = top + y * side / size;
        let y1 = (y0 + 1).max(top + (y + 1) * side / size);
        for x in 0..size {
            let x0 = left + x * side / size;
            let x1 = (x0 + 1).max(left + (x + 1) * side / size);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for sy in y0..y1.min(height) {
                for sx in x0..x1.min(width) {
                    let p = (sy * width + sx) * 4;
                    r += source[p] as u64;
                    g += source[p + 1] as u64;
                    b += source[p + 2] as u64;
                    a += source[p + 3] as u64;
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let o = (y * size + x) * 3;
            // The block's own alpha, kept out of the colour: a see-through block reads
            // as its colour, not darkened by the air behind it.
            let alpha = (a / n).max(1);
            out[o] = ((r / n) * 255 / alpha).min(255) as u8;
            out[o + 1] = ((g / n) * 255 / alpha).min(255) as u8;
            out[o + 2] = ((b / n) * 255 / alpha).min(255) as u8;
        }
    }
    Some(out)
}

/// The cover's pixels, from the server, kept for the terminal's next ask.
pub async fn pixels(app: &App, cover_art: &str, size: usize) -> Option<Vec<u8>> {
    let key = format!("{cover_art}/{size}");
    {
        let cache = cache().lock().unwrap();
        if let Some(saved) = cache.made.get(&key) {
            return Some(saved.clone());
        }
    }
    let url = app.cover_url(cover_art, size as u32)?;
    let response = reqwest::get(&url).await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    let out = scale(&bytes, size)?;
    {
        let mut cache = cache().lock().unwrap();
        cache.made.insert(key.clone(), out.clone());
        cache.order.push(key);
        if cache.order.len() > 64 {
            let first = cache.order.remove(0);
            cache.made.remove(&first);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat-colour cover, encoded as PNG: the pixels come back the colour asked of.
    fn cover(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([r, g, b]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .save(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::PNG)
            .unwrap();
        bytes
    }

    #[test]
    fn a_flat_cover_reads_its_colour() {
        let bytes = cover(64, 64, 200, 100, 50);
        let out = scale(&bytes, 8).unwrap();
        assert_eq!(out.len(), 8 * 8 * 3);
        for pixel in out.as_chunks::<3>().0 {
            assert!((pixel[0] as i32 - 200).abs() <= 1);
            assert!((pixel[1] as i32 - 100).abs() <= 1);
            assert!((pixel[2] as i32 - 50).abs() <= 1);
        }
    }

    #[test]
    fn the_middle_square_is_what_shows() {
        // A cover with a white square in the middle of black: scaled down, every pixel
        // stays black unless the middle is asked for -- the frame is cropped away.
        let mut image = image::RgbImage::from_pixel(64, 64, image::Rgb([0, 0, 0]));
        for y in 24..40 {
            for x in 24..40 {
                image.put_pixel(x, y, image::Rgb([255, 255, 255]));
            }
        }
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .save(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::PNG)
            .unwrap();
        let out = scale(&bytes, 16).unwrap();
        // The middle sixth of the cover is white-ish only where the square was; the
        // average of a mostly-black block stays dark.
        let middle = &out[(8 * 16 + 8) * 3..(8 * 16 + 8) * 3 + 3];
        assert!(
            middle[0] > 100,
            "the middle of the cover should read lighter: {middle:?}"
        );
        let corner = &out[0..3];
        assert!(corner[0] < 100, "the corner should stay dark: {corner:?}");
    }

    #[test]
    fn nothing_in_is_nothing_out() {
        assert!(scale(b"not an image", 8).is_none());
    }
}
