use std::ops::Range;

use tiny_skia::{Pixmap, Rect, Transform};

use super::Scene;
use super::needs::Needs;
use super::node::Node;
use super::shape::around;
use super::sprite::Sprite;
use crate::face::Piece;

pub struct Row {
    pub nodes: Vec<Node>,
    runs: Vec<Run>,
    pub needs: Needs,
    pub is_still: bool,
}

struct Run {
    nodes: Range<usize>,
    is_still: bool,
    needs: Needs,
    sprite: Option<Option<Sprite>>,
}

impl Row {
    pub fn new(nodes: Vec<Node>) -> Row {
        let mut runs: Vec<Run> = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            let (is_still, needs) = (node.is_still(), node.needs());
            let shows_song = |needs: Needs| needs != Needs::NOTHING;
            match runs.last_mut() {
                Some(run) if is_still && run.is_still && shows_song(run.needs) == shows_song(needs) => {
                    run.nodes.end = index + 1;
                    run.needs |= needs;
                }
                _ => runs.push(Run {
                    nodes: index..index + 1,
                    is_still,
                    needs,
                    sprite: None,
                }),
            }
        }
        Row {
            needs: runs.iter().fold(Needs::NOTHING, |all, run| all | run.needs),
            is_still: runs.iter().all(|run| run.is_still),
            nodes,
            runs,
        }
    }

    pub fn forget(&mut self, changed: Needs) {
        for run in self.runs.iter_mut().filter(|run| run.needs.meets(changed)) {
            run.sprite = None;
            self.nodes[run.nodes.clone()]
                .iter_mut()
                .for_each(|node| node.forget(changed));
        }
    }

    pub fn forget_all(&mut self) {
        self.runs.iter_mut().for_each(|run| run.sprite = None);
        self.nodes.iter_mut().for_each(Node::forget_all);
    }

    pub fn keep_drawings_of(&mut self, old: Row) {
        for (run, old) in self.runs.iter_mut().zip(old.runs) {
            if !run.needs.meets(Needs::COVER) {
                run.sprite = old.sprite;
            }
        }
        for (node, old) in self.nodes.iter_mut().zip(old.nodes) {
            node.keep_drawings_of(old);
        }
    }

    pub fn add_pieces(&mut self, place: Transform, opacity: f32, scene: &Scene, pieces: &mut Vec<Piece>) {
        for run in &mut self.runs {
            let nodes = &mut self.nodes[run.nodes.clone()];
            if !run.is_still {
                nodes
                    .iter_mut()
                    .for_each(|node| node.add_pieces(place, opacity, scene, pieces));
                continue;
            }
            let sprite = run.sprite.get_or_insert_with(|| together(nodes, scene));
            pieces.extend(sprite.as_ref().map(|sprite| sprite.piece(place, scene.scale, opacity)));
        }
    }

    pub fn paint(&self, canvas: &mut Pixmap, place: Transform, opacity: f32, scene: &Scene) {
        for node in &self.nodes {
            node.paint(canvas, place, opacity, scene);
        }
    }

    pub fn bounds(&self) -> Option<Rect> {
        around(&self.nodes, Node::placed_bounds)
    }
}

fn together(nodes: &[Node], scene: &Scene) -> Option<Sprite> {
    let reach = around(nodes, Node::placed_reach)?;
    Sprite::draw(reach, scene.scale, |canvas, place| {
        for node in nodes {
            node.paint(canvas, place, 1.0, scene);
        }
    })
}
