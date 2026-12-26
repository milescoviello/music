use std::error::Error;

use gtk4::cairo;
use gtk4::pango;
use gtk4::pango::prelude::*;
use music_pictures::lettering::{LetterMask, Lettering};

const FAMILIES: &str = "Inter Variable, Inter, sans-serif";

pub struct PangoLettering;

impl Lettering for PangoLettering {
    fn line_within(&self, text: &str, size: f32, is_bold: bool, widest: f32) -> LetterMask {
        let context = pangocairo::FontMap::default().create_context();
        let layout = pango::Layout::new(&context);
        let mut font = pango::FontDescription::new();
        font.set_family(FAMILIES);
        font.set_absolute_size((size * pango::SCALE as f32) as f64);
        font.set_weight(if is_bold {
            pango::Weight::Bold
        } else {
            pango::Weight::Normal
        });
        layout.set_font_description(Some(&font));
        layout.set_single_paragraph_mode(true);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_width((widest * pango::SCALE as f32) as i32);
        layout.set_text(text);
        let (width, height) = layout.pixel_size();
        let alpha = coverage(&layout, width, height).unwrap_or_else(|_| vec![0; (width * height) as usize]);
        LetterMask {
            width: width as u32,
            height: height as u32,
            alpha,
        }
    }
}

fn coverage(layout: &pango::Layout, width: i32, height: i32) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut surface = cairo::ImageSurface::create(cairo::Format::A8, width, height)?;
    let cr = cairo::Context::new(&surface)?;
    pangocairo::functions::show_layout(&cr, layout);
    drop(cr);
    let stride = surface.stride() as usize;
    let data = surface.data()?;
    let rows = data.chunks(stride).take(height as usize);
    Ok(rows.flat_map(|row| &row[..width as usize]).copied().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_drawn_and_a_long_line_is_cut_to_fit() {
        let short = PangoLettering.line_within("Song A", 30.0, true, 400.0);
        assert_eq!(short.alpha.len(), (short.width * short.height) as usize);
        assert!(short.alpha.iter().any(|a| *a > 200));
        assert!(short.width < 200);
        let long = PangoLettering.line_within(&"Song A ".repeat(40), 30.0, true, 400.0);
        assert!(long.width <= 400 && long.width > 300, "{}", long.width);
    }
}
