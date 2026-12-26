use std::collections::BTreeMap;

use tiny_skia::{
    Color, GradientStop, LinearGradient, Point, RadialGradient, Shader, SpreadMode, SweepGradient, Transform,
};

use super::file::Fill;
use crate::colours::CoverColours;

pub fn colour(text: &str, names: &BTreeMap<String, String>, cover: &CoverColours) -> Result<Color, String> {
    let (name, alpha) = match text.split_once('/') {
        Some((name, alpha)) => {
            let alpha: f32 = alpha.trim().parse().map_err(|_| wrong(text))?;
            (name.trim(), alpha.clamp(0.0, 1.0))
        }
        None => (text.trim(), 1.0),
    };
    let mut made = match name {
        "cover.accent" => cover.accent,
        "cover.ink" => cover.ink,
        "cover.dark" => cover.dark,
        "cover.darker" => cover.darker,
        "cover.light" => cover.light,
        _ => match (name.strip_prefix('#'), names.get(name)) {
            (Some(hex), _) => from_hex(hex).ok_or_else(|| wrong(text))?,
            (None, Some(named)) if named != name => colour(named, &without(names, name), cover)?,
            _ => return Err(wrong(text)),
        },
    };
    made.apply_opacity(alpha);
    Ok(made)
}

fn without(names: &BTreeMap<String, String>, name: &str) -> BTreeMap<String, String> {
    let mut rest = names.clone();
    rest.remove(name);
    rest
}

fn wrong(text: &str) -> String {
    format!("\u{201c}{text}\u{201d} is not a colour")
}

fn from_hex(hex: &str) -> Option<Color> {
    let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    match hex.len() {
        6 => Some(Color::from_rgba8(part(0)?, part(2)?, part(4)?, 255)),
        8 => Some(Color::from_rgba8(part(0)?, part(2)?, part(4)?, part(6)?)),
        _ => None,
    }
}

pub fn shader(fill: &Fill, names: &BTreeMap<String, String>, cover: &CoverColours) -> Result<Shader<'static>, String> {
    let made = |stops: &[(f32, String)]| -> Result<Vec<GradientStop>, String> {
        stops
            .iter()
            .map(|(at, text)| Ok(GradientStop::new(*at, colour(text, names, cover)?)))
            .collect()
    };
    let point = |at: &[f32; 2]| Point::from_xy(at[0], at[1]);
    let gradient = match fill {
        Fill::Colour(text) => return Ok(Shader::SolidColor(colour(text, names, cover)?)),
        Fill::Linear { from, to, stops } => LinearGradient::new(
            point(from),
            point(to),
            made(stops)?,
            SpreadMode::Pad,
            Transform::identity(),
        ),
        Fill::Sweep { centre, start, sweep } => SweepGradient::new(
            point(centre),
            0.0,
            360.0,
            made(sweep)?,
            SpreadMode::Pad,
            Transform::from_rotate_at(*start, centre[0], centre[1]),
        ),
        Fill::Radial { centre, radius, stops } => RadialGradient::new(
            point(centre),
            0.0,
            point(centre),
            *radius,
            made(stops)?,
            SpreadMode::Pad,
            Transform::identity(),
        ),
    };
    gradient.ok_or_else(|| "a gradient needs two stops and some length".to_string())
}
