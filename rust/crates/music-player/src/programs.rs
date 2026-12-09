//! One of Plexamp's visualisers: its name, its shader, and its config as Plexamp ships
//! it. (Swift: `VisualizerProgram`.)
//!
//! The config is what the visualiser asks of the audio (`data`), how many pixels across
//! it is drawn at (`pixels`), and whether it stays up while paused
//! (`displayWhenIdle`). One that does not flips back to the artwork when the music
//! stops, as in Plexamp. Drawing stays in each UI; the table is the data both read.

use crate::viz::VisualizerData;

/// One visualiser program.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub name: &'static str,
    /// The shader's entry point: a function in the app's Metal library on the phone, the
    /// key of its GLSL in `VisualizerShaders` on Linux.
    pub function: &'static str,
    pub data: VisualizerData,
    pub pixels: u32,
    pub display_when_idle: bool,
}

const fn data(frequency: bool, frequency_history: bool, peaks: bool, alpha: f32) -> VisualizerData {
    VisualizerData {
        frequency_history,
        frequency,
        peaks,
        alpha,
    }
}

/// All of Plexamp's but Tahitian Pearls, which Plexamp itself only has on the web. In
/// name order, which is the order Plexamp lists and cycles them in.
pub const ALL: &[Program] = &[
    Program {
        name: "Amnesiac",
        function: "viz_amnesiac",
        data: data(true, false, false, 0.3),
        pixels: 375,
        display_when_idle: true,
    },
    Program {
        name: "Amoeba",
        function: "viz_amoeba",
        data: data(true, false, false, 0.3),
        pixels: 375,
        display_when_idle: true,
    },
    Program {
        name: "Aurora",
        function: "viz_aurora",
        data: data(true, false, true, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Disco Ball",
        function: "viz_disco_ball",
        data: data(true, false, false, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Freaqy",
        function: "viz_freaqy",
        data: data(true, false, false, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Galaxy",
        function: "viz_galaxy",
        data: data(true, false, false, 0.25),
        pixels: 375,
        display_when_idle: false,
    },
    Program {
        name: "Hyper Paint",
        function: "viz_hyper_paint",
        data: data(true, false, false, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Neutrona",
        function: "viz_neutrona",
        data: data(true, false, false, 0.3),
        pixels: 375,
        display_when_idle: false,
    },
    Program {
        name: "Paint Mixer",
        function: "viz_paint_mixer",
        data: data(true, false, true, 0.3),
        pixels: 375,
        display_when_idle: true,
    },
    Program {
        name: "Pulsar Joy",
        function: "viz_pulsar_joy",
        data: data(false, true, false, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Retrospect",
        function: "viz_retrospect",
        data: data(true, false, false, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Rothko",
        function: "viz_rothko",
        data: data(true, false, false, 0.3),
        pixels: 375,
        display_when_idle: true,
    },
    Program {
        name: "Scratch",
        function: "viz_scratch",
        data: data(true, false, false, 0.2),
        pixels: 375,
        display_when_idle: false,
    },
    Program {
        name: "Shuriken",
        function: "viz_shuriken",
        data: data(true, false, false, 0.2),
        pixels: 375,
        display_when_idle: true,
    },
    Program {
        name: "Snowflake",
        function: "viz_snowflake",
        data: data(true, false, false, 0.5),
        pixels: 400,
        display_when_idle: true,
    },
    Program {
        name: "Soundprint",
        function: "viz_soundprint",
        data: data(false, false, false, 0.3),
        pixels: 512,
        display_when_idle: true,
    },
    Program {
        name: "Spectrum",
        function: "viz_spectrum",
        data: data(true, false, true, 0.3),
        pixels: 512,
        display_when_idle: false,
    },
    Program {
        name: "Strings",
        function: "viz_strings",
        data: data(true, false, false, 0.3),
        pixels: 375,
        display_when_idle: true,
    },
    Program {
        name: "Trails",
        function: "viz_trails",
        data: data(false, true, false, 0.3),
        pixels: 375,
        display_when_idle: false,
    },
    Program {
        name: "Vertigo",
        function: "viz_vertigo",
        data: data(true, false, false, 0.3),
        pixels: 512,
        display_when_idle: true,
    },
    Program {
        name: "Waffles",
        function: "viz_waffles",
        data: data(true, true, false, 0.3),
        pixels: 375,
        display_when_idle: true,
    },
];

/// For a fresh install, for anyone who has not chosen, and for a remembered name this
/// build does not have. Plexamp's own fallback is Spectrum; Retrospect is the choice
/// made for this app.
pub const DEFAULT_NAME: &str = "Retrospect";

/// Where the choice is remembered. Plexamp's own key is `ui:visualizerprogram`.
pub const STORAGE_KEY: &str = "visualizer.program";

/// Plexamp's Higher Quality Visualizers: the screen's full resolution rather than each
/// program's own `pixels` across. Off by default, as there.
pub const HIGH_QUALITY_KEY: &str = "visualizer.highQuality";

pub fn named(name: &str) -> &'static Program {
    ALL.iter()
        .find(|p| p.name == name)
        .or_else(|| ALL.iter().find(|p| p.name == DEFAULT_NAME))
        .unwrap_or(&ALL[0])
}

/// Swiping left: the next in the list, wrapping round.
pub fn next(program: &Program) -> &'static Program {
    let index = ALL.iter().position(|p| p.name == program.name).unwrap_or(0);
    &ALL[(index + 1) % ALL.len()]
}

/// Swiping right.
pub fn previous(program: &Program) -> &'static Program {
    let index = ALL.iter().position(|p| p.name == program.name).unwrap_or(0);
    &ALL[(index + ALL.len() - 1) % ALL.len()]
}
