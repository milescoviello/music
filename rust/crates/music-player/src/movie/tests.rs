use super::*;

const SIDE: u32 = 128;
const RED: [u8; 4] = [200, 40, 40, 255];
const BLUE: [u8; 4] = [30, 60, 190, 255];

fn beep() -> ClipSound {
    let rate = 48_000;
    let interleaved = (0..rate)
        .flat_map(|n| {
            let loud = if n < rate / 2 { 0.0 } else { 0.5 };
            let value = loud * (n as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin();
            [value, value]
        })
        .collect();
    ClipSound {
        rate,
        interleaved,
        outgoing_levels: vec![0.0; 30],
        incoming_levels: vec![0.0; 30],
        overlap: (0.4, 0.6),
    }
}

fn movie(sound: &ClipSound) -> Movie<'_> {
    Movie {
        sound,
        side: SIDE,
        frames: 30,
        frames_per_second: 30,
    }
}

fn decode(path: &Path, kind: ffmpeg::media::Type, mut hear: impl FnMut(&mut codec::decoder::Opened, Rational)) {
    let mut input = format::input(path).unwrap();
    let stream = input.streams().best(kind).unwrap();
    let (index, time_base) = (stream.index(), stream.time_base());
    let context = codec::context::Context::from_parameters(stream.parameters()).unwrap();
    let mut decoder = context.decoder();
    decoder.set_packet_time_base(time_base);
    let codec = ffmpeg::decoder::find(decoder.id()).unwrap();
    let mut decoder = decoder.open_as(codec).unwrap();
    for (stream, packet) in input.packets() {
        if stream.index() == index {
            decoder.send_packet(&packet).unwrap();
            hear(&mut decoder, time_base);
        }
    }
    decoder.send_eof().unwrap();
    hear(&mut decoder, time_base);
}

fn decoded_pictures(path: &Path) -> Vec<(color::Space, [u8; 3])> {
    let (rgb24, yuv, flags) = (Pixel::RGB24, Pixel::YUV420P, scaling::Flags::BILINEAR);
    let mut scaler = scaling::Context::get(yuv, SIDE, SIDE, rgb24, SIDE, SIDE, flags).unwrap();
    let mut seen = Vec::new();
    decode(path, ffmpeg::media::Type::Video, |decoder, _| {
        let mut picture = frame::Video::empty();
        while decoder.receive_frame(&mut picture).is_ok() {
            let mut rgb = frame::Video::empty();
            scaler.run(&picture, &mut rgb).unwrap();
            let middle = (SIDE / 2) as usize * (rgb.stride(0) + 3);
            let pixel = &rgb.data(0)[middle..middle + 3];
            seen.push((picture.color_space(), [pixel[0], pixel[1], pixel[2]]));
        }
    });
    seen
}

fn first_loud_second(path: &Path) -> Option<f64> {
    let mut found = None;
    decode(path, ffmpeg::media::Type::Audio, |decoder, time_base| {
        let mut block = frame::Audio::empty();
        while decoder.receive_frame(&mut block).is_ok() {
            let begins = block.pts().unwrap() as f64 * f64::from(time_base);
            let loud = block.plane::<f32>(0).iter().position(|s| s.abs() > 0.1);
            found = found.or(loud.map(|at| begins + at as f64 / block.rate() as f64));
        }
    });
    found
}

#[test]
fn the_file_has_every_picture_in_its_colours_and_the_sound_in_time() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.mp4");
    let sound = beep();
    write(&path, &movie(&sound), &|index| {
        let colour = if index < 15 { RED } else { BLUE };
        colour.repeat((SIDE * SIDE) as usize)
    })
    .unwrap();

    let pictures = decoded_pictures(&path);
    assert_eq!(pictures.len(), 30);
    for (index, (space, rgb)) in pictures.iter().enumerate() {
        assert_eq!(*space, color::Space::SMPTE170M);
        let wanted = if index < 15 { RED } else { BLUE };
        for (got, want) in rgb.iter().zip(wanted) {
            assert!(got.abs_diff(want) <= 6, "picture {index} is {rgb:?}");
        }
    }

    let first_loud = first_loud_second(&path).unwrap();
    assert!((first_loud - 0.5).abs() < 0.01, "the beep starts at {first_loud}");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn a_picture_that_cannot_be_drawn_leaves_the_file_there_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.mp4");
    std::fs::write(&path, "kept").unwrap();
    let sound = beep();
    let why = write(&path, &movie(&sound), &|_| Vec::new()).unwrap_err();
    assert!(why.contains("could not be drawn"), "{why}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}
