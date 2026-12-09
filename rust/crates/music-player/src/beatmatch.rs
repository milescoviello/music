//! Beat-matched fades: a Sweet Fade that lands the incoming track's beats on the outgoing
//! track's for the whole overlap, the way a DJ mixes — for the pairs whose tempos allow
//! it. (Swift: `BeatMatch`.)
//!
//! The beats are our sonic service's, from Essentia's multi-feature tracker run on the
//! stored file. Two things about them shape this. Their times are quantised to the
//! tracker's 512-sample hop, 11.6 ms. And `bpm` is a whole-track figure that often says
//! little about a track's last or first fifteen seconds. So `bpm` is never used for
//! timing. A straight beat grid is fitted to the beats actually inside the overlap, on
//! both sides, and the fade is matched only when both grids are steady — every beat
//! within a few milliseconds of its line — and their tempos are within a DJ's pitch
//! range of each other, or of half or double.
//!
//! The incoming track still starts from its beginning, as in any Sweet Fade. What changes
//! is exactly when, and how fast: it starts so that its first beat lands on a beat of the
//! outgoing track, plays at the outgoing track's tempo through the overlap, and eases back
//! to its own over the two bars after. The overlap is a whole number of bars, as near to
//! what Sweet Fades chose as fits and as is steady.
//!
//! Bars line up only by luck: the service finds beats, not downbeats, so beat one of one
//! track can land on beat three of the other. The beats themselves are what this matches.

use crate::dsp::sweet_fades::MAXIMUM_OVERLAP as HORIZON;
use crate::dsp::sweet_fades::MINIMUM_OVERLAP;

/// The tracker's beats for one song, as the sonic service reports them. (Swift:
/// `SonicClient.Rhythm`.)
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
}

/// A beat-matched version of a Sweet Fade. (Swift: `BeatMatch.Plan`.)
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Seconds into the outgoing track at which the incoming one starts, from its own
    /// beginning.
    pub start: f64,
    /// How long the outgoing track is, as the plan was made for. The player checks it
    /// against the item it has: a plan for a different file would be confidently wrong.
    pub outgoing_duration: f64,
    /// The incoming track's speed through the overlap, relative to its own: what puts
    /// its tempo on the outgoing one's.
    pub rate: f64,
    /// Seconds, at the outgoing track's tempo, over which the incoming one eases back to
    /// its own once the overlap is over.
    pub ease_out: f64,
    /// Outgoing beats the overlap spans, give or take the incoming track's lead-in to
    /// its first beat: a whole number of bars.
    pub beats: i64,
}

impl Plan {
    /// Seconds from `start` to the outgoing track's end.
    pub fn overlap(&self) -> f64 {
        self.outgoing_duration - self.start
    }
}

/// The tracker's own confidence, below which its beats are not trusted. Essentia's scale
/// runs to about 5.3; 1.5 to 3.5 is usable.
pub const MINIMUM_CONFIDENCE: f64 = 1.5;
/// A DJ's pitch fader. Beyond this the change of speed is a change of character.
pub const MAXIMUM_RATE_CHANGE: f64 = 0.08;
pub const BEATS_PER_BAR: i64 = 4;
/// Two bars: anything shorter is over before a matched tempo can be heard as one.
pub const MINIMUM_BEATS: i64 = 8;
pub const EASE_BEATS: f64 = 8.0;
/// How far any one beat may sit from its fitted grid, and the RMS across a window. The
/// tracker's quantisation alone accounts for a few milliseconds; past these, the music
/// itself is drifting, and two drifting tracks would flam.
pub const MAXIMUM_DEVIATION: f64 = 0.030;
pub const MAXIMUM_RMS_DEVIATION: f64 = 0.015;
/// The share of a window's beats that must be there. The tracker skips the odd beat;
/// one that skips many has lost the pulse.
pub const MINIMUM_COVERAGE: f64 = 0.8;

/// Why a pair was not matched, for the log. (Swift: `BeatMatch.Refusal`.)
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// The tracker was unsure of one side's beats; its confidence, outgoing then incoming.
    Unsure(f64, f64),
    NoLength,
    /// Too few beats near the end of the outgoing track or the start of the incoming one.
    FewBeats,
    /// Tempos too far apart, even at half or double: outgoing, then incoming, in BPM.
    Tempos(f64, f64),
    /// Beats there, but not on a straight enough grid, on one side or both.
    Unsteady {
        outgoing: bool,
        incoming: bool,
    },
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

/// A beat-matched version of a Sweet Fade of `overlap` seconds, or `None` when the two
/// tracks' beats do not allow one and the fade should go ahead as it is.
///
/// `outgoing_duration` is the outgoing track's length if the player knows it better than
/// the service; the service's own measurement otherwise.
pub fn plan(outgoing: &Rhythm, incoming: &Rhythm, overlap: f64, outgoing_duration: Option<f64>) -> Option<Plan> {
    decide(outgoing, incoming, overlap, outgoing_duration).ok()
}

/// `plan`, or why not.
pub fn decide(
    outgoing: &Rhythm,
    incoming: &Rhythm,
    overlap: f64,
    outgoing_duration: Option<f64>,
) -> Result<Plan, Refusal> {
    if outgoing.bpm.is_none()
        || incoming.bpm.is_none()
        || outgoing.confidence.unwrap_or(0.0) < MINIMUM_CONFIDENCE
        || incoming.confidence.unwrap_or(0.0) < MINIMUM_CONFIDENCE
    {
        return Err(Refusal::Unsure(
            outgoing.confidence.unwrap_or(0.0),
            incoming.confidence.unwrap_or(0.0),
        ));
    }
    let end = outgoing_duration
        .or(outgoing.duration)
        .filter(|d| *d > 0.0)
        .ok_or(Refusal::NoLength)?;

    // Rough tempos over the most an overlap can be, for sizing the windows and for
    // whether one track is at half or double the other's. Loosely: the grids decide.
    let out_window: Vec<f64> = outgoing
        .beats
        .iter()
        .copied()
        .filter(|b| *b >= end - HORIZON && *b <= end)
        .collect();
    let in_window: Vec<f64> = incoming.beats.iter().copied().filter(|b| *b <= HORIZON).collect();
    let out_period = typical_period(&out_window).ok_or(Refusal::FewBeats)?;
    let in_period = typical_period(&in_window).ok_or(Refusal::FewBeats)?;
    let (multiple, rough_rate) = tempo_match(in_period, out_period, 2.0 * MAXIMUM_RATE_CHANGE)
        .ok_or_else(|| Refusal::Tempos(60.0 / out_period, 60.0 / in_period))?;

    let bar_seconds = out_period * BEATS_PER_BAR as f64;
    let fewest = MINIMUM_BEATS / BEATS_PER_BAR;
    let most = (HORIZON / bar_seconds) as i64;
    if most < fewest {
        return Err(Refusal::NoRoom);
    }
    let nearest = ((overlap / bar_seconds).round() as i64).clamp(fewest, most);

    // Shorter overlaps are steadier — an outro that slows down often only does so in its
    // last few bars — so a pair that cannot be matched at Sweet Fades' length may still
    // be matched at a shorter one.
    let mut refusal = Refusal::NoRoom;
    let mut bars = nearest;
    while bars >= fewest {
        let beats = bars * BEATS_PER_BAR;
        let span = beats as f64 * out_period;
        // The incoming track's own seconds the overlap covers.
        let incoming_span = span * rough_rate.clamp(1.0 - MAXIMUM_RATE_CHANGE, 1.0 + MAXIMUM_RATE_CHANGE);

        let out_beats: Vec<f64> = outgoing
            .beats
            .iter()
            .copied()
            .filter(|b| *b >= end - span - out_period / 2.0 && *b <= end)
            .collect();
        let in_beats: Vec<f64> = incoming
            .beats
            .iter()
            .copied()
            .filter(|b| *b <= incoming_span + in_period / 2.0)
            .collect();
        let out_grid = Grid::fit(&out_beats);
        let in_grid = Grid::fit(&in_beats);
        let out_steady = out_grid.as_ref().map(|g| g.is_steady(span / g.period)).unwrap_or(false);
        let in_steady = in_grid
            .as_ref()
            .map(|g| g.is_steady(incoming_span / g.period))
            .unwrap_or(false);
        let (Some(out_grid), Some(in_grid)) = (out_grid, in_grid) else {
            refusal = Refusal::Unsteady {
                outgoing: !out_steady,
                incoming: !in_steady,
            };
            bars -= 1;
            continue;
        };
        if !out_steady || !in_steady {
            refusal = Refusal::Unsteady {
                outgoing: !out_steady,
                incoming: !in_steady,
            };
            bars -= 1;
            continue;
        }

        // From the fitted grids, which are finer than any one beat.
        let rate = in_grid.period / (multiple * out_grid.period);
        if (rate - 1.0).abs() > MAXIMUM_RATE_CHANGE {
            refusal = Refusal::Tempos(60.0 / out_grid.period, 60.0 / in_grid.period);
            bars -= 1;
            continue;
        }

        // Outgoing seconds from the incoming track's start to its first beat.
        let lead = in_grid.origin / rate;
        // The outgoing beat that first beat lands on: whichever makes the overlap nearest
        // `beats` long. Any outgoing beat will do for a track at half or double the tempo
        // too — its beats then fall on every other one, or on and between them.
        let mut landing = ((end - span + lead - out_grid.origin) / out_grid.period).round() as i64;
        let mut start = out_grid.origin + landing as f64 * out_grid.period - lead;
        while end - start > HORIZON {
            landing += 1;
            start = out_grid.origin + landing as f64 * out_grid.period - lead;
        }
        if start > 0.0 && end - start >= MINIMUM_OVERLAP {
            return Ok(Plan {
                start,
                outgoing_duration: end,
                rate,
                ease_out: EASE_BEATS * out_grid.period,
                beats,
            });
        }
        refusal = Refusal::NoRoom;
        bars -= 1;
    }
    Err(refusal)
}

/// The incoming track's speed that puts its beats on the outgoing one's — or on every
/// other one, or on and between them, for a track the tracker heard at half or double
/// the tempo — and which of those it is. `None` when none is `within` of unchanged.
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

/// The median gap between consecutive beats: a tempo that one skipped or doubled beat
/// does not move. `None` for too few beats to say.
pub fn typical_period(beats: &[f64]) -> Option<f64> {
    if beats.len() < 4 {
        return None;
    }
    let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = gaps[gaps.len() / 2];
    if median > 0.0 { Some(median) } else { None }
}

/// A straight line through a run of beats: beat `k` at `origin + period * k`, where beat
/// 0 is the run's first. (Swift: `BeatMatch.Grid`.)
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub origin: f64,
    pub period: f64,
    /// Beats the line was fitted to.
    pub count: usize,
    /// Beats the run spans, first to last, counting any the tracker missed.
    pub span: i64,
    pub rms_deviation: f64,
    pub maximum_deviation: f64,
}

impl Grid {
    /// Each beat is numbered by rounding its distance from the first in the run's own
    /// typical gap, so a beat the tracker missed costs only its own absence; then a
    /// least-squares line through the numbered beats. `None` for fewer than four, or two
    /// that round to the same number.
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

    /// Steady enough to match against: every beat close to the line, and most of the
    /// `expecting` beats there at all.
    pub fn is_steady(&self, expecting: f64) -> bool {
        self.period > 0.0
            && self.maximum_deviation <= MAXIMUM_DEVIATION
            && self.rms_deviation <= MAXIMUM_RMS_DEVIATION
            && self.count as f64 >= MINIMUM_COVERAGE * expecting
    }
}
