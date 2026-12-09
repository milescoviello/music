//! The sample-level half of the player: what plays, how loud, and when the next track comes
//! in -- decided per sample, on the output's thread, as each buffer is filled. (Swift on
//! Linux: `Mixer`, `Voice`, `FadePlan`, `Timeline`. On the phone the same plans were two
//! `AVQueuePlayer`s scheduled against the host clock; here both platforms mix every sample.)
//!
//! - A **gapless** join is the next track's first sample written right after the last
//!   track's last, in the same buffer.
//! - A **fade** starts at the sample where the outgoing track reaches its fade point, with
//!   equal-power gains computed per sample.
//! - A **beat-matched** start is the incoming track's first sample written at the sample
//!   where the outgoing one reaches the planned beat, at the planned tempo, easing back to
//!   its own once the fade is over.
//!
//! What plays and what is planned is set by the queue output, which applies Sweet Fades'
//! rules; the mixer executes. What it did is recorded in a timeline of output frames, read
//! against the output's latency to know what is being *heard*.

use std::sync::{Arc, Mutex};

use crate::beatmatch::Plan as BeatPlan;
use crate::dsp::sweet_fades::MINIMUM_OVERLAP;
use crate::sample_buffer::SampleBuffer;
use crate::source::TrackSource;

/// A fade the queue output has planned: out of the active voice's current track, into the
/// incoming voice's first, overlapping by `overlap` seconds -- or, with `beats`, starting on
/// the beat the plan names.
#[derive(Debug, Clone, PartialEq)]
pub struct FadePlan {
    pub outgoing_serial: u64,
    pub incoming_id: String,
    pub overlap: f64,
    pub beats: Option<BeatPlan>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Linear,
    /// sin: the incoming side of an equal-power fade.
    EqualPowerIn,
    /// The outgoing side. A linear pair dips about 3 dB in the middle, heard as a hole.
    EqualPowerOut,
}

#[derive(Debug, Clone, Copy)]
struct Ramp {
    from: f32,
    to: f32,
    length: usize,
    done: usize,
    curve: Curve,
}

/// One player's worth of output: a track, the tracks that follow it gaplessly, and its gain
/// and tempo over time.
pub struct Voice {
    pub sources: Vec<Arc<TrackSource>>,
    pub gain: f32,
    /// Speed relative to the mixer's: 1, except for a track beat-matched into.
    pub tempo: f64,
    /// For a beat-matched track: frames until its tempo starts easing back to 1, and over
    /// how many frames.
    pub ease_after: Option<(i64, usize)>,
    ramp: Option<Ramp>,
    ease: Option<(f64, usize, usize)>,
}

impl Voice {
    pub fn new(sources: Vec<Arc<TrackSource>>) -> Self {
        Voice {
            sources,
            gain: 1.0,
            tempo: 1.0,
            ease_after: None,
            ramp: None,
            ease: None,
        }
    }

    /// Faded all the way out, or with nothing left to play.
    pub fn is_silent_for_good(&self) -> bool {
        self.sources.is_empty() || (self.ramp.is_none() && self.gain <= 0.0)
    }

    pub fn fade(&mut self, to: f32, frames: usize, curve: Curve) {
        self.ramp = Some(Ramp {
            from: self.gain,
            to,
            length: frames.max(1),
            done: 0,
            curve,
        });
    }

    /// Advances the tempo ease by a buffer and returns the tempo to play it at.
    fn advance_tempo(&mut self, frames: usize) -> f64 {
        if let Some((delay, length)) = self.ease_after {
            let delay = delay - frames as i64;
            if delay <= 0 {
                self.ease_after = None;
                if self.tempo != 1.0 {
                    self.ease = Some((self.tempo, 0, length.max(1)));
                }
            } else {
                self.ease_after = Some((delay, length));
            }
        }
        if let Some((from, done, length)) = self.ease {
            let done = (done + frames).min(length);
            let fraction = done as f64 / length as f64;
            self.tempo = from + (1.0 - from) * fraction;
            self.ease = if done >= length {
                None
            } else {
                Some((from, done, length))
            };
        }
        self.tempo
    }

    /// Adds this voice's buffer into the mix at its gain, ramping where a fade is running.
    fn mix(
        &mut self,
        left: &[f32],
        right: &[f32],
        produced: usize,
        count: usize,
        mix_left: &mut [f32],
        mix_right: &mut [f32],
    ) {
        let Some(mut ramp) = self.ramp else {
            if self.gain > 0.0 {
                for i in 0..produced {
                    mix_left[i] += left[i] * self.gain;
                    mix_right[i] += right[i] * self.gain;
                }
            }
            return;
        };
        for i in 0..count {
            ramp.done = (ramp.done + 1).min(ramp.length);
            let fraction = ramp.done as f32 / ramp.length as f32;
            let shaped = match ramp.curve {
                Curve::Linear => fraction,
                Curve::EqualPowerIn => (fraction * std::f32::consts::FRAC_PI_2).sin(),
                Curve::EqualPowerOut => 1.0 - (fraction * std::f32::consts::FRAC_PI_2).cos(),
            };
            self.gain = ramp.from + (ramp.to - ramp.from) * shaped;
            if i < produced {
                mix_left[i] += left[i] * self.gain;
                mix_right[i] += right[i] * self.gain;
            }
        }
        self.ramp = if ramp.done >= ramp.length { None } else { Some(ramp) };
    }
}

/// What the mixer played, by output frame: which track, at what position, moving how fast.
///
/// A track is the source playing it, not only its song id: the same song queued twice in a
/// row is two sources with one id. A fixed ring; a marker that only continues the previous
/// one in a straight line is not stored.
pub struct Timeline {
    markers: Vec<Marker>,
    count: usize,
    head: usize,
}

#[derive(Clone, Default)]
struct Marker {
    frame: i64,
    song_id: Option<String>,
    serial: u64,
    position: f64,
    step: f64,
}

/// What is heard at a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub song_id: Option<String>,
    /// The source's serial, 0 for silence.
    pub serial: u64,
    pub position: f64,
    pub is_moving: bool,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline {
            markers: vec![Marker::default(); 1024],
            count: 0,
            head: 0,
        }
    }
}

impl Timeline {
    pub fn append(&mut self, frame: i64, source: Option<&TrackSource>, position: f64, step: f64) {
        let serial = source.map(|s| s.serial).unwrap_or(0);
        if self.count > 0 {
            let last = &self.markers[(self.head + self.markers.len() - 1) % self.markers.len()];
            let projected = last.position + (frame - last.frame) as f64 * last.step;
            if last.serial == serial && (last.step - step).abs() < 1e-12 && (projected - position).abs() < 0.002 {
                return;
            }
        }
        let len = self.markers.len();
        self.markers[self.head] = Marker {
            frame,
            song_id: source.map(|s| s.song.id.clone()),
            serial,
            position,
            step,
        };
        self.head = (self.head + 1) % len;
        self.count = (self.count + 1).min(len);
    }

    pub fn reading(&self, frame: i64) -> Option<Reading> {
        if self.count == 0 {
            return None;
        }
        let len = self.markers.len();
        for back in 1..=self.count {
            let marker = &self.markers[(self.head + len - back) % len];
            if marker.frame <= frame || back == self.count {
                let elapsed = (frame - marker.frame).max(0) as f64 * marker.step;
                return Some(Reading {
                    song_id: marker.song_id.clone(),
                    serial: marker.serial,
                    position: marker.position + elapsed,
                    is_moving: marker.step > 0.0,
                });
            }
        }
        None
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.head = 0;
    }
}

/// Everything the mixer decides with, behind its one lock.
pub struct MixerState {
    pub rate: u32,
    /// What is playing: the current track and its gapless continuation.
    pub active: Option<Voice>,
    /// Ready for the planned fade: the track it brings in, and its continuation.
    pub incoming: Option<Voice>,
    /// Fading out under the active voice.
    pub fading: Vec<Voice>,
    /// The fade from the active voice's current track into `incoming`'s, if one is planned.
    pub plan: Option<FadePlan>,
    /// Playback speed, pitch preserved; multiplies every voice's own tempo.
    pub speed: f64,
    /// The sleep timer's fade. Multiplies with any crossfade, never replaces it.
    pub volume: f32,
    /// Where to copy what the active voice plays, for the visualiser.
    pub spectrum: Option<Arc<Mutex<SampleBuffer>>>,
    /// Frames written to the output since it opened.
    pub written_frames: i64,
    /// Sources finished with on the render thread, let go by the queue output.
    pub released: Vec<Arc<TrackSource>>,
    /// Lines for Diagnostics, collected here and recorded by the queue output.
    pub notes: Vec<String>,
    /// Whether the active voice's track was moving at the end of the last buffer.
    pub is_stalled: bool,
    pub timeline: Timeline,
    voice_left: Vec<f32>,
    voice_right: Vec<f32>,
    mix_left: Vec<f32>,
    mix_right: Vec<f32>,
    applied_volume: f32,
}

impl MixerState {
    pub fn new(rate: u32) -> Self {
        MixerState {
            rate,
            active: None,
            incoming: None,
            fading: Vec::new(),
            plan: None,
            speed: 1.0,
            volume: 1.0,
            spectrum: None,
            written_frames: 0,
            released: Vec::with_capacity(32),
            notes: Vec::with_capacity(16),
            is_stalled: false,
            timeline: Timeline::default(),
            voice_left: vec![0.0; 16_384],
            voice_right: vec![0.0; 16_384],
            mix_left: vec![0.0; 16_384],
            mix_right: vec![0.0; 16_384],
            applied_volume: 1.0,
        }
    }

    fn ensure_capacity(&mut self, frames: usize) {
        if frames > self.mix_left.len() {
            for b in [
                &mut self.voice_left,
                &mut self.voice_right,
                &mut self.mix_left,
                &mut self.mix_right,
            ] {
                b.resize(frames, 0.0);
            }
        }
    }

    /// Fills `frames` interleaved stereo frames.
    pub fn render(&mut self, output: &mut [f32], frames: usize) {
        self.ensure_capacity(frames);
        for v in &mut self.mix_left[..frames] {
            *v = 0.0;
        }
        for v in &mut self.mix_right[..frames] {
            *v = 0.0;
        }
        let mut cursor = 0;
        while cursor < frames {
            if self.begin_fade_if_due() {
                continue;
            }
            let segment = (frames - cursor).min(self.frames_until_fade().unwrap_or(frames)).max(1);
            self.render_segment(cursor, segment);
            cursor += segment;
        }
        // The sleep timer's fade, ramped across the buffer so a step is never a click.
        let start = self.applied_volume;
        let end = self.volume;
        let step = (end - start) / frames as f32;
        for i in 0..frames {
            let gain = start + step * (i + 1) as f32;
            output[i * 2] = self.mix_left[i] * gain;
            output[i * 2 + 1] = self.mix_right[i] * gain;
        }
        self.applied_volume = end;
        self.written_frames += frames as i64;
    }

    /// The active voice and anything fading out, for `count` frames from `offset`.
    fn render_segment(&mut self, offset: usize, count: usize) {
        if let Some(mut active) = self.active.take() {
            self.render_voice(&mut active, offset, count, true);
            if active.sources.is_empty() {
                // Ran out before its fade point, or with nothing planned at all.
                if let Some(incoming) = self.incoming.take() {
                    self.active = Some(incoming);
                    self.plan = None;
                } else {
                    self.timeline
                        .append(self.written_frames + (offset + count) as i64, None, 0.0, 0.0);
                }
            } else {
                self.active = Some(active);
            }
        } else {
            self.timeline
                .append(self.written_frames + offset as i64, None, 0.0, 0.0);
        }
        let mut fading = std::mem::take(&mut self.fading);
        for voice in fading.iter_mut() {
            self.render_voice(voice, offset, count, false);
        }
        fading.retain_mut(|voice| {
            if voice.is_silent_for_good() {
                self.released.append(&mut voice.sources);
                false
            } else {
                true
            }
        });
        self.fading = fading;
    }

    fn render_voice(&mut self, voice: &mut Voice, offset: usize, count: usize, is_current: bool) {
        let tempo = voice.advance_tempo(count);
        let mut produced = 0;
        let mut stalled = false;
        while produced < count {
            let Some(source) = voice.sources.first().cloned() else {
                break;
            };
            if is_current {
                self.timeline.append(
                    self.written_frames + (offset + produced) as i64,
                    Some(&source),
                    source.position(),
                    tempo * self.speed / self.rate as f64,
                );
            }
            let got = source.pull(
                &mut self.voice_left[produced..count],
                &mut self.voice_right[produced..count],
                tempo * self.speed,
            );
            produced += got;
            if source.is_exhausted() {
                // A track whose server stopped answering is held where it ran dry, not
                // joined past: the next one would fail the same way.
                if source.is_unreachable() {
                    stalled = true;
                    break;
                }
                // The gapless join: the next track carries on in this same buffer.
                self.released.push(voice.sources.remove(0));
                continue;
            }
            if produced < count {
                stalled = true;
                break;
            }
        }
        if is_current {
            self.is_stalled = stalled;
            if stalled {
                if let Some(source) = voice.sources.first() {
                    self.timeline.append(
                        self.written_frames + (offset + produced) as i64,
                        Some(source),
                        source.position(),
                        0.0,
                    );
                }
            }
            if produced > 0 {
                if let Some(spectrum) = self.spectrum.as_ref() {
                    if let Ok(mut buffer) = spectrum.try_lock() {
                        buffer.sample_rate = self.rate as f64;
                        buffer.write(&self.voice_left[..produced]);
                    }
                }
            }
        }
        let (vl, vr) = (&self.voice_left[..count], &self.voice_right[..count]);
        let (ml, mr) = (
            &mut self.mix_left[offset..offset + count],
            &mut self.mix_right[offset..offset + count],
        );
        voice.mix(vl, vr, produced, count, ml, mr);
    }

    /// Where the planned fade starts, in the outgoing track's seconds: the beat it was
    /// matched to, or its fade point counted back from the end.
    fn trigger(plan: &FadePlan, source: &TrackSource) -> Option<f64> {
        if let Some(beats) = &plan.beats {
            return Some(beats.start);
        }
        let duration = source.duration();
        (duration > 0.0).then(|| duration - plan.overlap)
    }

    /// Frames of the active voice until its fade is due, so a buffer can be split there.
    fn frames_until_fade(&self) -> Option<usize> {
        let plan = self.plan.as_ref()?;
        self.incoming.as_ref()?;
        let active = self.active.as_ref()?;
        let source = active.sources.first()?;
        if source.serial != plan.outgoing_serial {
            return None;
        }
        let trigger = Self::trigger(plan, source)?;
        let seconds = (trigger - source.position()) / (active.tempo * self.speed).max(0.1);
        Some(((seconds * self.rate as f64).ceil() as i64).max(1) as usize)
    }

    /// Starts the planned fade if the active voice has reached it. True when it did.
    fn begin_fade_if_due(&mut self) -> bool {
        let (Some(plan), Some(active)) = (self.plan.clone(), self.active.as_ref()) else {
            return false;
        };
        if self.incoming.is_none() {
            return false;
        }
        let Some(source) = active.sources.first().cloned() else {
            return false;
        };
        if source.serial != plan.outgoing_serial {
            return false;
        }
        let Some(trigger) = Self::trigger(&plan, &source) else {
            return false;
        };
        if source.position() < trigger - 0.5 / self.rate as f64 {
            return false;
        }
        let mut plan = plan;
        if let Some(beats) = plan.beats.clone() {
            if let Some(reason) = self.beat_match_problem(&beats, &source) {
                // The plain fade goes ahead in its place, at its own point.
                self.notes.push(format!("beat-matched start skipped: {reason}"));
                plan.beats = None;
                self.plan = Some(plan);
                return true;
            }
        }
        let mut incoming = self.incoming.take().expect("checked above");
        let mut active = self.active.take().expect("checked above");
        let seconds = if let Some(beats) = &plan.beats {
            let s = (beats.overlap() / self.speed).max(MINIMUM_OVERLAP);
            incoming.tempo = beats.rate;
            incoming.ease_after = Some((
                (s * self.rate as f64) as i64,
                (beats.ease_out / self.speed * self.rate as f64) as usize,
            ));
            s
        } else {
            (source.duration() - source.position()).max(MINIMUM_OVERLAP)
        };
        let length = ((seconds * self.rate as f64) as usize).max(1);
        active.fade(0.0, length, Curve::EqualPowerOut);
        incoming.gain = 0.0;
        incoming.fade(1.0, length, Curve::EqualPowerIn);
        self.fading.push(active);
        self.active = Some(incoming);
        self.plan = None;
        true
    }

    /// Why a beat-matched start cannot be made now, or `None` when it can.
    fn beat_match_problem(&self, beats: &BeatPlan, outgoing: &TrackSource) -> Option<String> {
        let active = self.active.as_ref()?;
        if active.ease_after.is_some() || active.tempo != 1.0 {
            return Some("the outgoing track is still easing its tempo".into());
        }
        if !outgoing.knows_duration() || (outgoing.duration() - beats.outgoing_duration).abs() > 0.5 {
            return Some(format!(
                "the outgoing track is {:.1} s here, {:.1} s analysed",
                outgoing.duration(),
                beats.outgoing_duration
            ));
        }
        let ready = self
            .incoming
            .as_ref()
            .and_then(|v| v.sources.first())
            .is_some_and(|s| s.is_ready() && !s.did_fail());
        if !ready {
            return Some("the incoming track is not ready".into());
        }
        None
    }

    /// What is heard at `frame`.
    pub fn heard(&self, frame: i64) -> Option<Reading> {
        self.timeline.reading(frame)
    }

    /// Every source the mixer holds.
    pub fn all_sources(&self) -> Vec<Arc<TrackSource>> {
        let mut all: Vec<Arc<TrackSource>> = Vec::new();
        if let Some(v) = &self.active {
            all.extend(v.sources.iter().cloned());
        }
        if let Some(v) = &self.incoming {
            all.extend(v.sources.iter().cloned());
        }
        for v in &self.fading {
            all.extend(v.sources.iter().cloned());
        }
        all.extend(self.released.iter().cloned());
        all
    }

    /// Every track back to its own tempo at once: for a seek, a pause, or anything else
    /// that ends the matched part of a transition early.
    pub fn settle_tempo(&mut self) {
        for voice in [self.active.as_mut(), self.incoming.as_mut()].into_iter().flatten() {
            voice.tempo = 1.0;
            voice.ease_after = None;
        }
    }
}
