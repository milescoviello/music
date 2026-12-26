use tiny_skia::{
    FillRule, FilterQuality, IntSize, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Shader, Transform,
};

use super::file::{Align, Bars, Text, Wave, Words};
use super::{Scene, spin};
use crate::colours::faint_white;
use crate::fonts;
use crate::inputs::Input;
use crate::lettering::LetterMask;
use crate::shapes::rounded_rect;

pub fn painted(shader: &Shader<'static>, opacity: f32) -> Paint<'static> {
    let mut shader = shader.clone();
    shader.apply_opacity(opacity);
    Paint {
        shader,
        ..Paint::default()
    }
}

pub fn cover(
    canvas: &mut Pixmap,
    art: Option<&Pixmap>,
    area: [f32; 4],
    is_round: bool,
    spun: f32,
    place: Transform,
    opacity: f32,
) {
    let [x, y, width, height] = area;
    let outline = if is_round {
        PathBuilder::from_circle(x + width / 2.0, y + height / 2.0, width.min(height) / 2.0)
    } else {
        rounded_rect(x, y, width, height, 0.0)
    };
    let (Some(outline), Some(mut mask)) = (outline, Mask::new(canvas.width(), canvas.height())) else {
        return;
    };
    let Some(art) = art else {
        let paint = painted(&Shader::SolidColor(faint_white(0.12)), opacity);
        canvas.fill_path(&outline, &paint, FillRule::Winding, place, None);
        return;
    };
    mask.fill_path(&outline, FillRule::Winding, true, place);
    let mut halved = None;
    loop {
        let art = halved.as_ref().unwrap_or(art);
        let shown = place.get_scale().0 * (width / art.width() as f32).max(height / art.height() as f32);
        match half(art).filter(|_| shown < 0.5) {
            Some(smaller) => halved = Some(smaller),
            None => break,
        }
    }
    let art = halved.as_ref().unwrap_or(art);
    let scale = (width / art.width() as f32).max(height / art.height() as f32);
    let left = x + (width - art.width() as f32 * scale) / 2.0;
    let top = y + (height - art.height() as f32 * scale) / 2.0;
    let within = Transform::from_row(scale, 0.0, 0.0, scale, left, top);
    if spun <= 0.0 {
        let paint = PixmapPaint {
            opacity,
            quality: FilterQuality::Bicubic,
            ..PixmapPaint::default()
        };
        canvas.draw_pixmap(0, 0, art.as_ref(), &paint, place.pre_concat(within), Some(&mask));
        return;
    }
    let shown = place.get_scale().0 * width;
    let Some(layer) = spin::spun(art, shown.round().max(1.0) as u32, spun) else {
        return;
    };
    let paint = PixmapPaint {
        opacity,
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let fit = width / layer.width() as f32;
    let place = place.pre_concat(Transform::from_row(fit, 0.0, 0.0, fit, x, y));
    canvas.draw_pixmap(0, 0, layer.as_ref(), &paint, place, Some(&mask));
}

/// The filter reads only the pixels round each point, so a picture shrunk past half in one go sparkles.
fn half(art: &Pixmap) -> Option<Pixmap> {
    let mut made = Pixmap::new(art.width() / 2, art.height() / 2)?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    made.draw_pixmap(0, 0, art.as_ref(), &paint, Transform::from_scale(0.5, 0.5), None);
    Some(made)
}

impl Text {
    pub fn words(&self, scene: &Scene) -> String {
        let now = scene.now;
        let elapsed = scene.inputs.value(Input::Elapsed);
        let words = match &self.show {
            Words::Title => now.title.clone(),
            Words::Artist => now.artist.clone(),
            Words::Album => now.album.clone(),
            Words::Elapsed => minutes(elapsed),
            Words::Left => format!("-{}", minutes(now.duration - elapsed)),
            Words::Duration => minutes(now.duration),
            Words::Format => now.format.clone(),
            Words::Always(words) => words.clone(),
        };
        if self.capitals { words.to_uppercase() } else { words }
    }
}

pub fn text(canvas: &mut Pixmap, text: &Text, paint: &Paint, place: Transform, scene: &Scene) {
    let scale = place.get_scale().0;
    let words = text.words(scene);
    let (size, widest) = (text.size * scale, text.width * scale);
    let line = fonts::line(text.font, &words, size, text.spacing * scale, widest)
        .unwrap_or_else(|| scene.letters.line_within(&words, size, text.bold, widest));
    let Some((mask, mut coloured)) = blank(&line) else {
        return;
    };
    let (width, height) = (line.width as f32, line.height as f32);
    let spare = text.width - width / scale;
    let left = text.at[0]
        + match text.align {
            Align::Left => 0.0,
            Align::Centre => spare / 2.0,
            Align::Right => spare,
        };
    let mut paint = paint.clone();
    paint
        .shader
        .transform(Transform::from_translate(-left, -text.at[1]).post_scale(scale, scale));
    if let Some(all) = Rect::from_xywh(0.0, 0.0, width, height) {
        coloured.fill_rect(all, &paint, Transform::identity(), None);
    }
    coloured.apply_mask(&mask);
    let corner = place.pre_translate(left, text.at[1]);
    let place = Transform::from_translate(corner.tx.round(), corner.ty.round());
    canvas.draw_pixmap(0, 0, coloured.as_ref(), &PixmapPaint::default(), place, None);
}

fn blank(line: &LetterMask) -> Option<(Mask, Pixmap)> {
    let mask = Mask::from_vec(line.alpha.clone(), IntSize::from_wh(line.width, line.height)?)?;
    Some((mask, Pixmap::new(line.width, line.height)?))
}

pub fn bars(canvas: &mut Pixmap, bars: &Bars, paint: &Paint, place: Transform, heights: &[f32]) {
    let [x, y, width, height] = bars.area;
    let bottom = y + height;
    let step = width / bars.count as f32;
    let mut path = PathBuilder::new();
    let mut add = |left: f32, top: f32, tall: f32| {
        if let Some(rect) = Rect::from_xywh(left, top, (step - bars.gap).max(0.2), tall.max(0.2)) {
            path.push_rect(rect);
        }
    };
    for (index, part) in heights.iter().enumerate() {
        let left = x + index as f32 * step;
        if bars.steps == 0 {
            let tall = (part * height).max(1.0);
            add(left, bottom - tall, tall);
            continue;
        }
        let one = height / bars.steps as f32;
        let lit = (part * bars.steps as f32).round() as usize;
        for level in 1..=lit.min(bars.steps) {
            add(left, bottom - level as f32 * one, one - bars.gap);
        }
    }
    if let Some(path) = path.finish() {
        canvas.fill_path(&path, paint, FillRule::Winding, place, None);
    }
}

pub fn played(wave: &Wave, scene: &Scene) -> usize {
    (scene.inputs.value(Input::Position) * wave.count as f64).round() as usize
}

pub fn wave(canvas: &mut Pixmap, wave: &Wave, [played_in, rest_in]: [&Paint; 2], place: Transform, scene: &Scene) {
    let [x, y, width, height] = wave.area;
    let step = width / wave.count as f32;
    let played = played(wave, scene);
    let levels = &scene.now.waveform;
    let loudest = levels.iter().fold(1e-6f32, |most, level| most.max(*level));
    for (bars, paint) in [
        (0..played.min(wave.count), played_in),
        (played.min(wave.count)..wave.count, rest_in),
    ] {
        let mut path = PathBuilder::new();
        for bar in bars {
            let from = bar * levels.len() / wave.count;
            let to = ((bar + 1) * levels.len() / wave.count).max(from + 1).min(levels.len());
            let most = levels
                .get(from..to)
                .unwrap_or_default()
                .iter()
                .fold(0.0f32, |a, b| a.max(*b));
            let tall = (most / loudest).clamp(0.06, 1.0) * height;
            let top = if wave.centred {
                y + (height - tall) / 2.0
            } else {
                y + height - tall
            };
            if let Some(rect) = Rect::from_xywh(x + bar as f32 * step, top, (step - wave.gap).max(0.3), tall) {
                path.push_rect(rect);
            }
        }
        if let Some(path) = path.finish() {
            canvas.fill_path(&path, paint, FillRule::Winding, place, None);
        }
    }
}

pub fn minutes(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    if whole >= 3_600 {
        format!("{}:{:02}:{:02}", whole / 3_600, whole / 60 % 60, whole % 60)
    } else {
        format!("{}:{:02}", whole / 60, whole % 60)
    }
}
