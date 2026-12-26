use music_player::palette::{self, Hsl, Rgb};
use tiny_skia::Color;

use crate::clip::Cover;

#[derive(Debug, Clone, Copy)]
pub struct CoverColours {
    pub accent: Color,
    pub ink: Color,
    pub light: Color,
    pub dark: Color,
    pub darker: Color,
}

impl CoverColours {
    pub fn of(cover: Option<&Cover>) -> CoverColours {
        let corners = cover.map_or_else(Vec::new, |cover| {
            palette::corner_colours(&cover.straight_rgba, cover.width as usize, cover.height as usize)
        });
        let first = corners.first().copied().unwrap_or(GREY);
        let last = corners.last().copied().unwrap_or(GREY);
        CoverColours {
            accent: accent(&corners, 62.0, 75.0).unwrap_or(faint_white(0.85)),
            ink: accent(&corners, 38.0, 48.0).unwrap_or(at_lightness(GREY, 38.0)),
            light: at_lightness(first, 78.0),
            dark: at_lightness(first, 24.0),
            darker: at_lightness(last, 9.0),
        }
    }
}

const GREY: Rgb = Rgb {
    r: 64.0,
    g: 64.0,
    b: 77.0,
};

pub fn faint_white(alpha: f32) -> Color {
    let mut white = Color::WHITE;
    white.set_alpha(alpha);
    white
}

fn colour(rgb: Rgb) -> Color {
    let part = |value: f64| (value as f32 / 255.0).clamp(0.0, 1.0);
    Color::from_rgba(part(rgb.r), part(rgb.g), part(rgb.b), 1.0).unwrap_or(Color::BLACK)
}

fn at_lightness(rgb: Rgb, lightness: f64) -> Color {
    let mut hsl = Hsl::from_rgb(rgb);
    hsl.s = hsl.s.min(60.0);
    hsl.l = lightness;
    colour(hsl.to_rgb())
}

fn accent(colours: &[Rgb], darkest: f64, lightest: f64) -> Option<Color> {
    let most_vivid = colours
        .iter()
        .map(|c| Hsl::from_rgb(*c))
        .max_by(|a, b| a.s.total_cmp(&b.s));
    let mut hsl = most_vivid.filter(|hsl| hsl.s > 12.0)?;
    hsl.s = hsl.s.max(55.0);
    hsl.l = hsl.l.clamp(darkest, lightest);
    Some(colour(hsl.to_rgb()))
}
