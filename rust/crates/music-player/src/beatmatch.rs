use crate::dsp::sweet_fades::MAXIMUM_OVERLAP as HORIZON;
use crate::dsp::sweet_fades::MINIMUM_OVERLAP;

#[derive(Debug, Clone, PartialEq)]
pub struct Rhythm {
    pub id: String,
    pub bpm: Option<f64>,
    pub confidence: Option<f64>,
    pub beats: Vec<f64>,
    pub key: Option<String>,
    pub scale: Option<String>,
    pub key_strength: Option<f64>,
    pub duration: Option<f64>,
    pub loudness: Option<f64>,
    pub section_starts: Vec<f64>,
    pub start_beats: Option<Vec<f64>>,
    pub end_beats: Option<Vec<f64>>,
    pub start_downbeats: Vec<f64>,
    pub end_downbeats: Vec<f64>,
}

impl Rhythm {
    fn trusted_beats(&self) -> Option<&[f64]> {
        let trusted = self.bpm.is_some() && self.confidence.unwrap_or(0.0) >= MINIMUM_CONFIDENCE;
        trusted.then_some(&self.beats)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub start: f64,
    /// How long the outgoing track is, as the plan was made for. The player checks it
    /// against the item it has: a plan for a different file would be confidently wrong.
    pub outgoing_duration: f64,
    pub rate: f64,
    pub ease_out: f64,
    pub beats: i64,
    pub cut: f64,
    pub at_section_start: bool,
    pub on_the_bar: bool,
}

impl Plan {
    pub fn overlap(&self) -> f64 {
        self.outgoing_duration - self.cut - self.start
    }
}

pub const MINIMUM_CONFIDENCE: f64 = 1.0;
/// A DJ's pitch fader. Beyond this the change of speed is a change of character.
pub const MAXIMUM_RATE_CHANGE: f64 = 0.12;
pub const MAXIMUM_CUT: f64 = 10.0;
pub const MAXIMUM_TEMPO_DRIFT: f64 = 0.03;
pub const BEATS_PER_BAR: i64 = 4;
/// The share of a window's downbeats that agree on which beat starts the bar. On 300 GTZAN clips
/// with bars marked by hand, 80% of windows have this many, and it is the right beat in 90%.
const AGREED_DOWNBEATS: f64 = 2.0 / 3.0;
/// Two bars: anything shorter is over before a matched tempo can be heard as one.
pub const MINIMUM_BEATS: i64 = 8;
pub const EASE_BEATS: f64 = 8.0;
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub maximum_deviation: f64,
    pub rms_deviation: f64,
}

pub const STRICT: Limits = Limits {
    maximum_deviation: 0.030,
    rms_deviation: 0.015,
};
pub const LOOSE: Limits = Limits {
    maximum_deviation: 0.120,
    rms_deviation: 0.050,
};
/// The share of a window's beats that must be there. The tracker skips the odd beat;
/// one that skips many has lost the pulse.
pub const MINIMUM_COVERAGE: f64 = 0.8;

#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    Unsure(f64, f64),
    NoLength,
    FewBeats,
    Tempos(f64, f64),
    Unsteady { outgoing: bool, incoming: bool },
    NoRoom,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Unsure(out, into) => write!(
                f,
                "the beats are too uncertain (confidence {:.1} and {:.1}, {:.1} needed)",
                out, into, MINIMUM_CONFIDENCE
            ),
            Refusal::NoLength => write!(f, "the outgoing track's length is not known"),
            Refusal::FewBeats => write!(f, "too few beats at the end of one or the start of the other"),
            Refusal::Tempos(out, into) => {
                write!(f, "tempos too far apart: {:.0} and {:.0} BPM", out, into)
            }
            Refusal::Unsteady { outgoing, incoming } => {
                let mut parts: Vec<&str> = Vec::new();
                if *outgoing {
                    parts.push("the end of the outgoing track");
                }
                if *incoming {
                    parts.push("the start of the incoming one");
                }
                write!(f, "the beats drift at {}", parts.join(" and "))
            }
            Refusal::NoRoom => write!(f, "no whole number of bars fits the fade"),
        }
    }
}

pub fn plan(outgoing: &Rhythm, incoming: &Rhythm, overlap: f64, outgoing_duration: Option<f64>) -> Option<Plan> {
    decide(outgoing, incoming, overlap, outgoing_duration).ok()
}

pub fn decide(
    outgoing: &Rhythm,
    incoming: &Rhythm,
    overlap: f64,
    outgoing_duration: Option<f64>,
) -> Result<Plan, Refusal> {
    let out_beats = outgoing.end_beats.as_deref().or(outgoing.trusted_beats());
    let in_beats = incoming.start_beats.as_deref().or(incoming.trusted_beats());
    let (Some(out_beats), Some(in_beats)) = (out_beats, in_beats) else {
        return Err(Refusal::Unsure(
            outgoing.confidence.unwrap_or(0.0),
            incoming.confidence.unwrap_or(0.0),
        ));
    };
    let end = outgoing_duration
        .or(outgoing.duration)
        .filter(|d| *d > 0.0)
        .ok_or(Refusal::NoLength)?;

    let out_window: Vec<f64> = out_beats
        .iter()
        .copied()
        .filter(|b| *b >= end - HORIZON && *b <= end)
        .collect();
    let in_window: Vec<f64> = in_beats.iter().copied().filter(|b| *b <= HORIZON).collect();
    let out_period = typical_period(&out_window).ok_or(Refusal::FewBeats)?;
    let in_period = typical_period(&in_window).ok_or(Refusal::FewBeats)?;
    let (multiple, rough_rate) = tempo_match(in_period, out_period, 2.0 * MAXIMUM_RATE_CHANGE)
        .ok_or(Refusal::Tempos(60.0 / out_period, 60.0 / in_period))?;

    let bar_seconds = out_period * BEATS_PER_BAR as f64;
    let fewest = MINIMUM_BEATS / BEATS_PER_BAR;
    let most = (HORIZON / bar_seconds) as i64;
    if most < fewest {
        return Err(Refusal::NoRoom);
    }
    let nearest = ((overlap / bar_seconds).round() as i64).clamp(fewest, most);
    let lead = in_beats.first().copied().unwrap_or(0.0) / rough_rate;
    let on_sections = section_windows(&outgoing.section_starts, end, lead, bar_seconds, nearest, fewest..=most);

    let steps = Steps {
        out_beats,
        in_beats,
        out_downbeats: &outgoing.end_downbeats,
        in_downbeats: &incoming.start_downbeats,
        out_period,
        in_period,
        multiple,
        rough_rate,
        nearest,
        fewest,
    };
    let mut refusal = None;
    for limits in [STRICT, LOOSE] {
        for &(section, cut, bars) in &on_sections {
            if let Ok(plan) = window(end - cut, bars, steps, limits)
                && (plan.start + lead - section).abs() <= beats_from_a_section(&plan) * out_period
            {
                return Ok(Plan {
                    outgoing_duration: end,
                    cut,
                    at_section_start: true,
                    ..plan
                });
            }
        }
        let mut cut = 0.0;
        while cut <= MAXIMUM_CUT {
            match windows(end - cut, steps, limits) {
                Ok(plan) => {
                    return Ok(Plan {
                        outgoing_duration: end,
                        cut,
                        ..plan
                    });
                }
                Err(why) => {
                    refusal.get_or_insert(why);
                }
            }
            cut += bar_seconds;
        }
    }
    Err(refusal.unwrap_or(Refusal::NoRoom))
}

#[derive(Clone, Copy)]
struct Steps<'a> {
    out_beats: &'a [f64],
    in_beats: &'a [f64],
    out_downbeats: &'a [f64],
    in_downbeats: &'a [f64],
    out_period: f64,
    in_period: f64,
    multiple: f64,
    rough_rate: f64,
    nearest: i64,
    fewest: i64,
}

/// A track that starts within a bar has its first full bar, not its first beat, on the section.
fn beats_from_a_section(plan: &Plan) -> f64 {
    if plan.on_the_bar {
        BEATS_PER_BAR as f64 / 2.0
    } else {
        1.0
    }
}

fn section_windows(
    starts: &[f64],
    end: f64,
    lead: f64,
    bar_seconds: f64,
    nearest: i64,
    bars: std::ops::RangeInclusive<i64>,
) -> Vec<(f64, f64, i64)> {
    let mut found: Vec<(f64, (f64, f64, i64))> = Vec::new();
    for &start in starts {
        for bars in bars.clone() {
            let cut = end - (start - lead + bars as f64 * bar_seconds);
            let cost = cut.max(0.0) + (bars - nearest).abs() as f64 * bar_seconds;
            if cut > -bar_seconds / (2.0 * BEATS_PER_BAR as f64) && cost <= MAXIMUM_CUT {
                found.push((cost, (start, cut.max(0.0), bars)));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.1.total_cmp(&b.1.1)));
    found.into_iter().map(|(_, window)| window).collect()
}

fn windows(end: f64, steps: Steps, limits: Limits) -> Result<Plan, Refusal> {
    let mut refusal = Refusal::NoRoom;
    for bars in (steps.fewest..=steps.nearest).rev() {
        match window(end, bars, steps, limits) {
            Ok(plan) => return Ok(plan),
            Err(why) => refusal = why,
        }
    }
    Err(refusal)
}

fn window(end: f64, bars: i64, steps: Steps, limits: Limits) -> Result<Plan, Refusal> {
    let Steps {
        out_period,
        in_period,
        multiple,
        rough_rate,
        ..
    } = steps;
    let beats = bars * BEATS_PER_BAR;
    let span = beats as f64 * out_period;
    let incoming_span = span * rough_rate.clamp(1.0 - MAXIMUM_RATE_CHANGE, 1.0 + MAXIMUM_RATE_CHANGE);

    let out_beats: Vec<f64> = steps
        .out_beats
        .iter()
        .copied()
        .filter(|b| *b >= end - span - out_period / 2.0 && *b <= end)
        .collect();
    let in_beats: Vec<f64> = steps
        .in_beats
        .iter()
        .copied()
        .filter(|b| *b <= incoming_span + in_period / 2.0)
        .collect();
    let out_grid = Grid::fit(&out_beats);
    let in_grid = Grid::fit(&in_beats);
    let out_steady = out_grid
        .as_ref()
        .map(|g| g.is_steady(span / g.period, limits) && holds_its_tempo(&out_beats))
        .unwrap_or(false);
    let in_steady = in_grid
        .as_ref()
        .map(|g| g.is_steady(incoming_span / g.period, limits) && holds_its_tempo(&in_beats))
        .unwrap_or(false);
    let (Some(out_grid), Some(in_grid)) = (out_grid, in_grid) else {
        return Err(Refusal::Unsteady {
            outgoing: !out_steady,
            incoming: !in_steady,
        });
    };
    if !out_steady || !in_steady {
        return Err(Refusal::Unsteady {
            outgoing: !out_steady,
            incoming: !in_steady,
        });
    }

    let rate = in_grid.period / (multiple * out_grid.period);
    if (rate - 1.0).abs() > MAXIMUM_RATE_CHANGE {
        return Err(Refusal::Tempos(60.0 / out_grid.period, 60.0 / in_grid.period));
    }

    let lead = in_grid.origin / rate;
    let start_landing_on = |beat: i64| out_grid.origin + beat as f64 * out_grid.period - lead;
    let fits = |beat: &i64| {
        let start = start_landing_on(*beat);
        start > 0.0 && (MINIMUM_OVERLAP..=HORIZON).contains(&(end - start))
    };
    let nearest = ((end - span + lead - out_grid.origin) / out_grid.period).round() as i64;
    let bar_on_bar = beat_of_the_bar_to_land_on(&steps, &out_grid, &in_grid)
        .and_then(|beat| nearest_in_step(nearest, beat).into_iter().find(|beat| fits(beat)));
    let landing = bar_on_bar
        .or_else(|| (nearest..=nearest + BEATS_PER_BAR).find(|beat| fits(beat)))
        .ok_or(Refusal::NoRoom)?;
    let start = start_landing_on(landing);
    Ok(Plan {
        start,
        outgoing_duration: end,
        cut: 0.0,
        at_section_start: false,
        on_the_bar: bar_on_bar.is_some(),
        rate,
        ease_out: EASE_BEATS * out_grid.period,
        beats: beats + nearest - landing,
    })
}

fn beat_of_the_bar_to_land_on(steps: &Steps, out_grid: &Grid, in_grid: &Grid) -> Option<i64> {
    let out_bar = out_grid.starts_bars_at(steps.out_downbeats)?;
    let in_bar = in_grid.starts_bars_at(steps.in_downbeats)?;
    let into_the_bar = in_bar as f64 * steps.multiple;
    (into_the_bar.fract() == 0.0).then(|| (out_bar - into_the_bar as i64).rem_euclid(BEATS_PER_BAR))
}

fn nearest_in_step(nearest: i64, beat: i64) -> [i64; 2] {
    let before = nearest - (nearest - beat).rem_euclid(BEATS_PER_BAR);
    let after = before + BEATS_PER_BAR;
    if nearest - before <= after - nearest {
        [before, after]
    } else {
        [after, before]
    }
}

fn holds_its_tempo(beats: &[f64]) -> bool {
    let half = beats.len() / 2;
    match (Grid::fit(&beats[..=half]), Grid::fit(&beats[half..])) {
        (Some(first), Some(second)) => (second.period / first.period - 1.0).abs() <= MAXIMUM_TEMPO_DRIFT,
        _ => true,
    }
}

pub fn tempo_match(incoming_period: f64, outgoing_period: f64, within: f64) -> Option<(f64, f64)> {
    if incoming_period <= 0.0 || outgoing_period <= 0.0 {
        return None;
    }
    let ratio = incoming_period / outgoing_period;
    let mut best: Option<(f64, f64)> = None;
    for multiple in [1.0, 2.0, 0.5] {
        let rate = ratio / multiple;
        let better = match best {
            None => true,
            Some((_, best_rate)) => (rate - 1.0).abs() < (best_rate - 1.0).abs(),
        };
        if better {
            best = Some((multiple, rate));
        }
    }
    let (multiple, rate) = best?;
    if (rate - 1.0).abs() <= within {
        Some((multiple, rate))
    } else {
        None
    }
}

pub fn typical_period(beats: &[f64]) -> Option<f64> {
    if beats.len() < 4 {
        return None;
    }
    let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = gaps[gaps.len() / 2];
    if median > 0.0 { Some(median) } else { None }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub origin: f64,
    pub period: f64,
    pub count: usize,
    pub span: i64,
    pub rms_deviation: f64,
    pub maximum_deviation: f64,
}

impl Grid {
    pub fn fit(beats: &[f64]) -> Option<Grid> {
        let gap = typical_period(beats)?;
        let first = *beats.first()?;
        let numbers: Vec<f64> = beats.iter().map(|b| ((b - first) / gap).round()).collect();
        let mut unique = numbers.clone();
        unique.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        unique.dedup_by(|a, b| a == b);
        if unique.len() != numbers.len() {
            return None;
        }
        let last = *numbers.last()?;

        let count = beats.len() as f64;
        let mean_number: f64 = numbers.iter().sum::<f64>() / count;
        let mean_time: f64 = beats.iter().sum::<f64>() / count;
        let mut covariance = 0.0;
        let mut variance = 0.0;
        for (number, time) in numbers.iter().zip(beats) {
            covariance += (number - mean_number) * (time - mean_time);
            variance += (number - mean_number) * (number - mean_number);
        }
        if variance <= 0.0 {
            return None;
        }
        let period = covariance / variance;
        let origin = mean_time - period * mean_number;

        let deviations: Vec<f64> = numbers
            .iter()
            .zip(beats)
            .map(|(number, time)| (time - (origin + period * number)).abs())
            .collect();
        let rms = (deviations.iter().map(|d| d * d).sum::<f64>() / count).sqrt();
        let max_deviation = deviations.iter().fold(0.0f64, |m, d| m.max(*d));
        Some(Grid {
            origin,
            period,
            count: beats.len(),
            span: last as i64 + 1,
            rms_deviation: rms,
            maximum_deviation: max_deviation,
        })
    }

    fn starts_bars_at(&self, downbeats: &[f64]) -> Option<i64> {
        let mut votes = [0usize; BEATS_PER_BAR as usize];
        for downbeat in downbeats {
            let beat = (downbeat - self.origin) / self.period;
            if beat > -0.5 && beat < self.span as f64 - 0.5 {
                votes[(beat.round() as i64).rem_euclid(BEATS_PER_BAR) as usize] += 1;
            }
        }
        let heard: usize = votes.iter().sum();
        let (beat, most) = votes.iter().enumerate().max_by_key(|(_, votes)| **votes)?;
        (heard >= 2 && *most as f64 >= AGREED_DOWNBEATS * heard as f64).then_some(beat as i64)
    }

    pub fn is_steady(&self, expecting: f64, limits: Limits) -> bool {
        self.period > 0.0
            && self.maximum_deviation <= limits.maximum_deviation
            && self.rms_deviation <= limits.rms_deviation
            && self.count as f64 >= MINIMUM_COVERAGE * expecting
    }
}
