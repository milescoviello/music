use tiny_skia::{
    FillRule, FilterQuality, IntSize, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Shader, Transform,
};

use super::Scene;
use super::file::{Align, Bars, Text, Words};
use crate::colours::faint_white;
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
    let paint = PixmapPaint {
        opacity,
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    let place = place.pre_concat(Transform::from_row(scale, 0.0, 0.0, scale, left, top));
    canvas.draw_pixmap(0, 0, art.as_ref(), &paint, place, Some(&mask));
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
        match &self.show {
            Words::Title => now.title.clone(),
            Words::Artist => now.artist.clone(),
            Words::Album => now.album.clone(),
            Words::Elapsed => minutes(elapsed),
            Words::Left => format!("-{}", minutes(now.duration - elapsed)),
            Words::Duration => minutes(now.duration),
            Words::Always(words) => words.clone(),
        }
    }
}

pub fn text(canvas: &mut Pixmap, text: &Text, paint: &Paint, place: Transform, scene: &Scene) {
    let scale = place.get_scale().0;
    let line = scene
        .letters
        .line_within(&text.words(scene), text.size * scale, text.bold, text.width * scale);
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

pub fn minutes(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    if whole >= 3_600 {
        format!("{}:{:02}:{:02}", whole / 3_600, whole / 60 % 60, whole % 60)
    } else {
        format!("{}:{:02}", whole / 60, whole % 60)
    }
}
