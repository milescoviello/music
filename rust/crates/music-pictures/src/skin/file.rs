use std::collections::BTreeMap;

use serde::Deserialize;

use crate::face::Action;
use crate::fonts::FontName;
use crate::inputs::Input;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinFile {
    pub name: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub colours: BTreeMap<String, String>,
    #[serde(default)]
    pub behind: Option<Behind>,
    #[serde(default)]
    pub parts: BTreeMap<String, Vec<Layer>>,
    #[serde(default)]
    pub layouts: Vec<Layout>,
    #[serde(default)]
    size: Option<[f32; 2]>,
    #[serde(default)]
    layers: Vec<Layer>,
}

impl SkinFile {
    pub fn read(text: &str) -> Result<SkinFile, String> {
        let mut file: SkinFile = serde_json::from_str(text).map_err(|e| format!("this is not a skin: {e}"))?;
        if let Some(size) = file.size {
            let layers = std::mem::take(&mut file.layers);
            file.layouts.push(Layout { size, layers });
        }
        Ok(file)
    }
}

/// Fills the screen whatever its shape, so its gradients go by parts of it, from 0 to 1.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Behind {
    pub fills: Vec<Fill>,
    #[serde(default)]
    pub grain: Vec<Grain>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub size: [f32; 2],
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
    pub spun: f32,
    pub even_odd: bool,
    pub text: Option<Text>,
    pub bars: Option<Bars>,
    pub wave: Option<Wave>,
    pub rings: Option<Rings>,
    pub layers: Vec<Layer>,
    #[serde(rename = "use")]
    pub part: Option<String>,
    pub at: [f32; 2],
    pub scale: Option<f32>,

    pub fill: Option<Fill>,
    pub stroke: Option<Fill>,
    pub line: Option<f32>,
    pub opacity: Option<Amount>,
    pub shadow: Option<Shadow>,
    pub inner: Option<Shadow>,
    pub blur: f32,
    pub grain: Option<Grain>,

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
    #[serde(default)]
    pub font: FontName,
    #[serde(default)]
    pub spacing: f32,
    #[serde(default)]
    pub capitals: bool,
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
    Format,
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
#[serde(untagged, deny_unknown_fields)]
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
    Sweep {
        centre: [f32; 2],
        #[serde(default)]
        start: f32,
        sweep: Vec<(f32, String)>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    #[serde(default)]
    pub by: [f32; 2],
    pub blur: f32,
    pub fill: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grain {
    pub amount: f32,
    #[serde(default)]
    pub along: f32,
    #[serde(default)]
    pub thick: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rings {
    pub centre: [f32; 2],
    pub from: f32,
    pub to: f32,
    pub every: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wave {
    pub area: [f32; 4],
    pub count: usize,
    #[serde(default = "Bars::default_gap")]
    pub gap: f32,
    pub played: Fill,
    #[serde(default)]
    pub centred: bool,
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
    Shuffled,
    Unshuffled,
    Repeating,
    Unrepeating,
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
    Menu,
    Queue,
    Lyrics,
    Output,
    Close,
    Seek(Along),
    Volume(Along),
}

impl TouchDoes {
    pub fn is_pressed(self) -> bool {
        self.action().is_some()
    }

    pub fn action(self) -> Option<Action> {
        Some(match self {
            TouchDoes::PlayPause => Action::PlayPause,
            TouchDoes::Play => Action::Play,
            TouchDoes::Pause => Action::Pause,
            TouchDoes::Next => Action::Next,
            TouchDoes::Previous => Action::Previous,
            TouchDoes::Shuffle => Action::Shuffle,
            TouchDoes::Repeat => Action::Repeat,
            TouchDoes::Menu => Action::Menu,
            TouchDoes::Queue => Action::Queue,
            TouchDoes::Lyrics => Action::Lyrics,
            TouchDoes::Output => Action::Output,
            TouchDoes::Close => Action::Leave,
            TouchDoes::Seek(_) | TouchDoes::Volume(_) => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Along {
    Turn,
    Shift,
    Across,
}
