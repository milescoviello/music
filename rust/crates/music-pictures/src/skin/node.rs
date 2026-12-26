use std::sync::atomic::{AtomicU64, Ordering};

use tiny_skia::{FillRule, LineCap, LineJoin, Path, Pixmap, PixmapPaint, Point, Rect, Shader, Stroke, Transform};

use super::drag::Track;
use super::file::{Along, Amount, Drive, Fill, Grain, Layer, Shift, SkinFile, TouchDoes, When, Words};
use super::needs::Needs;
use super::shape::Shape;
use super::sprite::Sprite;
use super::{Scene, drawing, effects, paint};
use crate::colours::CoverColours;
use crate::face::{Action, Now, Piece};
use crate::inputs::Inputs;

const TOUCH_MARGIN: f32 = 6.0;
const DEEPEST: usize = 12;
const PRESSED_SIZE: f32 = 0.95;

pub struct Node {
    id: u64,
    needs: Needs,
    pub shape: Shape,
    fill: Option<Shader<'static>>,
    stroke: Option<Shader<'static>>,
    line: f32,
    rule: FillRule,
    opacity: Amount,
    effects: Option<Effects>,
    turn: Option<Drive>,
    shift: Option<Shift>,
    grow: Option<Drive>,
    stretch: Option<Drive>,
    when: Option<When>,
    touch: Option<TouchDoes>,
    place: Transform,
    pub bounds: Rect,
    drawn: Option<(Contents, Sprite)>,
}

struct Effects {
    shadow: Option<Cast>,
    inner: Option<Cast>,
    blur: f32,
    grain: Option<Grain>,
}

struct Cast {
    by: [f32; 2],
    blur: f32,
    colour: tiny_skia::Color,
}

impl Effects {
    fn reach(&self) -> f32 {
        let cast = self.shadow.as_ref().map_or(0.0, |shadow| {
            shadow.by[0].abs().max(shadow.by[1].abs()) + shadow.blur * 2.0
        });
        cast.max(self.blur * 2.0)
    }
}

#[derive(PartialEq)]
enum Contents {
    Still,
    Words(String),
    Heights(Vec<u8>),
    Played(usize),
}

pub struct Hit {
    pub node: u64,
    pub does: TouchDoes,
    pub track: Option<Track>,
    pub to_layer: Transform,
}

pub struct Making<'a> {
    pub file: &'a SkinFile,
    pub cover: &'a CoverColours,
    pub depth: usize,
}

impl Making<'_> {
    fn deeper(&self) -> Result<Making<'_>, String> {
        if self.depth == DEEPEST {
            return Err("layers lie too deep, or a part uses itself".into());
        }
        Ok(Making {
            depth: self.depth + 1,
            ..*self
        })
    }

    pub fn nodes(&self, layers: &[Layer]) -> Result<Vec<Node>, String> {
        let deeper = self.deeper()?;
        layers.iter().map(|layer| Node::make(layer, &deeper)).collect()
    }

    pub fn part(&self, name: &str) -> Result<Vec<Node>, String> {
        let part = self.file.parts.get(name);
        self.nodes(part.ok_or_else(|| format!("there is no part called \u{201c}{name}\u{201d}"))?)
    }

    fn colour(&self, text: &str) -> Result<tiny_skia::Color, String> {
        paint::colour(text, &self.file.colours, self.cover)
    }

    pub fn shader(&self, fill: &Fill) -> Result<Shader<'static>, String> {
        paint::shader(fill, &self.file.colours, self.cover)
    }
}

fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl Node {
    fn make(layer: &Layer, making: &Making) -> Result<Node, String> {
        let shape = Shape::of(layer, making)?;
        let shader = |fill: &Option<Fill>| fill.as_ref().map(|fill| making.shader(fill)).transpose();
        let cast = |shadow: &Option<super::file::Shadow>| -> Result<Option<Cast>, String> {
            let Some(shadow) = shadow else { return Ok(None) };
            Ok(Some(Cast {
                by: shadow.by,
                blur: shadow.blur,
                colour: making.colour(&shadow.fill)?,
            }))
        };
        let effects = Effects {
            shadow: cast(&layer.shadow)?,
            inner: cast(&layer.inner)?,
            blur: layer.blur,
            grain: layer.grain,
        };
        let has_effects =
            effects.shadow.is_some() || effects.inner.is_some() || effects.blur > 0.0 || effects.grain.is_some();
        let line = layer.line.unwrap_or(1.0);
        let within = match &shape {
            Shape::Group(row) => row.needs,
            _ => Needs::NOTHING,
        };
        let scale = layer.scale.unwrap_or(1.0);
        Ok(Node {
            id: next_id(),
            needs: Needs::of(layer) | within,
            bounds: shape.bounds(line).ok_or("a layer has no size")?,
            shape,
            fill: shader(&layer.fill)?,
            stroke: shader(&layer.stroke)?,
            line,
            rule: if layer.even_odd {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            },
            opacity: layer.opacity.clone().unwrap_or(Amount::Always(1.0)),
            effects: has_effects.then_some(effects),
            turn: layer.turn,
            shift: layer.shift.clone(),
            grow: layer.grow,
            stretch: layer.stretch,
            when: layer.when,
            touch: layer.touch,
            place: Transform::from_row(scale, 0.0, 0.0, scale, layer.at[0], layer.at[1]),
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
            || self.touch.is_some_and(TouchDoes::is_pressed)
            || matches!(self.opacity, Amount::By(_))
    }

    fn has_still_contents(&self) -> bool {
        match &self.shape {
            Shape::Path(_) | Shape::Cover { .. } | Shape::Rings(_) => true,
            Shape::Text(text) => !matches!(text.show, Words::Elapsed | Words::Left),
            Shape::Bars(_) | Shape::Wave { .. } => false,
            Shape::Group(row) => row.is_still,
        }
    }

    pub fn needs(&self) -> Needs {
        self.needs
    }

    pub fn forget(&mut self, changed: Needs) {
        if self.needs.meets(changed) {
            self.drawn = None;
            if let Shape::Group(row) = &mut self.shape {
                row.forget(changed);
            }
        }
    }

    pub fn forget_all(&mut self) {
        self.drawn = None;
        if let Shape::Group(row) = &mut self.shape {
            row.forget_all();
        }
    }

    pub fn keep_drawings_of(&mut self, old: Node) {
        self.id = old.id;
        if !self.needs.meets(Needs::COVER) {
            self.drawn = old.drawn;
        }
        if let (Shape::Group(row), Shape::Group(old)) = (&mut self.shape, old.shape) {
            row.keep_drawings_of(old);
        }
    }

    fn is_shown(&self, now: &Now) -> bool {
        self.when.is_none_or(|when| match when {
            When::Playing => now.is_playing,
            When::Paused => !now.is_playing,
            When::Shuffled => now.is_shuffled,
            When::Unshuffled => !now.is_shuffled,
            When::Repeating => now.repeats,
            When::Unrepeating => !now.repeats,
        })
    }

    fn motion(&self, inputs: &Inputs) -> Transform {
        let mut motion = self.place;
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
                Some(Contents::Heights(heights.map(|part| (part * 255.0) as u8).collect()))
            }
            Shape::Wave { wave, .. } => Some(Contents::Played(drawing::played(wave, scene))),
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
        let mut place = place.pre_concat(self.motion(scene.inputs));
        if scene.pressed == Some(self.id) {
            let (x, y) = (
                self.bounds.x() + self.bounds.width() / 2.0,
                self.bounds.y() + self.bounds.height() / 2.0,
            );
            place = place
                .pre_translate(x, y)
                .pre_scale(PRESSED_SIZE, PRESSED_SIZE)
                .pre_translate(-x, -y);
        }
        let Some(contents) = self.contents(scene) else {
            if let Shape::Group(row) = &mut self.shape {
                row.add_pieces(place, opacity, scene, pieces);
            }
            return;
        };
        if self.drawn.as_ref().is_none_or(|(drawn, _)| *drawn != contents) {
            let sprite = Sprite::draw(self.reach(), scene.scale, |canvas, place| {
                self.paint_contents(canvas, place, 1.0, scene);
            });
            self.drawn = sprite.map(|sprite| (contents, sprite));
        }
        if let Some((_, sprite)) = &self.drawn {
            pieces.push(sprite.piece(place, scene.scale, opacity));
        }
    }

    pub fn reach(&self) -> Rect {
        let by = self.effects.as_ref().map_or(0.0, Effects::reach);
        let inside = match &self.shape {
            Shape::Group(row) => super::shape::around(&row.nodes, Node::placed_reach),
            _ => None,
        };
        let bounds = inside.unwrap_or(self.bounds);
        bounds.outset(by, by).unwrap_or(bounds)
    }

    pub fn placed_reach(&self) -> Option<Rect> {
        self.reach().transform(self.place)
    }

    pub fn paint(&self, canvas: &mut Pixmap, place: Transform, opacity: f32, scene: &Scene) {
        let Amount::Always(own) = self.opacity else { return };
        self.paint_contents(canvas, place.pre_concat(self.place), opacity * own, scene);
    }

    fn paint_contents(&self, canvas: &mut Pixmap, place: Transform, opacity: f32, scene: &Scene) {
        let Some(effects) = &self.effects else {
            self.paint_shape(canvas, place, opacity, scene);
            return;
        };
        let area = self.reach().transform(place).and_then(|area| area.round_out());
        let Some(area) = area else { return };
        let Some(mut layer) = Pixmap::new(area.width() + 2, area.height() + 2) else {
            return;
        };
        let (left, top) = (area.x() - 1, area.y() - 1);
        let within = place.post_translate(-left as f32, -top as f32);
        self.paint_shape(&mut layer, within, 1.0, scene);
        let scale = place.get_scale().0;
        let by = |cast: &Cast| (cast.by[0] * scale, cast.by[1] * scale);
        effects::blur(&mut layer, effects.blur * scale);
        if let Some(grain) = effects.grain {
            effects::grain(&mut layer, grain, scale);
        }
        let paint = PixmapPaint {
            opacity,
            ..PixmapPaint::default()
        };
        let mut put = |picture: &Pixmap| {
            canvas.draw_pixmap(left, top, picture.as_ref(), &paint, Transform::identity(), None);
        };
        if let Some(cast) = &effects.shadow
            && let Some(shadow) = effects::shadow(&layer, by(cast), cast.blur * scale, cast.colour)
        {
            put(&shadow);
        }
        put(&layer);
        if let Some(cast) = &effects.inner
            && let Some(shadow) = effects::inner_shadow(&layer, by(cast), cast.blur * scale, cast.colour)
        {
            put(&shadow);
        }
    }

    fn paint_shape(&self, canvas: &mut Pixmap, place: Transform, opacity: f32, scene: &Scene) {
        let fill = self.fill.as_ref().map(|shader| drawing::painted(shader, opacity));
        match (&self.shape, fill) {
            (Shape::Path(path), fill) => {
                if let Some(paint) = fill {
                    canvas.fill_path(path, &paint, self.rule, place, None);
                }
                self.stroke(canvas, path, place, opacity);
            }
            (Shape::Rings(path), _) => self.stroke(canvas, path, place, opacity),
            (Shape::Cover { area, is_round, spun }, _) => {
                drawing::cover(canvas, scene.cover, *area, *is_round, *spun, place, opacity);
            }
            (Shape::Text(text), Some(paint)) => drawing::text(canvas, text, &paint, place, scene),
            (Shape::Bars(bars), Some(paint)) => {
                drawing::bars(canvas, bars, &paint, place, &scene.inputs.bars(bars.count));
            }
            (Shape::Wave { wave, played }, Some(paint)) => {
                let played = drawing::painted(played, opacity);
                drawing::wave(canvas, wave, [&played, &paint], place, scene);
            }
            (Shape::Group(row), _) => row.paint(canvas, place, opacity, scene),
            (Shape::Text(_) | Shape::Bars(_) | Shape::Wave { .. }, None) => {}
        }
    }

    fn stroke(&self, canvas: &mut Pixmap, path: &Path, place: Transform, opacity: f32) {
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

    pub fn touched(nodes: &[Node], at: Point, to_layer: Transform, inputs: &Inputs, now: &Now) -> Option<Hit> {
        let shown = nodes.iter().rev().filter(|node| node.is_shown(now));
        shown
            .filter_map(|node| node.touched_at(at, to_layer, inputs, now))
            .next()
    }

    fn touched_at(&self, at: Point, to_layer: Transform, inputs: &Inputs, now: &Now) -> Option<Hit> {
        let inside = self.motion(inputs).invert()?.pre_concat(to_layer);
        if let Shape::Group(row) = &self.shape
            && let Some(hit) = Node::touched(&row.nodes, at, inside, inputs, now)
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
            node: self.id,
            does,
            track: self.track(does),
            to_layer: self.place.invert().unwrap_or_default().pre_concat(to_layer),
        })
    }

    pub fn place_of(nodes: &[Node], wanted: Action, place: Transform) -> Option<Rect> {
        nodes.iter().rev().find_map(|node| {
            let place = place.pre_concat(node.place);
            if node.touch.and_then(TouchDoes::action) == Some(wanted) {
                return node.bounds.transform(place);
            }
            match &node.shape {
                Shape::Group(row) => Node::place_of(&row.nodes, wanted, place),
                _ => None,
            }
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

    pub fn placed_bounds(&self) -> Option<Rect> {
        self.bounds.transform(self.place)
    }
}
