//! The terminal: raw mode on the alternate screen, a grid of cells drawn to and compared
//! with what is already on screen so only changed cells are written, and the keys read
//! from stdin as `Key`s. No library: termios, ioctl and poll.

use std::io::Write;
use std::os::fd::RawFd;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Style {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub dim: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Style {
    pub const PLAIN: Style = Style {
        fg: None,
        bg: None,
        bold: false,
        dim: false,
        underline: false,
        reverse: false,
    };
    pub fn fg(color: Rgb) -> Style {
        Style {
            fg: Some(color),
            ..Style::PLAIN
        }
    }
    pub fn on(mut self, color: Rgb) -> Style {
        self.bg = Some(color);
        self
    }
    pub fn bold(mut self) -> Style {
        self.bold = true;
        self
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Cell {
    /// The character, or empty for the right half of a wide one.
    text: String,
    style: Style,
}

impl Cell {
    fn blank(style: Style) -> Cell {
        Cell {
            text: " ".into(),
            style,
        }
    }
}

pub struct Screen {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
    shown: Vec<Cell>,
    truecolor: bool,
    /// Where the text cursor goes after drawing (a prompt's), or hidden.
    pub cursor: Option<(usize, usize)>,
    force: bool,
}

impl Screen {
    pub fn new(width: usize, height: usize) -> Screen {
        let truecolor = std::env::var("COLORTERM")
            .map(|v| v.contains("truecolor") || v.contains("24bit"))
            .unwrap_or(false)
            || std::env::var("TERM")
                .map(|v| v.contains("direct") || v.contains("kitty") || v.contains("alacritty"))
                .unwrap_or(false);
        Screen {
            width,
            height,
            cells: vec![Cell::blank(Style::PLAIN); width * height],
            shown: Vec::new(),
            truecolor,
            cursor: None,
            force: true,
        }
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.cells = vec![Cell::blank(Style::PLAIN); width * height];
        self.force = true;
    }

    pub fn clear(&mut self, style: Style) {
        for cell in &mut self.cells {
            *cell = Cell::blank(style);
        }
        self.cursor = None;
    }

    pub fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, style: Style) {
        for row in y..(y + h).min(self.height) {
            for col in x..(x + w).min(self.width) {
                self.cells[row * self.width + col] = Cell::blank(style);
            }
        }
    }

    /// Text at a place, cut at `limit` columns; the columns it took.
    pub fn put(&mut self, x: usize, y: usize, text: &str, style: Style, limit: usize) -> usize {
        if y >= self.height {
            return 0;
        }
        let end = (x + limit).min(self.width);
        let mut col = x;
        for ch in text.chars() {
            let ch = if ch.is_control() { ' ' } else { ch };
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            if w == 0 {
                continue;
            }
            if col + w > end {
                break;
            }
            self.cells[y * self.width + col] = Cell {
                text: ch.to_string(),
                style,
            };
            if w == 2 {
                self.cells[y * self.width + col + 1] = Cell {
                    text: String::new(),
                    style,
                };
            }
            col += w;
        }
        col - x
    }

    /// Half-block pixels: each cell two pixels high, the top in the foreground of `▀`.
    pub fn pixels(&mut self, x: usize, y: usize, rgb: &[u8], side: usize, rows: usize) {
        for row in 0..rows {
            for col in 0..side {
                let top = pixel(rgb, side, col, row * 2);
                let bottom = pixel(rgb, side, col, row * 2 + 1);
                if y + row < self.height && x + col < self.width {
                    self.cells[(y + row) * self.width + x + col] = Cell {
                        text: "▀".into(),
                        style: Style::fg(top).on(bottom),
                    };
                }
            }
        }
    }

    /// What changed since the last draw, as escape sequences, to `out`.
    pub fn draw(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        let mut bytes = Vec::with_capacity(4096);
        bytes.extend_from_slice(b"\x1b[?25l");
        let full = self.force || self.shown.len() != self.cells.len();
        let mut current: Option<Style> = None;
        let mut at: Option<(usize, usize)> = None;
        for y in 0..self.height {
            for x in 0..self.width {
                let index = y * self.width + x;
                let cell = &self.cells[index];
                if !full && self.shown[index] == *cell {
                    continue;
                }
                if cell.text.is_empty() {
                    continue;
                }
                if at != Some((x, y)) {
                    bytes.extend_from_slice(format!("\x1b[{};{}H", y + 1, x + 1).as_bytes());
                }
                if current != Some(cell.style) {
                    bytes.extend_from_slice(self.sgr(cell.style).as_bytes());
                    current = Some(cell.style);
                }
                bytes.extend_from_slice(cell.text.as_bytes());
                let w = cell.text.chars().next().and_then(UnicodeWidthChar::width).unwrap_or(1);
                at = Some((x + w, y));
            }
        }
        bytes.extend_from_slice(b"\x1b[0m");
        if let Some((x, y)) = self.cursor {
            bytes.extend_from_slice(format!("\x1b[{};{}H\x1b[?25h", y + 1, x + 1).as_bytes());
        }
        self.shown = self.cells.clone();
        self.force = false;
        out.write_all(&bytes)?;
        out.flush()
    }

    fn sgr(&self, style: Style) -> String {
        let mut codes = vec!["0".to_string()];
        if style.bold {
            codes.push("1".into());
        }
        if style.dim {
            codes.push("2".into());
        }
        if style.underline {
            codes.push("4".into());
        }
        if style.reverse {
            codes.push("7".into());
        }
        if let Some(c) = style.fg {
            codes.push(self.color(c, 38));
        }
        if let Some(c) = style.bg {
            codes.push(self.color(c, 48));
        }
        format!("\x1b[{}m", codes.join(";"))
    }

    fn color(&self, Rgb(r, g, b): Rgb, base: u8) -> String {
        if self.truecolor {
            return format!("{base};2;{r};{g};{b}");
        }
        // The 6x6x6 cube or the grey ramp, whichever is nearer.
        let level = |v: u8| -> u8 {
            if v < 48 {
                0
            } else if v < 115 {
                1
            } else {
                (v - 35) / 40
            }
        };
        let (cr, cg, cb) = (level(r), level(g), level(b));
        let cube = 16 + 36 * cr + 6 * cg + cb;
        let average = (r as u16 + g as u16 + b as u16) / 3;
        let grey = if average > 238 {
            255
        } else {
            232 + ((average.saturating_sub(8)) / 10).min(23) as u8
        };
        let back = |n: u8| -> u8 {
            if n == 0 {
                0
            } else {
                55 + n * 40
            }
        };
        let cube_error = (back(cr) as i32 - r as i32).pow(2)
            + (back(cg) as i32 - g as i32).pow(2)
            + (back(cb) as i32 - b as i32).pow(2);
        let grey_value = 8 + 10 * (grey as i32 - 232);
        let grey_error = 3 * (grey_value - average as i32).pow(2);
        format!("{base};5;{}", if grey_error < cube_error { grey } else { cube })
    }
}

fn pixel(rgb: &[u8], side: usize, x: usize, y: usize) -> Rgb {
    let index = (y.min(side - 1) * side + x.min(side - 1)) * 3;
    if index + 2 < rgb.len() {
        Rgb(rgb[index], rgb[index + 1], rgb[index + 2])
    } else {
        Rgb(0, 0, 0)
    }
}

// MARK: - Raw mode

pub struct Raw {
    saved: libc::termios,
}

impl Raw {
    pub fn enter() -> std::io::Result<Raw> {
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut saved) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut raw = saved;
            libc::cfmakeraw(&mut raw);
            raw.c_oflag |= libc::OPOST;
            libc::tcsetattr(0, libc::TCSANOW, &raw);
            // The alternate screen, bracketed paste, the cursor hidden.
            print!("\x1b[?1049h\x1b[?2004h\x1b[?25l\x1b[2J");
            let _ = std::io::stdout().flush();
            Ok(Raw { saved })
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        print!("\x1b[0m\x1b[?2004l\x1b[?25h\x1b[?1049l");
        let _ = std::io::stdout().flush();
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, &self.saved);
        }
    }
}

pub fn size() -> (usize, usize) {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
            return (ws.ws_col as usize, ws.ws_row as usize);
        }
    }
    (80, 24)
}

// MARK: - Keys

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Enter,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Paste(String),
}

/// Bytes from stdin as keys. `more` says whether more bytes are waiting right now, to tell
/// Escape alone from the start of a sequence.
pub fn decode(bytes: &[u8]) -> Vec<Key> {
    let mut keys = Vec::new();
    let text = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '\x1b' => {
                if i >= chars.len() {
                    keys.push(Key::Escape);
                    continue;
                }
                let next = chars[i];
                if next == '[' || next == 'O' {
                    i += 1;
                    let mut params = String::new();
                    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == ';') {
                        params.push(chars[i]);
                        i += 1;
                    }
                    if i >= chars.len() {
                        break;
                    }
                    let last = chars[i];
                    i += 1;
                    let key = match (last, params.as_str()) {
                        ('A', _) => Some(Key::Up),
                        ('B', _) => Some(Key::Down),
                        ('C', _) => Some(Key::Right),
                        ('D', _) => Some(Key::Left),
                        ('H', _) => Some(Key::Home),
                        ('F', _) => Some(Key::End),
                        ('Z', _) => Some(Key::BackTab),
                        ('~', "1") | ('~', "7") => Some(Key::Home),
                        ('~', "4") | ('~', "8") => Some(Key::End),
                        ('~', "3") => Some(Key::Delete),
                        ('~', "5") => Some(Key::PageUp),
                        ('~', "6") => Some(Key::PageDown),
                        ('~', "200") => {
                            // Bracketed paste, to its end marker.
                            let rest: String = chars[i..].iter().collect();
                            let (pasted, after) = match rest.find("\x1b[201~") {
                                Some(end) => (rest[..end].to_string(), end + 6),
                                None => (rest.clone(), rest.len()),
                            };
                            i += rest[..after].chars().count();
                            Some(Key::Paste(pasted))
                        }
                        _ => None,
                    };
                    if let Some(key) = key {
                        keys.push(key);
                    }
                } else {
                    // Alt+key: treated as the key.
                    i += 1;
                    keys.push(Key::Char(next));
                }
            }
            '\r' | '\n' => keys.push(Key::Enter),
            '\t' => keys.push(Key::Tab),
            '\x7f' | '\x08' => keys.push(Key::Backspace),
            c if (c as u32) < 32 => keys.push(Key::Ctrl((b'a' + (c as u8) - 1) as char)),
            c => keys.push(Key::Char(c)),
        }
    }
    keys
}

/// Waits for stdin or any of `others` to be readable, up to `timeout` (ms, -1 for ever);
/// which were.
pub fn wait(others: &[RawFd], timeout: i32) -> Vec<RawFd> {
    let mut fds: Vec<libc::pollfd> = std::iter::once(0)
        .chain(others.iter().copied())
        .map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let count = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
    if count <= 0 {
        return Vec::new();
    }
    fds.iter()
        .filter(|p| p.revents & (libc::POLLIN | libc::POLLHUP) != 0)
        .map(|p| p.fd)
        .collect()
}

pub fn read_stdin() -> Vec<u8> {
    let mut buffer = [0u8; 4096];
    let count = unsafe { libc::read(0, buffer.as_mut_ptr() as *mut libc::c_void, buffer.len()) };
    if count <= 0 {
        Vec::new()
    } else {
        buffer[..count as usize].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_from_bytes() {
        assert_eq!(decode(b"j"), vec![Key::Char('j')]);
        assert_eq!(decode(b"\x1b[A\x1b[B"), vec![Key::Up, Key::Down]);
        assert_eq!(decode(b"\x1b"), vec![Key::Escape]);
        assert_eq!(decode(b"\x1b[5~"), vec![Key::PageUp]);
        assert_eq!(decode(b"\r"), vec![Key::Enter]);
        assert_eq!(decode(b"\x03"), vec![Key::Ctrl('c')]);
        assert_eq!(decode("音".as_bytes()), vec![Key::Char('音')]);
        assert_eq!(decode(b"\x1b[200~hello\x1b[201~"), vec![Key::Paste("hello".into())]);
    }

    #[test]
    fn only_changes_are_drawn() {
        let mut screen = Screen::new(10, 2);
        let mut out = Vec::new();
        screen.put(0, 0, "hi", Style::PLAIN, 10);
        screen.draw(&mut out).unwrap();
        let first = out.len();
        out.clear();
        screen.draw(&mut out).unwrap();
        assert!(out.len() < first);
        assert!(!String::from_utf8_lossy(&out).contains("hi"));
        screen.put(0, 1, "音", Style::PLAIN, 10);
        out.clear();
        screen.draw(&mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("音"));
    }
}
