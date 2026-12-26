use tiny_skia::{FillRule, LineCap, LineJoin, Path, PathBuilder, Pixmap, Point, Rect, Shader, Stroke, Transform};

use super::drag::Track;
use super::file::{Along, Amount, Bars, Drive, Fill, Layer, Shift, SkinFile, Text, TouchDoes, When, Words};
use super::sprite::Sprite;
use super::{Scene, drawing, paint, path};
use crate::colours::CoverColours;
use crate::face::{Now, Piece};
use crate::inputs::Inputs;
use crate::shapes::rounded_rect;

const TOUCH_MARGIN: f32 = 8.0;
const LINE_HEIGHT: f32 = 1.5;

pub struct Node {
    shape: Shape,
    fill: Option<Shader<'static>>,
    stroke: Option<Shader<'static>>,
    line: f32,
    opacity: Amount,
    turn: Option<Drive>,
    shift: Option<Shift>,
    grow: Option<Drive>,
    stretch: Option<Drive>,
    when: Option<When>,
    touch: Option<TouchDoes>,
    bounds: Rect,
    drawn: Option<(Contents, Sprite)>,
}

enum Shape {
    Path(Path),
    Cover { area: [f32; 4], is_round: bool },
    Text(Text),
    Bars(Bars),
    Group(Vec<Node>),
}

#[derive(PartialEq)]
enum Contents {
    Still,
    Words(String),
    Bars(Vec<u8>),
}

pub struct Hit {
    pub does: TouchDoes,
    pub track: Option<Track>,
    pub to_layer: Transform,
}

impl Node {
    pub fn make(layer: &Layer, file: &SkinFile, cover: &CoverColours) -> Result<Node, String> {
        let shape = Shape::of(layer, file, cover)?;
        let shader = |fill: &Option<Fill>| {
            fill.as_ref()
                .map(|fill| paint::shader(fill, &file.colours, cover))
                .transpose()
        };
        let line = layer.line.unwrap_or(1.0);
        Ok(Node {
            bounds: shape.bounds(line).ok_or("a layer has no size")?,
            shape,
            fill: shader(&layer.fill)?,
            stroke: shader(&layer.stroke)?,
            line,
            opacity: layer.opacity.clone().unwrap_or(Amount::Always(1.0)),
            turn: layer.turn,
            shift: layer.shift.clone(),
            grow: layer.grow,
            stretch: layer.stretch,
            when: layer.when,
            touch: layer.touch,
            drawn: None,
        })
    }

    pub fn is_still(&self) -> bool {
        !self.moves() && self.has_still_contents()
    }

    fn moves(&self) -> bool {
        self.turn.is_some()
            || self.shift.is_some()
            || self.grow.is_some()
            || self.stretch.is_some()
            || self.when.is_some()
            || matches!(self.opacity, Amount::By(_))
    }

    fn has_still_contents(&self) -> bool {
        match &self.shape {
            Shape::Path(_) | Shape::Cover { .. } => true,
            Shape::Text(text) => !matches!(text.show, Words::Elapsed | Words::Left),
            Shape::Bars(_) => false,
            Shape::Group(nodes) => nodes.iter().all(Node::is_still),
        }
    }

    pub fn forget_drawings(&mut self) {
        self.drawn = None;
        if let Shape::Group(nodes) = &mut self.shape {
            nodes.iter_mut().for_each(Node::forget_drawings);
        }
    }

    fn is_shown(&self, now: &Now) -> bool {
        self.when.is_none_or(|when| (when == When::Playing) == now.is_playing)
    }

    fn motion(&self, inputs: &Inputs) -> Transform {
        let mut motion = Transform::identity();
        if let Some(shift) = &self.shift {
            let along = inputs.value(shift.by).clamp(0.0, 1.0) as f32;
            let [from, to] = shift.to;
            let part = |axis: usize| from[axis] + (to[axis] - from[axis]) * along;
            motion = motion.pre_translate(part(0), part(1));
        }
        if let Some(turn) = &self.turn {
            motion = motion.pre_rotate_at(turn.of(inputs.value(turn.by)), turn.about[0], turn.about[1]);
        }
        for (drive, is_across_only) in [(&self.grow, false), (&self.stretch, true)] {
            if let Some(drive) = drive {
                let scale = drive.of(inputs.value(drive.by)).max(0.001);
                let tall = if is_across_only { 1.0 } else { scale };
                let [x, y] = drive.about;
                motion = motion.pre_translate(x, y).pre_scale(scale, tall).pre_translate(-x, -y);
            }
        }
        motion
    }

    fn contents(&self, scene: &Scene) -> Option<Contents> {
        match &self.shape {
            _ if self.has_still_contents() => Some(Contents::Still),
            Shape::Text(text) => Some(Contents::Words(text.words(scene))),
            Shape::Bars(bars) => {
                let heights = scene.inputs.bars(bars.count).into_iter();
                Some(Contents::Bars(heights.map(|part| (part * 255.0) as u8).collect()))
            }
            _ => None,
        }
    }

    pub fn add_pieces(&mut self, place: Transform, opacity: f32, scene: &Scene, pieces: &mut Vec<Piece>) {
        let own = match &self.opacity {
            Amount::Always(opacity) => *opacity,
            Amount::By(drive) => drive.of(scene.inputs.value(drive.by)),
        };
        let opacity = opacity * own.clamp(0.0, 1.0);
        if opacity <= 0.0 || !self.is_shown(scene.now) {
            return;
        }
        let place = place.pre_concat(self.motion(scene.inputs));
        let Some(contents) = self.contents(scene) else {
            if let Shape::Group(nodes) = &mut self.shape {
                for node in nodes {
                    node.add_pieces(place, opacity, scene, pieces);
                }
            }
            return;
        };
        let at_rest = Transform::from_scale(scene.scale, scene.scale);
        if self.drawn.as_ref().is_none_or(|(drawn, _)| *drawn != contents) {
            self.drawn = self.drawing(at_rest, scene).map(|sprite| (contents, sprite));
        }
        if let (Some((_, sprite)), Some(back)) = (&self.drawn, at_rest.invert()) {
            pieces.push(sprite.piece(place.pre_concat(back), opacity));
        }
    }

    /// With room for what lies left of and above the face's corner, which a pixmap cannot hold.
    fn drawing(&self, at_rest: Transform, scene: &Scene) -> Option<Sprite> {
        let bounds = self.bounds.transform(at_rest)?.round_out()?;
        let (left, top) = (bounds.x() - 1, bounds.y() - 1);
        let mut picture = Pixmap::new(bounds.width() + 2, bounds.height() + 2)?;
        self.paint_shape(
            &mut picture,
            at_rest.post_translate(-left as f32, -top as f32),
            1.0,
            scene,
        );
        Some(Sprite::new(picture, left, top))
    }

    pub fn paint(&self, canvas: &mut Pixmap, place: Transform, opacity: f32, scene: &Scene) {
        let Amount::Always(own) = self.opacity else { return };
        self.paint_shape(canvas, place, opacity * own, scene);
    }

    fn paint_shape(&self, canvas: &mut Pixmap, place: Transform, opacity: f32, scene: &Scene) {
        let fill = self.fill.as_ref().map(|shader| drawing::painted(shader, opacity));
        match (&self.shape, fill) {
            (Shape::Path(path), fill) => {
                if let Some(paint) = fill {
                    canvas.fill_path(path, &paint, FillRule::Winding, place, None);
                }
                if let Some(shader) = &self.stroke {
                    let stroke = Stroke {
                        width: self.line,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    canvas.stroke_path(path, &drawing::painted(shader, opacity), &stroke, place, None);
                }
            }
            (Shape::Cover { area, is_round }, _) => {
                drawing::cover(canvas, scene.cover, *area, *is_round, place, opacity);
            }
            (Shape::Text(text), Some(paint)) => drawing::text(canvas, text, &paint, place, scene),
            (Shape::Bars(bars), Some(paint)) => {
                drawing::bars(canvas, bars, &paint, place, &scene.inputs.bars(bars.count));
            }
            (Shape::Group(nodes), _) => {
                for node in nodes {
                    node.paint(canvas, place, opacity, scene);
                }
            }
            (Shape::Text(_) | Shape::Bars(_), None) => {}
        }
    }

    pub fn touched(nodes: &[Node], at: Point, to_layer: Transform, inputs: &Inputs, now: &Now) -> Option<Hit> {
        let shown = nodes.iter().rev().filter(|node| node.is_shown(now));
        shown
            .filter_map(|node| node.touched_at(at, to_layer, inputs, now))
            .next()
    }

    fn touched_at(&self, at: Point, to_layer: Transform, inputs: &Inputs, now: &Now) -> Option<Hit> {
        let inside = self.motion(inputs).invert()?.pre_concat(to_layer);
        if let Shape::Group(nodes) = &self.shape
            && let Some(hit) = Node::touched(nodes, at, inside, inputs, now)
        {
            return Some(hit);
        }
        let does = self.touch?;
        let mut point = at;
        inside.map_point(&mut point);
        let reach = self.bounds.outset(TOUCH_MARGIN, TOUCH_MARGIN)?;
        let is_inside =
            (reach.left()..=reach.right()).contains(&point.x) && (reach.top()..=reach.bottom()).contains(&point.y);
        is_inside.then(|| Hit {
            does,
            track: self.track(does),
            to_layer,
        })
    }

    fn track(&self, does: TouchDoes) -> Option<Track> {
        let (TouchDoes::Seek(along) | TouchDoes::Volume(along)) = does else {
            return None;
        };
        match along {
            Along::Turn => self.turn.map(Track::Turn),
            Along::Shift => self.shift.as_ref().map(|shift| Track::Shift(shift.to)),
            Along::Across => Some(Track::Across {
                left: self.bounds.left(),
                width: self.bounds.width(),
            }),
        }
    }
}

impl Shape {
    fn of(layer: &Layer, file: &SkinFile, cover: &CoverColours) -> Result<Shape, String> {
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
            let is_round = layer.round;
            shapes.push(Shape::Cover { area, is_round });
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
        if !layer.layers.is_empty() {
            let children = layer.layers.iter().map(|layer| Node::make(layer, file, cover));
            shapes.push(Shape::Group(children.collect::<Result<_, _>>()?));
        }
        let mut shapes = shapes.into_iter();
        match (shapes.next(), shapes.next()) {
            (Some(shape), None) => Ok(shape),
            _ => Err("a layer is one of rect, circle, path, cover, text, bars or layers".into()),
        }
    }

    fn bounds(&self, line: f32) -> Option<Rect> {
        let area = |[x, y, width, height]: [f32; 4]| Rect::from_xywh(x, y, width, height);
        match self {
            Shape::Path(path) => path.bounds().outset(line / 2.0 + 0.5, line / 2.0 + 0.5),
            Shape::Cover { area: cover, .. } => area(*cover),
            Shape::Bars(bars) => area(bars.area),
            Shape::Text(text) => area([text.at[0], text.at[1], text.width, text.size * LINE_HEIGHT]),
            Shape::Group(nodes) => nodes.iter().map(|node| node.bounds).reduce(|a, b| {
                let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
                let (right, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
                Rect::from_ltrb(left, top, right, bottom).unwrap_or(a)
            }),
        }
    }
}
