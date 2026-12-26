use std::path::Path;
use std::thread;

use ffmpeg::codec::{self, encoder};
use ffmpeg::format::{self, Pixel, Sample, sample};
use ffmpeg::software::scaling;
use ffmpeg::util::{color, frame};
use ffmpeg::{ChannelLayout, Dictionary, Packet, Rational, picture};
use ffmpeg_next as ffmpeg;

use crate::clip::ClipSound;

const H264_ENCODERS: [&str; 2] = ["libx264", "libopenh264"];
const AUDIO_BITS_PER_SECOND: usize = 256_000;
const VIDEO_BITS_PER_SECOND: usize = 4_000_000;

pub struct Movie<'a> {
    pub sound: &'a ClipSound,
    pub side: u32,
    pub frames: u32,
    pub frames_per_second: u32,
}

pub fn write(path: &Path, movie: &Movie, opaque_rgba: &(dyn Fn(u32) -> Vec<u8> + Sync)) -> Result<(), String> {
    ffmpeg::init().map_err(|e| e.to_string())?;
    ffmpeg::log::set_level(ffmpeg::log::Level::Error);
    let unfinished = path.with_added_extension("part");
    let made = encode(&unfinished, movie, opaque_rgba)
        .and_then(|()| std::fs::rename(&unfinished, path).map_err(|e| e.to_string()));
    if made.is_err() {
        let _ = std::fs::remove_file(&unfinished);
    }
    made
}

fn encode(path: &Path, movie: &Movie, opaque_rgba: &(dyn Fn(u32) -> Vec<u8> + Sync)) -> Result<(), String> {
    let codec = H264_ENCODERS
        .iter()
        .find_map(|name| encoder::find_by_name(name))
        .ok_or("this system's FFmpeg cannot write H.264 video: it has neither x264 nor OpenH264")?;
    let failed = |e: ffmpeg::Error| e.to_string();
    let mut file = format::output_as(path, "mp4").map_err(failed)?;
    let mut video = VideoTrack::new(&mut file, codec, movie).map_err(failed)?;
    let mut audio = AudioTrack::new(&mut file, movie.sound).map_err(failed)?;
    let mut options = Dictionary::new();
    options.set("movflags", "+faststart");
    file.write_header_with(options).map_err(failed)?;

    let at_once = thread::available_parallelism().map_or(2, |n| n.get().min(8)) as u32;
    let mut first = 0;
    while first < movie.frames {
        let batch = first..(first + at_once).min(movie.frames);
        let pictures: Vec<Vec<u8>> = thread::scope(|scope| {
            let drawing: Vec<_> = batch
                .clone()
                .map(|index| scope.spawn(move || opaque_rgba(index)))
                .collect();
            drawing.into_iter().map(|d| d.join().unwrap_or_default()).collect()
        });
        for (index, rgba) in batch.clone().zip(pictures) {
            if rgba.len() != (movie.side * movie.side * 4) as usize {
                return Err(format!("picture {index} could not be drawn"));
            }
            video.add(&mut file, index, &rgba).map_err(failed)?;
            let until = (index + 1) as f64 / movie.frames_per_second as f64;
            audio.add_until(&mut file, movie.sound, until).map_err(failed)?;
        }
        first = batch.end;
    }
    audio
        .add_until(&mut file, movie.sound, movie.sound.seconds())
        .map_err(failed)?;
    video.finish(&mut file).map_err(failed)?;
    audio.finish(&mut file).map_err(failed)?;
    file.write_trailer().map_err(failed)
}

struct VideoTrack {
    encoder: encoder::Video,
    scaler: scaling::Context,
    stream: usize,
    time_base: Rational,
    side: u32,
}

impl VideoTrack {
    fn new(file: &mut format::context::Output, codec: ffmpeg::Codec, movie: &Movie) -> Result<Self, ffmpeg::Error> {
        let time_base = Rational(1, movie.frames_per_second as i32);
        let mut settings = codec::context::Context::new_with_codec(codec).encoder().video()?;
        settings.set_width(movie.side);
        settings.set_height(movie.side);
        settings.set_format(Pixel::YUV420P);
        settings.set_time_base(time_base);
        settings.set_frame_rate(Some(time_base.invert()));
        // The scaler makes BT.601 colours; unlabelled, a player takes a picture this large for BT.709.
        settings.set_colorspace(color::Space::SMPTE170M);
        settings.set_color_range(color::Range::MPEG);
        settings.set_color_primaries(color::Primaries::BT709);
        settings.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
        settings.set_flags(codec::Flags::GLOBAL_HEADER);
        let mut options = Dictionary::new();
        if codec.name() == "libx264" {
            options.set("preset", "fast");
            options.set("crf", "20");
        } else {
            settings.set_bit_rate(VIDEO_BITS_PER_SECOND);
        }
        let mut stream = file.add_stream(codec)?;
        stream.set_time_base(time_base);
        let encoder = settings.open_with(options)?;
        stream.set_parameters(&encoder);
        Ok(VideoTrack {
            encoder,
            scaler: scaling::Context::get(
                Pixel::RGBA,
                movie.side,
                movie.side,
                Pixel::YUV420P,
                movie.side,
                movie.side,
                scaling::Flags::BILINEAR,
            )?,
            stream: stream.index(),
            time_base,
            side: movie.side,
        })
    }

    fn add(&mut self, file: &mut format::context::Output, index: u32, rgba: &[u8]) -> Result<(), ffmpeg::Error> {
        let mut picture = frame::Video::new(Pixel::RGBA, self.side, self.side);
        let stride = picture.stride(0);
        let row = self.side as usize * 4;
        for (into, from) in picture.data_mut(0).chunks_mut(stride).zip(rgba.chunks(row)) {
            into[..row].copy_from_slice(from);
        }
        let mut scaled = frame::Video::empty();
        self.scaler.run(&picture, &mut scaled)?;
        scaled.set_pts(Some(index as i64));
        scaled.set_kind(picture::Type::None);
        self.encoder.send_frame(&scaled)?;
        write_ready(&mut self.encoder, file, self.stream, self.time_base)
    }

    fn finish(&mut self, file: &mut format::context::Output) -> Result<(), ffmpeg::Error> {
        self.encoder.send_eof()?;
        write_ready(&mut self.encoder, file, self.stream, self.time_base)
    }
}

struct AudioTrack {
    encoder: encoder::Audio,
    stream: usize,
    time_base: Rational,
    written: usize,
}

impl AudioTrack {
    fn new(file: &mut format::context::Output, sound: &ClipSound) -> Result<Self, ffmpeg::Error> {
        let codec = encoder::find(codec::Id::AAC).ok_or(ffmpeg::Error::EncoderNotFound)?;
        let time_base = Rational(1, sound.rate as i32);
        let mut settings = codec::context::Context::new_with_codec(codec).encoder().audio()?;
        settings.set_rate(sound.rate as i32);
        settings.set_channel_layout(ChannelLayout::STEREO);
        settings.set_format(Sample::F32(sample::Type::Planar));
        settings.set_bit_rate(AUDIO_BITS_PER_SECOND);
        settings.set_time_base(time_base);
        settings.set_flags(codec::Flags::GLOBAL_HEADER);
        let mut stream = file.add_stream(codec)?;
        stream.set_time_base(time_base);
        let encoder = settings.open()?;
        stream.set_parameters(&encoder);
        Ok(AudioTrack {
            encoder,
            stream: stream.index(),
            time_base,
            written: 0,
        })
    }

    fn add_until(
        &mut self,
        file: &mut format::context::Output,
        sound: &ClipSound,
        seconds: f64,
    ) -> Result<(), ffmpeg::Error> {
        let whole = sound.interleaved.len() / 2;
        let until = ((seconds * sound.rate as f64) as usize).min(whole);
        while self.written < until {
            let samples = (self.encoder.frame_size() as usize).min(whole - self.written);
            let mut block = frame::Audio::new(Sample::F32(sample::Type::Planar), samples, ChannelLayout::STEREO);
            block.set_rate(sound.rate);
            block.set_pts(Some(self.written as i64));
            for channel in 0..2 {
                let from = sound.interleaved[self.written * 2..].iter().skip(channel).step_by(2);
                for (into, value) in block.plane_mut::<f32>(channel).iter_mut().zip(from) {
                    *into = *value;
                }
            }
            self.encoder.send_frame(&block)?;
            write_ready(&mut self.encoder, file, self.stream, self.time_base)?;
            self.written += samples;
        }
        Ok(())
    }

    fn finish(&mut self, file: &mut format::context::Output) -> Result<(), ffmpeg::Error> {
        self.encoder.send_eof()?;
        write_ready(&mut self.encoder, file, self.stream, self.time_base)
    }
}

fn write_ready(
    encoder: &mut encoder::Encoder,
    file: &mut format::context::Output,
    stream: usize,
    time_base: Rational,
) -> Result<(), ffmpeg::Error> {
    let Some(written_in) = file.stream(stream).map(|s| s.time_base()) else {
        return Err(ffmpeg::Error::StreamNotFound);
    };
    let mut packet = Packet::empty();
    loop {
        match encoder.receive_packet(&mut packet) {
            Ok(()) => {
                packet.set_stream(stream);
                packet.rescale_ts(time_base, written_in);
                packet.write_interleaved(file)?;
            }
            Err(ffmpeg::Error::Eof) => return Ok(()),
            Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests;
