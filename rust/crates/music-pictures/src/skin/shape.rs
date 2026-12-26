use tiny_skia::{Path, PathBuilder, Rect, Shader};

use super::file::{Bars, Layer, Rings, Text, Wave};
use super::node::{Making, Node};
use super::path;
use super::row::Row;
use crate::shapes::rounded_rect;

const LINE_HEIGHT: f32 = 1.5;
const MOST_RINGS: f32 = 400.0;

pub enum Shape {
    Path(Path),
    Rings(Path),
    Cover { area: [f32; 4], is_round: bool, spun: f32 },
    Text(Text),
    Bars(Bars),
    Wave { wave: Wave, played: Shader<'static> },
    Group(Row),
}

impl Shape {
    pub fn of(layer: &Layer, making: &Making) -> Result<Shape, String> {
        let mut shapes = Vec::new();
        if let Some([x, y, width, height]) = layer.rect {
            let path = rounded_rect(x, y, width, height, layer.radius);
            shapes.push(Shape::Path(path.ok_or("a rectangle has no size")?));
        }
        if let Some([x, y, radius]) = layer.circle {
            let circle = PathBuilder::from_circle(x, y, radius);
            shapes.push(Shape::Path(circle.ok_or("a circle has no size")?));
        }
        if let Some(text) = &layer.path {
            shapes.push(Shape::Path(path::parse(text)?));
        }
        if let Some(area) = layer.cover {
            shapes.push(Shape::Cover {
                area,
                is_round: layer.round,
                spun: layer.spun,
            });
        }
        if let Some(text) = &layer.text {
            shapes.push(Shape::Text(text.clone()));
        }
        if let Some(bars) = &layer.bars {
            if !(1..=64).contains(&bars.count) || bars.steps > 64 {
                return Err("there are from 1 to 64 bars, of up to 64 steps".into());
            }
            shapes.push(Shape::Bars(bars.clone()));
        }
        if let Some(wave) = &layer.wave {
            if !(2..=256).contains(&wave.count) {
                return Err("a waveform has from 2 to 256 bars".into());
            }
            shapes.push(Shape::Wave {
                wave: wave.clone(),
                played: making.shader(&wave.played)?,
            });
        }
        if let Some(rings) = &layer.rings {
            shapes.push(Shape::Rings(circles(rings)?));
        }
        if let Some(part) = &layer.part {
            shapes.push(Shape::Group(Row::new(making.part(part)?)));
        }
        if !layer.layers.is_empty() {
            shapes.push(Shape::Group(Row::new(making.nodes(&layer.layers)?)));
        }
        let mut shapes = shapes.into_iter();
        match (shapes.next(), shapes.next()) {
            (Some(shape), None) => Ok(shape),
            _ => Err("a layer is one of rect, circle, path, cover, text, bars, wave, rings, layers or use".to_string()),
        }
    }

    pub fn bounds(&self, line: f32) -> Option<Rect> {
        let area = |[x, y, width, height]: [f32; 4]| Rect::from_xywh(x, y, width, height);
        match self {
            Shape::Path(path) | Shape::Rings(path) => path.bounds().outset(line / 2.0 + 0.5, line / 2.0 + 0.5),
            Shape::Cover { area: cover, .. } => area(*cover),
            Shape::Bars(bars) => area(bars.area),
            Shape::Wave { wave, .. } => area(wave.area),
            Shape::Text(text) => area([text.at[0], text.at[1], text.width, text.size * LINE_HEIGHT]),
            Shape::Group(row) => row.bounds(),
        }
    }
}

pub fn around(nodes: &[Node], bounds: impl Fn(&Node) -> Option<Rect>) -> Option<Rect> {
    nodes.iter().filter_map(bounds).reduce(|a, b| {
        let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
        let (right, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
        Rect::from_ltrb(left, top, right, bottom).unwrap_or(a)
    })
}

fn circles(rings: &Rings) -> Result<Path, String> {
    let count = (rings.to - rings.from) / rings.every;
    if !(0.0..=MOST_RINGS).contains(&count) {
        return Err(format!("there are up to {MOST_RINGS} rings"));
    }
    let mut path = PathBuilder::new();
    for index in 0..=count as usize {
        path.push_circle(
            rings.centre[0],
            rings.centre[1],
            rings.from + index as f32 * rings.every,
        );
    }
    path.finish().ok_or_else(|| "rings have no size".into())
}
