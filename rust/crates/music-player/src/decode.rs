//! One track, decoded to planar 32-bit float stereo at the output's rate.
//!
//! (Swift on Linux: `AudioDecoder`, FFmpeg + swresample. Here: symphonia, which is pure Rust
//! and so the same decoder on the phone as on the desktop, and rubato.)
//!
//! - FLAC, MP3, AAC and ALAC in M4A, Ogg Vorbis and WAV, from a file or an HTTP stream,
//!   opened the same way.
//! - **Gapless**: the demuxer is asked to trim encoder delay and padding (MP3's LAME header,
//!   MP4's edit list), and the resampler's own delay is cut from the start and its tail
//!   flushed at the end, so the samples out are exactly the track's samples, no more and no
//!   fewer, and one track's last sample can meet the next one's first.
//! - **Mono** is resampled as mono and copied into both channels, so a mono recording is
//!   exactly as loud as its stereo neighbours (an upmix would put it at -3 dB).
//! - **Seeking is exact**: the demuxer lands on a packet boundary at or before the target,
//!   and what comes before the target is decoded and dropped. A beat-matched start that
//!   lands a few hundred milliseconds early would land wrong.
//!
//! Not shared between threads: each decoder belongs to one track's decoding thread.

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};
use symphonia::core::audio::{AudioBufferRef, SampleBuffer};
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};

use crate::flac_skip::FlacPictureSkip;
use crate::http::{self, HttpFailure, HttpSource};
use crate::track::MediaLocation;

/// Why a track could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeFailure {
    /// The bytes or the container would not open, or a read failed for what the file holds.
    Open(String),
    /// A stream that failed for want of a server -- no answer, a refused or dropped
    /// connection, a 5xx -- rather than for what it holds. Worth trying again; not worth
    /// skipping, since every other stream from that server fails the same way.
    Unreachable(String),
    /// No audio track in it.
    NoAudio,
    /// No decoder for its codec.
    Codec(String),
    /// Let go on purpose.
    Cancelled,
}

impl DecodeFailure {
    pub fn is_unreachable(&self) -> bool {
        matches!(self, DecodeFailure::Unreachable(_))
    }
}

impl std::fmt::Display for DecodeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeFailure::Open(why) => write!(f, "could not read it: {why}"),
            DecodeFailure::Unreachable(why) => write!(f, "{why}"),
            DecodeFailure::NoAudio => write!(f, "no audio in it"),
            DecodeFailure::Codec(why) => write!(f, "no decoder for it: {why}"),
            DecodeFailure::Cancelled => write!(f, "cancelled"),
        }
    }
}

/// A symphonia error, sorted: what the network did is unreachable, the rest is the file's.
fn failure_from(error: SymphoniaError) -> DecodeFailure {
    match error {
        SymphoniaError::IoError(e) => match http::failure_of(&e) {
            Some(HttpFailure::Unreachable(why)) => DecodeFailure::Unreachable(why),
            Some(HttpFailure::Refused(why)) => DecodeFailure::Open(why),
            Some(HttpFailure::Cancelled) => DecodeFailure::Cancelled,
            None => DecodeFailure::Open(e.to_string()),
        },
        SymphoniaError::Unsupported(what) => DecodeFailure::Codec(what.to_string()),
        other => DecodeFailure::Open(other.to_string()),
    }
}

/// Planar stereo frames of one call, valid until the next.
pub struct Chunk<'a> {
    pub left: &'a [f32],
    pub right: &'a [f32],
}

impl Chunk<'_> {
    pub fn len(&self) -> usize {
        self.left.len()
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }
}

/// The resampler for one track, with its delay cut from the start and its tail flushed at
/// the end: a track of n source frames comes out as exactly round(n * out / in) frames.
pub struct Resample {
    fft: Fft<f32>,
    channels: usize,
    ratio: f64,
    /// Interleaved source frames waiting for a full chunk.
    pending: Vec<f32>,
    input: Vec<f32>,
    output: Vec<f32>,
    /// Output frames still to drop at the start (the resampler's delay).
    to_drop: usize,
    frames_in: u64,
    frames_out: u64,
}

impl Resample {
    pub fn new(from: u32, to: u32, channels: usize) -> Option<Self> {
        let fft = Fft::<f32>::new(from as usize, to as usize, 1024, channels, FixedSync::Input).ok()?;
        Self::with(fft, from, to, channels)
    }

    /// For listening to the very top of the band rather than for low delay: one large FFT
    /// block, whose anti-aliasing filter passes to within a fraction of a percent of the
    /// new Nyquist frequency (the player's small blocks roll off from about 92%).
    pub fn new_sharp(from: u32, to: u32, channels: usize) -> Option<Self> {
        let fft = Fft::<f32>::new_custom(
            from as usize,
            to as usize,
            16_384,
            1,
            channels,
            rubato::WindowFunction::BlackmanHarris2,
            FixedSync::Input,
        )
        .ok()?;
        Self::with(fft, from, to, channels)
    }

    fn with(fft: Fft<f32>, from: u32, to: u32, channels: usize) -> Option<Self> {
        let chunk = fft.input_frames_max();
        let delay = fft.output_delay();
        let max_out = fft.output_frames_max();
        Some(Resample {
            fft,
            channels,
            ratio: to as f64 / from as f64,
            pending: Vec::with_capacity(chunk * channels * 2),
            input: vec![0.0; chunk * channels],
            output: vec![0.0; max_out * channels],
            to_drop: delay,
            frames_in: 0,
            frames_out: 0,
        })
    }

    fn reset(&mut self) {
        self.fft.reset();
        self.pending.clear();
        self.to_drop = self.fft.output_delay();
        self.frames_in = 0;
        self.frames_out = 0;
    }

    /// Takes interleaved source frames; appends whatever output is ready to `out`.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        self.frames_in += (samples.len() / self.channels) as u64;
        self.pending.extend_from_slice(samples);
        loop {
            let need = self.fft.input_frames_next();
            if self.pending.len() < need * self.channels {
                break;
            }
            let take = need * self.channels;
            self.input[..take].copy_from_slice(&self.pending[..take]);
            self.pending.drain(..take);
            self.run(need, None, out);
        }
    }

    /// The end of the track: everything still inside comes out, cut to the exact length.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let expected = (self.frames_in as f64 * self.ratio).round() as u64;
        let mut guard = 0;
        while self.frames_out < expected && guard < 64 {
            guard += 1;
            let need = self.fft.input_frames_next();
            let have = self.pending.len() / self.channels;
            let partial = have.min(need);
            for v in self.input.iter_mut() {
                *v = 0.0;
            }
            self.input[..partial * self.channels].copy_from_slice(&self.pending[..partial * self.channels]);
            self.pending.drain(..partial * self.channels);
            let before = out.len();
            self.run(need, Some(partial), out);
            // Past the expected length is the zeros we fed: cut there.
            let over = self.frames_out.saturating_sub(expected) as usize;
            if over > 0 {
                let new_len = out
                    .len()
                    .saturating_sub(over * self.channels)
                    .max(before.min(out.len()));
                out.truncate(new_len);
                self.frames_out = expected;
            }
        }
    }

    fn run(&mut self, frames: usize, partial: Option<usize>, out: &mut Vec<f32>) {
        let input = match InterleavedSlice::new(&self.input[..], self.channels, frames) {
            Ok(i) => i,
            Err(_) => return,
        };
        let capacity = self.output.len() / self.channels;
        let mut output = match InterleavedSlice::new_mut(&mut self.output[..], self.channels, capacity) {
            Ok(o) => o,
            Err(_) => return,
        };
        let mut indexing = Indexing::new();
        indexing.partial_len = partial;
        let Ok((_, written)) = self.fft.process_into_buffer(&input, &mut output, Some(&indexing)) else {
            return;
        };
        let drop = self.to_drop.min(written);
        self.to_drop -= drop;
        let keep = written - drop;
        out.extend_from_slice(&self.output[drop * self.channels..written * self.channels]);
        self.frames_out += keep as u64;
    }
}

/// One track's decoder.
/// Below this a sample rate is a placeholder, not a rate.
const LOWEST_RATE: u32 = 4_000;

/// The source's sample rate: the decoder's own where it has one, as a container can carry a
/// wrong one in its track header while the codec's configuration is right (MP4 keeps it in
/// 16 bits, so ALAC above 65,535 Hz has 0 or 1 there); else the header's.
fn source_rate(header: Option<u32>, decoder: u32) -> Result<u32, DecodeFailure> {
    [decoder, header.unwrap_or(0)]
        .into_iter()
        .find(|rate| *rate >= LOWEST_RATE)
        .ok_or_else(|| DecodeFailure::Codec(format!("no sample rate: the header says {header:?}")))
}

/// What a track's file holds, as its decoder found it.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFormat {
    /// The codec's short name: "flac", "alac", "mp3", "aac", "vorbis", "pcm_s16le"...
    pub codec: String,
    /// Whether the codec keeps every sample as it was recorded.
    pub lossless: bool,
    pub sample_rate: u32,
    /// Bits a sample; `None` for a lossy codec, which has no such thing.
    pub bits: Option<u32>,
    pub channels: usize,
}

impl SourceFormat {
    fn of(params: &symphonia::core::codecs::CodecParameters, sample_rate: u32) -> Self {
        let codec = symphonia::default::get_codecs()
            .get_codec(params.codec)
            .map(|d| d.short_name.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let lossless = codec.starts_with("pcm") || matches!(codec.as_str(), "flac" | "alac" | "wavpack");
        SourceFormat {
            lossless,
            sample_rate,
            bits: lossless
                .then(|| params.bits_per_sample.or(params.bits_per_coded_sample))
                .flatten(),
            channels: params.channels.map(|c| c.count()).unwrap_or(2),
            codec,
        }
    }
}

pub struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    source_rate: u32,
    output_rate: u32,
    source: SourceFormat,
    /// 1 for a mono source, else 2 (more than two are folded to the front pair).
    source_channels: usize,
    duration: Option<f64>,
    resample: Option<Resample>,
    /// Source frames still to drop after a seek, counted from the next decoded packet.
    discard: u64,
    /// Seconds: drop everything before this (for a source that cannot seek and reads
    /// forward instead).
    skip_until: Option<f64>,
    /// Seconds into the track of the next source frame decoded.
    clock: f64,
    at_end: bool,
    seekable: bool,
    interleaved: Vec<f32>,
    resampled: Vec<f32>,
    left: Vec<f32>,
    right: Vec<f32>,
    sample_buffer: Option<SampleBuffer<f32>>,
}

impl Decoder {
    /// Opens a track from wherever it is.
    pub fn open(location: &MediaLocation, output_rate: u32, cancelled: Arc<AtomicBool>) -> Result<Self, DecodeFailure> {
        let mut hint = Hint::new();
        let (source, seekable): (Box<dyn MediaSource>, bool) = if location.is_local || is_path(&location.url) {
            let path = local_path(&location.url);
            if let Some(ext) = Path::new(&path).extension().and_then(|e| e.to_str()) {
                hint.with_extension(ext);
            }
            let file = File::open(&path).map_err(|e| DecodeFailure::Open(format!("{path}: {e}")))?;
            (Box::new(FlacPictureSkip::new(ReadOnlyFile(file))), true)
        } else {
            let source = HttpSource::open(&location.url, cancelled).map_err(|f| match f {
                HttpFailure::Unreachable(why) => DecodeFailure::Unreachable(why),
                HttpFailure::Refused(why) => DecodeFailure::Open(why),
                HttpFailure::Cancelled => DecodeFailure::Cancelled,
            })?;
            let mime = location.mime_type.clone().or_else(|| source.content_type.clone());
            if let Some(mime) = mime.as_deref() {
                hint.mime_type(mime);
                if let Some(ext) = extension_for(mime) {
                    hint.with_extension(ext);
                }
            }
            let seekable = source.is_seekable();
            (Box::new(FlacPictureSkip::new(source)), seekable)
        };
        let stream = MediaSourceStream::new(source, MediaSourceStreamOptions { buffer_len: 64 * 1024 });
        let options = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let probed = symphonia::default::get_probe()
            .format(&hint, stream, &options, &MetadataOptions::default())
            .map_err(failure_from)?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
            .ok_or(DecodeFailure::NoAudio)?;
        let params = track.codec_params.clone();
        let track_id = track.id;
        let decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .map_err(failure_from)?;
        let source_rate = source_rate(params.sample_rate, decoder.last_decoded().spec().rate)?;
        let source_channels = match params.channels.map(|c| c.count()) {
            Some(1) => 1,
            _ => 2,
        };
        let time_base = params.time_base.or_else(|| Some(TimeBase::new(1, source_rate)));
        let duration = match (params.n_frames, time_base) {
            (Some(frames), Some(tb)) if frames > 0 => {
                let t = tb.calc_time(frames);
                Some(t.seconds as f64 + t.frac)
            }
            _ => None,
        };
        let source = SourceFormat::of(&params, source_rate);
        let resample = if source_rate != output_rate {
            Some(
                Resample::new(source_rate, output_rate, source_channels)
                    .ok_or_else(|| DecodeFailure::Codec(format!("cannot resample {source_rate} Hz")))?,
            )
        } else {
            None
        };
        Ok(Decoder {
            format,
            decoder,
            track_id,
            time_base,
            source_rate,
            output_rate,
            source,
            source_channels,
            duration,
            resample,
            discard: 0,
            skip_until: None,
            clock: 0.0,
            at_end: false,
            seekable,
            interleaved: Vec::new(),
            resampled: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
            sample_buffer: None,
        })
    }

    /// Seconds, from the container when it says; `None` for a stream that does not.
    pub fn duration(&self) -> Option<f64> {
        self.duration
    }

    pub fn source_format(&self) -> &SourceFormat {
        &self.source
    }

    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// The next decoded frames, or `None` at the end of the track.
    pub fn next_chunk(&mut self) -> Result<Option<Chunk<'_>>, DecodeFailure> {
        loop {
            if self.at_end {
                return Ok(None);
            }
            self.resampled.clear();
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == io::ErrorKind::UnexpectedEof && http::failure_of(&e).is_none() =>
                {
                    self.at_end = true;
                    if let Some(r) = self.resample.as_mut() {
                        r.finish(&mut self.resampled);
                    }
                    if self.resampled.is_empty() {
                        return Ok(None);
                    }
                    self.split_resampled();
                    return Ok(Some(Chunk {
                        left: &self.left,
                        right: &self.right,
                    }));
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(failure_from(e)),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                // A damaged packet is skipped rather than ending the track.
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(SymphoniaError::IoError(e)) => {
                    return Err(failure_from(SymphoniaError::IoError(e)));
                }
                Err(e) => return Err(failure_from(e)),
            };
            let frames = decoded.frames();
            if frames == 0 {
                continue;
            }
            interleave(
                &mut self.sample_buffer,
                &mut self.interleaved,
                self.source_channels,
                decoded,
            );
            let start_clock = self.clock;
            self.clock += frames as f64 / self.source_rate as f64;

            // Dropped up to a seek target, measured in source frames.
            let mut skip = 0usize;
            if self.discard > 0 {
                skip = (self.discard as usize).min(frames);
                self.discard -= skip as u64;
            }
            if let Some(until) = self.skip_until {
                if self.clock <= until {
                    continue;
                }
                let s = ((until - start_clock) * self.source_rate as f64).round().max(0.0) as usize;
                skip = skip.max(s.min(frames));
                self.skip_until = None;
            }
            if skip >= frames {
                continue;
            }
            let ch = self.source_channels;
            let kept = &self.interleaved[skip * ch..frames * ch];
            match self.resample.as_mut() {
                Some(r) => r.push(kept, &mut self.resampled),
                None => self.resampled.extend_from_slice(kept),
            }
            if self.resampled.is_empty() {
                continue;
            }
            self.split_resampled();
            return Ok(Some(Chunk {
                left: &self.left,
                right: &self.right,
            }));
        }
    }

    fn split_resampled(&mut self) {
        self.left.clear();
        self.right.clear();
        if self.source_channels == 1 {
            self.left.extend_from_slice(&self.resampled);
            self.right.extend_from_slice(&self.resampled);
        } else {
            for pair in self.resampled.as_chunks::<2>().0 {
                self.left.push(pair[0]);
                self.right.push(pair[1]);
            }
        }
    }

    /// Seeks to a time, exactly: the next chunk starts there. False when the source cannot
    /// seek -- a stream sent with no ranges -- in which case the caller opens it again and
    /// calls [`Decoder::skip_forward`].
    pub fn seek(&mut self, seconds: f64) -> bool {
        let target = seconds.max(0.0);
        if !self.seekable {
            return false;
        }
        let time = Time::new(target.trunc() as u64, target.fract());
        let seeked = match self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(self.track_id),
            },
        ) {
            Ok(s) => s,
            Err(_) => return false,
        };
        self.decoder.reset();
        if let Some(r) = self.resample.as_mut() {
            r.reset();
        }
        self.at_end = false;
        self.skip_until = None;
        // The demuxer lands on a packet at or before the target: what lies between is
        // decoded and dropped. Timestamps are in the track's time base.
        let (actual, required) = (seeked.actual_ts, seeked.required_ts);
        let to_frames = |ts: u64| -> f64 {
            match self.time_base {
                Some(tb) => {
                    let t = tb.calc_time(ts);
                    (t.seconds as f64 + t.frac) * self.source_rate as f64
                }
                None => ts as f64,
            }
        };
        let gap = (to_frames(required) - to_frames(actual)).round().max(0.0) as u64;
        self.discard = gap;
        self.clock = to_frames(actual) / self.source_rate as f64;
        true
    }

    /// For a source that cannot seek: everything before `seconds` is decoded and dropped,
    /// from wherever the decoder is now.
    pub fn skip_forward(&mut self, seconds: f64) {
        self.skip_until = Some(seconds);
    }
}

/// The decoded buffer as interleaved f32, folded to one or two channels.
fn interleave(
    sample_buffer: &mut Option<SampleBuffer<f32>>,
    interleaved: &mut Vec<f32>,
    source_channels: usize,
    decoded: AudioBufferRef<'_>,
) {
    let spec = *decoded.spec();
    let frames = decoded.frames();
    let capacity = decoded.capacity() as u64;
    let needs_new = sample_buffer
        .as_ref()
        .is_none_or(|b| b.capacity() < frames * spec.channels.count());
    if needs_new {
        *sample_buffer = Some(SampleBuffer::<f32>::new(capacity.max(frames as u64), spec));
    }
    let buffer = sample_buffer.as_mut().expect("made above");
    buffer.copy_interleaved_ref(decoded);
    let samples = buffer.samples();
    let n = spec.channels.count();
    interleaved.clear();
    if source_channels == 1 {
        interleaved.extend_from_slice(&samples[..frames]);
    } else if n == 2 {
        interleaved.extend_from_slice(&samples[..frames * 2]);
    } else if n == 1 {
        // A stream that said stereo and sent mono: copied into both.
        for &v in &samples[..frames] {
            interleaved.push(v);
            interleaved.push(v);
        }
    } else {
        // More than two: the front pair.
        for f in 0..frames {
            interleaved.push(samples[f * n]);
            interleaved.push(samples[f * n + 1]);
        }
    }
}

/// A file as a media source: `File` is one already, but the picture skipper needs the
/// trait on what it wraps.
struct ReadOnlyFile(File);

impl io::Read for ReadOnlyFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl io::Seek for ReadOnlyFile {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

impl MediaSource for ReadOnlyFile {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.0.metadata().ok().map(|m| m.len())
    }
}

fn is_path(url: &str) -> bool {
    url.starts_with('/') || url.starts_with("file:")
}

fn local_path(url: &str) -> String {
    match url.strip_prefix("file://") {
        Some(rest) => percent_decode(rest),
        None => url.to_string(),
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: Option<&u8>) -> Option<u8> {
    match b? {
        c @ b'0'..=b'9' => Some(c - b'0'),
        c @ b'a'..=b'f' => Some(c - b'a' + 10),
        c @ b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// A file extension for a MIME type, for the demuxer's hint: `stream.view` has no
/// extension, and without one FLAC fails to pick a decoder.
fn extension_for(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" | "audio/aac" => "m4a",
        "audio/ogg" | "audio/vorbis" | "application/ogg" => "ogg",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(local_path("file:///home/a%20b/x.flac"), "/home/a b/x.flac");
        assert_eq!(local_path("/plain/path.mp3"), "/plain/path.mp3");
    }

    #[test]
    fn stream_types_get_an_extension() {
        assert_eq!(extension_for("audio/flac"), Some("flac"));
        assert_eq!(extension_for("audio/mpeg"), Some("mp3"));
        assert_eq!(extension_for("text/html"), None);
    }
}
