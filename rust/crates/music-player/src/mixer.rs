use std::sync::{Arc, Mutex};

use crate::bass::{Handover, Side, Timing};
use crate::beatmatch::Plan as BeatPlan;
use crate::clip::Meter;
use crate::dsp::sweet_fades::MINIMUM_OVERLAP;
use crate::dsp::{DspStore, Enhancer};
use crate::sample_buffer::SampleBuffer;
use crate::source::TrackSource;

#[derive(Debug, Clone, PartialEq)]
pub struct FadePlan {
    pub outgoing_serial: u64,
    pub incoming_id: String,
    pub overlap: f64,
    pub beats: Option<BeatPlan>,
    pub plain_because: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Linear,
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

impl Ramp {
    fn gain_after(&self, frames: usize) -> f32 {
        let fraction = (self.done + frames).min(self.length) as f32 / self.length as f32;
        let shaped = match self.curve {
            Curve::Linear => fraction,
            Curve::EqualPowerIn => (fraction * std::f32::consts::FRAC_PI_2).sin(),
            Curve::EqualPowerOut => 1.0 - (fraction * std::f32::consts::FRAC_PI_2).cos(),
        };
        self.from + (self.to - self.from) * shaped
    }
}

pub struct Voice {
    pub sources: Vec<Arc<TrackSource>>,
    pub gain: f32,
    pub tempo: f64,
    pub ease_after: Option<(i64, usize)>,
    pub meter: Option<Meter>,
    ramp: Option<Ramp>,
    ease: Option<(f64, usize, usize)>,
    bass: Option<Handover>,
}

impl Voice {
    fn can_make(&self, frames: usize, speed: f64) -> bool {
        const STRETCHER_READS_AHEAD: f64 = 4_096.0;
        let pace = self.tempo.max(1.0) * speed;
        let wanted = frames as f64 * pace + if pace == 1.0 { 0.0 } else { STRETCHER_READS_AHEAD };
        let mut decoded = 0;
        for source in &self.sources {
            decoded += source.frames_decoded();
            if decoded as f64 >= wanted {
                return true;
            }
            if !source.is_decoded_to_the_end() {
                return false;
            }
        }
        true
    }

    pub fn new(sources: Vec<Arc<TrackSource>>) -> Self {
        Voice {
            sources,
            gain: 1.0,
            tempo: 1.0,
            ease_after: None,
            meter: None,
            ramp: None,
            ease: None,
            bass: None,
        }
    }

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

    fn add(&mut self, left: f32, right: f32, mix_left: &mut f32, mix_right: &mut f32) {
        let (left, right) = (left * self.gain, right * self.gain);
        *mix_left += left;
        *mix_right += right;
        if let Some(meter) = self.meter.as_mut() {
            meter.hear(left, right);
        }
    }

    fn hand_over_bass(&mut self, left: &mut [f32], right: &mut [f32], count: usize) {
        let (ramp, gain) = (self.ramp, self.gain);
        let Some(bass) = self.bass.as_mut() else { return };
        let produced = left.len();
        bass.process(left, right, |frame| ramp.map_or(gain, |r| r.gain_after(frame + 1)));
        bass.skip(count - produced);
        if ramp.is_none() && bass.is_over() {
            self.bass = None;
        }
    }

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
                    self.add(left[i], right[i], &mut mix_left[i], &mut mix_right[i]);
                }
            }
            return;
        };
        for i in 0..count {
            self.gain = ramp.gain_after(1);
            ramp.done = (ramp.done + 1).min(ramp.length);
            if i < produced {
                self.add(left[i], right[i], &mut mix_left[i], &mut mix_right[i]);
            }
        }
        self.ramp = if ramp.done >= ramp.length { None } else { Some(ramp) };
    }
}

/// A track is the source playing it, not only its song id: the same song queued twice in a
/// row is two sources with one id. A fixed ring; a marker that only continues the previous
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

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub song_id: Option<String>,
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

pub struct MixerState {
    pub rate: u32,
    pub active: Option<Voice>,
    pub incoming: Option<Voice>,
    pub fading: Vec<Voice>,
    pub plan: Option<FadePlan>,
    pub speed: f64,
    pub volume: f32,
    pub spectrum: Option<Arc<Mutex<SampleBuffer>>>,
    pub shows_spectrum: bool,
    pub sound_settings: Option<Arc<DspStore>>,
    enhancer: Option<Enhancer>,
    pub written_frames: i64,
    pub released: Vec<Arc<TrackSource>>,
    pub notes: Vec<String>,
    pub is_stalled: bool,
    beat_matched: Option<std::ops::Range<i64>>,
    bass: Option<Timing>,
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
            shows_spectrum: true,
            sound_settings: None,
            enhancer: None,
            written_frames: 0,
            released: Vec::with_capacity(32),
            notes: Vec::with_capacity(16),
            is_stalled: false,
            beat_matched: None,
            bass: None,
            timeline: Timeline::default(),
            voice_left: vec![0.0; 16_384],
            voice_right: vec![0.0; 16_384],
            mix_left: vec![0.0; 16_384],
            mix_right: vec![0.0; 16_384],
            applied_volume: 1.0,
        }
    }

    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
        self.enhancer = self
            .sound_settings
            .clone()
            .map(|settings| Enhancer::new(settings, rate));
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
            if self.begin_fade_if_due(self.written_frames + cursor as i64) {
                continue;
            }
            let until_bass = self.frames_until_bass_changes_hands();
            let segment = (frames - cursor)
                .min(self.frames_until_fade().unwrap_or(frames))
                .min(until_bass.unwrap_or(frames))
                .max(1);
            self.render_segment(cursor, segment);
            cursor += segment;
        }
        if let Some(enhancer) = self.enhancer.as_mut() {
            enhancer.process(&mut self.mix_left[..frames], &mut self.mix_right[..frames]);
        }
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

    fn render_segment(&mut self, offset: usize, count: usize) {
        if let Some(mut active) = self.active.take() {
            self.render_voice(&mut active, offset, count, true);
            if active.sources.is_empty() {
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
            if stalled && let Some(source) = voice.sources.first() {
                self.timeline.append(
                    self.written_frames + (offset + produced) as i64,
                    Some(source),
                    source.position(),
                    0.0,
                );
            }
            if produced > 0
                && self.shows_spectrum
                && let Some(spectrum) = self.spectrum.as_ref()
                && let Ok(mut buffer) = spectrum.try_lock()
            {
                buffer.sample_rate = self.rate as f64;
                buffer.write(&self.voice_left[..produced]);
            }
        }
        voice.hand_over_bass(
            &mut self.voice_left[..produced],
            &mut self.voice_right[..produced],
            count,
        );
        let (vl, vr) = (&self.voice_left[..count], &self.voice_right[..count]);
        let (ml, mr) = (
            &mut self.mix_left[offset..offset + count],
            &mut self.mix_right[offset..offset + count],
        );
        voice.mix(vl, vr, produced, count, ml, mr);
    }

    /// Whether the next `frames` can be made with no song running dry in them.
    pub fn can_make(&self, frames: usize) -> bool {
        let starts_a_fade = self.frames_until_fade().is_some_and(|left| left <= frames);
        let incoming = self.incoming.iter().filter(|_| starts_a_fade);
        self.active
            .iter()
            .chain(incoming)
            .chain(&self.fading)
            .all(|voice| voice.can_make(frames, self.speed))
    }

    fn trigger(plan: &FadePlan, source: &TrackSource) -> Option<f64> {
        if let Some(beats) = &plan.beats {
            return Some(beats.start);
        }
        let duration = source.duration();
        (duration > 0.0).then_some(duration - plan.overlap)
    }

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

    fn begin_fade_if_due(&mut self, at: i64) -> bool {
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
        if let Some(beats) = plan.beats.clone()
            && let Some(reason) = self.beat_match_problem(&beats, &source)
        {
            self.notes.push(format!("beat-matched start skipped: {reason}"));
            plan.beats = None;
            self.plan = Some(plan);
            return true;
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
        if let Some(beats) = &plan.beats {
            self.beat_matched = Some(at..at + length as i64);
            let timing = Timing::new(beats, length);
            active.bass = Some(Handover::new(Side::Gives, &timing, self.rate));
            incoming.bass = Some(Handover::new(Side::Takes, &timing, self.rate));
            self.bass = Some(timing);
        }
        active.fade(0.0, length, Curve::EqualPowerOut);
        incoming.gain = 0.0;
        incoming.fade(1.0, length, Curve::EqualPowerIn);
        self.fading.push(active);
        self.active = Some(incoming);
        self.plan = None;
        true
    }

    fn frames_until_bass_changes_hands(&mut self) -> Option<usize> {
        let mut timing = self.bass.take()?;
        let takes = self.active.as_mut()?.bass.as_mut()?;
        let Some(gives) = self.fading.iter_mut().find_map(|v| v.bass.as_mut()) else {
            takes.take_now();
            return None;
        };
        while timing.frames_until_next(gives) == Some(0) {
            timing.decide(gives, takes);
        }
        let until = timing.frames_until_next(gives)?;
        self.bass = Some(timing);
        Some(until)
    }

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

    pub fn is_beat_matching(&self, frame: i64) -> bool {
        self.beat_matched.as_ref().is_some_and(|fade| fade.contains(&frame))
    }

    pub fn heard(&self, frame: i64) -> Option<Reading> {
        self.timeline.reading(frame)
    }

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

    pub fn meters(&mut self) -> impl Iterator<Item = (u64, &mut Meter)> {
        let voices = self.active.iter_mut().chain(&mut self.incoming).chain(&mut self.fading);
        voices.filter_map(|voice| Some((voice.sources.first()?.serial, voice.meter.as_mut()?)))
    }

    pub fn settle_tempo(&mut self) {
        self.beat_matched = None;
        for voice in [self.active.as_mut(), self.incoming.as_mut()].into_iter().flatten() {
            voice.tempo = 1.0;
            voice.ease_after = None;
        }
    }
}
