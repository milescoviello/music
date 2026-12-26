use std::sync::Arc;

use tiny_skia::{IntRect, Pixmap, PremultipliedColorU8, Transform};

use crate::face::{Picture, Piece, new_key};

pub struct Sprite {
    key: u64,
    picture: Arc<Picture>,
    left: i32,
    top: i32,
}

impl Sprite {
    pub fn new(picture: Pixmap, left: i32, top: i32) -> Sprite {
        Sprite {
            key: new_key(),
            picture: Arc::new(Picture {
                width: picture.width(),
                height: picture.height(),
                premultiplied_rgba: picture.take(),
            }),
            left,
            top,
        }
    }

    pub fn cropped(layer: &Pixmap) -> Option<Sprite> {
        let rows: Vec<_> = layer.pixels().chunks(layer.width() as usize).collect();
        let is_drawn = |pixel: &PremultipliedColorU8| pixel.alpha() > 0;
        let top = rows.iter().position(|row| row.iter().any(is_drawn))?;
        let bottom = rows.iter().rposition(|row| row.iter().any(is_drawn))?;
        let left = rows.iter().filter_map(|row| row.iter().position(is_drawn)).min()?;
        let right = rows.iter().filter_map(|row| row.iter().rposition(is_drawn)).max()?;
        let area = IntRect::from_ltrb(left as i32, top as i32, right as i32 + 1, bottom as i32 + 1)?;
        Some(Sprite::new(layer.clone_rect(area)?, left as i32, top as i32))
    }

    pub fn piece(&self, place: Transform, opacity: f32) -> Piece {
        let place = place.pre_translate(self.left as f32, self.top as f32);
        Piece {
            key: self.key,
            picture: self.picture.clone(),
            place: [place.sx, place.ky, place.kx, place.sy, place.tx, place.ty],
            opacity,
            is_pixel_art: false,
        }
    }
}
