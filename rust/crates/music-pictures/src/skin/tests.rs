use super::*;
use crate::inputs::Input;
use crate::lettering::LetterMask;

const CANVAS: (u32, u32) = (200, 200);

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

fn playing() -> Now {
    Now {
        title: "Song A".into(),
        artist: "Test Artist".into(),
        elapsed: 60.0,
        duration: 240.0,
        is_playing: true,
        sample_rate: 48_000.0,
        ..Now::default()
    }
}

fn skin(layers: &str) -> Skin {
    Skin::read(&format!(r##"{{"name":"Test","size":[100,100],"layers":[{layers}]}}"##)).unwrap()
}

fn shown(skin: &mut Skin, now: &Now, seconds: f64) -> Pixmap {
    let mut canvas = Pixmap::new(CANVAS.0, CANVAS.1).unwrap();
    for piece in skin.pieces(now, seconds, CANVAS, &Blocks) {
        let picture = &piece.picture;
        let bytes = &picture.premultiplied_rgba;
        let picture = tiny_skia::PixmapRef::from_bytes(bytes, picture.width, picture.height).unwrap();
        let [xx, yx, xy, yy, x, y] = piece.place;
        let paint = tiny_skia::PixmapPaint {
            opacity: piece.opacity,
            ..Default::default()
        };
        canvas.draw_pixmap(0, 0, picture, &paint, Transform::from_row(xx, yx, xy, yy, x, y), None);
    }
    canvas
}

fn colour_at(canvas: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let pixel = canvas.pixel(x, y).unwrap();
    [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
}

#[test]
fn the_skins_that_come_with_it_all_draw() {
    for (id, text) in BUILT_IN {
        let mut skin = Skin::read(text).unwrap_or_else(|why| panic!("{id}: {why}"));
        assert!(skin.pieces(&playing(), 0.02, (360, 560), &Blocks).len() > 3, "{id}");
    }
}

#[test]
fn layers_lie_where_they_are_put_whatever_the_canvas() {
    let mut skin = skin(r##"{"rect":[0,0,100,100],"fill":"#ff0000"},{"rect":[50,0,50,100],"fill":"#0000ff"}"##);
    let canvas = shown(&mut skin, &playing(), 0.0);
    assert_eq!(colour_at(&canvas, 40, 100), [255, 0, 0, 255]);
    assert_eq!(colour_at(&canvas, 160, 100), [0, 0, 255, 255]);
    let wide = skin.pieces(&playing(), 0.0, (400, 200), &Blocks);
    assert_eq!((wide[0].picture.width, wide[0].place[4]), (200, 100.0));
}

#[test]
fn what_does_not_change_is_drawn_once() {
    let mut skin = skin(
        r##"{"rect":[0,0,100,100],"fill":"#ff0000"},
        {"turn":{"about":[50,50],"by":"turned","each":90},"layers":[{"rect":[50,0,10,50],"fill":"#ffffff"}]},
        {"text":{"show":"elapsed","at":[0,0],"width":50,"size":10},"fill":"#ffffff"}"##,
    );
    let keys = |skin: &mut Skin, now: &Now| -> Vec<u64> {
        let pieces = skin.pieces(now, 0.1, CANVAS, &Blocks);
        pieces.iter().map(|piece| piece.key).collect()
    };
    let mut now = playing();
    let first = keys(&mut skin, &now);
    assert_eq!(keys(&mut skin, &now), first);
    now.elapsed += 1.0;
    let later = keys(&mut skin, &now);
    assert_eq!(later[..2], first[..2]);
    assert_ne!(later[2], first[2]);
    now.title = "Song B".into();
    assert_ne!(keys(&mut skin, &now)[0], first[0]);
}

#[test]
fn a_record_turns_only_while_it_plays() {
    let mut skin = skin(
        r##"{"turn":{"about":[50,50],"by":"turned","each":90},"layers":[{"rect":[45,0,10,40],"fill":"#ffffff"}]}"##,
    );
    let mut now = playing();
    shown(&mut skin, &now, 1.0);
    let canvas = shown(&mut skin, &now, 1.0);
    assert_eq!(colour_at(&canvas, 100, 160)[3], 255);
    now.is_playing = false;
    shown(&mut skin, &now, 1.0);
    let stopped = shown(&mut skin, &now, 1.0);
    assert_eq!(stopped.data(), shown(&mut skin, &now, 1.0).data());
}

#[test]
fn a_button_does_its_work_only_where_it_is_and_when_it_is_shown() {
    let mut skin = skin(
        r##"{"rect":[0,0,40,40],"fill":"#ffffff","touch":"next"},
        {"when":"paused","rect":[60,60,30,30],"fill":"#ffffff","touch":"play"}"##,
    );
    let mut now = playing();
    assert_eq!(skin.touch(&now, (20.0, 20.0), Touch::Began), Some(Action::Next));
    assert_eq!(skin.touch(&now, (75.0, 20.0), Touch::Began), None);
    assert_eq!(skin.touch(&now, (75.0, 75.0), Touch::Began), None);
    now.is_playing = false;
    assert_eq!(skin.touch(&now, (75.0, 75.0), Touch::Began), Some(Action::Play));
}

#[test]
fn an_arm_dragged_round_seeks_when_it_is_let_go() {
    let mut skin = skin(
        r##"{"turn":{"about":[0,0],"by":"position","to":[0,90]},"touch":{"seek":"turn"},
        "layers":[{"rect":[0,-2,90,4],"fill":"#ffffff"}]}"##,
    );
    let now = Now {
        elapsed: 0.0,
        ..playing()
    };
    skin.pieces(&now, 0.0, CANVAS, &Blocks);
    assert_eq!(skin.touch(&now, (50.0, 0.0), Touch::Began), None);
    assert_eq!(skin.touch(&now, (35.0, 35.0), Touch::Moved), None);
    let Some(Action::Seek(to)) = skin.touch(&now, (0.0, 50.0), Touch::Ended) else {
        panic!("no seek");
    };
    assert!((to - 1.0).abs() < 0.001, "{to}");
    assert_eq!(skin.touch(&now, (50.0, 0.0), Touch::Moved), None);
    skin.pieces(&now, 0.1, CANVAS, &Blocks);
    assert_eq!(skin.inputs.value(Input::Position), to);
    skin.pieces(&now, 1.0, CANVAS, &Blocks);
    skin.pieces(&now, 0.1, CANVAS, &Blocks);
    assert_eq!(skin.inputs.value(Input::Position), 0.0);
}

#[test]
fn a_slider_goes_to_the_touch_and_a_volume_follows_it() {
    let mut skin = skin(
        r##"{"rect":[10,10,80,4],"fill":"#ffffff","touch":{"seek":"across"}},
        {"rect":[10,60,80,4],"fill":"#ffffff","touch":{"volume":"across"}}"##,
    );
    let now = playing();
    assert_eq!(skin.touch(&now, (50.0, 12.0), Touch::Began), None);
    let Some(Action::Seek(to)) = skin.touch(&now, (50.0, 12.0), Touch::Ended) else {
        panic!("no seek");
    };
    assert!((to - 0.5).abs() < 0.01, "{to}");
    let Some(Action::Volume(level)) = skin.touch(&now, (30.0, 62.0), Touch::Began) else {
        panic!("no volume");
    };
    assert!((level - 0.25).abs() < 0.01, "{level}");
}

#[test]
fn a_needle_rises_with_the_music_and_falls_without() {
    let mut skin = skin(r##"{"rect":[0,0,10,10],"fill":"#ffffff"}"##);
    let loud = Now {
        samples: (0..2_048).map(|n| (n as f32 * 0.3).sin() * 0.7).collect(),
        ..playing()
    };
    for _ in 0..20 {
        skin.pieces(&loud, 0.05, CANVAS, &Blocks);
    }
    let level = skin.inputs.value(Input::Level);
    assert!(level > 0.7, "{level}");
    assert!(skin.inputs.bars(8).iter().any(|bar| *bar > 0.2));
    for _ in 0..60 {
        skin.pieces(&playing(), 0.05, CANVAS, &Blocks);
    }
    assert!(skin.inputs.value(Input::Level) < 0.02);
    assert_eq!(skin.inputs.bars(8), vec![0.0; 8]);
}

#[test]
fn a_file_that_is_wrong_says_what_is() {
    let why = |text: &str| Skin::read(text).err().unwrap();
    assert!(why("PK").contains("not a skin"));
    let with = |layer: &str| why(&format!(r##"{{"name":"Test","size":[9,9],"layers":[{layer}]}}"##));
    assert!(with(r##"{"rect":[0,0,1,1],"fill":"reddish"}"##).contains("reddish"));
    assert!(with(r##"{"rect":[0,0,1,1],"spin":1}"##).contains("spin"));
    assert!(with(r##"{"path":"M 0 0 A 1 1","fill":"#ffffff"}"##).contains("\u{201c}A\u{201d}"));
    assert!(with(r##"{"rect":[0,0,1,1],"circle":[1,1,1]}"##).contains("one of"));
    let looped =
        r##"{"name":"Test","size":[9,9],"colours":{"a":"b","b":"a"},"layers":[{"circle":[1,1,1],"fill":"a"}]}"##;
    assert!(why(looped).contains("not a colour"));
}
