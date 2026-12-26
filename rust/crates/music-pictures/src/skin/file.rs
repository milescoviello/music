use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinFile {
    pub name: String,
    #[serde(default)]
    pub by: String,
    pub size: [f32; 2],
    #[serde(default)]
    pub colours: BTreeMap<String, String>,
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Layer {
    pub rect: Option<[f32; 4]>,
    pub radius: f32,
    pub circle: Option<[f32; 3]>,
    pub path: Option<String>,
    pub cover: Option<[f32; 4]>,
    pub round: bool,
    pub text: Option<Text>,
    pub bars: Option<Bars>,
    pub layers: Vec<Layer>,

    pub fill: Option<Fill>,
    pub stroke: Option<Fill>,
    pub line: Option<f32>,
    pub opacity: Option<Amount>,

    pub turn: Option<Drive>,
    pub shift: Option<Shift>,
    pub grow: Option<Drive>,
    pub stretch: Option<Drive>,
    pub when: Option<When>,
    pub touch: Option<TouchDoes>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub show: Words,
    pub at: [f32; 2],
    pub width: f32,
    pub size: f32,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub align: Align,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Words {
    Title,
    Artist,
    Album,
    Elapsed,
    Left,
    Duration,
    Always(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Centre,
    Right,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bars {
    pub area: [f32; 4],
    pub count: usize,
    #[serde(default = "Bars::default_gap")]
    pub gap: f32,
    #[serde(default)]
    pub steps: usize,
}

impl Bars {
    fn default_gap() -> f32 {
        2.0
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Fill {
    Colour(String),
    Linear {
        from: [f32; 2],
        to: [f32; 2],
        stops: Vec<(f32, String)>,
    },
    Radial {
        centre: [f32; 2],
        radius: f32,
        stops: Vec<(f32, String)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Level,
    Position,
    Elapsed,
    Turned,
    Playing,
    Volume,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Amount {
    Always(f32),
    By(Drive),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub by: Input,
    #[serde(default)]
    pub about: [f32; 2],
    #[serde(default)]
    pub each: Option<f32>,
    #[serde(default = "Drive::whole")]
    pub from: [f32; 2],
    #[serde(default = "Drive::whole")]
    pub to: [f32; 2],
}

impl Drive {
    fn whole() -> [f32; 2] {
        [0.0, 1.0]
    }

    pub fn of(&self, input: f64) -> f32 {
        if let Some(each) = self.each {
            return (input * each as f64 % 360_000.0) as f32;
        }
        let [low, high] = self.from;
        let along = ((input as f32 - low) / (high - low)).clamp(0.0, 1.0);
        self.to[0] + (self.to[1] - self.to[0]) * along
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shift {
    pub by: Input,
    pub to: [[f32; 2]; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchDoes {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Seek(Along),
    Volume(Along),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Along {
    Turn,
    Shift,
    Across,
}
