//! The 32 colours the visualisers draw with, taken from the cover.
//!
//! Each corner of the cover, two fifths of it on a side, gives the five colours it has most
//! of, leaving out near black, near white and colours too like one already found. From each
//! corner's five one is chosen: a colourful one before a grey one, and one whose hue is well
//! away from the previous corner's. The four are set to a low lightness, so they glow on a
//! dark screen rather than glare, and spread over 32 steps, the last corner first.
//!
//! The phone works the same numbers in the same order (`App/Core/VisualizerPalette.swift`),
//! so a cover gets the same colours on both, to the bit. That is why single and double
//! precision are mixed where they are below.

use std::ops::Range;

/// A colour, 0 to 255 per channel, unrounded until the last step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

impl Rgb {
    pub fn new(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }

    pub fn rounded(&self) -> Self {
        Self::new(self.r.round(), self.g.round(), self.b.round())
    }
}

/// Hue in degrees, saturation and lightness in percent, unrounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsl {
    pub h: f64,
    pub s: f64,
    pub l: f64,
}

impl Hsl {
    pub fn from_rgb(colour: Rgb) -> Self {
        let (r, g, b) = (colour.r / 255.0, colour.g / 255.0, colour.b / 255.0);
        let high = r.max(g).max(b);
        let low = r.min(g).min(b);
        let lightness = (low + high) / 2.0;
        if high == low {
            return Self {
                h: 0.0,
                s: 0.0,
                l: lightness * 100.0,
            };
        }
        let spread = high - low;
        let sector = if r == high {
            (g - b) / spread
        } else if g == high {
            2.0 + (b - r) / spread
        } else {
            4.0 + (r - g) / spread
        };
        let mut h = (sector * 60.0).min(360.0);
        if h < 0.0 {
            h += 360.0;
        }
        let s = if lightness <= 0.5 {
            spread / (high + low)
        } else {
            spread / (2.0 - high - low)
        };
        Self {
            h,
            s: s * 100.0,
            l: lightness * 100.0,
        }
    }

    pub fn to_rgb(&self) -> Rgb {
        let (h, s, l) = (self.h / 360.0, self.s / 100.0, self.l / 100.0);
        if s == 0.0 {
            return Rgb::new(l * 255.0, l * 255.0, l * 255.0);
        }
        let high = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let low = 2.0 * l - high;
        let channel = |mut at: f64| {
            if at < 0.0 {
                at += 1.0;
            }
            if at > 1.0 {
                at -= 1.0;
            }
            let level = if 6.0 * at < 1.0 {
                low + (high - low) * 6.0 * at
            } else if 2.0 * at < 1.0 {
                high
            } else if 3.0 * at < 2.0 {
                low + (high - low) * (2.0 / 3.0 - at) * 6.0
            } else {
                low
            };
            level * 255.0
        };
        Rgb::new(channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0))
    }

    fn with_lightness(&self, l: f64) -> Self {
        Self {
            l: l.clamp(0.0, 100.0),
            ..*self
        }
    }
}

pub const SIZE: usize = 32;

/// The visualiser's colours from a corner list (`corner_colours`): one chosen per corner,
/// last corner first, spread over `SIZE`.
pub fn gradient(corner_colours: &[Rgb]) -> Vec<Rgb> {
    let mut four = choose_four(corner_colours);
    four.reverse();
    spread(&four)
}

// MARK: - Choosing one colour per corner

const PER_CORNER: usize = 5;
const CORNERS: usize = 4;

/// What a missing corner colour counts as.
const PAD: Rgb = Rgb {
    r: 221.0,
    g: 221.0,
    b: 221.0,
};

/// One of five for each corner of `colours`, five per corner in corner order (missing ones
/// count as light grey), each at 30 % lightness if it is strongly saturated and 33 % if
/// not, whole numbers per channel.
pub fn choose_four(colours: &[Rgb]) -> Vec<Rgb> {
    let rated: Vec<Rated> = colours
        .iter()
        .copied()
        .chain(std::iter::repeat(PAD))
        .take(PER_CORNER * CORNERS)
        .map(Rated::new)
        .collect();
    let mut previous: Option<Rated> = None;
    let mut four: Vec<Hsl> = rated
        .chunks(PER_CORNER)
        .map(|corner| {
            let chosen = choose(corner, previous.as_ref());
            previous = Some(chosen);
            let hsl = Hsl::from_rgb(chosen.colour);
            hsl.with_lightness(if hsl.s > 80.0 { 30.0 } else { 33.0 })
        })
        .collect();
    for (first, second) in [(0, 1), (2, 3)] {
        if difference(four[first].to_rgb(), four[second].to_rgb()) < 15.0 {
            push_apart(&mut four, first, second);
        }
    }
    four.iter().map(|hsl| hsl.to_rgb().rounded()).collect()
}

/// A colour with what choosing goes by: its brightest channel and how far its dimmest falls
/// short of that (HSV's value and saturation), both in percent, and its hue.
#[derive(Debug, Clone, Copy)]
struct Rated {
    colour: Rgb,
    brightness: f64,
    colourfulness: f64,
    hue: f64,
}

impl Rated {
    fn new(colour: Rgb) -> Self {
        let high = colour.r.max(colour.g).max(colour.b) / 255.0;
        let low = colour.r.min(colour.g).min(colour.b) / 255.0;
        Self {
            colour,
            brightness: high * 100.0,
            colourfulness: if high > 0.0 { (high - low) / high * 100.0 } else { 0.0 },
            hue: Hsl::from_rgb(colour).h,
        }
    }

    fn hue_from(&self, other: &Rated) -> f64 {
        let apart = (other.hue - self.hue).abs();
        apart.min(360.0 - apart)
    }
}

/// Which of a corner's five a round looks at.
#[derive(Clone, Copy)]
enum Among {
    All,
    FirstTwo,
    Second,
    AllButFirst,
}

/// One round of choosing: the colours it looks at and the colourfulness and brightness
/// they need, inclusive, in percent.
struct Round {
    among: Among,
    colourfulness: (f64, f64),
    brightness: (f64, f64),
}

impl Round {
    fn candidates<'a>(&self, corner: &'a [Rated]) -> &'a [Rated] {
        match self.among {
            Among::All => corner,
            Among::FirstTwo => &corner[..2],
            Among::Second => &corner[1..2],
            Among::AllButFirst => &corner[1..],
        }
    }

    fn passes(&self, colour: &Rated) -> bool {
        let within = |value: f64, (low, high): (f64, f64)| (low..=high).contains(&value);
        within(colour.colourfulness, self.colourfulness) && within(colour.brightness, self.brightness)
    }
}

/// Colourful first, then the corner's first two if mildly coloured, then muted but light,
/// then colourful again among all but the first, and at last anything not extreme.
const ROUNDS: [Round; 6] = [
    Round {
        among: Among::All,
        colourfulness: (15.0, 100.0),
        brightness: (20.0, 99.0),
    },
    Round {
        among: Among::FirstTwo,
        colourfulness: (2.0, 40.0),
        brightness: (30.0, 95.0),
    },
    Round {
        among: Among::Second,
        colourfulness: (2.0, 40.0),
        brightness: (60.0, 95.0),
    },
    Round {
        among: Among::AllButFirst,
        colourfulness: (30.0, 100.0),
        brightness: (25.0, 100.0),
    },
    Round {
        among: Among::AllButFirst,
        colourfulness: (15.0, 100.0),
        brightness: (25.0, 100.0),
    },
    Round {
        among: Among::All,
        colourfulness: (5.0, 90.0),
        brightness: (5.0, 90.0),
    },
];

/// The first round that any colour passes decides: of those that pass, the first more
/// than 20° of hue from the previous corner's choice, or failing that the furthest. With no
/// previous choice, the first that passes. No round passed: the corner's first colour.
fn choose(corner: &[Rated], previous: Option<&Rated>) -> Rated {
    for round in &ROUNDS {
        let passing: Vec<Rated> = round
            .candidates(corner)
            .iter()
            .copied()
            .filter(|c| round.passes(c))
            .collect();
        match (passing.first(), previous) {
            (None, _) => continue,
            (Some(first), None) => return *first,
            (Some(_), Some(previous)) => return furthest_in_hue(&passing, previous),
        }
    }
    corner[0]
}

fn furthest_in_hue(passing: &[Rated], previous: &Rated) -> Rated {
    let mut furthest = passing[0];
    let mut most = -1.0;
    for candidate in passing {
        let apart = candidate.hue_from(previous);
        if apart > 20.0 {
            return *candidate;
        }
        if apart > most {
            most = apart;
            furthest = *candidate;
        }
    }
    furthest
}

/// The mean difference of the channels, in percent.
fn difference(a: Rgb, b: Rgb) -> f64 {
    ((a.r - b.r).abs() / 255.0 + (a.g - b.g).abs() / 255.0 + (a.b - b.b).abs() / 255.0) / 3.0 * 100.0
}

/// Ten points of lightness more for the lighter of the two and ten less for the other (the
/// first counts as the darker when they are level).
fn push_apart(colours: &mut [Hsl], first: usize, second: usize) {
    let (lighter, darker) = if colours[first].l > colours[second].l {
        (first, second)
    } else {
        (second, first)
    };
    colours[lighter] = colours[lighter].with_lightness(colours[lighter].l + 10.0);
    colours[darker] = colours[darker].with_lightness(colours[darker].l - 10.0);
}

/// `stops` evenly over `SIZE` colours, both ends exact: each channel worked in single
/// precision between its two nearest stops, then cut to a whole number.
fn spread(stops: &[Rgb]) -> Vec<Rgb> {
    let channel = |of: fn(&Rgb) -> f64| -> Vec<f64> {
        let at: Vec<f32> = stops.iter().map(|stop| (of(stop) / 255.0) as f32).collect();
        let last = SIZE - 1;
        let step = (at.len() - 1) as f32 / last as f32;
        (0..SIZE)
            .map(|index| {
                let level = if index == 0 {
                    at[0]
                } else if index == last {
                    at[at.len() - 1]
                } else {
                    let position = index as f32 * step;
                    let (below, above) = (position.floor(), position.ceil());
                    (position - below) * (at[above as usize] - at[below as usize]) + at[below as usize]
                };
                (level as f64 * 255.0) as i64 as f64
            })
            .collect()
    };
    let (reds, greens, blues) = (channel(|c| c.r), channel(|c| c.g), channel(|c| c.b));
    (0..SIZE)
        .map(|index| Rgb::new(reds[index], greens[index], blues[index]))
        .collect()
}

// MARK: - The corners' colours

/// Cells per channel of the colour histogram.
const STEPS: usize = 30;

/// Five colours from each corner of the cover, clockwise from the top left: the corner's
/// commonest colours that are not near black or white, none too like one before it,
/// repeating its first if it has fewer than five. A corner with none but near black or
/// white gives its commonest colours as they are. `pixels` is 8-bit RGBA, rows top first;
/// empty if there are fewer than `width` × `height` of them.
pub fn corner_colours(pixels: &[u8], width: usize, height: usize) -> Vec<Rgb> {
    if width == 0 || height == 0 || pixels.len() < width * height * 4 {
        return Vec::new();
    }
    let mut colours = Vec::new();
    for corner in corners(width, height) {
        let histogram = Histogram::of(pixels, width, &corner);
        let mut found = histogram.commonest(true);
        if found.is_empty() {
            found = histogram.commonest(false);
        }
        if let Some(&first) = found.first() {
            colours.extend((0..PER_CORNER).map(|index| found.get(index).copied().unwrap_or(first)));
        }
    }
    colours
}

struct Corner {
    x: Range<usize>,
    y: Range<usize>,
}

fn corners(width: usize, height: usize) -> [Corner; 4] {
    let (w, h) = (width as f32, height as f32);
    let (left, top) = ((w * 0.4) as usize, (h * 0.4) as usize);
    let (right, bottom) = ((w - 0.4 * w) as usize, (h - 0.4 * h) as usize);
    [
        Corner { x: 0..left, y: 0..top },
        Corner {
            x: right..width,
            y: 0..top,
        },
        Corner {
            x: right..width,
            y: bottom..height,
        },
        Corner {
            x: 0..left,
            y: bottom..height,
        },
    ]
}

/// A cluster of a corner's pixels: how many, and their mean colour, 0 to 1 per channel.
#[derive(Clone, Copy)]
struct Peak {
    count: usize,
    colour: [f64; 3],
}

impl Peak {
    fn distance(&self, to: [f64; 3]) -> f64 {
        let [dr, dg, db] = [self.colour[0] - to[0], self.colour[1] - to[1], self.colour[2] - to[2]];
        (dr * dr + dg * dg + db * db).sqrt()
    }
}

/// A corner's pixels counted into `STEPS`³ cells of colour, with each cell's channel sums.
struct Histogram {
    counts: Vec<usize>,
    sums: Vec<[f64; 3]>,
}

fn cell(r: usize, g: usize, b: usize) -> usize {
    r + g * STEPS + b * STEPS * STEPS
}

impl Histogram {
    fn of(pixels: &[u8], width: usize, corner: &Corner) -> Self {
        let mut histogram = Self {
            counts: vec![0; STEPS * STEPS * STEPS],
            sums: vec![[0.0; 3]; STEPS * STEPS * STEPS],
        };
        let scale = (STEPS - 1) as f64;
        for y in corner.y.clone() {
            for x in corner.x.clone() {
                let at = (y * width + x) * 4;
                let [r, g, b] = [pixels[at], pixels[at + 1], pixels[at + 2]].map(|v| v as f64 / 255.0);
                let index = cell((r * scale) as usize, (g * scale) as usize, (b * scale) as usize);
                histogram.counts[index] += 1;
                let sum = &mut histogram.sums[index];
                sum[0] += r;
                sum[1] += g;
                sum[2] += b;
            }
        }
        histogram
    }

    /// Up to five of the corner's commonest colours, as whole bytes. `filtered` leaves out
    /// near black and near white and thins out colours too alike.
    fn commonest(&self, filtered: bool) -> Vec<Rgb> {
        let mut peaks = self.peaks();
        if filtered {
            peaks.retain(|peak| peak.distance([0.0; 3]) >= 0.25 && peak.distance([1.0; 3]) >= 0.25);
            peaks = thinned(peaks);
        }
        peaks.truncate(PER_CORNER);
        // Through single precision, as the colours were kept: 200/255 times 255 truncates
        // to 199 in double precision and to 200 through single.
        let byte = |value: f64| ((value as f32) as f64 * 255.0) as i64 as f64;
        peaks
            .iter()
            .map(|peak| Rgb::new(byte(peak.colour[0]), byte(peak.colour[1]), byte(peak.colour[2])))
            .collect()
    }

    /// The cells no neighbour outnumbers, commonest first; equal counts in the order red,
    /// then green, then blue, each from dark to light.
    fn peaks(&self) -> Vec<Peak> {
        let mut peaks = Vec::new();
        for r in 0..STEPS {
            for g in 0..STEPS {
                for b in 0..STEPS {
                    let index = cell(r, g, b);
                    let count = self.counts[index];
                    if count == 0 || self.outnumbered(r, g, b, count) {
                        continue;
                    }
                    let total = count as f64;
                    let [sr, sg, sb] = self.sums[index];
                    peaks.push(Peak {
                        count,
                        colour: [sr / total, sg / total, sb / total],
                    });
                }
            }
        }
        peaks.sort_by_key(|peak| std::cmp::Reverse(peak.count));
        peaks
    }

    fn outnumbered(&self, r: usize, g: usize, b: usize, count: usize) -> bool {
        let near = |at: usize| at.saturating_sub(1)..=(at + 1).min(STEPS - 1);
        near(r).any(|nr| near(g).any(|ng| near(b).any(|nb| self.counts[cell(nr, ng, nb)] > count)))
    }
}

/// More than five peaks: dropped, at a distance that grows by 0.05 a round from 0.1, are
/// those too near any peak before them, for as long as more than five would be left.
fn thinned(peaks: Vec<Peak>) -> Vec<Peak> {
    if peaks.len() <= PER_CORNER {
        return peaks;
    }
    let mut kept = peaks;
    let mut distance: f32 = 0.1;
    for _ in 0..10 {
        let apart = apart(&kept, distance as f64);
        if apart.len() <= PER_CORNER {
            break;
        }
        kept = apart;
        distance = (distance as f64 + 0.05) as f32;
    }
    kept
}

/// The peaks no earlier peak, kept or not, is within `distance` of.
fn apart(peaks: &[Peak], distance: f64) -> Vec<Peak> {
    peaks
        .iter()
        .enumerate()
        .filter(|(index, peak)| {
            peaks[..*index]
                .iter()
                .all(|earlier| peak.distance(earlier.colour) >= distance)
        })
        .map(|(_, peak)| *peak)
        .collect()
}
