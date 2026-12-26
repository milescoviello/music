use std::sync::Arc;

use super::bitmap::{Area, Bitmap, area};
use super::sheets::{PlaylistColours, Sheet, Sheets};
use crate::face::{Action, Picture, Piece, Queue, Touch, new_key};
use crate::lettering::Lettering;

const ROWS: usize = 9;
const ROW: i32 = 13;
const TOP: i32 = 20;
const BOTTOM: i32 = 38;
const LIST: Area = area(12, TOP, 243, ROWS as i32 * ROW);
pub const HEIGHT: i32 = TOP + ROWS as i32 * ROW + BOTTOM;
const WIDTH: i32 = 275;
const THUMB: Area = area(52, 53, 8, 18);
const BUTTONS_TOP: i32 = HEIGHT - 17;
const BUTTONS: [(i32, i32, Action); 6] = [
    (130, 8, Action::Previous),
    (138, 9, Action::Play),
    (147, 9, Action::PlayPause),
    (156, 9, Action::Stop),
    (165, 9, Action::Next),
    (174, 10, Action::Leave),
];
const LETTERS: f32 = 9.0;
const TIME_WIDTH: f32 = 34.0;
const MOVES_BEFORE_IT_IS_A_DRAG: f32 = 4.0;

#[derive(Default)]
pub struct Playlist {
    first: f32,
    follows: Option<usize>,
    pressed: Option<Action>,
    touched: Option<Touched>,
    frame: Option<((i32, bool), Piece)>,
    list: Option<(Drawn, Piece)>,
    title: Option<((String, u32), Piece)>,
}

struct Touched {
    began: (f32, f32),
    last_y: f32,
    is_bar: bool,
    is_drag: bool,
}

struct Drawn {
    queue: Arc<Queue>,
    first: usize,
    chosen: Option<usize>,
    scale: u32,
}

pub fn named(title: &str, artist: &str) -> String {
    if artist.is_empty() {
        title.to_string()
    } else {
        format!("{artist} - {title}")
    }
}

impl Playlist {
    fn furthest(queue: &Queue) -> f32 {
        queue.songs.len().saturating_sub(ROWS) as f32
    }

    pub fn scroll(&mut self, queue: &Queue, lines: f32) {
        self.first = (self.first + lines).clamp(0.0, Playlist::furthest(queue));
    }

    fn row_at(&self, queue: &Queue, x: f32, y: f32) -> Option<usize> {
        if !LIST.contains(x as i32, y as i32) {
            return None;
        }
        let index = self.first.round() as usize + ((y - LIST.y as f32) / ROW as f32) as usize;
        (index < queue.songs.len()).then_some(index)
    }

    pub fn leave_alone(&mut self) {
        self.pressed = None;
        self.touched = None;
    }

    pub fn touch(&mut self, queue: &Queue, x: f32, y: f32, touch: Touch) -> Option<Action> {
        if touch == Touch::Began {
            self.pressed = button_at(x, y);
        }
        if self.pressed.is_some() {
            let is_let_go = touch == Touch::Ended;
            return is_let_go
                .then(|| self.pressed.take())
                .flatten()
                .filter(|pressed| button_at(x, y) == Some(*pressed));
        }
        if touch == Touch::Began {
            self.touched = Some(Touched {
                began: (x, y),
                last_y: y,
                is_bar: x >= (LIST.x + LIST.width) as f32,
                is_drag: false,
            });
        }
        let touched = self.touched.as_mut()?;
        let moved = y - touched.last_y;
        touched.is_drag |= (y - touched.began.1).abs() > MOVES_BEFORE_IT_IS_A_DRAG;
        let (is_bar, is_drag, began) = (touched.is_bar, touched.is_drag, touched.began);
        if is_drag || is_bar {
            touched.last_y = y;
            let lines = if is_bar {
                moved / (LIST.height - THUMB.height) as f32 * Playlist::furthest(queue)
            } else {
                -moved / ROW as f32
            };
            self.scroll(queue, lines);
        }
        if touch != Touch::Ended {
            return None;
        }
        self.touched = None;
        let row = self.row_at(queue, began.0, began.1)?;
        (!is_drag && !is_bar).then_some(Action::PlayAt(row))
    }

    pub fn pieces(
        &mut self,
        sheets: &Sheets,
        queue: &Arc<Queue>,
        top: i32,
        scale: f32,
        letters: &dyn Lettering,
    ) -> Vec<Piece> {
        if self.follows != Some(queue.at) {
            self.follows = Some(queue.at);
            let (first, at) = (self.first, queue.at as f32);
            if at < first || at >= first + ROWS as f32 {
                self.first = at - (ROWS / 2) as f32;
            }
        }
        self.scroll(queue, 0.0);
        let furthest = Playlist::furthest(queue);
        let along = if furthest > 0.0 { self.first / furthest } else { 0.0 };
        let thumb = ((LIST.height - THUMB.height) as f32 * along).round() as i32;
        let is_held = self.touched.as_ref().is_some_and(|touched| touched.is_bar);
        if self.frame.as_ref().is_none_or(|(known, _)| *known != (thumb, is_held)) {
            self.frame = Some(((thumb, is_held), super::piece(frame(sheets, thumb, is_held))));
        }
        let first = self.first.round() as usize;
        let touched = self
            .touched
            .as_ref()
            .filter(|touched| !touched.is_drag && !touched.is_bar);
        let chosen = touched.and_then(|touched| self.row_at(queue, touched.began.0, touched.began.1));
        let is_same = |drawn: &Drawn| {
            Arc::ptr_eq(&drawn.queue, queue)
                && (drawn.first, drawn.chosen, drawn.scale) == (first, chosen, scale.to_bits())
        };
        if self.list.as_ref().is_none_or(|(drawn, _)| !is_same(drawn)) {
            let drawn = Drawn {
                queue: queue.clone(),
                first,
                chosen,
                scale: scale.to_bits(),
            };
            let piece = list(&drawn, sheets.playlist, scale, letters);
            self.list = Some((drawn, piece));
        }
        let shown = self.frame.iter().map(|(_, piece)| piece);
        let mut pieces: Vec<Piece> = shown.chain(self.list.iter().map(|(_, piece)| piece)).cloned().collect();
        for piece in &mut pieces {
            piece.place[5] += top as f32;
        }
        pieces
    }

    pub fn title(
        &mut self,
        text: &str,
        place: Area,
        colour: [u8; 4],
        scale: f32,
        letters: &dyn Lettering,
    ) -> Option<Piece> {
        let wanted = (text.to_string(), scale.to_bits());
        if self.title.as_ref().is_none_or(|(known, _)| *known != wanted) {
            let mut page = Page::new(place.width as f32, (place.height + 4) as f32, scale, [0; 4]);
            page.write(letters, text, 0.0, 0.0, place.width as f32, false, colour);
            let piece = page.into_piece(place.x as f32, (place.y - 2) as f32);
            self.title = Some((wanted, piece));
        }
        self.title.as_ref().map(|(_, piece)| piece.clone())
    }
}

fn button_at(x: f32, y: f32) -> Option<Action> {
    let button = BUTTONS
        .iter()
        .find(|(left, width, _)| area(*left, BUTTONS_TOP, *width, 11).contains(x as i32, y as i32));
    button.map(|(_, _, action)| *action)
}

fn frame(sheets: &Sheets, thumb: i32, is_held: bool) -> Bitmap {
    let mut canvas = Bitmap::new(WIDTH, HEIGHT, sheets.playlist.behind);
    let Some(sheet) = sheets.bitmaps.get(&Sheet::Playlist) else {
        return canvas;
    };
    for x in (0..WIDTH).step_by(25) {
        canvas.copy(sheet, area(127, 0, 25, 20), x, 0);
    }
    canvas.copy(sheet, area(0, 0, 25, 20), 0, 0);
    canvas.copy(sheet, area(26, 0, 100, 20), (WIDTH - 100) / 2, 0);
    canvas.copy(sheet, area(153, 0, 25, 20), WIDTH - 25, 0);
    let bottom = HEIGHT - BOTTOM;
    for y in (TOP..bottom).step_by(29) {
        let tall = 29.min(bottom - y);
        canvas.copy(sheet, area(0, 42, 12, tall), 0, y);
        canvas.copy(sheet, area(31, 42, 20, tall), WIDTH - 20, y);
    }
    canvas.copy(sheet, area(0, 72, 125, BOTTOM), 0, bottom);
    canvas.copy(sheet, area(126, 72, 150, BOTTOM), 125, bottom);
    let from = if is_held { area(61, 53, 8, 18) } else { THUMB };
    canvas.copy(sheet, from, WIDTH - 15, TOP + thumb);
    canvas
}

fn list(drawn: &Drawn, colours: PlaylistColours, scale: f32, letters: &dyn Lettering) -> Piece {
    let mut page = Page::new(LIST.width as f32, LIST.height as f32, scale, colours.behind);
    let songs = drawn.queue.songs.iter().enumerate().skip(drawn.first).take(ROWS);
    for (row, (index, song)) in songs.enumerate() {
        let y = (row as i32 * ROW) as f32;
        if drawn.chosen == Some(index) {
            page.fill(y, ROW as f32, colours.behind_chosen);
        }
        let colour = if index == drawn.queue.at {
            colours.current
        } else {
            colours.normal
        };
        let text = format!("{}. {}", index + 1, named(&song.title, &song.artist));
        let wide = LIST.width as f32 - TIME_WIDTH - 6.0;
        page.write(letters, &text, 3.0, y, wide, false, colour);
        let whole = song.seconds.max(0.0) as u64;
        let time = format!("{}:{:02}", whole / 60, whole % 60);
        page.write(
            letters,
            &time,
            LIST.width as f32 - TIME_WIDTH - 2.0,
            y,
            TIME_WIDTH,
            true,
            colour,
        );
    }
    page.into_piece(LIST.x as f32, LIST.y as f32)
}

/// Drawn at the screen's own pixels: letters this small are not readable enlarged.
struct Page {
    width: usize,
    height: usize,
    scale: f32,
    pixels: Vec<[u8; 4]>,
}

impl Page {
    fn new(width: f32, height: f32, scale: f32, behind: [u8; 4]) -> Page {
        let (width, height) = ((width * scale) as usize, (height * scale) as usize);
        Page {
            width,
            height,
            scale,
            pixels: vec![behind; width * height],
        }
    }

    fn fill(&mut self, y: f32, tall: f32, colour: [u8; 4]) {
        let from = (y * self.scale) as usize * self.width;
        let to = ((y + tall) * self.scale) as usize * self.width;
        let end = to.min(self.pixels.len());
        self.pixels[from.min(end)..end].fill(colour);
    }

    fn write(
        &mut self,
        letters: &dyn Lettering,
        text: &str,
        x: f32,
        y: f32,
        wide: f32,
        is_to_the_right: bool,
        colour: [u8; 4],
    ) {
        let line = letters.line_within(text, LETTERS * self.scale, false, wide * self.scale);
        let spare = if is_to_the_right {
            wide * self.scale - line.width as f32
        } else {
            0.0
        };
        let left = (x * self.scale + spare).max(0.0) as usize;
        let above = (ROW as f32 * self.scale - line.height as f32) / 2.0;
        let top = (y * self.scale + above).max(0.0) as usize;
        for (index, alpha) in line.alpha.iter().enumerate() {
            let (column, row) = (index % line.width as usize, index / line.width as usize);
            let (x, y) = (left + column, top + row);
            if *alpha == 0 || x >= self.width || y >= self.height {
                continue;
            }
            let pixel = &mut self.pixels[y * self.width + x];
            let part = *alpha as f32 / 255.0;
            for channel in 0..4 {
                let from = pixel[channel] as f32;
                pixel[channel] = (from + (colour[channel] as f32 - from) * part).round() as u8;
            }
        }
    }

    fn into_piece(self, x: f32, y: f32) -> Piece {
        Piece {
            key: new_key(),
            place: [1.0 / self.scale, 0.0, 0.0, 1.0 / self.scale, x, y],
            picture: Arc::new(Picture {
                width: self.width as u32,
                height: self.height as u32,
                premultiplied_rgba: self.pixels.into_flattened(),
            }),
            opacity: 1.0,
            is_pixel_art: false,
        }
    }
}
