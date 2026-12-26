#[derive(Clone)]
pub struct Bitmap {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<[u8; 4]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub const fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
    Area { x, y, width, height }
}

impl Area {
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    pub const fn below(self, rows: i32) -> Area {
        area(self.x, self.y + rows, self.width, self.height)
    }
}

impl Bitmap {
    pub fn new(width: i32, height: i32, colour: [u8; 4]) -> Bitmap {
        Bitmap {
            width,
            height,
            pixels: vec![colour; (width * height) as usize],
        }
    }

    pub fn get(&self, x: i32, y: i32) -> Option<[u8; 4]> {
        let is_inside = (0..self.width).contains(&x) && (0..self.height).contains(&y);
        is_inside.then(|| self.pixels[(y * self.width + x) as usize])
    }

    pub fn set(&mut self, x: i32, y: i32, colour: [u8; 4]) {
        if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
            self.pixels[(y * self.width + x) as usize] = colour;
        }
    }

    pub fn fill(&mut self, area: Area, colour: [u8; 4]) {
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                self.set(x, y, colour);
            }
        }
    }

    pub fn copy(&mut self, sheet: &Bitmap, from: Area, x: i32, y: i32) {
        for row in 0..from.height {
            for column in 0..from.width {
                if let Some(pixel) = sheet.get(from.x + column, from.y + row) {
                    self.set(x + column, y + row, pixel);
                }
            }
        }
    }

    pub fn into_rgba(self) -> Vec<u8> {
        self.pixels.into_flattened()
    }
}
