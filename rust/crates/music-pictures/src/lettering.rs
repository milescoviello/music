use tiny_skia::{Color, Pixmap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LetterMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

/// The platform's own text: its fonts are the ones with every script a title can be in.
pub trait Lettering {
    fn line_within(&self, text: &str, size: f32, is_bold: bool, widest: f32) -> LetterMask;
}

pub(crate) fn painted(mask: &LetterMask, colour: Color) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(mask.width, mask.height)?;
    for (pixel, alpha) in pixmap.pixels_mut().iter_mut().zip(&mask.alpha) {
        let mut thinner = colour;
        thinner.apply_opacity(*alpha as f32 / 255.0);
        *pixel = thinner.premultiply().to_color_u8();
    }
    Some(pixmap)
}
