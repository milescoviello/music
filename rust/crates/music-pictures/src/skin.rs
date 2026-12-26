use std::sync::Arc;

use tiny_skia::{Pixmap, Point, Rect, Transform};

use crate::clip::{Cover, whole};
use crate::colours::CoverColours;
use crate::face::{Action, Face, Fit, Now, Picture, Piece, Space, Touch, new_key};
use crate::inputs::Inputs;
use crate::lettering::Lettering;

mod drag;
mod drawing;
mod effects;
mod file;
mod needs;
mod node;
mod paint;
mod path;
mod row;
mod shape;
mod spin;
mod sprite;

use drag::Drag;
use drawing::minutes;
use file::{SkinFile, TouchDoes};
use needs::Needs;
use node::{Hit, Making, Node};
use row::Row;

const GRAIN_WIDTH: f32 = 390.0;

pub const BUILT_IN: [(&str, &str); 3] = [
    ("cassette", include_str!("../skins/cassette.sonicskin")),
    ("turntable", include_str!("../skins/turntable.sonicskin")),
    ("disc", include_str!("../skins/disc.sonicskin")),
];

pub struct Skin {
    file: SkinFile,
    cover: Option<Pixmap>,
    colours: CoverColours,
    layouts: Vec<Laid>,
    chosen: usize,
    fit: Option<Fit>,
    inputs: Inputs,
    drag: Option<Drag>,
    pressed: Option<Pressed>,
    drawn_for: Option<DrawnFor>,
    behind: Option<Piece>,
}

struct Laid {
    size: (f32, f32),
    row: Row,
}

struct Pressed {
    node: u64,
    does: TouchDoes,
    is_under_finger: bool,
}

#[derive(PartialEq)]
struct DrawnFor {
    space: Space,
    words: [String; 5],
    waveform: usize,
}

impl DrawnFor {
    fn changed(&self, other: &DrawnFor) -> Needs {
        const SHOWN: [Needs; 5] = [
            Needs::TITLE,
            Needs::ARTIST,
            Needs::ALBUM,
            Needs::FORMAT,
            Needs::DURATION,
        ];
        let words = self.words.iter().zip(&other.words).zip(SHOWN);
        words.fold(
            Needs::WAVEFORM.when(self.waveform != other.waveform),
            |changed, ((was, is), shown)| changed | shown.when(was != is),
        )
    }
}

struct Scene<'a> {
    scale: f32,
    now: &'a Now,
    inputs: &'a Inputs,
    cover: Option<&'a Pixmap>,
    letters: &'a dyn Lettering,
    pressed: Option<u64>,
}

impl Skin {
    pub fn read(text: &str) -> Result<Skin, String> {
        let file = SkinFile::read(text)?;
        let is_a_size = |side: f32| side.is_finite() && (1.0..=10_000.0).contains(&side);
        let sizes = file.layouts.iter().flat_map(|layout| layout.size);
        if file.layouts.is_empty() || !sizes.into_iter().all(is_a_size) {
            return Err("a skin needs a layout, with a size from 1 to 10,000 each way".into());
        }
        let colours = CoverColours::of(None);
        let layouts = laid(&file, &colours)?;
        let mut skin = Skin {
            file,
            cover: None,
            colours,
            layouts,
            chosen: 0,
            fit: None,
            inputs: Inputs::default(),
            drag: None,
            pressed: None,
            drawn_for: None,
            behind: None,
        };
        skin.paint_behind(1, 1)?;
        Ok(skin)
    }

    pub fn name(&self) -> &str {
        &self.file.name
    }

    pub fn by(&self) -> &str {
        &self.file.by
    }

    fn choose_layout(&mut self, space: Space) {
        let shape = |width: f32, height: f32| (width / height.max(1.0)).max(1e-3).ln();
        let height = space.height.saturating_sub(space.above + space.below);
        let wanted = shape(space.width as f32, height as f32);
        let off = |laid: &Laid| (shape(laid.size.0, laid.size.1) - wanted).abs();
        let nearest = (0..self.layouts.len()).min_by(|a, b| off(&self.layouts[*a]).total_cmp(&off(&self.layouts[*b])));
        self.chosen = nearest.unwrap_or(0);
        self.fit = Some(space.fit(self.layouts[self.chosen].size));
    }

    fn hit(&self, now: &Now, at: Point) -> Option<Hit> {
        let nodes = &self.layouts[self.chosen].row.nodes;
        Node::touched(nodes, at, Transform::identity(), &self.inputs, now)
    }

    fn within(&self, at: (f32, f32)) -> Point {
        Point::from(self.fit.map_or(at, |fit| fit.within(at)))
    }

    fn forget_drawings_of_another(&mut self, now: &Now, space: Space) {
        let words = [
            now.title.clone(),
            now.artist.clone(),
            now.album.clone(),
            now.format.clone(),
            minutes(now.duration),
        ];
        let wanted = DrawnFor {
            space,
            words,
            waveform: Arc::as_ptr(&now.waveform) as usize,
        };
        match &self.drawn_for {
            Some(drawn) if *drawn == wanted => return,
            Some(drawn) if drawn.space == space => {
                let changed = drawn.changed(&wanted);
                self.layouts[self.chosen].row.forget(changed);
            }
            _ => {
                self.choose_layout(space);
                self.layouts.iter_mut().for_each(|laid| laid.row.forget_all());
            }
        }
        self.drawn_for = Some(wanted);
    }

    fn paint_behind(&mut self, width: u32, height: u32) -> Result<Option<Piece>, String> {
        let Some(behind) = &self.file.behind else {
            return Ok(None);
        };
        let Some(mut canvas) = Pixmap::new(width, height) else {
            return Ok(None);
        };
        let whole = Rect::from_xywh(0.0, 0.0, 1.0, 1.0).ok_or("nothing to fill")?;
        let place = Transform::from_scale(width as f32, height as f32);
        for fill in &behind.fills {
            let shader = paint::shader(fill, &self.file.colours, &self.colours)?;
            canvas.fill_rect(whole, &drawing::painted(&shader, 1.0), place, None);
        }
        for grain in &behind.grain {
            effects::grain(&mut canvas, *grain, width as f32 / GRAIN_WIDTH);
        }
        let picture = Picture {
            width,
            height,
            premultiplied_rgba: canvas.take(),
        };
        Ok(Some(Piece {
            key: new_key(),
            picture: Arc::new(picture),
            place: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            opacity: 1.0,
            is_pixel_art: false,
        }))
    }
}

fn laid(file: &SkinFile, cover: &CoverColours) -> Result<Vec<Laid>, String> {
    let making = Making { file, cover, depth: 0 };
    let layouts = file.layouts.iter();
    layouts
        .map(|layout| {
            Ok(Laid {
                size: (layout.size[0], layout.size[1]),
                row: Row::new(making.nodes(&layout.layers)?),
            })
        })
        .collect()
}

impl Face for Skin {
    fn size(&self) -> (f32, f32) {
        self.layouts[self.chosen].size
    }

    fn set_cover(&mut self, cover: Option<Cover>) {
        self.colours = CoverColours::of(cover.as_ref());
        if let Ok(layouts) = laid(&self.file, &self.colours) {
            let old = std::mem::replace(&mut self.layouts, layouts);
            for (laid, old) in self.layouts.iter_mut().zip(old) {
                laid.row.keep_drawings_of(old.row);
            }
        }
        self.cover = cover.as_ref().and_then(whole);
        self.behind = None;
    }

    fn behind(&mut self, width: u32, height: u32) -> Option<Piece> {
        let fits = |piece: &Piece| (piece.picture.width, piece.picture.height) == (width, height);
        if !self.behind.as_ref().is_some_and(fits) {
            self.behind = self.paint_behind(width, height).ok().flatten();
        }
        self.behind.clone()
    }

    fn pieces(&mut self, now: &Now, seconds_since_last: f64, space: Space, letters: &dyn Lettering) -> Vec<Piece> {
        self.forget_drawings_of_another(now, space);
        let drag = self.drag.as_mut();
        if drag.is_some_and(|drag| drag.has_settled(seconds_since_last)) {
            self.drag = None;
        }
        let held = self.drag.as_ref().map(Drag::held).unwrap_or_default();
        self.inputs.follow(now, held, seconds_since_last);
        let Some(Fit { scale, left, top }) = self.fit else {
            return Vec::new();
        };
        let scene = Scene {
            scale,
            now,
            inputs: &self.inputs,
            cover: self.cover.as_ref(),
            letters,
            pressed: self
                .pressed
                .as_ref()
                .filter(|pressed| pressed.is_under_finger)
                .map(|pressed| pressed.node),
        };
        let place = Transform::from_row(scale, 0.0, 0.0, scale, left, top);
        let mut pieces = Vec::new();
        self.layouts[self.chosen]
            .row
            .add_pieces(place, 1.0, &scene, &mut pieces);
        pieces
    }

    fn can_touch(&self, now: &Now, at: (f32, f32)) -> bool {
        self.hit(now, self.within(at)).is_some()
    }

    fn touch(&mut self, now: &Now, at: (f32, f32), touch: Touch) -> Option<Action> {
        let at = self.within(at);
        match touch {
            Touch::Began => {
                let hit = self.hit(now, at)?;
                self.drag = Drag::begin(&hit, at, &self.inputs);
                self.pressed = hit.does.is_pressed().then_some(Pressed {
                    node: hit.node,
                    does: hit.does,
                    is_under_finger: true,
                });
                self.drag.as_ref()?.while_moving()
            }
            Touch::Moved | Touch::Ended => {
                let under = self.hit(now, at).map(|hit| hit.node);
                if let Some(pressed) = &mut self.pressed {
                    pressed.is_under_finger = under == Some(pressed.node);
                    let pressed = self.pressed.take_if(|_| touch == Touch::Ended)?;
                    return pressed.does.action().filter(|_| pressed.is_under_finger);
                }
                let drag = self.drag.as_mut().filter(|drag| drag.is_held())?;
                drag.move_to(at);
                if touch == Touch::Ended {
                    Some(drag.let_go())
                } else {
                    drag.while_moving()
                }
            }
            Touch::Cancelled => {
                self.drag = None;
                self.pressed = None;
                None
            }
        }
    }

    fn place_of(&self, action: Action) -> Option<[f32; 4]> {
        let Fit { scale, left, top } = self.fit?;
        let place = Transform::from_row(scale, 0.0, 0.0, scale, left, top);
        let found = Node::place_of(&self.layouts[self.chosen].row.nodes, action, place)?;
        Some([found.x(), found.y(), found.width(), found.height()])
    }
}

#[cfg(test)]
mod tests;
