use music_player::clip::ClipSound;
use music_player::palette::{self, Hsl, Rgb};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
    Rect, SpreadMode, Transform,
};

use crate::lettering::{Lettering, painted};

pub const SIDE: u32 = 1080;
pub const FRAMES_PER_SECOND: u32 = 30;

const COVER: f32 = 440.0;
const COVER_CENTRES: [f32; 2] = [290.0, 790.0];
const COVER_MIDDLE: f32 = 340.0;
const AWAY_SCALE: f32 = 0.78;
const AWAY_OPACITY: f32 = 0.45;
const TITLE_TOP: f32 = 596.0;
const ARTIST_TOP: f32 = 646.0;
const WORDS_WIDEST: f32 = 460.0;
const WAVE_LEFT: f32 = 60.0;
const WAVE_WIDTH: f32 = 960.0;
const WAVE_MIDDLE: f32 = 836.0;
const WAVE_HEIGHT: f32 = 104.0;
const BARS: usize = 160;
const CAPTION_TOP: f32 = 984.0;

pub struct Cover {
    pub straight_rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub struct Side {
    pub title: String,
    pub artist: String,
    pub cover: Option<Cover>,
}

struct Track {
    cover: Pixmap,
    title: Option<Pixmap>,
    artist: Option<Pixmap>,
    backdrop: Pixmap,
    accent: Color,
    bars: Vec<f32>,
}

pub struct ClipPicture {
    tracks: [Track; 2],
    caption: Option<Pixmap>,
    seconds: f64,
    overlap: (f64, f64),
}

impl ClipPicture {
    pub fn new(sides: [Side; 2], caption: &str, sound: &ClipSound, letters: &dyn Lettering) -> Option<ClipPicture> {
        let loudest = sound
            .outgoing_levels
            .iter()
            .chain(&sound.incoming_levels)
            .fold(1e-3f32, |most, level| most.max(*level));
        let [from, into] = sides;
        let white = Color::WHITE;
        let track = |side: Side, levels: &[f32]| -> Option<Track> {
            let colours = side.cover.as_ref().map_or_else(Vec::new, |c| {
                palette::corner_colours(&c.straight_rgba, c.width as usize, c.height as usize)
            });
            Some(Track {
                cover: rounded_cover(side.cover.as_ref())?,
                title: painted(&letters.line_within(&side.title, 38.0, true, WORDS_WIDEST), white),
                artist: painted(
                    &letters.line_within(&side.artist, 30.0, false, WORDS_WIDEST),
                    faint(0.65),
                ),
                backdrop: backdrop(&colours)?,
                accent: accent(&colours),
                bars: bars(levels, loudest),
            })
        };
        Some(ClipPicture {
            tracks: [
                track(from, &sound.outgoing_levels)?,
                track(into, &sound.incoming_levels)?,
            ],
            caption: painted(&letters.line_within(caption, 30.0, false, WAVE_WIDTH), faint(0.65)),
            seconds: sound.seconds(),
            overlap: sound.overlap,
        })
    }

    pub fn frames(&self) -> u32 {
        (self.seconds * FRAMES_PER_SECOND as f64) as u32
    }

    pub fn opaque_rgba(&self, index: u32) -> Vec<u8> {
        let at = index as f64 / FRAMES_PER_SECOND as f64;
        let across = self.across(at);
        let [from, into] = &self.tracks;
        let mut picture = from.backdrop.clone();
        draw(&mut picture, &into.backdrop, 0.0, 0.0, 1.0, across);
        for (track, centre, here) in [(from, COVER_CENTRES[0], 1.0 - across), (into, COVER_CENTRES[1], across)] {
            let scale = AWAY_SCALE + (1.0 - AWAY_SCALE) * here;
            let opacity = AWAY_OPACITY + (1.0 - AWAY_OPACITY) * here;
            let corner = COVER * scale / 2.0;
            draw(
                &mut picture,
                &track.cover,
                centre - corner,
                COVER_MIDDLE - corner,
                scale,
                opacity,
            );
            for (words, top) in [(&track.title, TITLE_TOP), (&track.artist, ARTIST_TOP)] {
                centred(&mut picture, words.as_ref(), centre, top, opacity);
            }
        }
        self.draw_wave(&mut picture, at);
        centred(&mut picture, self.caption.as_ref(), SIDE as f32 / 2.0, CAPTION_TOP, 1.0);
        picture.take()
    }

    fn across(&self, at: f64) -> f32 {
        let (from, to) = self.overlap;
        let length = (to - from).max(0.4);
        let middle = (from + to) / 2.0;
        let linear = ((at - (middle - length / 2.0)) / length).clamp(0.0, 1.0) as f32;
        linear * linear * (3.0 - 2.0 * linear)
    }

    fn draw_wave(&self, picture: &mut Pixmap, at: f64) {
        let step = WAVE_WIDTH / BARS as f32;
        let played = (at / self.seconds * BARS as f64) as usize;
        for (track, direction) in self.tracks.iter().zip([-1.0f32, 1.0]) {
            for (heard, bars) in [(true, 0..played.min(BARS)), (false, played.min(BARS)..BARS)] {
                let mut path = PathBuilder::new();
                for index in bars {
                    let height = (track.bars[index] * WAVE_HEIGHT).max(2.0);
                    let left = WAVE_LEFT + index as f32 * step;
                    let top = WAVE_MIDDLE + if direction < 0.0 { -height - 1.0 } else { 1.0 };
                    if let Some(bar) = Rect::from_xywh(left, top, step - 2.0, height) {
                        path.push_rect(bar);
                    }
                }
                let Some(path) = path.finish() else { continue };
                let mut colour = track.accent;
                colour.set_alpha(if heard { 1.0 } else { 0.35 });
                let mut paint = Paint::default();
                paint.set_color(colour);
                picture.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        let x = WAVE_LEFT + WAVE_WIDTH * (at / self.seconds) as f32;
        if let Some(line) = Rect::from_xywh(x - 1.5, WAVE_MIDDLE - WAVE_HEIGHT, 3.0, WAVE_HEIGHT * 2.0) {
            let mut paint = Paint::default();
            paint.set_color(Color::WHITE);
            picture.fill_rect(line, &paint, Transform::identity(), None);
        }
    }
}

fn faint(alpha: f32) -> Color {
    let mut white = Color::WHITE;
    white.set_alpha(alpha);
    white
}

fn draw(picture: &mut Pixmap, layer: &Pixmap, x: f32, y: f32, scale: f32, opacity: f32) {
    if opacity <= 0.0 {
        return;
    }
    let paint = PixmapPaint {
        opacity,
        quality: if scale == 1.0 {
            FilterQuality::Nearest
        } else {
            FilterQuality::Bilinear
        },
        ..PixmapPaint::default()
    };
    let place = Transform::from_row(scale, 0.0, 0.0, scale, x, y);
    picture.draw_pixmap(0, 0, layer.as_ref(), &paint, place, None);
}

fn centred(picture: &mut Pixmap, words: Option<&Pixmap>, centre: f32, top: f32, opacity: f32) {
    if let Some(words) = words {
        let left = (centre - words.width() as f32 / 2.0).round();
        draw(picture, words, left, top, 1.0, opacity);
    }
}

fn bars(levels: &[f32], loudest: f32) -> Vec<f32> {
    let of = |bar: usize| bar * levels.len() / BARS;
    (0..BARS)
        .map(|bar| {
            let (from, to) = (of(bar), of(bar + 1).max(of(bar) + 1).min(levels.len()));
            let most = levels
                .get(from..to)
                .unwrap_or_default()
                .iter()
                .fold(0.0f32, |most, level| most.max(*level));
            (most / loudest).powf(0.8)
        })
        .collect()
}

fn colour(rgb: Rgb) -> Color {
    let part = |value: f64| (value as f32 / 255.0).clamp(0.0, 1.0);
    Color::from_rgba(part(rgb.r), part(rgb.g), part(rgb.b), 1.0).unwrap_or(Color::BLACK)
}

fn accent(colours: &[Rgb]) -> Color {
    let most_vivid = colours
        .iter()
        .map(|c| Hsl::from_rgb(*c))
        .max_by(|a, b| a.s.total_cmp(&b.s));
    let Some(mut hsl) = most_vivid.filter(|hsl| hsl.s > 12.0) else {
        return faint(0.85);
    };
    hsl.s = hsl.s.max(55.0);
    hsl.l = hsl.l.clamp(62.0, 75.0);
    colour(hsl.to_rgb())
}

fn backdrop(colours: &[Rgb]) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(SIDE, SIDE)?;
    let dark = |index: usize, lightness: f64| {
        let mut hsl = Hsl::from_rgb(colours.get(index).copied().unwrap_or(Rgb::new(64.0, 64.0, 77.0)));
        hsl.s = hsl.s.min(60.0);
        hsl.l = lightness;
        colour(hsl.to_rgb())
    };
    let stops = vec![
        GradientStop::new(0.0, dark(0, 24.0)),
        GradientStop::new(1.0, dark(colours.len().saturating_sub(1), 9.0)),
    ];
    let side = SIDE as f32;
    let paint = Paint {
        shader: LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(side, side),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        )?,
        ..Paint::default()
    };
    pixmap.fill_rect(
        Rect::from_xywh(0.0, 0.0, side, side)?,
        &paint,
        Transform::identity(),
        None,
    );
    Some(pixmap)
}

fn rounded_cover(cover: Option<&Cover>) -> Option<Pixmap> {
    let side = COVER as u32;
    let mut pixmap = Pixmap::new(side, side)?;
    let radius = 22.0;
    let mut mask = Mask::new(side, side)?;
    mask.fill_path(
        &rounded_square(COVER, radius)?,
        FillRule::Winding,
        true,
        Transform::identity(),
    );
    match cover.and_then(whole) {
        Some(art) => {
            let shortest = art.width().min(art.height()) as f32;
            let scale = COVER / shortest;
            let place = Transform::from_row(
                scale,
                0.0,
                0.0,
                scale,
                (COVER - art.width() as f32 * scale) / 2.0,
                (COVER - art.height() as f32 * scale) / 2.0,
            );
            let paint = PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            };
            pixmap.draw_pixmap(0, 0, art.as_ref(), &paint, place, Some(&mask));
        }
        None => {
            let mut paint = Paint::default();
            paint.set_color(faint(0.12));
            let all = Rect::from_xywh(0.0, 0.0, COVER, COVER)?;
            pixmap.fill_rect(all, &paint, Transform::identity(), Some(&mask));
        }
    }
    Some(pixmap)
}

fn whole(cover: &Cover) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(cover.width, cover.height)?;
    if cover.straight_rgba.len() != pixmap.data().len() {
        return None;
    }
    for (pixel, rgba) in pixmap
        .pixels_mut()
        .iter_mut()
        .zip(cover.straight_rgba.as_chunks::<4>().0)
    {
        *pixel = tiny_skia::ColorU8::from_rgba(rgba[0], rgba[1], rgba[2], rgba[3]).premultiply();
    }
    Some(pixmap)
}

fn rounded_square(side: f32, radius: f32) -> Option<tiny_skia::Path> {
    let inner = side - radius;
    let mut path = PathBuilder::new();
    path.move_to(radius, 0.0);
    path.line_to(inner, 0.0);
    path.quad_to(side, 0.0, side, radius);
    path.line_to(side, inner);
    path.quad_to(side, side, inner, side);
    path.line_to(radius, side);
    path.quad_to(0.0, side, 0.0, inner);
    path.line_to(0.0, radius);
    path.quad_to(0.0, 0.0, radius, 0.0);
    path.close();
    path.finish()
}

#[cfg(test)]
mod tests;
