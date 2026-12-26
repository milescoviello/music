use super::bitmap::{Area, Bitmap, area};
use crate::face::Now;
use crate::inputs::Inputs;

pub const PLACE: Area = area(24, 43, 76, 16);
const BARS: usize = 19;
const TALL: i32 = 16;
const PEAKS_WAIT: f64 = 0.4;
const PEAKS_FALL_A_SECOND: f32 = 0.9;
const SCOPE_SAMPLES: usize = 576;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Spectrum,
    Oscilloscope,
    Off,
}

impl Look {
    pub fn next(self) -> Look {
        match self {
            Look::Spectrum => Look::Oscilloscope,
            Look::Oscilloscope => Look::Off,
            Look::Off => Look::Spectrum,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Peak {
    height: f32,
    waited: f64,
}

#[derive(Default)]
pub struct Visualiser {
    pub look: Look,
    bars: Vec<f32>,
    peaks: [Peak; BARS],
    line: Vec<f32>,
}

impl Visualiser {
    pub fn follow(&mut self, now: &Now, inputs: &Inputs, seconds: f64) {
        self.bars = inputs.bars(BARS);
        for (peak, bar) in self.peaks.iter_mut().zip(&self.bars) {
            peak.waited += seconds;
            if *bar >= peak.height {
                *peak = Peak {
                    height: *bar,
                    waited: 0.0,
                };
            } else if peak.waited > PEAKS_WAIT {
                peak.height = (peak.height - PEAKS_FALL_A_SECOND * seconds as f32).max(*bar);
            }
        }
        let newest = &now.samples[now.samples.len().saturating_sub(SCOPE_SAMPLES)..];
        let is_silent = !now.is_playing || newest.len() < SCOPE_SAMPLES;
        let at = |column: usize| {
            if is_silent {
                0.0
            } else {
                newest[column * SCOPE_SAMPLES / PLACE.width as usize]
            }
        };
        self.line = (0..PLACE.width as usize).map(at).collect();
    }

    pub fn draw(&self, canvas: &mut Bitmap, colours: &[[u8; 4]]) {
        if self.look == Look::Off {
            return;
        }
        let colour = |index: usize| colours.get(index).copied().unwrap_or([0, 0, 0, 255]);
        for y in 0..TALL {
            for x in 0..PLACE.width {
                let is_dot = x % 2 == 0 && y % 2 == 1;
                canvas.set(PLACE.x + x, PLACE.y + y, colour(usize::from(is_dot)));
            }
        }
        if self.look == Look::Spectrum {
            self.draw_bars(canvas, colour);
        } else {
            self.draw_line(canvas, colour);
        }
    }

    fn draw_bars(&self, canvas: &mut Bitmap, colour: impl Fn(usize) -> [u8; 4]) {
        for (index, (bar, peak)) in self.bars.iter().zip(&self.peaks).enumerate() {
            let x = PLACE.x + index as i32 * 4;
            let tall = (bar * TALL as f32).round() as i32;
            for row in TALL - tall..TALL {
                canvas.fill(area(x, PLACE.y + row, 3, 1), colour(2 + row as usize));
            }
            let peak = (peak.height * TALL as f32).round() as i32;
            if peak > 0 {
                canvas.fill(area(x, PLACE.y + TALL - peak, 3, 1), colour(23));
            }
        }
    }

    fn draw_line(&self, canvas: &mut Bitmap, colour: impl Fn(usize) -> [u8; 4]) {
        let row = |sample: f32| ((0.5 - sample * 0.5) * (TALL - 1) as f32).round().clamp(0.0, 15.0) as i32;
        let mut last = self.line.first().copied().map_or(TALL / 2, row);
        for (x, sample) in self.line.iter().enumerate() {
            let here = row(*sample);
            for y in here.min(last)..=here.max(last) {
                let from_the_middle = (y - TALL / 2).unsigned_abs() as usize / 2;
                canvas.set(PLACE.x + x as i32, PLACE.y + y, colour(18 + from_the_middle.min(4)));
            }
            last = here;
        }
    }
}
