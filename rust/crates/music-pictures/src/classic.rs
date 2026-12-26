use std::sync::Arc;

use crate::clip::Cover;
use crate::face::{Action, Face, Fit, Now, Picture, Piece, Space, Touch, new_key};
use crate::inputs::{Held, Input, Inputs};
use crate::lettering::Lettering;

mod bitmap;
mod letters;
mod plain;
mod playlist;
mod sheets;
mod visualiser;

use bitmap::{Area, Bitmap, area};
use playlist::Playlist;
use sheets::{Sheet, Sheets};
use visualiser::Visualiser;

pub const EXTENSION: &str = "wsz";

const WIDTH: i32 = 275;
const HEIGHT: i32 = 116;
const TITLE: Area = area(111, 27, 154, letters::TALL);
const TIME: Area = area(36, 26, 63, 13);
const DIGITS: [i32; 4] = [48, 60, 78, 90];
const POSITION: Area = area(16, 72, 248, 10);
const POSITION_THUMB: i32 = 29;
const VOLUME: Area = area(107, 57, 68, 13);
const BALANCE: Area = area(177, 57, 38, 13);
const LEVEL_THUMB: i32 = 14;
const LEVEL_STEPS: i32 = 28;
const SECONDS_A_LETTER: f64 = 0.22;
const BETWEEN_TURNS: &str = "  ***  ";
const SETTLES_IN: f64 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Previous,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Shuffle,
    Repeat,
    Equalizer,
    Playlist,
    Close,
    Minimize,
    Options,
    Shade,
    Position,
    Volume,
    Visualiser,
    Time,
    TitleBar,
}

const PARTS: [(Part, Area); 19] = [
    (Part::Options, area(6, 3, 9, 9)),
    (Part::Minimize, area(244, 3, 9, 9)),
    (Part::Shade, area(254, 3, 9, 9)),
    (Part::Close, area(264, 3, 9, 9)),
    (Part::TitleBar, area(0, 0, 275, 14)),
    (Part::Previous, area(16, 88, 23, 18)),
    (Part::Play, area(39, 88, 23, 18)),
    (Part::Pause, area(62, 88, 23, 18)),
    (Part::Stop, area(85, 88, 23, 18)),
    (Part::Next, area(108, 88, 22, 18)),
    (Part::Eject, area(136, 89, 22, 16)),
    (Part::Shuffle, area(164, 89, 47, 15)),
    (Part::Repeat, area(210, 89, 28, 15)),
    (Part::Equalizer, area(219, 58, 23, 12)),
    (Part::Playlist, area(242, 58, 23, 12)),
    (Part::Position, POSITION),
    (Part::Volume, VOLUME),
    (Part::Visualiser, visualiser::PLACE),
    (Part::Time, TIME),
];

pub struct Classic {
    sheets: Sheets,
    inputs: Inputs,
    visualiser: Visualiser,
    playlist: Playlist,
    has_playlist: bool,
    counts_down: bool,
    pressed: Option<Part>,
    held: Held,
    settles_in: f64,
    turned: f64,
    drawn: Option<(Vec<[u8; 4]>, Piece)>,
    fit: Option<Fit>,
}

impl Classic {
    pub fn plain() -> Classic {
        Classic::with(plain::sheets())
    }

    pub fn read(bytes: &[u8]) -> Result<Classic, String> {
        Sheets::read(bytes).map(Classic::with)
    }

    fn with(sheets: Sheets) -> Classic {
        Classic {
            sheets,
            inputs: Inputs::default(),
            visualiser: Visualiser::default(),
            playlist: Playlist::default(),
            has_playlist: false,
            counts_down: false,
            pressed: None,
            held: Held::default(),
            settles_in: 0.0,
            turned: 0.0,
            drawn: None,
            fit: None,
        }
    }

    pub fn show_playlist(&mut self, shows: bool) {
        self.has_playlist = shows;
    }

    pub fn has_playlist(&self) -> bool {
        self.has_playlist
    }

    fn within(&self, at: (f32, f32)) -> (f32, f32) {
        self.fit.map_or(at, |fit| fit.within(at))
    }

    fn sheet(&self, sheet: Sheet) -> Option<&Bitmap> {
        self.sheets.bitmaps.get(&sheet)
    }

    fn put(&self, canvas: &mut Bitmap, sheet: Sheet, from: Area, x: i32, y: i32) {
        if let Some(sheet) = self.sheet(sheet) {
            canvas.copy(sheet, from, x, y);
        }
    }

    fn is_pressed(&self, part: Part) -> bool {
        self.pressed == Some(part)
    }

    fn window(&self, now: &Now) -> Bitmap {
        let mut canvas = Bitmap::new(WIDTH, HEIGHT, [0, 0, 0, 255]);
        self.put(&mut canvas, Sheet::Main, area(0, 0, WIDTH, HEIGHT), 0, 0);
        self.draw_title_bar(&mut canvas);
        self.draw_time(&mut canvas, now);
        self.visualiser.draw(&mut canvas, &self.sheets.visualiser);
        self.draw_facts(&mut canvas, now);
        self.draw_levels(&mut canvas);
        self.draw_buttons(&mut canvas, now);
        self.draw_position(&mut canvas, now);
        canvas
    }

    fn draw_title_bar(&self, canvas: &mut Bitmap) {
        self.put(canvas, Sheet::TitleBar, area(27, 0, WIDTH, 14), 0, 0);
        let buttons = [
            (Part::Options, area(0, 0, 9, 9), area(0, 9, 9, 9), 6),
            (Part::Minimize, area(9, 0, 9, 9), area(9, 9, 9, 9), 244),
            (Part::Shade, area(0, 18, 9, 9), area(9, 18, 9, 9), 254),
            (Part::Close, area(18, 0, 9, 9), area(18, 9, 9, 9), 264),
        ];
        for (part, up, down, x) in buttons {
            let from = if self.is_pressed(part) { down } else { up };
            self.put(canvas, Sheet::TitleBar, from, x, 3);
        }
    }

    fn draw_time(&self, canvas: &mut Bitmap, now: &Now) {
        let state = match (now.is_playing, now.duration > 0.0) {
            (true, _) => 0,
            (false, true) => 9,
            (false, false) => 18,
        };
        self.put(canvas, Sheet::PlayState, area(state, 0, 9, 9), 26, 28);
        if now.duration <= 0.0 {
            return;
        }
        let elapsed = self.inputs.value(Input::Elapsed);
        let shown = if self.counts_down {
            now.duration - elapsed
        } else {
            elapsed
        };
        let shown = shown.max(0.0) as i32;
        let digits = [shown / 600 % 10, shown / 60 % 10, shown % 60 / 10, shown % 10];
        let wide = Sheet::NumbersWithMinus;
        let sheet = if self.sheet(wide).is_some() {
            wide
        } else {
            Sheet::Numbers
        };
        for (digit, x) in digits.into_iter().zip(DIGITS) {
            self.put(canvas, sheet, area(digit * 9, 0, 9, 13), x, TIME.y);
        }
        if !self.counts_down {
            return;
        }
        if sheet == wide {
            self.put(canvas, sheet, area(99, 0, 9, 13), 38, TIME.y);
        } else {
            self.put(canvas, sheet, area(20, 6, 5, 1), 40, TIME.y + 6);
        }
    }

    fn draw_facts(&self, canvas: &mut Bitmap, now: &Now) {
        if now.duration <= 0.0 {
            self.put(canvas, Sheet::Stereo, area(29, 12, 27, 12), 212, 41);
            self.put(canvas, Sheet::Stereo, area(0, 12, 29, 12), 239, 41);
            return;
        }
        if let Some(sheet) = self.sheet(Sheet::Text) {
            if now.kilobits > 0 {
                let kilobits = now.kilobits.min(9_999);
                let text = if kilobits > 999 {
                    format!("{}H", kilobits / 100)
                } else {
                    format!("{kilobits:>3}")
                };
                letters::write(canvas, sheet, &text, 111, 43);
            }
            if now.kilohertz > 0 {
                letters::write(canvas, sheet, &format!("{:>2}", now.kilohertz % 100), 156, 43);
            }
        }
        let lit = |is_lit: bool| if is_lit { 0 } else { 12 };
        self.put(canvas, Sheet::Stereo, area(29, lit(!now.is_stereo), 27, 12), 212, 41);
        self.put(canvas, Sheet::Stereo, area(0, lit(now.is_stereo), 29, 12), 239, 41);
    }

    fn draw_levels(&self, canvas: &mut Bitmap) {
        let volume = self.inputs.value(Input::Volume).clamp(0.0, 1.0);
        let step = (volume * (LEVEL_STEPS - 1) as f64).round() as i32;
        self.put(
            canvas,
            Sheet::Volume,
            area(0, step * 15, VOLUME.width, VOLUME.height),
            VOLUME.x,
            VOLUME.y,
        );
        let thumb = if self.is_pressed(Part::Volume) { 0 } else { 15 };
        let along = (volume * (VOLUME.width - LEVEL_THUMB - 3) as f64).round() as i32;
        let thumb = area(thumb, 422, LEVEL_THUMB, 11);
        self.put(canvas, Sheet::Volume, thumb, VOLUME.x + along, VOLUME.y + 1);
        self.put(
            canvas,
            Sheet::Balance,
            area(9, 0, BALANCE.width, BALANCE.height),
            BALANCE.x,
            BALANCE.y,
        );
        let middle = BALANCE.x + (BALANCE.width - LEVEL_THUMB) / 2;
        self.put(
            canvas,
            Sheet::Balance,
            area(15, 422, LEVEL_THUMB, 11),
            middle,
            BALANCE.y + 1,
        );
    }

    fn draw_buttons(&self, canvas: &mut Bitmap, now: &Now) {
        let transport = [
            (Part::Previous, area(0, 0, 23, 18)),
            (Part::Play, area(23, 0, 23, 18)),
            (Part::Pause, area(46, 0, 23, 18)),
            (Part::Stop, area(69, 0, 23, 18)),
            (Part::Next, area(92, 0, 22, 18)),
            (Part::Eject, area(114, 0, 22, 16)),
        ];
        let place = |wanted: Part| PARTS.iter().find(|(part, _)| *part == wanted).map(|(_, area)| *area);
        for (part, up) in transport {
            let from = if self.is_pressed(part) { up.below(up.height) } else { up };
            if let Some(place) = place(part) {
                self.put(canvas, Sheet::Buttons, from, place.x, place.y);
            }
        }
        let toggles = [
            (Part::Shuffle, area(28, 0, 47, 15), now.is_shuffled),
            (Part::Repeat, area(0, 0, 28, 15), now.repeats),
        ];
        for (part, off, is_on) in toggles {
            let row = 2 * i32::from(is_on) + i32::from(self.is_pressed(part));
            if let Some(place) = place(part) {
                self.put(canvas, Sheet::Toggles, off.below(row * 15), place.x, place.y);
            }
        }
        let windows = [
            (Part::Equalizer, 0, now.has_equalizer),
            (Part::Playlist, 23, self.has_playlist),
        ];
        for (part, x, is_on) in windows {
            let x = x + if self.is_pressed(part) { 46 } else { 0 };
            if let Some(place) = place(part) {
                let from = area(x, 61 + 12 * i32::from(is_on), 23, 12);
                self.put(canvas, Sheet::Toggles, from, place.x, place.y);
            }
        }
    }

    fn draw_position(&self, canvas: &mut Bitmap, now: &Now) {
        self.put(
            canvas,
            Sheet::Position,
            area(0, 0, POSITION.width, POSITION.height),
            POSITION.x,
            POSITION.y,
        );
        if now.duration <= 0.0 {
            return;
        }
        let along = self.inputs.value(Input::Position) * (POSITION.width - POSITION_THUMB) as f64;
        let from = if self.is_pressed(Part::Position) { 278 } else { 248 };
        let thumb = area(from, 0, POSITION_THUMB, 10);
        self.put(
            canvas,
            Sheet::Position,
            thumb,
            POSITION.x + along.round() as i32,
            POSITION.y,
        );
    }

    fn title(now: &Now) -> String {
        if now.title.is_empty() {
            return "SONIC".into();
        }
        let named = playlist::named(&now.title, &now.artist);
        let whole = now.duration as u64;
        format!("{named} ({}:{:02})", whole / 60, whole % 60)
    }

    fn title_window(&self, now: &Now) -> Option<Bitmap> {
        let title = Classic::title(now);
        let sheet = self.sheet(Sheet::Text)?;
        letters::can_write(&title).then(|| {
            let space = sheet.get(150, 0).unwrap_or([0, 0, 0, 255]);
            let mut line = Bitmap::new(TITLE.width, TITLE.height, space);
            let count = title.chars().count();
            if count as i32 * letters::WIDE <= TITLE.width {
                letters::write(&mut line, sheet, &title, 0, 0);
                return line;
            }
            let round = format!("{title}{BETWEEN_TURNS}");
            let long = round.chars().count();
            let gone = (self.turned / SECONDS_A_LETTER) as usize % long;
            let fits = (TITLE.width / letters::WIDE) as usize + 1;
            let shown: String = round.chars().cycle().skip(gone).take(fits).collect();
            letters::write(&mut line, sheet, &shown, 0, 0);
            line
        })
    }

    fn drag_to(&mut self, x: f32) {
        let along = |place: Area, thumb: i32| {
            let room = (place.width - thumb) as f32;
            ((x - place.x as f32 - thumb as f32 / 2.0) / room).clamp(0.0, 1.0) as f64
        };
        match self.pressed {
            Some(Part::Position) => self.held.position = Some(along(POSITION, POSITION_THUMB)),
            Some(Part::Volume) => self.held.volume = Some(along(VOLUME, LEVEL_THUMB + 3)),
            _ => {}
        }
    }

    fn part_at(x: i32, y: i32) -> Option<Part> {
        let found = PARTS.iter().find(|(_, place)| place.contains(x, y));
        found.map(|(part, _)| *part)
    }

    fn let_go(&mut self, now: &Now, x: f32, y: f32) -> Option<Action> {
        let part = self.pressed.take()?;
        self.settles_in = SETTLES_IN;
        let is_still_on_it = PARTS
            .iter()
            .any(|(known, place)| *known == part && place.contains(x as i32, y as i32));
        match part {
            Part::Position => return self.held.position.map(Action::Seek),
            Part::Volume => return self.held.volume.map(Action::Volume),
            _ if !is_still_on_it => return None,
            _ => {}
        }
        match part {
            Part::Previous => Some(Action::Previous),
            Part::Play if now.is_playing => Some(Action::Seek(0.0)),
            Part::Play => Some(Action::Play),
            Part::Pause => Some(Action::PlayPause),
            Part::Stop => Some(Action::Stop),
            Part::Next => Some(Action::Next),
            Part::Shuffle => Some(Action::Shuffle),
            Part::Repeat => Some(Action::Repeat),
            Part::Equalizer => Some(Action::Equalizer),
            Part::Minimize => Some(Action::Minimize),
            Part::Eject | Part::Options | Part::Shade | Part::Close => Some(Action::Leave),
            Part::Playlist => {
                self.has_playlist = !self.has_playlist;
                None
            }
            Part::Visualiser => {
                self.visualiser.look = self.visualiser.look.next();
                None
            }
            Part::Time => {
                self.counts_down = !self.counts_down;
                None
            }
            Part::Position | Part::Volume | Part::TitleBar => None,
        }
    }
}

impl Face for Classic {
    fn size(&self) -> (f32, f32) {
        let playlist = if self.has_playlist { playlist::HEIGHT } else { 0 };
        (WIDTH as f32, (HEIGHT + playlist) as f32)
    }

    fn set_cover(&mut self, _cover: Option<Cover>) {}

    fn pieces(&mut self, now: &Now, seconds_since_last: f64, space: Space, letters: &dyn Lettering) -> Vec<Piece> {
        self.settles_in -= seconds_since_last;
        if self.pressed.is_none() && self.settles_in <= 0.0 {
            self.held = Held::default();
        }
        self.inputs.follow(now, self.held, seconds_since_last);
        self.visualiser.follow(now, &self.inputs, seconds_since_last);
        if now.is_playing {
            self.turned += seconds_since_last;
        }
        let fit = space.fit(self.size());
        let scale = fit.scale;
        self.fit = Some(fit);
        let mut window = self.window(now);
        let title = self.title_window(now);
        if let Some(title) = &title {
            window.copy(title, area(0, 0, TITLE.width, TITLE.height), TITLE.x, TITLE.y);
        }
        if self.drawn.as_ref().is_none_or(|(pixels, _)| *pixels != window.pixels) {
            let pixels = window.pixels.clone();
            self.drawn = Some((pixels, piece(window)));
        }
        let mut pieces: Vec<Piece> = self.drawn.iter().map(|(_, piece)| piece.clone()).collect();
        if title.is_none() {
            let colour = self.sheets.playlist.normal;
            pieces.extend(self.playlist.title(&Classic::title(now), TITLE, colour, scale, letters));
        }
        if self.has_playlist {
            pieces.extend(self.playlist.pieces(&self.sheets, &now.queue, HEIGHT, scale, letters));
        }
        for piece in &mut pieces {
            let [xx, yx, xy, yy, x, y] = piece.place;
            piece.place = [
                xx * scale,
                yx,
                xy,
                yy * scale,
                fit.left + x * scale,
                fit.top + y * scale,
            ];
        }
        pieces
    }

    fn can_touch(&self, _now: &Now, at: (f32, f32)) -> bool {
        let (x, y) = self.within(at);
        Classic::part_at(x as i32, y as i32).is_some() || (self.has_playlist && y >= HEIGHT as f32)
    }

    fn touch(&mut self, now: &Now, at: (f32, f32), touch: Touch) -> Option<Action> {
        let (x, y) = self.within(at);
        if touch == Touch::Cancelled {
            self.pressed = None;
            self.held = Held::default();
            self.playlist.leave_alone();
            return None;
        }
        if touch == Touch::Began {
            self.pressed = Classic::part_at(x as i32, y as i32);
            if self.pressed == Some(Part::TitleBar) {
                self.pressed = None;
                return Some(Action::MoveWindow);
            }
        }
        if self.pressed.is_none() && self.has_playlist {
            return self.playlist.touch(&now.queue, x, y - HEIGHT as f32, touch);
        }
        self.drag_to(x);
        match touch {
            Touch::Ended => self.let_go(now, x, y),
            _ => self
                .held
                .volume
                .filter(|_| self.is_pressed(Part::Volume))
                .map(Action::Volume),
        }
    }

    fn scroll(&mut self, now: &Now, lines: f32) {
        self.playlist.scroll(&now.queue, lines);
    }
}

fn piece(bitmap: Bitmap) -> Piece {
    Piece {
        key: new_key(),
        picture: Arc::new(Picture {
            width: bitmap.width as u32,
            height: bitmap.height as u32,
            premultiplied_rgba: bitmap.into_rgba(),
        }),
        place: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        opacity: 1.0,
        is_pixel_art: true,
    }
}

#[cfg(test)]
mod tests;
