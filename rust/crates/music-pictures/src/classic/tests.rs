use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;

use super::*;
use crate::face::{Queue, QueuedSong, Space};
use crate::lettering::LetterMask;

struct Blocks;

impl Lettering for Blocks {
    fn line_within(&self, text: &str, size: f32, _is_bold: bool, widest: f32) -> LetterMask {
        let width = (text.chars().count() as f32 * size / 2.0).min(widest).max(1.0) as u32;
        let height = size as u32;
        LetterMask {
            width,
            height,
            alpha: vec![255; (width * height) as usize],
        }
    }
}

fn playing() -> Now {
    let song = |number: usize| QueuedSong {
        title: format!("Song {number}"),
        artist: "Test Artist".into(),
        seconds: 200.0,
    };
    Now {
        title: "Song A".into(),
        artist: "Test Artist".into(),
        elapsed: 83.0,
        duration: 240.0,
        is_playing: true,
        volume: 0.5,
        kilobits: 320,
        kilohertz: 44,
        is_stereo: true,
        sample_rate: 44_100.0,
        queue: Arc::new(Queue {
            at: 2,
            songs: (0..30).map(song).collect(),
        }),
        ..Now::default()
    }
}

fn middle(part: Part) -> (f32, f32) {
    let (_, place) = PARTS.iter().find(|(known, _)| *known == part).unwrap();
    let (x, y) = (place.x + place.width / 2, place.y + place.height / 2);
    (x as f32, y as f32)
}

fn press(face: &mut Classic, now: &Now, part: Part) -> Option<Action> {
    face.touch(now, middle(part), Touch::Began);
    face.touch(now, middle(part), Touch::Ended)
}

fn pixel(pieces: &[Piece], x: usize, y: usize) -> [u8; 4] {
    let picture = &pieces[0].picture;
    let at = (y * picture.width as usize + x) * 4;
    picture.premultiplied_rgba[at..at + 4].try_into().unwrap()
}

fn bmp(width: i32, height: i32, blue_green_red: [u8; 3]) -> Vec<u8> {
    let row = (width * 3 + 3) / 4 * 4;
    let mut made = Vec::new();
    made.extend(b"BM");
    made.extend((54 + row * height).to_le_bytes());
    made.extend([0; 4]);
    made.extend(54u32.to_le_bytes());
    made.extend(40u32.to_le_bytes());
    made.extend(width.to_le_bytes());
    made.extend(height.to_le_bytes());
    made.extend([1, 0, 24, 0]);
    made.extend([0; 24]);
    for _ in 0..height {
        let mut line: Vec<u8> = blue_green_red.repeat(width as usize);
        line.resize(row as usize, 0);
        made.extend(line);
    }
    made
}

fn zipped(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn the_window_is_its_own_size_and_the_playlist_is_docked_under_it() {
    let mut face = Classic::plain();
    let now = playing();
    assert_eq!(face.size(), (275.0, 116.0));
    assert_eq!(face.pieces(&now, 0.0, Space::plain(275, 116), &Blocks).len(), 1);
    assert_eq!(press(&mut face, &now, Part::Playlist), None);
    assert_eq!(face.size(), (275.0, (116 + playlist::HEIGHT) as f32));
    let pieces = face.pieces(
        &now,
        0.0,
        Space::plain(550, 2 * (116 + playlist::HEIGHT as u32)),
        &Blocks,
    );
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[1].place, [2.0, 0.0, 0.0, 2.0, 0.0, 232.0]);
    assert_eq!(pieces[2].place[0], 1.0);
}

#[test]
fn each_button_does_what_it_says_when_let_go_on_it() {
    let mut face = Classic::plain();
    let mut now = playing();
    assert_eq!(press(&mut face, &now, Part::Next), Some(Action::Next));
    assert_eq!(press(&mut face, &now, Part::Pause), Some(Action::PlayPause));
    assert_eq!(press(&mut face, &now, Part::Play), Some(Action::Seek(0.0)));
    assert_eq!(press(&mut face, &now, Part::Close), Some(Action::Leave));
    now.is_playing = false;
    assert_eq!(press(&mut face, &now, Part::Play), Some(Action::Play));
    face.touch(&now, middle(Part::Stop), Touch::Began);
    assert_eq!(face.touch(&now, (200.0, 30.0), Touch::Ended), None);
    assert_eq!(face.touch(&now, (150.0, 5.0), Touch::Began), Some(Action::MoveWindow));
}

#[test]
fn the_sliders_go_where_they_are_dragged() {
    let mut face = Classic::plain();
    let now = playing();
    face.touch(&now, middle(Part::Position), Touch::Began);
    face.touch(&now, (400.0, 76.0), Touch::Moved);
    assert_eq!(face.touch(&now, (400.0, 90.0), Touch::Ended), Some(Action::Seek(1.0)));
    let level = face.touch(&now, (107.0, 62.0), Touch::Began);
    assert_eq!(level, Some(Action::Volume(0.0)));
    assert_eq!(face.touch(&now, (300.0, 62.0), Touch::Ended), Some(Action::Volume(1.0)));
}

#[test]
fn a_touch_lands_on_what_is_shown_there_whatever_the_canvas() {
    let mut face = Classic::plain();
    let now = playing();
    face.pieces(&now, 0.0, Space::plain(1_100, 1_464), &Blocks);
    let (x, y) = middle(Part::Next);
    let at = (x * 4.0, 500.0 + y * 4.0);
    assert!(face.can_touch(&now, at));
    face.touch(&now, at, Touch::Began);
    assert_eq!(face.touch(&now, at, Touch::Ended), Some(Action::Next));
    face.touch(&now, at, Touch::Began);
    assert_eq!(face.touch(&now, at, Touch::Cancelled), None);
    assert_eq!(face.touch(&now, at, Touch::Ended), None);
}

#[test]
fn a_tap_on_the_playlist_plays_and_a_drag_scrolls() {
    let mut face = Classic::plain();
    face.show_playlist(true);
    let now = playing();
    face.pieces(&now, 0.0, Space::plain(275, 291), &Blocks);
    let row = |index: usize| (60.0, 116.0 + 20.0 + index as f32 * 13.0 + 6.0);
    face.touch(&now, row(4), Touch::Began);
    assert_eq!(face.touch(&now, row(4), Touch::Ended), Some(Action::PlayAt(4)));
    face.touch(&now, row(6), Touch::Began);
    face.touch(&now, row(1), Touch::Moved);
    assert_eq!(face.touch(&now, row(1), Touch::Ended), None);
    face.touch(&now, row(0), Touch::Began);
    assert_eq!(face.touch(&now, row(0), Touch::Ended), Some(Action::PlayAt(5)));
    face.scroll(&now, 100.0);
    face.touch(&now, row(8), Touch::Began);
    assert_eq!(face.touch(&now, row(8), Touch::Ended), Some(Action::PlayAt(29)));
}

#[test]
fn the_small_buttons_under_the_playlist_work_too() {
    let mut face = Classic::plain();
    face.show_playlist(true);
    let now = playing();
    let at = |x: f32| (x, (116 + playlist::HEIGHT - 12) as f32);
    face.touch(&now, at(169.0), Touch::Began);
    assert_eq!(face.touch(&now, at(169.0), Touch::Ended), Some(Action::Next));
    face.touch(&now, at(160.0), Touch::Began);
    assert_eq!(face.touch(&now, at(250.0), Touch::Ended), None);
}

#[test]
fn nothing_is_drawn_again_while_nothing_changes() {
    let mut face = Classic::plain();
    face.show_playlist(true);
    let now = Now {
        is_playing: false,
        ..playing()
    };
    let keys = |face: &mut Classic, now: &Now| -> Vec<u64> {
        let pieces = face.pieces(now, 0.1, Space::plain(275, 291), &Blocks);
        pieces.iter().map(|piece| piece.key).collect()
    };
    let first = keys(&mut face, &now);
    assert_eq!(keys(&mut face, &now), first);
    let later = Now { elapsed: 84.0, ..now };
    let next = keys(&mut face, &later);
    assert_ne!(next[0], first[0]);
    assert_eq!(next[1..], first[1..]);
}

#[test]
fn a_long_title_goes_round_and_one_in_another_script_is_still_written() {
    let mut face = Classic::plain();
    let mut now = playing();
    now.title = "A Song With A Name Too Long For The Window".into();
    let first = face.title_window(&now).unwrap();
    face.pieces(&now, 1.0, Space::plain(275, 116), &Blocks);
    assert_ne!(first.pixels, face.title_window(&now).unwrap().pixels);
    assert_eq!(letters::place(' '), Some(area(150, 0, 5, 6)));
    now.title = "\u{6b4c}".into();
    assert!(face.title_window(&now).is_none());
    assert_eq!(face.pieces(&now, 0.0, Space::plain(275, 116), &Blocks).len(), 2);
}

#[test]
fn the_picture_moves_with_the_music_and_turns_into_an_oscilloscope() {
    let mut face = Classic::plain();
    let now = Now {
        samples: (0..2_048).map(|n| (n as f32 * 0.2).sin() * 0.8).collect(),
        ..playing()
    };
    let place = visualiser::PLACE;
    let shown = |face: &mut Classic| {
        let pieces = face.pieces(&now, 0.05, Space::plain(275, 116), &Blocks);
        let rows = place.y..place.y + place.height;
        rows.flat_map(|y| (place.x..place.x + place.width).map(move |x| (x, y)))
            .map(|(x, y)| pixel(&pieces, x as usize, y as usize))
            .collect::<Vec<_>>()
    };
    let bars = shown(&mut face);
    let lit = face.sheets.visualiser[17];
    assert!(bars.contains(&lit));
    press(&mut face, &now, Part::Visualiser);
    let line = shown(&mut face);
    assert!(!line.contains(&lit));
    assert!(line.contains(&face.sheets.visualiser[18]));
}

#[test]
fn a_skin_file_is_used_and_what_it_lacks_is_the_plain_ones() {
    let zip = zipped(&[
        ("Some Skin/MAIN.BMP", bmp(275, 116, [10, 20, 200])),
        ("Some Skin/viscolor.txt", b"1,2,3, // behind\r\n4,5,6,\r\n".to_vec()),
        (
            "Some Skin/pledit.txt",
            b"[Text]\r\nNormal=#112233\r\nCurrent=#445566\r\n".to_vec(),
        ),
        ("Some Skin/readme.txt", b"hello".to_vec()),
    ]);
    let mut face = Classic::read(&zip).unwrap();
    let pieces = face.pieces(&playing(), 0.0, Space::plain(275, 116), &Blocks);
    assert_eq!(pixel(&pieces, 5, 50), [200, 20, 10, 255]);
    assert_eq!(face.sheets.visualiser[1], [4, 5, 6, 255]);
    assert_eq!(face.sheets.playlist.normal, [17, 34, 51, 255]);
    assert_eq!(face.sheets.playlist.behind, plain::sheets().playlist.behind);
    let plain = Classic::plain().pieces(&playing(), 0.0, Space::plain(275, 116), &Blocks);
    assert_eq!(pixel(&pieces, 45, 95), pixel(&plain, 45, 95));
}

#[test]
fn what_is_not_a_classic_skin_is_refused() {
    let why = |bytes: &[u8]| Classic::read(bytes).err().unwrap();
    assert!(why(b"hello").contains("not a classic skin"));
    assert!(why(&zipped(&[("readme.txt", b"hello".to_vec())])).contains("no main.bmp"));
    assert!(why(&zipped(&[("main.bmp", b"hello".to_vec())])).contains("main.bmp cannot be read"));
}

#[test]
fn a_classic_skin_is_kept_beside_the_others() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = crate::shelf::Shelf::new(folder.path().join("Skins"));
    let file = folder.path().join("Old One.zip");
    std::fs::write(&file, zipped(&[("main.bmp", bmp(275, 116, [0, 0, 0]))])).unwrap();
    let added = shelf.add(&file).unwrap();
    assert!(added.is_classic);
    let listed = shelf.classics();
    assert_eq!((listed.len(), listed[1].name.as_str()), (2, "Old One"));
    assert!(shelf.open_classic(&listed[0].id).is_ok());
    assert!(shelf.open_classic(&added.id).is_ok());
    assert!(shelf.open(&added.id).is_err());
}
