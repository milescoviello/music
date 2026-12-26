use tiny_skia::{Point, Transform};

use super::file::{Drive, TouchDoes};
use super::node::Hit;
use crate::face::Action;
use crate::inputs::{Held, Input, Inputs};

/// The player takes a moment to be where it was told to go, and the face would jump back until then.
const SETTLES_IN: f64 = 0.7;

pub enum Track {
    Turn(Drive),
    Shift([[f32; 2]; 2]),
    Across { left: f32, width: f32 },
}

pub struct Drag {
    is_volume: bool,
    track: Track,
    to_layer: Transform,
    began_at: Point,
    began_value: f32,
    value: f32,
    let_go: Option<f64>,
}

impl Drag {
    pub fn begin(hit: &Hit, at: Point, inputs: &Inputs) -> Option<Drag> {
        let track = match hit.track.as_ref()? {
            Track::Turn(drive) => Track::Turn(*drive),
            Track::Shift(to) => Track::Shift(*to),
            Track::Across { left, width } => Track::Across {
                left: *left,
                width: *width,
            },
        };
        let is_volume = matches!(hit.does, TouchDoes::Volume(_));
        let input = if is_volume { Input::Volume } else { Input::Position };
        let value = inputs.value(input) as f32;
        let mut drag = Drag {
            is_volume,
            track,
            to_layer: hit.to_layer,
            began_at: at,
            began_value: value,
            value,
            let_go: None,
        };
        if matches!(drag.track, Track::Across { .. }) {
            drag.move_to(at);
        }
        Some(drag)
    }

    pub fn is_held(&self) -> bool {
        self.let_go.is_none()
    }

    pub fn has_settled(&mut self, seconds: f64) -> bool {
        self.let_go.as_mut().is_some_and(|left| {
            *left -= seconds;
            *left <= 0.0
        })
    }

    pub fn held(&self) -> Held {
        let value = Some(self.value as f64);
        Held {
            position: value.filter(|_| !self.is_volume),
            volume: value.filter(|_| self.is_volume),
        }
    }

    pub fn while_moving(&self) -> Option<Action> {
        self.held().volume.map(Action::Volume)
    }

    pub fn let_go(&mut self) -> Action {
        self.let_go = Some(SETTLES_IN);
        let value = self.value as f64;
        if self.is_volume {
            Action::Volume(value)
        } else {
            Action::Seek(value)
        }
    }

    pub fn move_to(&mut self, at: Point) {
        let within = |mut point: Point| {
            self.to_layer.map_point(&mut point);
            point
        };
        let (began, here) = (within(self.began_at), within(at));
        let value = match &self.track {
            Track::Turn(drive) => {
                let angle = |point: Point| (point.y - drive.about[1]).atan2(point.x - drive.about[0]).to_degrees();
                let mut turned = angle(here) - angle(began);
                turned -= (turned / 360.0).round() * 360.0;
                let along = turned / (drive.to[1] - drive.to[0]);
                self.began_value + along * (drive.from[1] - drive.from[0])
            }
            Track::Shift([from, to]) => {
                let whole = (to[0] - from[0], to[1] - from[1]);
                let moved = (here.x - began.x, here.y - began.y);
                let along = moved.0 * whole.0 + moved.1 * whole.1;
                self.began_value + along / (whole.0 * whole.0 + whole.1 * whole.1)
            }
            Track::Across { left, width } => (here.x - left) / width,
        };
        if value.is_finite() {
            self.value = value.clamp(0.0, 1.0);
        }
    }
}
