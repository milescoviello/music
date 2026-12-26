use std::collections::HashMap;

use tiny_skia::{Pixmap, Point, Transform};

use crate::clip::{Cover, whole};
use crate::colours::CoverColours;
use crate::face::{Action, Face, Now, Piece, Touch, fit};
use crate::inputs::Inputs;
use crate::lettering::Lettering;

mod drag;
mod drawing;
mod file;
mod node;
mod paint;
mod path;
mod sprite;

use drag::Drag;
use drawing::minutes;
use file::{Layer, SkinFile, TouchDoes};
use node::{Hit, Node};
use sprite::Sprite;

pub const BUILT_IN: [(&str, &str); 3] = [
    ("cassette", include_str!("../skins/cassette.sonicskin")),
    ("turntable", include_str!("../skins/turntable.sonicskin")),
    ("disc", include_str!("../skins/disc.sonicskin")),
];

pub struct Skin {
    file: SkinFile,
    cover: Option<Pixmap>,
    nodes: Vec<Node>,
    inputs: Inputs,
    drag: Option<Drag>,
    drawn_for: Option<DrawnFor>,
    still: HashMap<usize, Option<Sprite>>,
}

#[derive(PartialEq)]
struct DrawnFor {
    canvas: (u32, u32),
    words: [String; 4],
}

struct Scene<'a> {
    scale: f32,
    now: &'a Now,
    inputs: &'a Inputs,
    cover: Option<&'a Pixmap>,
    letters: &'a dyn Lettering,
}

impl Skin {
    pub fn read(text: &str) -> Result<Skin, String> {
        let file: SkinFile = serde_json::from_str(text).map_err(|e| format!("this is not a skin: {e}"))?;
        let is_a_size = |side: f32| side.is_finite() && (1.0..=10_000.0).contains(&side);
        if !file.size.into_iter().all(is_a_size) {
            return Err("a skin needs a size, from 1 to 10,000 each way".into());
        }
        let mut skin = Skin {
            file,
            cover: None,
            nodes: Vec::new(),
            inputs: Inputs::default(),
            drag: None,
            drawn_for: None,
            still: HashMap::new(),
        };
        skin.nodes = skin.nodes_in(&CoverColours::of(None))?;
        Ok(skin)
    }

    pub fn name(&self) -> &str {
        &self.file.name
    }

    pub fn by(&self) -> &str {
        &self.file.by
    }

    fn nodes_in(&self, cover: &CoverColours) -> Result<Vec<Node>, String> {
        let make = |layer: &Layer| Node::make(layer, &self.file, cover);
        self.file.layers.iter().map(make).collect()
    }

    fn hit(&self, now: &Now, at: Point) -> Option<Hit> {
        Node::touched(&self.nodes, at, Transform::identity(), &self.inputs, now)
    }

    fn forget_drawings_of_another(&mut self, now: &Now, canvas: (u32, u32)) {
        let duration = minutes(now.duration);
        let words = [now.title.clone(), now.artist.clone(), now.album.clone(), duration];
        let wanted = DrawnFor { canvas, words };
        if self.drawn_for.as_ref() != Some(&wanted) {
            self.still.clear();
            self.nodes.iter_mut().for_each(Node::forget_drawings);
            self.drawn_for = Some(wanted);
        }
    }
}

impl Face for Skin {
    fn size(&self) -> (f32, f32) {
        (self.file.size[0], self.file.size[1])
    }

    fn set_cover(&mut self, cover: Option<Cover>) {
        if let Ok(nodes) = self.nodes_in(&CoverColours::of(cover.as_ref())) {
            self.nodes = nodes;
        }
        self.cover = cover.as_ref().and_then(whole);
        self.drawn_for = None;
    }

    fn pieces(
        &mut self,
        now: &Now,
        seconds_since_last: f64,
        canvas: (u32, u32),
        letters: &dyn Lettering,
    ) -> Vec<Piece> {
        self.forget_drawings_of_another(now, canvas);
        let drag = self.drag.as_mut();
        if drag.is_some_and(|drag| drag.has_settled(seconds_since_last)) {
            self.drag = None;
        }
        let held = self.drag.as_ref().map(Drag::held).unwrap_or_default();
        self.inputs.follow(now, held, seconds_since_last);
        let (scale, left, top) = fit((self.file.size[0], self.file.size[1]), canvas);
        let scene = Scene {
            scale,
            now,
            inputs: &self.inputs,
            cover: self.cover.as_ref(),
            letters,
        };
        let place = Transform::from_row(scale, 0.0, 0.0, scale, left, top);
        let mut pieces = Vec::new();
        let mut index = 0;
        while index < self.nodes.len() {
            let still = self.nodes[index..].iter().take_while(|node| node.is_still()).count();
            if still == 0 {
                self.nodes[index].add_pieces(place, 1.0, &scene, &mut pieces);
                index += 1;
                continue;
            }
            let nodes = &self.nodes[index..index + still];
            let sprite = self.still.entry(index).or_insert_with(|| {
                let mut layer = Pixmap::new(canvas.0, canvas.1)?;
                for node in nodes {
                    node.paint(&mut layer, place, 1.0, &scene);
                }
                Sprite::cropped(&layer)
            });
            pieces.extend(sprite.as_ref().map(|sprite| sprite.piece(Transform::identity(), 1.0)));
            index += still;
        }
        pieces
    }

    fn can_touch(&self, now: &Now, at: (f32, f32)) -> bool {
        self.hit(now, Point::from(at)).is_some()
    }

    fn touch(&mut self, now: &Now, at: (f32, f32), touch: Touch) -> Option<Action> {
        let at = Point::from(at);
        if touch == Touch::Began {
            let hit = self.hit(now, at)?;
            self.drag = Drag::begin(&hit, at, &self.inputs);
            return match hit.does {
                TouchDoes::PlayPause => Some(Action::PlayPause),
                TouchDoes::Play => Some(Action::Play),
                TouchDoes::Pause => Some(Action::Pause),
                TouchDoes::Next => Some(Action::Next),
                TouchDoes::Previous => Some(Action::Previous),
                TouchDoes::Shuffle => Some(Action::Shuffle),
                TouchDoes::Repeat => Some(Action::Repeat),
                TouchDoes::Seek(_) | TouchDoes::Volume(_) => self.drag.as_ref()?.while_moving(),
            };
        }
        let drag = self.drag.as_mut().filter(|drag| drag.is_held())?;
        drag.move_to(at);
        if touch == Touch::Ended {
            Some(drag.let_go())
        } else {
            drag.while_moving()
        }
    }
}

#[cfg(test)]
mod tests;
