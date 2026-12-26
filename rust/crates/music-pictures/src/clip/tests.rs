use super::*;
use crate::lettering::LetterMask;

struct Blocks;

impl Lettering for Blocks {
    fn line_within(&self, text: &str, size: f32, _is_bold: bool, widest: f32) -> LetterMask {
        let width = (text.chars().count() as f32 * size / 2.0).min(widest) as u32;
        let height = size as u32;
        LetterMask {
            width,
            height,
            alpha: vec![255; (width * height) as usize],
        }
    }
}

fn cover(rgb: [u8; 3]) -> Cover {
    Cover {
        straight_rgba: [rgb[0], rgb[1], rgb[2], 255].repeat(100 * 100),
        width: 100,
        height: 100,
    }
}

fn picture() -> ClipPicture {
    let count = 18 * 30;
    let ramp = |from: usize, to: usize, rises: bool| -> Vec<f32> {
        (0..count)
            .map(|i| {
                let across = ((i as f32 - from as f32) / (to - from) as f32).clamp(0.0, 1.0);
                0.4 * if rises { across } else { 1.0 - across }
            })
            .collect()
    };
    let sound = ClipSound {
        rate: 48_000,
        interleaved: vec![0.0; 18 * 48_000 * 2],
        outgoing_levels: ramp(210, 330, false),
        incoming_levels: ramp(210, 330, true),
        overlap: (7.0, 11.0),
    };
    let side = |title: &str, rgb| Side {
        title: title.into(),
        artist: "Test Artist".into(),
        cover: Some(cover(rgb)),
    };
    let sides = [side("Song A", [200, 40, 40]), side("Song B", [40, 80, 210])];
    ClipPicture::new(sides, "Beat-matched at 120 BPM", &sound, &Blocks).unwrap()
}

fn pixel(frame: &[u8], x: f32, y: f32) -> [i32; 4] {
    let at = (y as usize * SIDE as usize + x as usize) * 4;
    std::array::from_fn(|i| frame[at + i] as i32)
}

#[test]
fn the_covers_trade_places_across_the_overlap() {
    let picture = picture();
    assert_eq!(picture.frames(), 18 * FRAMES_PER_SECOND);
    let (first, last) = (picture.opaque_rgba(0), picture.opaque_rgba(picture.frames() - 1));
    assert_eq!(first.len(), (SIDE * SIDE * 4) as usize);
    assert!(first.iter().skip(3).step_by(4).all(|alpha| *alpha == 255));
    let red = |frame: &[u8]| pixel(frame, COVER_CENTRES[0], COVER_MIDDLE)[0];
    let blue = |frame: &[u8]| pixel(frame, COVER_CENTRES[1], COVER_MIDDLE)[2];
    assert!(red(&first) > 190 && red(&last) < 130, "{} {}", red(&first), red(&last));
    assert!(
        blue(&last) > 200 && blue(&first) < 140,
        "{} {}",
        blue(&first),
        blue(&last)
    );
}

#[test]
fn the_line_is_where_the_sound_is_and_what_was_heard_is_bright() {
    let picture = picture();
    let halfway = picture.opaque_rgba(picture.frames() / 2);
    let line = pixel(&halfway, WAVE_LEFT + WAVE_WIDTH / 2.0, WAVE_MIDDLE - WAVE_HEIGHT + 2.0);
    assert!(line[..3].iter().all(|c| *c > 200), "{line:?}");
    let bar = |frame: &[u8], share: f32| pixel(frame, WAVE_LEFT + WAVE_WIDTH * share + 2.0, WAVE_MIDDLE - 10.0)[0];
    assert!(bar(&halfway, 0.1) > bar(&picture.opaque_rgba(0), 0.1) + 60);
}

#[test]
fn a_track_without_a_cover_still_has_a_place() {
    let sound = ClipSound {
        rate: 48_000,
        interleaved: vec![0.0; 48_000 * 2],
        outgoing_levels: vec![0.0; 30],
        incoming_levels: vec![0.0; 30],
        overlap: (0.5, 0.5),
    };
    let side = |title: &str| Side {
        title: title.into(),
        artist: String::new(),
        cover: None,
    };
    let picture = ClipPicture::new([side("Song A"), side("Song B")], "", &sound, &Blocks).unwrap();
    assert_eq!(picture.opaque_rgba(3).len(), (SIDE * SIDE * 4) as usize);
}
