use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont, point};
use serde::Deserialize;

use crate::lettering::LetterMask;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontName {
    #[default]
    Plain,
    Handwritten,
    Engraved,
    Typed,
    Segments,
}

type Loaded = LazyLock<Option<FontRef<'static>>>;

static HANDWRITTEN: Loaded = LazyLock::new(|| load(include_bytes!("../fonts/PermanentMarker-Regular.ttf")));
static ENGRAVED: Loaded = LazyLock::new(|| load(include_bytes!("../fonts/Michroma-Regular.ttf")));
static TYPED: Loaded = LazyLock::new(|| load(include_bytes!("../fonts/ShareTechMono-Regular.ttf")));
static SEGMENTS: Loaded = LazyLock::new(|| load(include_bytes!("../fonts/DSEG7Classic-Bold.ttf")));

fn load(bytes: &'static [u8]) -> Option<FontRef<'static>> {
    FontRef::try_from_slice(bytes).ok()
}

/// Nothing for words with a letter the font lacks: the platform's own fonts have every script.
pub fn line(name: FontName, text: &str, size: f32, spacing: f32, widest: f32) -> Option<LetterMask> {
    let font = match name {
        FontName::Plain => return None,
        FontName::Handwritten => HANDWRITTEN.as_ref(),
        FontName::Engraved => ENGRAVED.as_ref(),
        FontName::Typed => TYPED.as_ref(),
        FontName::Segments => SEGMENTS.as_ref(),
    }?;
    let has = |letter: char| letter == ' ' || font.glyph_id(letter).0 != 0;
    if !text.chars().all(has) {
        return None;
    }
    let units = font.units_per_em()?;
    let scale = PxScale::from(size * font.height_unscaled() / units);
    let whole = laid_out(font, text, scale, spacing);
    let (glyphs, width) = if whole.1 <= widest {
        whole
    } else {
        cut(font, text, scale, spacing, widest)
    };
    let leans_out = if name == FontName::Handwritten {
        size * 0.12
    } else {
        1.0
    };
    Some(drawn(font, glyphs, width + leans_out, scale))
}

fn laid_out(font: &FontRef, text: &str, scale: PxScale, spacing: f32) -> (Vec<Glyph>, f32) {
    let scaled = font.as_scaled(scale);
    let mut x = 0.0;
    let mut last = None;
    let mut glyphs = Vec::new();
    for letter in text.chars() {
        let id = font.glyph_id(letter);
        if let Some(last) = last {
            x += scaled.kern(last, id) + spacing;
        }
        glyphs.push(id.with_scale_and_position(scale, point(x, scaled.ascent())));
        x += scaled.h_advance(id);
        last = Some(id);
    }
    (glyphs, x)
}

fn cut(font: &FontRef, text: &str, scale: PxScale, spacing: f32, widest: f32) -> (Vec<Glyph>, f32) {
    let dots = if font.glyph_id('\u{2026}').0 == 0 {
        "..."
    } else {
        "\u{2026}"
    };
    let letters: Vec<char> = text.chars().collect();
    (0..letters.len())
        .rev()
        .map(|kept| {
            let short: String = letters[..kept].iter().collect();
            laid_out(font, &format!("{}{dots}", short.trim_end()), scale, spacing)
        })
        .find(|(_, width)| *width <= widest)
        .unwrap_or_default()
}

fn drawn(font: &FontRef, glyphs: Vec<Glyph>, width: f32, scale: PxScale) -> LetterMask {
    let width = width.ceil().max(1.0) as u32;
    let height = font.as_scaled(scale).height().ceil().max(1.0) as u32;
    let mut alpha = vec![0u8; (width * height) as usize];
    for glyph in glyphs {
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|x, y, coverage| {
            let (x, y) = (bounds.min.x as i32 + x as i32, bounds.min.y as i32 + y as i32);
            if x >= 0 && y >= 0 && (x as u32) < width && (y as u32) < height {
                let pixel = &mut alpha[(y as u32 * width + x as u32) as usize];
                *pixel = (*pixel).max((coverage.clamp(0.0, 1.0) * 255.0) as u8);
            }
        });
    }
    LetterMask { width, height, alpha }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_font_writes_and_cuts_what_is_too_long() {
        for name in [FontName::Handwritten, FontName::Engraved, FontName::Typed] {
            let short = line(name, "Song A", 30.0, 0.0, 400.0).unwrap();
            assert!(short.alpha.iter().any(|a| *a > 200), "{name:?}");
            let long = line(name, &"Song A ".repeat(40), 30.0, 0.0, 400.0).unwrap();
            assert!(long.width <= 405 && long.width > 300, "{name:?}: {}", long.width);
        }
        assert!(line(FontName::Segments, "12:34", 30.0, 0.0, 400.0).is_some());
    }

    #[test]
    fn words_a_font_cannot_write_are_left_to_the_platform() {
        assert!(line(FontName::Handwritten, "\u{6b4c}", 30.0, 0.0, 400.0).is_none());
        assert!(line(FontName::Plain, "Song A", 30.0, 0.0, 400.0).is_none());
    }
}
