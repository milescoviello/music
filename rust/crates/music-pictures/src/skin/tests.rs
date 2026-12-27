use super::*;
use crate::inputs::Input;
use crate::lettering::LetterMask;

const CANVAS: Space = Space {
    width: 200,
    height: 200,
    above: 0,
    below: 0,
};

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
    let mut canvas = Pixmap::new(CANVAS.width, CANVAS.height).unwrap();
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
        for (space, shape) in [(Space::plain(360, 760), "tall"), (Space::plain(440, 570), "short")] {
            assert!(skin.pieces(&playing(), 0.02, space, &Blocks).len() > 10, "{id} {shape}");
            assert!(skin.behind(space.width, space.height).is_some(), "{id}");
            let has_a_menu = skin.place_of(Action::Menu).is_some();
            assert_eq!(has_a_menu, shape == "tall", "{id}");
        }
    }
}

#[test]
fn layers_lie_where_they_are_put_whatever_the_canvas() {
    let mut skin = skin(r##"{"rect":[0,0,100,100],"fill":"#ff0000"},{"rect":[50,0,50,100],"fill":"#0000ff"}"##);
    let canvas = shown(&mut skin, &playing(), 0.0);
    assert_eq!(colour_at(&canvas, 40, 100), [255, 0, 0, 255]);
    assert_eq!(colour_at(&canvas, 160, 100), [0, 0, 255, 255]);
    let wide = skin.pieces(&playing(), 0.0, Space::plain(400, 200), &Blocks);
    assert_eq!((wide[0].picture.width, wide[0].place[4]), (200, 100.0));
    let under_a_bar = Space {
        above: 60,
        below: 40,
        ..Space::plain(200, 300)
    };
    let low = skin.pieces(&playing(), 0.0, under_a_bar, &Blocks);
    assert_eq!((low[0].picture.width, low[0].place[5]), (200, 60.0));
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
}

#[test]
fn a_new_song_draws_only_what_shows_it() {
    let mut skin = skin(
        r##"{"rect":[0,0,100,100],"fill":"#ff0000"},
        {"text":{"show":"title","at":[0,0],"width":50,"size":10},"fill":"#ffffff"},
        {"touch":"next","layers":[{"rect":[0,50,20,20],"fill":"#00ff00"}]},
        {"rect":[50,50,20,20],"fill":"cover.accent"}"##,
    );
    let keys = |skin: &mut Skin, now: &Now| -> Vec<u64> {
        let pieces = skin.pieces(now, 0.1, CANVAS, &Blocks);
        pieces.iter().map(|piece| piece.key).collect()
    };
    let mut now = playing();
    let first = keys(&mut skin, &now);
    assert_eq!(first.len(), 4);
    now.title = "Song B".into();
    let renamed = keys(&mut skin, &now);
    assert_ne!(renamed[1], first[1]);
    assert_eq!((renamed[0], renamed[2], renamed[3]), (first[0], first[2], first[3]));
    skin.set_cover(Some(Cover {
        width: 2,
        height: 2,
        straight_rgba: [200, 40, 40, 255].repeat(4),
    }));
    let covered = keys(&mut skin, &now);
    assert_eq!(covered[..3], renamed[..3]);
    assert_ne!(covered[3], renamed[3]);
}

#[test]
fn another_songs_waveform_is_drawn_even_where_the_last_one_lay_in_memory() {
    let mut skin = skin(
        r##"{"wave":{"area":[0,0,100,100],"count":2,"gap":0,"played":"#ff0000"},"fill":"#ff0000"},
        {"touch":"next","rect":[90,90,1,1]}"##,
    );
    let mut now = playing();
    now.waveform = Arc::new(vec![1.0, 0.1]);
    let first = shown(&mut skin, &now, 0.0);
    assert!(colour_at(&first, 20, 20)[3] > 0 && colour_at(&first, 180, 20)[3] == 0);
    *Arc::make_mut(&mut now.waveform) = vec![0.1, 1.0];
    let next = shown(&mut skin, &now, 0.0);
    assert!(colour_at(&next, 20, 20)[3] == 0 && colour_at(&next, 180, 20)[3] > 0);
}

#[test]
fn the_layout_nearest_the_canvas_is_shown() {
    let mut skin = Skin::read(
        r##"{"name":"Test","parts":{"dot":[{"rect":[0,0,10,10],"fill":"#ffffff"}]},"layouts":[
        {"size":[100,200],"layers":[{"use":"dot","at":[0,0]}]},
        {"size":[100,100],"layers":[{"use":"dot","at":[0,0],"scale":2}]}]}"##,
    )
    .unwrap();
    let mut width = |space: Space| skin.pieces(&playing(), 0.0, space, &Blocks)[0].picture.width;
    assert_eq!(width(Space::plain(100, 220)), 10);
    assert_eq!(width(Space::plain(100, 110)), 20);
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
    let mut tap = |now: &Now, at: (f32, f32)| {
        assert_eq!(skin.touch(now, at, Touch::Began), None);
        skin.touch(now, at, Touch::Ended)
    };
    assert_eq!(tap(&now, (20.0, 20.0)), Some(Action::Next));
    assert_eq!(tap(&now, (75.0, 20.0)), None);
    assert_eq!(tap(&now, (75.0, 75.0)), None);
    now.is_playing = false;
    assert_eq!(tap(&now, (75.0, 75.0)), Some(Action::Play));
}

#[test]
fn a_button_gives_way_under_a_finger_and_does_nothing_when_let_go_elsewhere() {
    let mut skin = skin(r##"{"touch":"next","layers":[{"rect":[0,0,40,40],"fill":"#ffffff"}]}"##);
    let now = playing();
    let width = |skin: &mut Skin| skin.pieces(&now, 0.0, CANVAS, &Blocks)[0].place[0];
    assert_eq!(width(&mut skin), 1.0);
    skin.touch(&now, (40.0, 40.0), Touch::Began);
    assert!(width(&mut skin) < 1.0);
    skin.touch(&now, (180.0, 180.0), Touch::Moved);
    assert_eq!(width(&mut skin), 1.0);
    assert_eq!(skin.touch(&now, (180.0, 180.0), Touch::Ended), None);
    skin.touch(&now, (40.0, 40.0), Touch::Began);
    assert_eq!(skin.touch(&now, (40.0, 40.0), Touch::Cancelled), None);
    assert_eq!(skin.touch(&now, (40.0, 40.0), Touch::Ended), None);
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
    assert_eq!(skin.touch(&now, (100.0, 0.0), Touch::Began), None);
    assert_eq!(skin.touch(&now, (70.0, 70.0), Touch::Moved), None);
    let Some(Action::Seek(to)) = skin.touch(&now, (0.0, 100.0), Touch::Ended) else {
        panic!("no seek");
    };
    assert!((to - 1.0).abs() < 0.001, "{to}");
    assert_eq!(skin.touch(&now, (100.0, 0.0), Touch::Moved), None);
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
        levels: [0.2, 0.05],
        ..playing()
    };
    for _ in 0..20 {
        skin.pieces(&loud, 0.05, CANVAS, &Blocks);
    }
    let [left, right] = [Input::LevelLeft, Input::LevelRight].map(|side| skin.inputs.value(side));
    assert!((left - 0.71).abs() < 0.02, "{left}");
    assert!((right - 0.18).abs() < 0.02, "{right}");
    assert_eq!(skin.inputs.value(Input::Level), left);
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
    let nested = r##"{"name":"Test","size":[9,9],"parts":{"a":[{"use":"a"}]},"layers":[{"use":"a"}]}"##;
    assert!(why(nested).contains("uses itself"));
    assert!(with(r##"{"use":"gone"}"##).contains("gone"));
    assert!(why(r##"{"name":"Test"}"##).contains("needs a layout"));
}

#[test]
fn the_example_in_the_documentation_is_a_skin() {
    let page = include_str!("../../../../../docs/SKINS.md");
    let example = page.split("```json").nth(1).and_then(|rest| rest.split("```").next());
    let mut skin = Skin::read(example.unwrap()).unwrap();
    assert!(!skin.pieces(&playing(), 0.0, Space::plain(360, 560), &Blocks).is_empty());
}

#[test]
fn the_bars_follow_sound_another_device_plays() {
    let mut skin = skin(r##"{"rect":[0,0,10,10],"fill":"#ffffff"}"##);
    let mut now = Now {
        bands: Some(vec![0.4; 64]),
        ..playing()
    };
    skin.pieces(&now, 0.05, CANVAS, &Blocks);
    assert!(skin.inputs.bars(8).iter().all(|bar| *bar > 0.3));
    now.is_playing = false;
    for _ in 0..40 {
        skin.pieces(&now, 0.05, CANVAS, &Blocks);
    }
    assert_eq!(skin.inputs.bars(8), vec![0.0; 8]);
}
