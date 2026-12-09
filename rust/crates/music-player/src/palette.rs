//! The 32 colours every visualiser draws with, from the album art, the way Plexamp
//! derives them. (Swift: `VisualizerPalette`, `ColorCube`.) Three steps, each a port:
//!
//! 1. **ColorCube** over the cover at 150 px: five colours from each corner, clockwise
//!    from the top left, so twenty in all.
//! 2. **Pick four** of those: one per corner, preferring colourful over grey and
//!    different hues over similar ones, then every one set to 30–33 % lightness. That
//!    darkening is why Plexamp's visualisers glow rather than glare.
//! 3. **Stretch to 32**: the four, reversed, interpolated linearly per channel.

use crate::viz;

/// 0...255 per channel. Doubles, because the JS colour library Plexamp uses keeps
/// unrounded values between its conversions and only rounds when writing hex.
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

    pub fn from_hex(hex: i64) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as f64,
            g: ((hex >> 8) & 0xFF) as f64,
            b: (hex & 0xFF) as f64,
        }
    }

    /// What `color.hex()` gives back, parsed again: each channel rounded.
    pub fn rounded(&self) -> Self {
        Self {
            r: self.r.round(),
            g: self.g.round(),
            b: self.b.round(),
        }
    }
}

/// HSL as the `color-convert` package computes it, unrounded, in degrees and percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsl {
    pub h: f64,
    pub s: f64,
    pub l: f64,
}

impl Hsl {
    pub fn new(h: f64, s: f64, l: f64) -> Self {
        Self { h, s, l }
    }

    pub fn from_rgb(colour: Rgb) -> Self {
        let r = colour.r / 255.0;
        let g = colour.g / 255.0;
        let b = colour.b / 255.0;
        let low = r.min(g).min(b);
        let high = r.max(g).max(b);
        let delta = high - low;

        let mut hue = if high == low {
            0.0
        } else if r == high {
            (g - b) / delta
        } else if g == high {
            2.0 + (b - r) / delta
        } else {
            4.0 + (r - g) / delta
        };
        hue *= 60.0;
        if hue > 360.0 {
            hue = 360.0;
        }
        if hue < 0.0 {
            hue += 360.0;
        }

        let lightness = (low + high) / 2.0;
        let saturation = if high == low {
            0.0
        } else if lightness <= 0.5 {
            delta / (high + low)
        } else {
            delta / (2.0 - high - low)
        };
        Self {
            h: hue,
            s: saturation * 100.0,
            l: lightness * 100.0,
        }
    }

    /// The colour library's setter, which clamps to 0...100.
    pub fn with_lightness(&self, value: f64) -> Self {
        Self {
            h: self.h,
            s: self.s,
            l: value.clamp(0.0, 100.0),
        }
    }

    pub fn to_rgb(&self) -> Rgb {
        let h = self.h / 360.0;
        let s = self.s / 100.0;
        let l = self.l / 100.0;
        if s == 0.0 {
            return Rgb::new(l * 255.0, l * 255.0, l * 255.0);
        }
        let t2 = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let t1 = 2.0 * l - t2;
        let mut channels = [0.0f64; 3];
        for index in 0..3 {
            // Swift: `h + 1 / 3 * -Double(index - 1)` — note the sign.
            let mut t3 = h - (index as f64 - 1.0) / 3.0;
            if t3 < 0.0 {
                t3 += 1.0;
            }
            if t3 > 1.0 {
                t3 -= 1.0;
            }
            let value = if 6.0 * t3 < 1.0 {
                t1 + (t2 - t1) * 6.0 * t3
            } else if 2.0 * t3 < 1.0 {
                t2
            } else if 3.0 * t3 < 2.0 {
                t1 + (t2 - t1) * (2.0 / 3.0 - t3) * 6.0
            } else {
                t1
            };
            channels[index] = value * 255.0;
        }
        Rgb::new(channels[0], channels[1], channels[2])
    }
}

pub const SIZE: usize = 32;

/// Steps 2 and 3, from ColorCube's twenty colours to the texture's thirty-two.
pub fn gradient(from_quadrant_colours: &[Rgb]) -> Vec<Rgb> {
    let mut picked = pick_circular_gradient_colours(from_quadrant_colours);
    picked.reverse();
    interpolate(&picked, SIZE)
}

// MARK: - Picking four

/// A colour with the two measures the picker filters on. Both are HSV-style: "lum" is
/// the brightest channel and "sat" its spread, in percent.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    colour: Rgb,
    lum: f64,
    sat: f64,
    hue: f64,
}

impl Candidate {
    fn new(colour: Rgb) -> Self {
        let high = colour.r.max(colour.g).max(colour.b) / 255.0;
        let low = colour.r.min(colour.g).min(colour.b) / 255.0;
        Self {
            colour,
            lum: high * 100.0,
            sat: if high > 0.0 { (high - low) / high * 100.0 } else { 0.0 },
            hue: Hsl::from_rgb(colour).h,
        }
    }

    fn within(&self, sat: (f64, f64), lum: (f64, f64)) -> bool {
        self.sat >= sat.0 && self.sat <= sat.1 && self.lum >= lum.0 && self.lum <= lum.1
    }
}

/// `pickBestCircularGradientColors`: one colour per group of five, each chosen against
/// the one before so neighbouring corners differ in hue.
pub fn pick_circular_gradient_colours(palette: &[Rgb]) -> Vec<Rgb> {
    let mut palette: Vec<Rgb> = palette.to_vec();
    if palette.len() < 20 {
        palette.extend(std::iter::repeat_n(Rgb::new(221.0, 221.0, 221.0), 20 - palette.len()));
    }
    let candidates: Vec<Candidate> = palette.iter().take(20).copied().map(Candidate::new).collect();

    let first = boring_filtered(&candidates[0..5], None);
    let second = boring_filtered(&candidates[5..10], Some(&first));
    let third = boring_filtered(&candidates[10..15], Some(&second));
    let fourth = boring_filtered(&candidates[15..20], Some(&third));

    let mut picked: Vec<Hsl> = [first, second, third, fourth]
        .iter()
        .map(|candidate| {
            let hsl = Hsl::from_rgb(candidate.colour);
            hsl.with_lightness(if hsl.s > 80.0 { 30.0 } else { 33.0 })
        })
        .collect();

    if percentage_different(picked[0].to_rgb(), picked[1].to_rgb()) < 15.0 {
        stretch_lightness(&mut picked, 0, 1, 10.0);
    }
    if percentage_different(picked[2].to_rgb(), picked[3].to_rgb()) < 15.0 {
        stretch_lightness(&mut picked, 2, 3, 10.0);
    }

    picked.iter().map(|hsl| hsl.to_rgb().rounded()).collect()
}

/// `dropBoringColorsInStages`: the first of these that finds anything wins.
fn boring_filtered(group: &[Candidate], after: Option<&Candidate>) -> Candidate {
    let keep = |from: &[Candidate], sat: (f64, f64), lum: (f64, f64)| -> Option<Vec<Candidate>> {
        let kept: Vec<Candidate> = from.iter().copied().filter(|c| c.within(sat, lum)).collect();
        if kept.is_empty() { None } else { Some(kept) }
    };

    let rest = &group[1..];
    let stages: [Option<Vec<Candidate>>; 6] = [
        most_different(keep(group, (15.0, 100.0), (20.0, 99.0)), after),
        most_different(keep(&group[..2], (2.0, 40.0), (30.0, 95.0)), after),
        keep(&group[1..2], (2.0, 40.0), (60.0, 95.0)),
        most_different(keep(rest, (30.0, 100.0), (25.0, 100.0)), after),
        most_different(keep(rest, (15.0, 100.0), (25.0, 100.0)), after),
        most_different(keep(group, (5.0, 90.0), (5.0, 90.0)), after),
    ];
    for stage in stages {
        if let Some(found) = stage
            && let Some(found_first) = found.first()
        {
            return *found_first;
        }
    }
    group[0]
}

/// `getMostDifferentColor`: the first candidate more than 20° of hue from the last pick,
/// or failing that the furthest.
fn most_different(candidates: Option<Vec<Candidate>>, previous: Option<&Candidate>) -> Option<Vec<Candidate>> {
    let candidates = candidates?;
    if candidates.len() < 2 {
        return Some(candidates);
    }
    let previous = previous?;
    let mut best: Option<Candidate> = None;
    let mut best_distance = -1.0;
    for candidate in candidates.iter().copied() {
        let raw = (previous.hue - candidate.hue).abs();
        let distance = raw.min(360.0 - raw);
        if distance > best_distance {
            best_distance = distance;
            best = Some(candidate);
        }
        if distance > 20.0 {
            return Some(vec![candidate]);
        }
    }
    best.map(|b| vec![b])
}

/// Mean channel difference, in percent.
pub fn percentage_different(a: Rgb, b: Rgb) -> f64 {
    ((a.r - b.r).abs() / 255.0 + (a.g - b.g).abs() / 255.0 + (a.b - b.b).abs() / 255.0) / 3.0 * 100.0
}

/// `stretchColorPair` on lightness: push the lighter one up and the darker one down.
fn stretch_lightness(colours: &mut [Hsl], first: usize, second: usize, amount: f64) {
    if colours[first].l > colours[second].l {
        colours[first] = colours[first].with_lightness(colours[first].l + amount);
        colours[second] = colours[second].with_lightness(colours[second].l - amount);
    } else {
        colours[first] = colours[first].with_lightness(colours[first].l - amount);
        colours[second] = colours[second].with_lightness(colours[second].l + amount);
    }
}

// MARK: - Stretching to 32

/// `ColorCube::InterpolateRgb`: each channel through `Utils::Interpolate`, in Float as
/// the original does, and truncated back to bytes. Thirty-two or more colours are taken
/// as they are.
pub fn interpolate(colours: &[Rgb], count: usize) -> Vec<Rgb> {
    if colours.is_empty() {
        return Vec::new();
    }
    if colours.len() >= count {
        return colours.iter().take(count).copied().collect();
    }

    let channel = |pick: fn(&Rgb) -> f64| -> Vec<f32> {
        let values: Vec<f32> = colours.iter().map(|c| (pick(c) / 255.0) as f32).collect();
        viz::interpolate(&values, count)
    };
    let byte = |value: f32| (value as f64 * 255.0) as i64 as f64;
    let reds = channel(|c| c.r);
    let greens = channel(|c| c.g);
    let blues = channel(|c| c.b);
    let mut gradient = Vec::with_capacity(count);
    for index in 0..count {
        gradient.push(Rgb::new(byte(reds[index]), byte(greens[index]), byte(blues[index])));
    }
    gradient
}

// MARK: - ColorCube

/// Ole Krause-Sparmann's ColorCube (MIT), as Plexamp's native engine runs it: a 30×30×30
/// histogram of a region's colours, its local maxima in order of how many pixels landed
/// there, minus anything near black or white, thinned until distinct.
mod color_cube {
    use super::Rgb;

    const RESOLUTION: usize = 30;

    #[derive(Clone, Copy)]
    struct Region {
        x0: usize,
        y0: usize,
        x1: usize,
        y1: usize,
    }

    #[derive(Debug, Clone, Copy)]
    struct Maximum {
        hits: usize,
        r: f64,
        g: f64,
        b: f64,
    }

    impl Maximum {
        fn distance(&self, other: (f64, f64, f64)) -> f64 {
            let dr = self.r - other.0;
            let dg = self.g - other.1;
            let db = self.b - other.2;
            (dr * dr + dg * dg + db * db).sqrt()
        }
    }

    /// Twenty colours: five per corner region, each region 40 % of the image on a side,
    /// clockwise from the top left. A region that yields fewer than five repeats its
    /// first; one that yields none (a black or white corner) is tried again unfiltered.
    ///
    /// `pixels` is 8-bit RGBA, rows top to bottom.
    pub fn quadrant_colours(pixels: &[u8], width: usize, height: usize, per_region: usize) -> Vec<Rgb> {
        if width == 0 || height == 0 || pixels.len() < width * height * 4 {
            return Vec::new();
        }

        let fraction: f32 = 0.4;
        let w = width as f32;
        let h = height as f32;
        let regions = [
            Region {
                x0: 0,
                y0: 0,
                x1: (w * fraction) as usize,
                y1: (h * fraction) as usize,
            },
            Region {
                x0: (w - fraction * w) as usize,
                y0: 0,
                x1: width,
                y1: (h * fraction) as usize,
            },
            Region {
                x0: (w - fraction * w) as usize,
                y0: (h - fraction * h) as usize,
                x1: width,
                y1: height,
            },
            Region {
                x0: 0,
                y0: (h - fraction * h) as usize,
                x1: (w * fraction) as usize,
                y1: height,
            },
        ];

        let mut colours = Vec::new();
        for region in regions {
            let mut found = region_colours(region, pixels, width, true, Some(per_region));
            if found.is_empty() {
                found = region_colours(region, pixels, width, false, None);
            }
            let Some(first) = found.first().copied() else {
                continue;
            };
            for index in 0..per_region {
                colours.push(if index < found.len() { found[index] } else { first });
            }
        }
        colours
    }

    /// The colours as Plexamp hands them to JS: hex strings, each channel `Int(c × 255)`.
    fn region_colours(region: Region, pixels: &[u8], width: usize, filtered: bool, count: Option<usize>) -> Vec<Rgb> {
        let mut maxima = local_maxima(region, pixels, width);
        if filtered {
            maxima.retain(|m| m.distance((0.0, 0.0, 0.0)) >= 0.25);
            maxima.retain(|m| m.distance((1.0, 1.0, 1.0)) >= 0.25);
        }
        if let Some(count) = count {
            maxima = adaptively_distinct(maxima, count);
        }
        // Through Float first, as the original stores them: 200/255 as a Double times 255
        // truncates to 199, as a Float to 200.
        let byte = |value: f64| ((value as f32) as f64 * 255.0) as i64 as f64;
        maxima
            .iter()
            .map(|m| Rgb::new(byte(m.r), byte(m.g), byte(m.b)))
            .collect()
    }

    fn local_maxima(region: Region, pixels: &[u8], width: usize) -> Vec<Maximum> {
        let size = RESOLUTION;
        let cell_count = size * size * size;
        let mut hits = vec![0usize; cell_count];
        let mut sums = vec![0.0f64; cell_count * 3];

        let scale = (size - 1) as f64;
        if region.y0 < region.y1 && region.x0 < region.x1 {
            for y in region.y0..region.y1 {
                for x in region.x0..region.x1 {
                    let offset = (y * width + x) * 4;
                    if offset + 2 >= pixels.len() {
                        continue;
                    }
                    let r = pixels[offset] as f64 / 255.0;
                    let g = pixels[offset + 1] as f64 / 255.0;
                    let b = pixels[offset + 2] as f64 / 255.0;
                    let cell = (r * scale) as usize + (g * scale) as usize * size + (b * scale) as usize * size * size;
                    hits[cell] += 1;
                    sums[cell * 3] += r;
                    sums[cell * 3 + 1] += g;
                    sums[cell * 3 + 2] += b;
                }
            }
        }

        let mut maxima = Vec::new();
        for r in 0..size {
            for g in 0..size {
                for b in 0..size {
                    let cell = r + g * size + b * size * size;
                    let local = hits[cell];
                    if local == 0 {
                        continue;
                    }

                    let mut is_maximum = true;
                    'neighbours: for dr in -1i32..=1 {
                        for dg in -1i32..=1 {
                            for db in -1i32..=1 {
                                let nr = r as i32 + dr;
                                let ng = g as i32 + dg;
                                let nb = b as i32 + db;
                                if nr < 0
                                    || ng < 0
                                    || nb < 0
                                    || nr >= size as i32
                                    || ng >= size as i32
                                    || nb >= size as i32
                                {
                                    continue;
                                }
                                if hits[nr as usize + ng as usize * size + nb as usize * size * size] > local {
                                    is_maximum = false;
                                    break 'neighbours;
                                }
                            }
                        }
                    }
                    if !is_maximum {
                        continue;
                    }

                    let total = local as f64;
                    maxima.push(Maximum {
                        hits: local,
                        r: sums[cell * 3] / total,
                        g: sums[cell * 3 + 1] / total,
                        b: sums[cell * 3 + 2] / total,
                    });
                }
            }
        }

        // Stable, so equal counts keep cube order; the original's unstable sort leaves
        // ties in no particular order, and this is one of the orders it could give.
        maxima.sort_by_key(|maximum| std::cmp::Reverse(maximum.hits));
        maxima
    }

    /// More than `count`? Thin with a rising distinctness threshold, keeping the last
    /// result that still had more than `count`, then take the first `count` of it.
    fn adaptively_distinct(maxima: Vec<Maximum>, count: usize) -> Vec<Maximum> {
        if maxima.len() <= count {
            return maxima;
        }
        let mut current = maxima;
        let mut threshold: f32 = 0.1;
        for _ in 0..10 {
            let thinned = distinct(&current, threshold as f64);
            if thinned.len() <= count {
                break;
            }
            current = thinned;
            threshold = (threshold as f64 + 0.05) as f32;
        }
        current.iter().take(count).copied().collect()
    }

    /// Keeps a maximum only if no maximum before it in the list — kept or not — is
    /// within `threshold`.
    fn distinct(maxima: &[Maximum], threshold: f64) -> Vec<Maximum> {
        let mut kept = Vec::new();
        for (index, candidate) in maxima.iter().enumerate() {
            let is_distinct = !maxima[..index]
                .iter()
                .any(|m| candidate.distance((m.r, m.g, m.b)) < threshold);
            if is_distinct {
                kept.push(*candidate);
            }
        }
        kept
    }
}

pub use color_cube::quadrant_colours;
