//! Speed without pitch, for one track. (Swift on Linux: `Stretcher`, Rubber Band; on the
//! phone, `AVPlayerItem.audioTimePitchAlgorithm = .spectral`. Here: Signalsmith Stretch,
//! which builds for both, so the phone and the desktop sound the same.)
//!
//! It carries both reasons a track plays at another speed -- the 0.5-2x speed control, and
//! a beat-matched fade's incoming track running at the outgoing one's tempo and easing back
//! -- so its ratio changes while it runs.
//!
//! Created only when a track first needs a speed other than 1, and kept for the rest of
//! that track: switching back to the raw samples part way would be a seam. The start is
//! primed and the processing delay dropped, so the first sample out is the first sample in
//! -- which is what lets a beat-matched start land where it was planned.
//!
//! Render thread only.

use signalsmith_stretch::Stretch;

pub struct Stretcher {
    stretch: Stretch,
    rate: u32,
    /// Output frames still to drop at the start: the processing delay.
    discard: usize,
    /// Fractional input frames owed, so a long run at 1.37x consumes exactly 1.37x.
    owed: f64,
    input: Vec<f32>,
    output: Vec<f32>,
    /// Planar input, grown once to the largest request and kept.
    scratch_left: Vec<f32>,
    scratch_right: Vec<f32>,
    flushed: bool,
    finished: bool,
}

impl Stretcher {
    pub fn new(rate: u32) -> Self {
        let mut stretch = Stretch::preset_default(2, rate);
        let input_latency = stretch.input_latency();
        // History before the first sample, so the output starts aligned with it.
        let silence = vec![0f32; input_latency * 2];
        stretch.seek(&silence, 1.0);
        let discard = stretch.output_latency();
        Stretcher {
            stretch,
            rate,
            discard,
            owed: 0.0,
            input: Vec::with_capacity(4096 * 8 * 2),
            output: Vec::with_capacity(4096 * 2),
            scratch_left: vec![0.0; 4096 * 8],
            scratch_right: vec![0.0; 4096 * 8],
            flushed: false,
            finished: false,
        }
    }

    /// Seconds of the source between what has been fed and what is coming out now.
    pub fn latency_seconds(&self, tempo: f64) -> f64 {
        (self.stretch.input_latency() as f64 + self.stretch.output_latency() as f64 * tempo) / self.rate as f64
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Up to `left.len()` frames at `tempo`, reading the source through `read` (planar, into
    /// the two slices, returning frames read; `ended` says whether the source has no more).
    /// Fewer means the source ran dry: a stall, or the end.
    pub fn pull(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        tempo: f64,
        mut read: impl FnMut(&mut [f32], &mut [f32]) -> usize,
        ended: impl Fn() -> bool,
    ) -> usize {
        let count = left.len();
        let tempo = tempo.clamp(0.25, 4.0);
        let mut produced = 0;
        while produced < count && !self.finished {
            let want_out = (count - produced).min(4096);
            let exact = want_out as f64 * tempo + self.owed;
            let want_in = exact.floor() as usize;
            if self.scratch_left.len() < want_in {
                self.scratch_left.resize(want_in, 0.0);
                self.scratch_right.resize(want_in, 0.0);
            }
            let got = if want_in > 0 {
                read(&mut self.scratch_left[..want_in], &mut self.scratch_right[..want_in])
            } else {
                0
            };
            let out_frames;
            if got < want_in {
                if got == 0 && ended() {
                    // The end: whatever is still inside comes out, once.
                    if !self.flushed {
                        self.flushed = true;
                        let tail = self.stretch.output_latency();
                        self.output.clear();
                        self.output.resize(tail * 2, 0.0);
                        self.stretch.flush(&mut self.output);
                        produced += self.emit(tail, &mut left[produced..], &mut right[produced..]);
                    }
                    self.finished = true;
                    break;
                }
                if got == 0 {
                    break;
                }
                out_frames = ((got as f64 - self.owed.min(got as f64)) / tempo).floor().max(1.0) as usize;
                self.owed = 0.0;
            } else {
                out_frames = want_out;
                self.owed = exact - want_in as f64;
            }
            self.input.clear();
            for i in 0..got {
                self.input.push(self.scratch_left[i]);
                self.input.push(self.scratch_right[i]);
            }
            self.output.clear();
            self.output.resize(out_frames * 2, 0.0);
            self.stretch.process(&self.input, &mut self.output);
            produced += self.emit(out_frames, &mut left[produced..], &mut right[produced..]);
            if got < want_in {
                break;
            }
        }
        produced
    }

    /// Copies `frames` of the interleaved output out, after any frames still to drop.
    fn emit(&mut self, frames: usize, left: &mut [f32], right: &mut [f32]) -> usize {
        let drop = self.discard.min(frames);
        self.discard -= drop;
        let n = (frames - drop).min(left.len());
        for i in 0..n {
            left[i] = self.output[(drop + i) * 2];
            right[i] = self.output[(drop + i) * 2 + 1];
        }
        n
    }
}
