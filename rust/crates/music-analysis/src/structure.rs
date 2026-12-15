//! Sections: where the music changes, which parts come back, and a guess at what each is.
//!
//! Each unit (a beat, or half a second without beats) is described by its chroma and its
//! timbre. Their self-similarity matrix, run along its diagonal with a Gaussian-tapered
//! checkerboard kernel, gives a novelty curve whose peaks are the boundaries (Foote's
//! method). Sections whose mean descriptions are close share a letter, and neighbours that
//! share one are one section. The names follow from where a section falls, how often its
//! group returns and how loud it is.

use crate::document::Section;

/// Units either side in the kernel: 16 beats is four bars.
const KERNEL_HALF: usize = 16;
/// Boundaries closer than this many units are one.
const MIN_SECTION: usize = 16;
/// The most units the matrix is built over; longer tracks are averaged down to it.
const MAX_UNITS: usize = 1200;
/// Cosine similarity at which two sections count as the same group.
const SAME_GROUP: f64 = 0.92;

pub struct Unit {
    pub start: f32,
    pub end: f32,
    pub description: Vec<f64>,
    pub loudness: f64,
}

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    if na <= 0.0 || nb <= 0.0 { 0.0 } else { dot / (na * nb) }
}

/// Neighbouring units averaged together until there are at most `MAX_UNITS`.
fn coarsen(units: Vec<Unit>) -> Vec<Unit> {
    if units.len() <= MAX_UNITS {
        return units;
    }
    let group = units.len().div_ceil(MAX_UNITS);
    units
        .chunks(group)
        .map(|chunk| {
            let width = chunk[0].description.len();
            let mut description = vec![0.0; width];
            for u in chunk {
                for (d, v) in description.iter_mut().zip(&u.description) {
                    *d += v / chunk.len() as f64;
                }
            }
            Unit {
                start: chunk[0].start,
                end: chunk[chunk.len() - 1].end,
                description,
                loudness: chunk.iter().map(|u| u.loudness).sum::<f64>() / chunk.len() as f64,
            }
        })
        .collect()
}

/// Foote's novelty: the checkerboard kernel slid along the self-similarity matrix.
pub fn novelty(units: &[Unit]) -> Vec<f64> {
    let n = units.len();
    let half = KERNEL_HALF.min(n / 4).max(1);
    let sigma = half as f64 / 2.0;
    let similarity = |i: usize, j: usize| cosine(&units[i].description, &units[j].description);
    (0..n)
        .map(|c| {
            let mut sum = 0.0;
            for di in -(half as isize)..half as isize {
                for dj in -(half as isize)..half as isize {
                    let (i, j) = (c as isize + di, c as isize + dj);
                    if i < 0 || j < 0 || i >= n as isize || j >= n as isize {
                        continue;
                    }
                    let (a, b) = (di as f64 + 0.5, dj as f64 + 0.5);
                    let taper = (-(a * a + b * b) / (2.0 * sigma * sigma)).exp();
                    let sign = if (di < 0) == (dj < 0) { 1.0 } else { -1.0 };
                    sum += sign * taper * similarity(i as usize, j as usize);
                }
            }
            sum.max(0.0)
        })
        .collect()
}

/// Peaks of the novelty above its median by a deviation, at least `MIN_SECTION` apart,
/// strongest first.
fn boundaries(curve: &[f64]) -> Vec<usize> {
    let n = curve.len();
    if n < 2 * MIN_SECTION {
        return Vec::new();
    }
    let mut sorted = curve.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted[n / 2];
    let mean = curve.iter().sum::<f64>() / n as f64;
    let deviation = (curve.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    let threshold = median + 0.5 * deviation;
    let mut peaks: Vec<usize> = (1..n - 1)
        .filter(|&i| curve[i] > threshold && curve[i] >= curve[i - 1] && curve[i] >= curve[i + 1])
        .collect();
    peaks.sort_by(|a, b| curve[*b].total_cmp(&curve[*a]));
    let mut chosen: Vec<usize> = Vec::new();
    for p in peaks {
        if p >= MIN_SECTION / 2 && p + MIN_SECTION / 2 <= n && chosen.iter().all(|c| c.abs_diff(p) >= MIN_SECTION) {
            chosen.push(p);
        }
    }
    chosen.sort_unstable();
    chosen
}

/// The sections, and the novelty curve at one value per unit.
pub fn sections(units: Vec<Unit>) -> (Vec<Section>, Vec<f32>, Vec<f32>) {
    let units = coarsen(units);
    if units.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let curve = novelty(&units);
    let cuts = boundaries(&curve);
    let mut edges = vec![0usize];
    edges.extend(cuts);
    edges.push(units.len());
    let spans: Vec<(usize, usize)> = edges.windows(2).map(|w| (w[0], w[1])).filter(|(a, b)| b > a).collect();
    let mean_of = |(a, b): (usize, usize)| -> (Vec<f64>, f64) {
        let width = units[a].description.len();
        let mut d = vec![0.0; width];
        let mut loud = 0.0;
        for u in &units[a..b] {
            for (x, v) in d.iter_mut().zip(&u.description) {
                *x += v / (b - a) as f64;
            }
            loud += u.loudness / (b - a) as f64;
        }
        (d, loud)
    };
    let means: Vec<(Vec<f64>, f64)> = spans.iter().map(|s| mean_of(*s)).collect();
    let mut groups: Vec<usize> = Vec::with_capacity(spans.len());
    let mut leaders: Vec<usize> = Vec::new();
    for (i, (d, _)) in means.iter().enumerate() {
        match leaders.iter().position(|&l| cosine(&means[l].0, d) >= SAME_GROUP) {
            Some(g) => groups.push(g),
            None => {
                leaders.push(i);
                groups.push(leaders.len() - 1);
            }
        }
    }
    let (spans, groups) = merge_neighbours(&spans, &groups);
    let loudness: Vec<f64> = spans.iter().map(|s| mean_of(*s).1).collect();
    let names = name(&groups, &loudness, &spans);
    let sections = spans
        .iter()
        .enumerate()
        .map(|(i, (a, b))| Section {
            start: units[*a].start,
            end: units[b - 1].end,
            group: letter(groups[i]),
            name: names[i].to_string(),
        })
        .collect();
    let times = units.iter().map(|u| u.start).collect();
    let peak = curve.iter().cloned().fold(0.0f64, f64::max);
    let scaled = curve
        .iter()
        .map(|v| if peak > 0.0 { (v / peak) as f32 } else { 0.0 })
        .collect();
    (sections, scaled, times)
}

/// Neighbouring spans of one group as one span: the boundary between them was a change
/// within a part, and left split it would count as the part heard twice.
fn merge_neighbours(spans: &[(usize, usize)], groups: &[usize]) -> (Vec<(usize, usize)>, Vec<usize>) {
    let mut merged: Vec<((usize, usize), usize)> = Vec::with_capacity(spans.len());
    for (&span, &group) in spans.iter().zip(groups) {
        match merged.last_mut() {
            Some((last, g)) if *g == group => last.1 = span.1,
            _ => merged.push((span, group)),
        }
    }
    merged.into_iter().unzip()
}

fn letter(group: usize) -> String {
    let base = (b'A' + (group % 26) as u8) as char;
    if group < 26 {
        base.to_string()
    } else {
        format!("{base}{}", group / 26)
    }
}

/// The group heard most often among the louder half is the chorus; the most frequent
/// other the verse; a quiet first or last section the intro or outro; a group heard once
/// in the middle the bridge.
fn name(groups: &[usize], loudness: &[f64], spans: &[(usize, usize)]) -> Vec<&'static str> {
    let n = groups.len();
    let mut out = vec!["section"; n];
    if n < 3 {
        return out;
    }
    let count = |g: usize| groups.iter().filter(|x| **x == g).count();
    let group_loudness = |g: usize| {
        let members: Vec<f64> = (0..n).filter(|i| groups[*i] == g).map(|i| loudness[i]).collect();
        members.iter().sum::<f64>() / members.len() as f64
    };
    let mut distinct: Vec<usize> = groups.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    let mut sorted_loudness = loudness.to_vec();
    sorted_loudness.sort_by(|a, b| a.total_cmp(b));
    let median_loudness = sorted_loudness[n / 2];
    let chorus = distinct
        .iter()
        .copied()
        .filter(|g| count(*g) >= 2 && group_loudness(*g) >= median_loudness)
        .max_by(|a, b| {
            count(*a)
                .cmp(&count(*b))
                .then(group_loudness(*a).total_cmp(&group_loudness(*b)))
        });
    let verse = distinct
        .iter()
        .copied()
        .filter(|g| Some(*g) != chorus && count(*g) >= 2)
        .max_by(|a, b| count(*a).cmp(&count(*b)));
    for i in 0..n {
        if Some(groups[i]) == chorus {
            out[i] = "chorus";
        } else if Some(groups[i]) == verse {
            out[i] = "verse";
        } else if count(groups[i]) == 1 && i > 0 && i + 1 < n {
            out[i] = "bridge";
        }
    }
    let short = |i: usize| (spans[i].1 - spans[i].0) * 2 < spans.iter().map(|(a, b)| b - a).sum::<usize>() / n * 3;
    if count(groups[0]) == 1 && loudness[0] < median_loudness && short(0) {
        out[0] = "intro";
    }
    if count(groups[n - 1]) == 1 && loudness[n - 1] < median_loudness && short(n - 1) {
        out[n - 1] = "outro";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize, description: [f64; 3], loudness: f64) -> Unit {
        Unit {
            start: i as f32 * 0.5,
            end: (i + 1) as f32 * 0.5,
            description: description.to_vec(),
            loudness,
        }
    }

    #[test]
    fn verse_chorus_verse_chorus_is_cut_and_named() {
        // Intro (quiet), verse, chorus (loud), verse, chorus, outro (quiet): 32 units each.
        let plan: [([f64; 3], f64); 6] = [
            ([0.2, 0.9, 0.1], -30.0),
            ([1.0, 0.1, 0.1], -18.0),
            ([0.1, 0.1, 1.0], -10.0),
            ([1.0, 0.1, 0.1], -18.0),
            ([0.1, 0.1, 1.0], -10.0),
            ([0.1, 0.7, 0.6], -30.0),
        ];
        let mut units = Vec::new();
        for (part, (d, loud)) in plan.iter().enumerate() {
            for k in 0..32 {
                units.push(unit(part * 32 + k, *d, *loud));
            }
        }
        let (sections, curve, _) = sections(units);
        let starts: Vec<f32> = sections.iter().map(|s| s.start).collect();
        assert_eq!(starts, vec![0.0, 16.0, 32.0, 48.0, 64.0, 80.0]);
        let groups: Vec<&str> = sections.iter().map(|s| s.group.as_str()).collect();
        assert_eq!(groups, vec!["A", "B", "C", "B", "C", "D"]);
        let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["intro", "verse", "chorus", "verse", "chorus", "outro"]);
        assert_eq!(curve.len(), 192);
    }

    #[test]
    fn neighbours_of_one_group_are_one_section() {
        let spans = [(0, 16), (16, 32), (32, 48), (48, 64), (64, 80)];
        let (spans, groups) = merge_neighbours(&spans, &[0, 0, 1, 0, 0]);
        assert_eq!(spans, vec![(0, 32), (32, 48), (48, 80)]);
        assert_eq!(groups, vec![0, 1, 0]);
    }

    #[test]
    fn one_unchanging_sound_is_one_section() {
        let units: Vec<Unit> = (0..100).map(|i| unit(i, [0.5, 0.5, 0.5], -20.0)).collect();
        let (sections, _, _) = sections(units);
        assert_eq!(sections.len(), 1);
    }
}
